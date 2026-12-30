import { APPLE_FM_CONTEXT_WINDOW } from "./context-fit.ts";
import { runWithAgentScope, scopeFor } from "../agents/scope.ts";
import { deferMaintenanceStart, type CompositionMaintenance } from "../composition/maintenance.ts";
// Assembles the session subsystem for the core: store file, crash recovery, compactor with the pre-swap checkpoint,
// the turn runner, the `session.*` handlers. Kept apart from core.ts so the wiring there is one contained block.
import type { AgentRegistry } from "../agents.ts";
import type { HarnessLogger } from "../logger.ts";
import type { Handler } from "../rpc/server.ts";
import { Compactor, defaultCompaction, type CompactionConfig } from "./compaction.ts";
import { createLlmSummarizer } from "./summarizer.ts";
import { ToolPruner, defaultPrune, type PruneConfig, type LayaDecisionPort } from "./pruning.ts";
import { catalogWindow, type ReadCatalog } from "./tokens.ts";
import type { TurnMemory } from "./memory-port.ts";
import { buildSessionMethods, toWireEvent, type SessionMethodDeps } from "./methods.ts";
import type { ChatProvider } from "./provider.ts";
import { SessionStore } from "./store.ts";
import { TurnRunner, type TurnRunnerDeps } from "./turn-loop.ts";
import { RewindService, type RewindFilesPort } from "./rewind.ts";
import type { RewindServiceDeps } from "./rewind.ts";
import type { Summarizer, SummaryPurpose } from "./summarizer.ts";
import type { AuditSink } from "../rbac/audit.ts";
import { SessionError } from "./types.ts";

export interface SessionServiceDeps {
  maintenance?: CompositionMaintenance;
  dbPath: string; clock: () => number; logger: HarnessLogger; agents: AgentRegistry; isStopping: () => boolean;
  memory: TurnMemory;
  /** D120: absent audit refuses rewind; ordinary sessions remain available. */
  audit?: AuditSink;
  rewindFiles?: RewindFilesPort;
  rewindFilesFactory?: (store: SessionStore) => RewindFilesPort;
  rewindProject?: RewindServiceDeps["project"];
  autoRewindProjects?: () => readonly string[];
  /** null: none configured; composition supplies the routed provider pipeline. */
  provider: () => ChatProvider | null;
  /** `session.event` fan-out (opt-in notification; the core binds it to its RPC server). */
  notify: (method: string, params: object, opts: { optIn: true }) => void;
  /** The core's shutdown signal. */
  signal: AbortSignal;
  compaction?: CompactionConfig;
  prune?: PruneConfig;
  laya?: LayaDecisionPort;
  /** Live `decision.confidence.pruning` floor for three-way pruning verdicts. */
  pruneConfidence?: () => number;
  catalog?: ReadCatalog;
  /** Local resources owned by an archived session; observes committed archive/replacement only. */
  onSessionEnd?: (id: string) => void;
  approver?: SessionMethodDeps["approver"];
  linked?: SessionMethodDeps["linked"];
  onProvedTurn?: TurnRunnerDeps["onProvedTurn"];
  onMemoryFailure?: TurnRunnerDeps["onMemoryFailure"];
  /** Final identifier-free turn observations shared by persistent and ephemeral session runners. */
  onTurnTelemetry?: (
    telemetry: import("./turn-telemetry.ts").TurnTelemetry,
    context: { sessionId: string; turnId: string; agentId: string },
  ) => void;
}

export interface SessionService { ephemeral(): SessionService; forSession(id: string): SessionService; compactor: Compactor; pruner: ToolPruner; rewind: RewindService; store: SessionStore; runner: TurnRunner; methods: Record<string, Handler>; recovered: number; close(budgetMs?: number): Promise<void> }

export function openSessionService(d: SessionServiceDeps): SessionService {
  const store = new SessionStore({ path: d.dbPath, clock: d.clock });
  if (d.onSessionEnd) store.onArchived(d.onSessionEnd);
  // Acceptance 7: recover interrupted turns before admitting new work; maintenance can inspect their original state first.
  const maintenanceAbort = new AbortController();
  const maintenanceSignal = AbortSignal.any([d.signal,maintenanceAbort.signal]);
  let recovered = 0;
  const recover = () => { recovered = store.recoverRunningTurns().length;
    if (recovered > 0) d.logger.warn("session turns recovered as failed", { count: recovered }); };
  const unwatchRecovery = deferMaintenanceStart(d.maintenance, recover);
  if (!unwatchRecovery) recover();
  const pruner = new ToolPruner(store, d.prune ?? defaultPrune(), { ...(d.laya ? { decide: d.laya } : {}), ...(d.pruneConfidence ? { minConfidence: d.pruneConfidence } : {}), signal: maintenanceSignal, emit: (type, attrs) => d.logger.info(type, attrs) });
  const makeSummarizer = (purpose: SummaryPurpose): Summarizer => async (messages, maxTokens, sessionId, caller) => {
    const provider = d.provider(); const session = sessionId && store.getSession(sessionId);
    if (!provider || !session || maintenanceSignal.aborted) throw Error("summary-model-unavailable");
    const windows = (provider.roleModels?.("summarize") ?? []).map(m => (d.catalog ? catalogWindow(d.catalog,m) : undefined) ?? 8192);
    const window = windows.length ? Math.min(...windows) : 8192;
    const inputMax = Math.min(2048,window - maxTokens - 256);
    if (inputMax < 32) throw Error("summary-context-unavailable");
    return createLlmSummarizer(provider, { sessionId: session.id, agentId: session.agentId, principal: session.owner, ...(caller ? { caller } : {}), signal: maintenanceSignal },inputMax, chunk => {
      for (const sample of chunk.measurements ?? []) compactor.meter.observe(sample.model,sample.estimatedInputTokens,sample.inputTokens);
    }, purpose)(messages, maxTokens);
  };
  const compactor = new Compactor(store, d.compaction ?? defaultCompaction(), {
    pruner,
    emit: (type, attrs) => d.logger.info(type, attrs),
    summarizer: makeSummarizer("compaction"),
    // D23: the engine checkpoint `compaction` precedes every swap; an incognito session never checkpoints (D92 §3.3).
    beforeSwap: async ({ sessionId }) => {
      const s = store.getSession(sessionId);
      if (!s || s.memoryMode === "incognito") return "skipped";
      await runWithAgentScope(scopeFor(s.agentId, d.agents.workspaceOf?.(s.agentId) ?? `agents/${s.agentId}/workspace`), () => d.memory.checkpoint({ agentId: s.agentId, reason: "compaction" }));
    },
    onError: (what, err) => d.logger.warn(`${what} failed`, { err }),
  });
  const checkpoints = d.dbPath !== ":memory:" ? d.rewindFiles ?? d.rewindFilesFactory?.(store) : undefined;
  const rewind = new RewindService({ store, now: d.clock, summarize: makeSummarizer("lesson"), signal: maintenanceSignal,
    ...(d.rewindProject ? { project: d.rewindProject } : {}),
    ...(d.autoRewindProjects ? { autoProjects: d.autoRewindProjects } : {}),
    audit: d.audit ?? { append() { throw new SessionError("storage", "rewind audit is unavailable", "audit-unavailable"); } },
    ...(checkpoints ? { files: checkpoints } : {}),
    onError: err => d.logger.warn("rewind helper unavailable; persisted path remains authoritative", { err }),
    notify: event => {
      const session = store.getSession(event.sessionId);
      if (session) d.notify("session.event", { agentId: session.agentId, event: toWireEvent(event) }, { optIn: true });
    } });
  const runner = new TurnRunner({
    workspace: id => d.agents.workspaceOf?.(id) ?? `agents/${id}/workspace`,
    store, compactor, rewind, ...(checkpoints ? { checkpoints } : {}), ...(d.catalog ? { catalog: d.catalog } : {}), memory: d.memory, provider: d.provider, signal: d.signal,
    logger: { info: (m, f) => d.logger.info(m, f), warn: (m, f) => d.logger.warn(m, f) },
    ...(d.onTurnTelemetry ? { onTurnTelemetry: d.onTurnTelemetry } : {}),
    ...(d.onProvedTurn ? { onProvedTurn: d.onProvedTurn } : {}), ...(d.onMemoryFailure ? { onMemoryFailure: d.onMemoryFailure } : {}),
    notify: (e, s) => d.notify("session.event", { agentId: s.agentId, event: toWireEvent(e) }, { optIn: true }),
  });
  const modelContextWindow = (profile: string): number | undefined => {
    const windows = (d.provider()?.contextModels?.("", profile) ?? []).flatMap(model => {
      if (model.provider === "apple-fm" && model.model === "system") return [APPLE_FM_CONTEXT_WINDOW];
      const window = d.catalog ? catalogWindow(d.catalog, model) : undefined;
      return window === undefined ? [] : [window];
    });
    return windows.length ? Math.min(...windows) : undefined;
  };
  const methods = buildSessionMethods({ modelContextWindow, runtimeFor: id => { const r = service.forSession(id); return { store: r.store, runner: r.runner, compactor: r.compactor, rewind: r.rewind }; }, ephemeral: () => { const r = service.ephemeral(); return { store: r.store, runner: r.runner, compactor: r.compactor, rewind: r.rewind }; }, storeFor: id => service.forSession(id).store, modelProfiles: () => d.provider()?.modelProfiles?.() ?? [], defaultProfile: id => d.provider()?.defaultModelProfile?.(id), store, runner, compactor, rewind, agents: d.agents, isStopping: d.isStopping, ...(d.approver ? { approver: d.approver } : {}), ...(d.linked ? { linked: d.linked } : {}) });
  let volatile: SessionService | undefined;
  const service: SessionService = {
    ephemeral: () => volatile ??= openSessionService({ ...d, dbPath: ":memory:" }),
    forSession: id => volatile?.store.getSession(id) ? volatile : service,
    store, runner, compactor, pruner, rewind, methods, get recovered() { return recovered; },
    // A turn that ignores the shutdown abort is not waited for beyond the budget: it stays `running` in the file and the
    // next start marks it failed (recovery), so nothing is lost by closing the store under it.
    async close(budgetMs = 5_000) {
      unwatchRecovery?.();
      if (volatile) await volatile.close(budgetMs);
      maintenanceAbort.abort(Error("session-maintenance-closed"));
      compactor.stop();
      let timer: NodeJS.Timeout | undefined;
      try {
        // Abort owned Git/approval work immediately; drain it alongside the runner's existing shutdown budget.
        await Promise.all([checkpoints?.close?.(),
          Promise.race([runner.idle(), new Promise<void>((res) => { timer = setTimeout(res, budgetMs); timer.unref(); })])]);
      } finally { clearTimeout(timer); }
      store.close();
    },
  };
  return service;
}
