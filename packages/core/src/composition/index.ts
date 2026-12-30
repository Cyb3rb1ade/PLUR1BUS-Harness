import { composeLearning } from '../dreams/learn/compose.ts';
import type { LearnService } from '../dreams/learn/service.ts';
import { createAppleFmRuntime, type AppleFmRuntime, type AppleFmOptions } from "./apple-fm.ts";
import { pinnedGit } from "../external-agents/git.ts";
import { gitText } from "../collab/verifier.ts";
import { composeA2a } from "./a2a.ts";
import { availableParallelism, freemem, totalmem } from 'node:os';
import { isA2aTarget, targetRunner } from "../collab/target.ts";
import { createTurnObserver } from './turn-observer.ts';
import { SecretFormsCache, type SecretFormsSnapshot } from '../logs/secret-forms.ts';
import { createMemoryTools } from '../tools/memory.ts';
import { createWebFetch } from '../tools/web/fetch.ts';
import { restoreSessionSkills } from './session-skills.ts';
import { ruleSkills, selectDecisionSkills } from '../decision/skills.ts';
import { SessionModelRouting } from './model-routing.ts';
import { DecisionClient } from '../decision/client.ts';
import { createSystemOneBackend } from '../decision/system-one.ts';
import { decisionPruningPort } from '../decision/pruning.ts';
import { DEFAULT_PRUNE_CONFIDENCE } from '../session/pruning.ts';
import { toWireEvent } from '../session/methods.ts';
import { SkillMining } from '../skill-mining/miner.ts';
import { SkillReview, UnavailableSkillProposals } from '../skill-mining/review.ts';
import { WorkflowEvidence } from '../skill-mining/evidence.ts';
import { toolEntry } from '../toolcall/live-index.ts';
import { testModel } from './model-test.ts';
import { authenticatedPrincipal } from '../rbac/guard.ts';
import { loadClassProfiles } from '../triage/classes.ts';
import { ExtensionCapabilityFeed } from '../toolcall/extension-feed.ts';
import { LiveCapabilityIndex } from '../toolcall/live-index.ts';
import { createHostctlPool } from '../../../hostctl/src/pool.ts';
import { composeVoice, type VoiceRuntime } from './voice.ts';
import { deferMaintenanceStart, type CompositionMaintenance } from './maintenance.ts';
import { createOpenAIRuntime, type OpenAIRuntime } from '../openai-auth/runtime.ts';
import { createMediaSurface, mediaActionHash } from '../rpc/media-surface.ts';
import { decide } from '../policy/index.ts';
import { connectionSurface } from '../rbac/connection-surface.ts';
import { RpcError } from '../rpc/errors.ts';
import type { CacheTelemetry } from '../prompt/index.ts';
import type { Handler } from '../rpc/server.ts';
import { join } from 'node:path';
import { mkdir, writeFile } from 'node:fs/promises';
import { randomUUID } from 'node:crypto';
import type { HarnessConfig } from '@plur1bus/config-schema';
import type { Engine } from '@cyb3rb1ade/plur1bus-memory/types/engine.js';
import type { AgentRegistry } from '../agents.ts';
import type { HarnessLogger } from '../logger.ts';
import type { SecretStore } from '../secrets/store.ts';
import type { Egress } from '../egress/service.ts';
import type { PermissionRuntime } from '../approvals/runtime.ts';
import type { AuditSink } from '../rbac/audit.ts';
import type { IdentityService } from '../identity/service.ts';
import { deriveUserPrincipal } from '../identity/principals.ts';
import { createRecallScopeProvider } from '../identity/recall.ts';
import { engineTurnMemory } from '../session/memory-port.ts';
import { openSessionService, type SessionService } from '../session/service.ts';
import { sessionRoleFactory, sessionMaintenance } from '../session/maintenance.ts';
import type { ChatProvider, ChatRequest } from '../session/provider.ts';
import { createCallBudget, type CallBudget } from '../budget/index.ts';
import { createPolicyAudit } from '../policy/audit.ts';
import type { GrantSource } from '../policy/index.ts';
import { composeExtensions, type ExtensionMcpAuth } from './extensions.ts';
import { createSshImportService, buildSshImportMethods, type SshImportService } from '../import/ssh-service.ts';
import { composeMedia, type MediaDefinition } from './media.ts';
import { composeAuth, type ProviderDefinition, type RefusedProvider } from './auth.ts';
import { composeTools, type ToolCompositionOptions } from './tools.ts';
import { agentSecretRefs } from '../agents/secrets.ts';
import type { SecretNamesPort } from '../tools/secret-names.ts';
import { createWriter } from '../logs/writer.ts';
import { createEngineCompletion } from '../engine/llm.ts';
import { runWithAgentScope, scopeFor } from '../agents/scope.ts';
import { createTurnProvider, type TurnProviderOptions } from './provider.ts';
import { NO_REASONING, type ReasoningDescriptor } from '../../../providers/src/reasoning.ts';
import { fitToWire } from '../discovery/reasoning.ts';
import type { ChatModelSources } from '../session/chat-models.ts';
import { ToolRegistry } from '../tools/registry.ts';
import { firstPartyToolNames } from '../toolcall/first-party-metadata.ts';
import { createCollab, alsAgentScopePort, type Collab } from '../collab/index.ts';
import { liveLogsRedactionPort } from '../collab/ports.ts';
import { ChatPromotion, promotionMethods } from '../collab/chat-promotion.ts';
import { CodingGate } from '../collab/coding-gate.ts';
import { sandboxVerifier } from '../collab/verifier.ts';
import { codingMethods, reviewHooks, type CodingCompletion } from '../collab/coding-surface.ts';
import { composedAgentRunner } from './collaboration.ts';
import { wireExternalAgents } from './external-agents.ts';
import { collabMemory, externalMemory } from '../memory-exposure/index.ts';
import { createExternalTurnService } from '../external-turn/index.ts';
import { legacyAdapter } from './legacy.ts';
import { composeMediaSearch, mediaSearchMethods } from './media-search.ts';
import { createChannelUploadService } from './channel-uploads.ts';
import { createMediaOutputStore } from '../media-output-store.ts';
import { mediaToInbox } from '../inbox/producers.ts';
import { isLocalEndpoint, localEndpoints, localOnlyFor, localOnlyShared, LOCAL_ONLY_REASON, LOCAL_ONLY_HINT } from '../privacy/local-only.ts';
import { subjectForOrigin } from './protocols.ts';
import { CodingSessions } from '../coding/sessions.ts';
import { createRedactor } from '../logs/redact.ts';
import { CodingActions } from '../coding/actions.ts';
import { CODING_TOOL_NAMES, composeCodingTools } from '../coding/profile.ts';
import { buildCodeSurface } from '../rpc/code-surface.ts';
import { LOCAL_OWNER } from '../rbac/guard.ts';
import { ownerOf } from '../session/methods.ts';
import type { SessionOrigin } from '../session/types.ts';
import { rewindProjectContext } from '../session/rewind-project.ts';
import { RewindCheckpoints } from '../session/rewind-checkpoints.ts';

export interface CompositionOptions {
  appleFm?: Pick<AppleFmOptions, "slot" | "platform">;
  /** Internal loopback-only System One test endpoint; never a configuration or RPC field. */
  decisionTestOrigin?: string;
  projectWorktrees?: import("../collab/coding-surface.ts").ProjectWorktreePort;
  delegationTargets?: readonly import("../collab/target.ts").DelegationTarget[];
  /** Trusted in-process surfaces register here; no auth RPC is added. */
  voiceAudio?: import("../voice/v3.ts").VoiceV3Deps["audio"];
  onOpenAI?: (auth: import('../openai-auth/service.ts').AuthService) => void;
  onVoice?: (voice: import("../voice/runtime.ts").VoiceRuntime & Partial<Pick<VoiceRuntime, "openTalk" | "metrics" | "renderMetrics" | "v3">>) => void;
  definitions?: Readonly<Record<string, ProviderDefinition>>;
  fetch?: typeof fetch;
  providers?: Pick<TurnProviderOptions, 'profiles' | 'family' | 'router' | 'onPrompt' | 'maxTokens' | 'topK' | 'maxRounds' | 'billing'>;
  /** Test seam: replaces the turn provider factory (e.g. to prove partial initialisation closes what it opened). */
  createTurnProvider?: typeof createTurnProvider;
  tools?: Partial<Pick<ToolCompositionOptions, 'roots' | 'deny' | 'exec' | 'host' | 'extra' | 'mcp' | 'media' | 'documents'>>;
}
export interface CompositionDeps {
  learningMetrics?: Pick<import('../metrics/metrics.ts').Metrics, 'learnRun' | 'learnFinding'>;
  securePath?: (path: string, options?: { mode?: number }) => unknown;
  appleFm?: AppleFmRuntime;
  /** Background startup waits for the authenticated maintenance release. */
  maintenance?: CompositionMaintenance;
  mediaHostFetchReady?: boolean;
  supervised?: boolean;
  systemJobs?: import('../system-jobs/index.ts').SystemJobs;
  resolveCollaborationPerson?: (id: string) => import("../rbac/types.ts").Principal | null;
  voiceConfigSource?: import("../voice/v3.ts").VoiceV3Deps["set"];
  /** Owner SSH connection writes use the supervisor's existing validated configuration transaction. */
  importConfigSource?: (changes: { key: string; value: unknown }[]) => Promise<void> | null;
  resolvePrincipal?: import("../rbac/guard.ts").PrincipalResolver;
  policyShadow?: import("../shadow/compare.ts").DecisionShadow;
  home: string; config: () => HarnessConfig; engine: Engine; agents: AgentRegistry; logger: HarnessLogger;
  /** Live configuration events owned by the existing ConfigSource; no filesystem watcher or polling. */
  configChanges?: (listener: () => void) => () => void;
  /** Connection-derived trust for secret setup; no request field can supply it. */
  surfaceOf?: import('./extensions.ts').ExtensionCompositionOptions['surfaceOf'];
  /** Trusted provisioned runtime metadata; a missing uv/Python pair remains needs-setup. */
  mcpRuntime?: import('../mcp/extension-metadata.ts').McpExtensionRuntime;
  mcpAuth?: ExtensionMcpAuth;
  /** Already admitted turns retain memory access if the agent is paused while their reply is running. */
  memoryAgents?: AgentRegistry;
  secrets: SecretStore; egress: Egress; permissions: PermissionRuntime; audit: AuditSink; identity: IdentityService;
  clock: () => number; signal: AbortSignal; isStopping: () => boolean;
  notify: (method: string, params: object, opts: import("../rpc/server.ts").NotifyOptions) => void;
  approver?: import("../session/methods.ts").SessionMethodDeps["approver"];
  onStoredCapture?: (agentId: string) => void;
  /** The key the installation owner's terminal writes under beside their own, or null (identity/recall.ts). */
  ownerTerminal?: () => string | null;
  /** Final session-turn observations for the core's metrics aggregate. */
  onProvedTurn?: (agentId: string, person: string) => Promise<void>;
  onMemoryFailure?: (what: "recall" | "capture", reason: string) => void;
  onTurnTelemetry?: (telemetry: import("../session/turn-telemetry.ts").TurnTelemetry) => void;
  provider?: ChatProvider; options?: CompositionOptions;
  /** Inbox notices for media-index events; absent: the events only reach the log. */
  inbox?: import('../inbox/service.ts').InboxPort;
  /** web.search over the SearXNG sidecar (`sidecars/web-search.ts`); absent, no search tool is registered. */
  webSearch?: import('../tools/web/search.ts').WebSearch;
  memorySensitivity?: import("../memory-sensitivity/service.ts").MemorySensitivityService | (() => import("../memory-sensitivity/service.ts").MemorySensitivityService | null | undefined);
  /** Per-chat model choice (D112 catalog): reasoning per model before the wire fit, catalog facts and provider endpoints. */
  chatModels?: Pick<ChatModelSources, 'catalog' | 'endpoint'> & { reasoning(provider: string, model: string): ReasoningDescriptor };
}
export interface TurnComposition { learn: LearnService | null; /** Trusted channel ingress; stores bytes and enqueues background indexing only. */ ingestChannelAttachments: ReturnType<typeof createChannelUploadService>; codeSessions?: CodingSessions; a2a?: import("../a2a/peer-client.ts").A2aPeerClient | undefined;  importSsh: SshImportService; /** The turn provider's prompt-cache telemetry (process-local; null when no turn provider is composed). */ cacheTelemetry: CacheTelemetry | null; engineComplete: (agentId: string, params: import("@cyb3rb1ade/plur1bus-memory/types/engine.js").LlmParams) => Promise<import("@cyb3rb1ade/plur1bus-memory/types/engine.js").LlmResult>;  /** The turn call budget (L8), shared with the re-embedding run; null when its store could not be opened. */ budget: CallBudget | null; skillReview: SkillReview; mining: SkillMining; capabilities: LiveCapabilityIndex; /** Provider definitions refused at composition (`E_CONFIG_INVALID`); they serve no turn. Empty when all were composed. */ refusedProviders: readonly RefusedProvider[]; discoveryCredentials: (definition: ProviderDefinition) => import("../auth/credentials.ts").CredentialsProvider | undefined; voice: VoiceRuntime; openai: OpenAIRuntime; sessions: SessionService; collab: Collab | null; surfaceMethods: Record<string, Handler>; chatModels: ChatModelSources; close(): Promise<void> }
/** secret_names backend: the agent's configured secret references, with presence from the store's metadata (never a value). */
export function secretNamesPort(d: Pick<CompositionDeps, 'config' | 'secrets'>): SecretNamesPort {
  return {
    async namesFor(agentId) {
      const cfg = d.config(), agent = Object.hasOwn(cfg.agents, agentId) ? cfg.agents[agentId] : undefined;
      if (!agent) return [];
      const refs = agentSecretRefs(cfg, agent);
      let held: Map<string, string | undefined> | undefined;
      try { const status = await d.secrets.status({ kind: 'core' }); if (status.secrets) held = new Map(status.secrets.map(s => [s.name, s.description])); } catch { /* presence stays unknown; the names are still true */ }
      return refs.map(r => { const description = held?.get(r.name); return { name: r.name, scope: r.scope, ...(held ? { present: held.has(r.name) } : {}), ...(description ? { description } : {}) }; });
    },
  };
}
/**
 * D109: the approval service's repeat-denied / prompt-cap context for one dispatched call. The permission stores are opened by
 * `beforeTools` before any dispatch; if they are not, this throws and the dispatcher refuses the call (fail closed).
 */
export function approvalPolicyContext(
  permissions: Pick<PermissionRuntime, 'current'>,
  originOf?: (sessionId: string) => SessionOrigin | null | undefined,
): NonNullable<TurnProviderOptions['policyContext']> {
  return (ctx, req) => {
    const opened = permissions.current();
    if (!opened) throw new Error('approval service unavailable');
    const base = opened.service.policyContext()(ctx);
    if (!originOf) return base;
    const sessionId = ctx.sessionId ?? req?.sessionId;
    const kind = subjectForOrigin(sessionId ? originOf(sessionId) : undefined);
    return { ...base, subject: base.subject ?? { kind, agentId: ctx.agentId } };
  };
}
/** Router events and billing refusals go to the core log and the audit log, tagged with their turn. */
export function routerEventSink(d: Pick<CompositionDeps, 'logger' | 'audit' | 'clock'>): NonNullable<TurnProviderOptions['onRouterEvent']> {
  return (event, turn) => {
    const { type, ...detail } = event;
    const fields = { ...detail, ...turn };
    if (type === 'provider.breaker' || type === 'provider.retry') d.logger.info(type, fields); else d.logger.warn(type, fields);
    try { d.audit.append({ at: d.clock(), actor: { user: 'core', host: 'core' }, action: type, target: 'target' in event ? `${event.target.provider}/${event.target.model}` : `${event.to.provider}/${event.to.model}`, detail: fields }); }
    catch (e) { d.logger.warn('router event audit failed', { err: e, type }); }
  };
}
/** Composition owns session lifetime and its dependent turn services. Bootstrap retains engine/secret/RPC ownership. */
export async function openTurnComposition(d: CompositionDeps): Promise<TurnComposition> {
  const disposers: (() => void | Promise<void>)[] = [];
  // The scope owns registrations even when a child constructor throws before returning its own closer.
  if (d.maintenance) {
    const maintenance = d.maintenance;
    d = { ...d, maintenance: { held: () => maintenance.held(), onRelease: start => {
      const unwatch = maintenance.onRelease(start); disposers.push(unwatch); return unwatch;
    } } };
  }
  const isolated = <T>(name: string, create: () => T): T | null => { try { return create(); } catch (e) { d.logger.error(`${name} unavailable`, { err: e }); return null; } };
  const options = d.options ?? {};
  const principal = (req: ChatRequest) => {
    const linked = req.caller && d.identity.resolve(req.caller);
    return linked ? deriveUserPrincipal(linked.humanId) : req.principal!;
  };
  const scope = createRecallScopeProvider(d.identity, { id: LOCAL_OWNER.userId, terminal: d.ownerTerminal ?? (() => null) });
  const memory = engineTurnMemory({ engine: d.engine, config: d.config, agents: d.memoryAgents ?? d.agents, logger: d.logger, captureSignal: d.signal, isStopping: d.isStopping, ...(d.onStoredCapture ? { onStoredCapture: d.onStoredCapture } : {}), identity: d.identity, scope });
  const cfg = d.config();
  const budget = isolated('turn budget', () => createCallBudget({ path: join(d.home, 'state', 'budget.sqlite'), clock: { now: d.clock }, ...(d.maintenance ? { maintenance: d.maintenance } : {}), emitter: { emit(event) {
    if (event.type === 'refuse') d.audit.append({ at: d.clock(), actor: { user: 'core', host: 'core' }, action: 'budget.refused', target: event.refusal.id || 'global', detail: { ...event.refusal } });
    else if (event.type === 'expire') d.logger.warn('budget.reservation_expired', { ...event });
  } } }));
  if (budget) disposers.push(() => budget.close());
  // Everything after the first disposer runs under this try: a partial initialisation closes what it already opened.
  try {
    const capabilities = new LiveCapabilityIndex(d.home, d.clock, d.engine);
    if (d.supervised) { const feed = new ExtensionCapabilityFeed(d.home); capabilities.extensionFeed = feed; feed.onChanged = () => { void capabilities.syncExtensions().catch(() => {}); }; disposers.push(() => feed.close()); }
    disposers.push(() => capabilities.close());
    const workflowEvidence = new WorkflowEvidence(join(d.home, 'state', 'skill-mining.sqlite')); disposers.push(() => workflowEvidence.close());
    const startCapabilities = () => {
      capabilities.recheck(); capabilities.watchSkills();
      if (d.systemJobs) {
        const job = capabilities.job(); d.systemJobs.register(job);
        const timer = setInterval(() => { if (!d.signal.aborted && (job.nextRunAt() ?? Infinity) <= d.clock()) void d.systemJobs!.run(job.spec.name, {}, { trigger: 'cron', signal: d.signal }).catch(err => d.logger.warn('capability recheck failed', { err })); }, 60_000);
        timer.unref(); disposers.push(() => clearInterval(timer));
      }
    };
    const unwatchCapabilities = deferMaintenanceStart(d.maintenance, startCapabilities);
    if (unwatchCapabilities) disposers.push(unwatchCapabilities); else startCapabilities();
    const appleFm = d.appleFm ?? createAppleFmRuntime({ home: d.home, config: d.config, ...options.appleFm });
    const definitions = options.definitions ?? Object.fromEntries(Object.entries(cfg.providers).filter(([, value]) => !!value && typeof value === 'object' && 'wireFormat' in value)) as Record<string, ProviderDefinition>;
    const openai = createOpenAIRuntime(d); disposers.push(() => openai.close());
    let sessions: SessionService;
    const voice = composeVoice(d, openai, budget, () => sessions); disposers.push(() => voice.close());
    // Secret values this composition leased (provider credentials, media keys), newest kept. With every value the secret store's
    // redaction registry holds, they are what a failed tool's TurnToolError.detail and each successful tool result are redacted
    // against before anyone stores or sends them.
    const registered = new Set<string>();
    const composedForms = new SecretFormsCache();
    const secretValues = (): Set<string> => new Set([...registered, ...(d.secrets.redaction?.values() ?? [])]);
    const knownSecrets = (): SecretFormsSnapshot => {
      const shared = d.secrets.redaction;
      const base = new Set(shared?.values() ?? []);
      if (shared && typeof shared.snapshot === 'function' && [...registered].every(value => base.has(value))) return shared.snapshot();
      return composedForms.snapshot(secretValues());
    };
    const secretForms = (): readonly string[] => knownSecrets().forms;
    const registerSecret = (value: string) => { d.secrets.redaction?.register(value); registered.delete(value); registered.add(value); if (registered.size > 256) registered.delete(registered.values().next().value!); };
    disposers.push(() => registered.clear());
    const auth = isolated('turn providers', () => composeAuth({ config: cfg, definitions, appleFm, openai, secrets: d.secrets, egress: d.egress, registerSecret, log: record => d.logger.info('turn.stage', { ...record }), ...(options.fetch ? { fetch: options.fetch } : {}) }));
    if (auth) disposers.push(() => auth.close());
    for (const r of auth?.refused ?? []) d.logger.error('turn provider refused', { code: r.code, provider: r.provider, reason: r.reason });
    const hostctl = createHostctlPool({ config: cfg.tools?.hostctl, audit: event => d.audit.append({ at: d.clock(), actor: { user: event.principal, host: 'local' }, action: event.operation, target: event.paths.join(';'), detail: { ...event } }) });
    disposers.push(() => hostctl.close());
    const audit = createPolicyAudit({ sink: d.audit, clock: { now: d.clock }, ...(d.secrets.redaction ? { redactor: d.secrets.redaction.redactor() } : {}) });
    const execOutput = createWriter({ dir: join(d.home, 'logs'), role: 'core.out', source: { kind: 'harness', id: 'exec', version: '0.1.0' }, now: d.clock, ...(d.secrets.redaction ? { redactor: d.secrets.redaction.redactor() } : {}) });
    disposers.push(() => execOutput.close());
    const a2a = budget ? isolated('A2A client', () => composeA2a(d, budget, registerSecret)) : null;
    if (a2a) disposers.push(() => a2a.close());
    const grants: GrantSource = { maxGrantDays: () => d.config().approvals?.maxGrantDays ?? 90, list: q => d.permissions.current()?.grants.list(q) ?? [], get: id => d.permissions.current()?.grants.get(id) };
    // MCP-stdio stderr is child output like exec's: the same envelope (process.output.line, untrusted, redacted, line-capped), attributed to the harness's MCP client.
    // Registered before the registry so shutdown (reverse order) stops the servers, and flushes their last lines, before this writer closes.
    const mcpOutput = createWriter({ dir: join(d.home, 'logs'), role: 'core.out', source: { kind: 'harness', id: 'mcp', version: '0.1.0' }, now: d.clock, ...(d.secrets.redaction ? { redactor: d.secrets.redaction.redactor() } : {}) });
    disposers.push(() => mcpOutput.close());
    const extensions = await composeExtensions({ home: d.home, config: d.config, secrets: d.secrets, egress: d.egress,
      logger: d.logger, output: mcpOutput, clock: d.clock, ...(d.supervised ? { supervised: true } : {}),
      ...(d.configChanges ? { configChanges: d.configChanges } : {}),
      ...(d.resolvePrincipal ? { resolvePrincipal: d.resolvePrincipal } : {}),
      ...(d.surfaceOf ? { surfaceOf: d.surfaceOf } : {}), ...(d.mcpRuntime ? { runtime: d.mcpRuntime } : {}),
      ...(d.mcpAuth ? { auth: d.mcpAuth } : {}), ...(d.maintenance ? { maintenance: d.maintenance } : {}) });
    disposers.push(() => extensions.close());
    const mcp = extensions.registry;
    const mcpExtensions = extensions.controller;
    const importSsh = createSshImportService({ store: d.secrets, clock: d.clock, audit: d.audit,
      egress: () => d.config().egress,
      ...(d.resolveCollaborationPerson ? { person: d.resolveCollaborationPerson } : {}),
      config: () => d.config().import?.ssh?.connections ?? {},
      setConnections: connections => d.importConfigSource?.([{ key: 'import.ssh.connections', value: connections }]) ?? null });
    disposers.push(() => importSsh.close());
    const unwatchSsh = d.configChanges?.(() => importSsh.configChanged());
    if (unwatchSsh) disposers.push(unwatchSsh);
    const sshMethods = buildSshImportMethods(importSsh, d.resolvePrincipal ?? (() => null), d.surfaceOf);
    const mediaConfig = cfg.providers.media as { adapters?: MediaDefinition[] } | undefined;
    let media = options.tools?.media ?? null;
    // privacy.localOnly for media generation: per agent inside a turn, installation-wide for a direct RPC call.
    const mediaPrivacy = { localOnly: (agentId?: string) => localOnlyFor(d.config(), agentId), localEndpoints: () => localEndpoints(d.config()) };
    const mediaLocal = new Map<string, () => boolean>();
    if (!media) try { const composed = await composeMedia(d.home, mediaConfig?.adapters ?? [], d.secrets, d.egress, registerSecret, mediaPrivacy, d.maintenance, d.logger); if (composed) { mediaLocal.set(composed.adapter.id, composed.local); disposers.push(composed.close); } media = composed; }
    catch (e) { d.logger.error('turn media unavailable', { err: e }); }
    const adapters = media ? [media.adapter] : [];
    for (const definition of (mediaConfig?.adapters ?? []).slice(1)) {
      try {
        const configured = await composeMedia(d.home, [definition], d.secrets, d.egress, registerSecret, mediaPrivacy, d.maintenance, d.logger);
        if (configured) { adapters.push(configured.adapter); mediaLocal.set(configured.adapter.id, configured.local); disposers.push(configured.close); }
      } catch (error) { d.logger.error('media adapter unavailable', { err: error }); }
    }
    const mediaStore = media?.store ?? createMediaOutputStore(d.home, d.logger);
    if (!media) {
      // The core owns this home exclusively. Upload-only installations need the same crash recovery as generation.
      const unwatchRecovery = deferMaintenanceStart(d.maintenance, () => mediaStore.recoverStaging());
      if (unwatchRecovery) disposers.push(unwatchRecovery);
      else await mediaStore.recoverStaging();
    }
    const mediaSurface = createMediaSurface({ home: d.home, adapters, store: mediaStore, budget, signal: d.signal,
      notify: (method, params, opts) => d.notify(method,params,opts),
      async policy(operation, request, agentId, principal, ctx, adapterId) {
        if (!d.agents.has(agentId)) throw new RpcError('E_AGENT_UNKNOWN','unknown media agent');
        // An adapter composed elsewhere (a test seam) has no locality record and counts as cloud.
        if (localOnlyFor(d.config(), agentId) && !(adapterId !== undefined && mediaLocal.get(adapterId)?.() === true)) throw new RpcError('E_DENIED', `media adapter ${adapterId ?? 'unknown'} is not a local model; ${LOCAL_ONLY_HINT}`, { reason: LOCAL_ONLY_REASON });
        await d.permissions.open();
        const decision = decide({ capability: `media.${operation}`, tool: `media.${operation}`, flags: { outsideRoots: false, denyListHit: false }, actionHash: mediaActionHash(operation,request,agentId) },
          { principal: { person: principal.userId }, subject: { kind: 'agent', agentId }, surface: connectionSurface({ principal, now: d.clock() }) }, { grants, clock: { now: d.clock } });
        d.audit.append({ at: d.clock(), actor: { user: principal.userId, host: 'rpc' }, action: `media.${operation}.${decision.kind}`, target: agentId, detail: { capability: `media.${operation}` } });
        if (decision.kind !== 'allow') throw new RpcError(decision.kind === 'ask' ? 'E_APPROVAL_REQUIRED' : 'E_DENIED','media policy refused',{ reason: decision.kind === 'deny' ? decision.reason : 'approval-required' });
      }
    });
    const unwatchMediaRecovery = deferMaintenanceStart(d.maintenance, () => mediaSurface.recover());
    if (unwatchMediaRecovery) disposers.push(unwatchMediaRecovery); else await mediaSurface.recover();
    disposers.push(() => mediaSurface.close());
    // The media index is shared like the engine: its cloud tiers (media embedding, captioning) are pinned off while the
    // installation or any agent is local-only (the existing privacy-pin refusal, E_MEDIA_PRIVACY reason privacy-pin).
    const mediaSearch = await composeMediaSearch({ home: d.home, config: d.config, engine: d.engine, hostFetchReady: d.mediaHostFetchReady === true, agents: d.agents, logger: d.logger, store: mediaStore, budget, privacyPinned: () => localOnlyShared(d.config()), ...(d.maintenance ? { maintenance: d.maintenance } : {}), ...(d.inbox ? { emit: (name, payload) => { d.logger.info(name, payload); mediaToInbox(d.inbox!, name, payload); } } : {}) }); disposers.push(() => mediaSearch.close());
    const ingestChannelAttachments = createChannelUploadService({ home: d.home, store: mediaStore, hook: mediaSearch.hook,
      person: id => d.resolveCollaborationPerson?.(id) ?? null, hasAgent: id => d.agents.has(id), signal: d.signal });
    disposers.push(mediaStore.addListener({ onDeleteUploaded: id => mediaSearch.hook.onDeleted(id) }));
    // The authenticated maintenance gate postpones retention during import/startup recovery.
    let pruning: Promise<void> | undefined;
    const pruneOutputs = async (admittedByRelease = false) => {
      if (d.signal.aborted || (!admittedByRelease && d.maintenance?.held())) return;
      pruning ??= mediaStore.prune().then(() => {}).catch(() => {
        d.logger.warn('media retention failed', { code: 'storage-unavailable' });
      }).finally(() => { pruning = undefined; });
      await pruning;
    };
    // onRelease admits deferred startup before held() becomes false.
    const unwatchRetention = deferMaintenanceStart(d.maintenance, () => pruneOutputs(true));
    if (!unwatchRetention) await pruneOutputs();
    const retentionTimer = setInterval(() => { void pruneOutputs(); }, 60 * 60 * 1000);
    retentionTimer.unref();
    disposers.push(async () => { clearInterval(retentionTimer); unwatchRetention?.(); await pruning; });
    const profiles = options.providers?.profiles ?? (d.provider ? { default: [{ provider: 'fixture', model: 'gpt-4.1', adapter: legacyAdapter(d.provider) }] } : auth?.profiles ?? {});
    // privacy.localOnly: a chat/role provider is local when its endpoint is loopback or listed in privacy.localEndpoints.
    // No base_url means the vendor's cloud default; a managed OpenAI login is always cloud. The in-process test provider
    // (`fixture`, only with PLUR1BUS_TEST_CHAT_PROVIDER) sends nothing anywhere.
    const isLocalProvider = (id: string, model?: string): boolean => {
      if (id === "apple-fm") return model === "system";
      if (id === 'fixture' && d.provider) return true;
      const def = definitions[id];
      if (!def || openai.handles(def)) return false;
      const base = def.profile?.base_url;
      return typeof base === 'string' && isLocalEndpoint(base, localEndpoints(d.config()));
    };
    const classProfiles = cfg.decision.classProfiles as Record<string, string> | undefined;
    // Reserved `providers` namespace: `providers.modelProfilePolicy.<profile>.allowCrossBilling: true` opts one profile into
    // plan<->paid fallback; absent, a fallback across billing classes is refused.
    const profilePolicy = (cfg.providers as { modelProfilePolicy?: Record<string, { allowCrossBilling?: unknown }> }).modelProfilePolicy ?? {};
    let collab: Collab | null = null;
    let coding: CodingCompletion | undefined;
    let codeSessions: CodingSessions | undefined;
    const webFetch = createWebFetch({ request: (url, options) => d.egress.request(url, options) });
    const toolsForTurn = (req: ChatRequest) => {
      const binding = sessions?.forSession(req.sessionId).store.worktree(req.sessionId);
      const compose: typeof composeTools = binding ? (toolOptions, request) => composeCodingTools(toolOptions, request, binding.root) : composeTools;
      return compose({ webFetch, sandbox: { required: cfg.tools.sandbox.required, maxTasks: d.config().tools.sandbox.maxTasks }, home: d.home, roots: options.tools?.roots ?? [{ id: req.agentId, path: d.agents.workspaceOf(req.agentId) ?? join(d.home, 'agents', req.agentId, 'workspace') }], grants, audit: d.audit, hostctl, output: execOutput, ...(coding ? { coding } : {}), ...(collab ? { collaboration: {
      ...(coding ? { review: reviewHooks(coding) } : {}),
      collab, enabled: () => d.config().collaboration.fanoutEnabled,
      repair: async (input: unknown, issues: readonly string[]) => {
        if (!provider) throw new Error('no-provider');
        let text = '';
        for await (const chunk of provider.stream({ ...req, role: 'summarize', toolView: [], summaries: [], memory: '', peerResults: [{ id: randomUUID(), name: 'handoff_repair', text: JSON.stringify({ kind: 'tool_result', trust: 'untrusted', input, issues }) }], messages: [{ role: 'user', text: 'Repair the supplied handoff JSON once to match the reported schema/size issues. Preserve authority bindings. Return only JSON.' }] })) if (chunk.type === 'delta') text += chunk.text;
        return JSON.parse(text);
      },
      principal: (request: ChatRequest) => { const id = request.approver?.person ?? request.authenticatedPerson; return id ? d.resolveCollaborationPerson?.(id) ?? null : null; },
      authority: { approvals: { get: (id: string) => d.permissions.current()?.stores.approvals.get(id) }, grants: { get: (id: string) => d.permissions.current()?.grants.get(id) }, now: d.clock, audit: (event: { reason: string; person: string; taskId: string }) => { d.audit.append({ at: d.clock(), actor: { user: event.person, host: 'core' }, action: 'collab.handoff.refused', target: event.taskId, detail: { reason: event.reason } }); } }
    } } : {}), ...(d.webSearch ? { webSearch: d.webSearch } : {}), secretNames: secretNamesPort(d), ...(budget ? { budget } : {}), degraded: (service, error) => d.logger.warn('turn tool service degraded', { service, err: error }), ...options.tools, extra: [...createMemoryTools(memory, req), ...(options.tools?.extra ?? [])], ...(media ? { media: { adapter: media.adapter, store: mediaSurface.storeFor(req.agentId, principal(req)) } } : {}), ...(options.tools?.mcp ? {} : mcp && mcpExtensions ? { mcp: { port: mcp, servers: () => mcpExtensions.servers(), refresh: () => { extensions.retryPending(); return mcpExtensions.refresh(); }, visible: (server, agent) => mcpExtensions.visible(server, agent), revision: (server, agent) => mcpExtensions.revision(server, agent), declaration: server => mcpExtensions.declaration(server) } } : {}) }, { ...req, principal: principal(req) });
    };
    // M2: isolated additive Session wiring; the existing turn/tool composition below is unchanged.
    const families = options.providers?.family ?? auth?.families ?? {};
    const reasoningFor = (provider: string, model: string): ReasoningDescriptor => fitToWire(d.chatModels?.reasoning(provider, model) ?? NO_REASONING, families[provider] ?? 'openai-chat');
    const chatModels: ChatModelSources = {
      profiles: () => Object.fromEntries(Object.entries(profiles).map(([name, candidates]) => [name, candidates.map(c => ({ provider: c.provider, model: c.model }))])),
      defaultProfile: () => auth?.resolved.defaultProfile ?? (profiles.default ? 'default' : undefined),
      reasoning: reasoningFor, config: () => d.config(),
      catalog: (provider, model) => provider === "apple-fm" && model === "system"
        ? { displayName: "Apple Foundation Models — system", contextWindow: 4096,
          status: appleFm.available() ? "available" : "unavailable" }
        : d.chatModels?.catalog?.(provider, model),
      endpoint: provider => provider === "apple-fm" ? "http://apple-fm.invalid/v1" : d.chatModels?.endpoint?.(provider),
    };
    const decisionOptions = { config: d.config, egress: d.egress, secrets: d.secrets, budget,
      ...(options.decisionTestOrigin ? { testOrigin: options.decisionTestOrigin } : {}) };
    const decisionBackends = { jev: createSystemOneBackend('jev', decisionOptions), kev: createSystemOneBackend('kev', decisionOptions) };
    let decisions = new DecisionClient({ config: d.config, backends: decisionBackends });
    const create = sessionRoleFactory(options.createTurnProvider ?? createTurnProvider, d.config, {
      backends: decisionBackends,
      coding: { enabled: req => codeSessions?.enabled(req) === true, prepare: async req => codeSessions ? codeSessions.prepare(req) : req },
      onClient: client => { decisions = client; },
      emit: (context, event) => {
        // Raw state and model prose never enter telemetry. Incognito uses the volatile store.
        d.logger.info('decision.completed', { ...event });
        if (!context.sessionId || !context.turnId) return;
        const service = sessions.forSession(context.sessionId);
        const session = service.store.getSession(context.sessionId);
        if (!session || session.agentId !== context.agentId || session.owner !== context.principal) return;
        const stored = service.store.appendEvent(context.turnId, 'decision.completed', { ...event });
        d.notify('session.event', { agentId: session.agentId, event: toWireEvent(stored) }, { optIn: true });
      },
    });
    const maintenance = sessionMaintenance(d.home, cfg);
    // D105: a configured decision role is required for every foreground message (failure/timeout = default profile, core set only);
    // without modelRoles.decision the rule triage selects the shortlist as before.
    const modelRouting = new SessionModelRouting({ decision: () => decisions, agent: id => d.config().agents[id], localOnly: agentId => localOnlyFor(d.config(), agentId), isLocal: isLocalProvider,
      restore: request => {
        const store = sessions.forSession(request.sessionId).store, session = store.getSession(request.sessionId);
        if (!session || session.archivedAt !== null || session.agentId !== request.agentId || session.owner !== request.principal) return undefined;
        // Walk metadata pages backwards; a large streamed reply must not hide its earlier selection event.
        for (let after = Math.max(0, (store.lastEventSeq(session.id) ?? 0) - 2000);; after = Math.max(0, after - 2000)) {
          const events = store.listEvents(session.id, after, 2000);
          for (const event of events.reverse()) {
            if (event.type !== 'model.selected' || event.data.source !== 'auto' || !event.turnId || store.getTurn(event.turnId)?.state !== 'completed') continue;
            const { profile, provider, model } = event.data;
            if (typeof profile === 'string' && typeof provider === 'string' && typeof model === 'string') return { profile, provider, model };
          }
          if (after === 0) return undefined;
        }
      },
    });
    const observeTurn = createTurnObserver(telemetry => d.onTurnTelemetry?.(telemetry));
    const turnProviderOptions: TurnProviderOptions | null = budget && Object.keys(profiles).length ? { ...options.providers, modelRouting,
      onTelemetry: (request, telemetry) => observeTurn(telemetry, { sessionId: request.sessionId,
        turnId: request.turnId ?? request.sessionId, agentId: request.agentId }),
      toolUseMode: agent => d.config().agents[agent]?.toolUse?.mode ?? 'prefer',
      toolOffers: request => {
        const store = sessions.forSession(request.sessionId).store;
        const session = store.getSession(request.sessionId);
        return session?.agentId === request.agentId && session.owner === request.principal
          ? [...(!request.role && codeSessions?.enabled(request) ? CODING_TOOL_NAMES : []), ...store.toolOffers(request.sessionId)] : [];
      },
      rememberTools: (request, names) => {
        const store = sessions.forSession(request.sessionId).store;
        const session = store.getSession(request.sessionId);
        if (session?.agentId === request.agentId && session.owner === request.principal) {
          store.rememberToolOffers(request.sessionId, names);
        }
      },
      restoreSkills: request => restoreSessionSkills(sessions.forSession(request.sessionId).store, request),
      skillCatalogueSnapshot: (request, catalogue) => {
        const store = sessions.forSession(request.sessionId).store;
        const session = store.getSession(request.sessionId);
        if (!session || session.agentId !== request.agentId || session.owner !== request.principal) return catalogue;
        return store.freezeSkillCatalogue(request.sessionId, catalogue);
      }, onModelRouting: (event, turn) => {
      const service = sessions.forSession(turn.sessionId), session = service.store.getSession(turn.sessionId);
      if (!session || session.agentId !== turn.agentId || session.owner !== turn.principal || service.store.getTurn(turn.turnId)?.sessionId !== session.id) return;
      const stored = service.store.appendEvent(turn.turnId, 'model.selected', { ...event });
      d.notify('session.event', { agentId: session.agentId, event: toWireEvent(stored) }, { optIn: true });
    }, onExecution: execution => { try { workflowEvidence.record(execution); } catch { d.logger.warn('mining execution evidence unavailable'); } }, selectSkills: async (request,candidates,signal) => {
      const selection = d.config().agents[request.agentId]?.skills ?? {};
      const work = async (signal:AbortSignal) => selectDecisionSkills(decisions,{query:request.skillQuery ?? request.messages.filter(m=>m.role==='user').at(-1)?.text ?? '',candidates,...selection,maxMs:Math.min(Number(d.config().decision.timeoutMs ?? 2000),Number((d.config().decision.budgets as Record<string,number>|undefined)?.skills ?? 2000))},{agentId:request.agentId,sessionId:request.sessionId,...(request.turnId?{turnId:request.turnId}:{}),...(request.principal?{principal:request.principal}:{}),signal,chat:request});
      const selected=request.turnProfile ? await request.turnProfile.run('decisionService',work,ruleSkills({query:'',candidates,...selection}),signal) : await work(signal);
      return selected;
    }, onSkillsSelected: (request, selected) => {
      if (!request.turnId) return;
      const store = sessions.forSession(request.sessionId).store;
      const session = store.getSession(request.sessionId);
      if (!session || session.agentId !== request.agentId || session.owner !== request.principal) return;
      const event = store.appendEvent(request.turnId, 'skills.selected', { skills: selected.map(skill => ({
        id: skill.id, source: skill.source, ...(skill.confidence === undefined ? {} : { confidence: skill.confidence }),
      })) });
      d.notify('session.event', { agentId: request.agentId, event: toWireEvent(event) }, { optIn: true });
    }, requireTriage: !!cfg.modelRoles.decision, triageTimeoutMs: typeof cfg.decision.timeoutMs === 'number' ? cfg.decision.timeoutMs : 2000, profileForAgent: agent => d.config().agents[agent]?.model, capabilities, skillsForAgent: agent => d.config().agents[agent]?.skills ?? {}, profiles, reasoningFor, contextWindow: (provider, model) => chatModels.catalog?.(provider, model)?.contextWindow, profile: auth?.resolved.defaultProfile ?? 'default', profileForClass: modelClass => loadClassProfiles(join(d.home, 'model-class-profiles.json'), (d.config().decision.classProfiles as Record<string, string> | undefined) ?? classProfiles)[modelClass as import('../triage/classes.ts').ModelClass], router: { profileDefaults: auth?.resolved.defaults ?? {}, unsupportedProfiles: auth?.resolved.unsupported ?? {}, ...options.providers?.router }, family: options.providers?.family ?? auth?.families ?? {}, billing: options.providers?.billing ?? auth?.billing ?? {}, cacheRoutes: auth?.cacheRoutes ?? {}, profileCache: Object.fromEntries(Object.entries(auth?.resolved.profiles ?? {}).map(([name, p]) => [name, p.cache])), allowCrossBilling: name => profilePolicy[name]?.allowCrossBilling === true, localOnly: agentId => localOnlyFor(d.config(), agentId), isLocalProvider, secrets: secretValues, secretForms, knownSecrets, onRouterEvent: routerEventSink(d), policyContext: (ctx, request) => {
      const base = approvalPolicyContext(d.permissions, sessionId => sessions?.forSession(sessionId).store.getSession(sessionId)?.origin)(ctx, request);
      const taskId = request?.approver?.taskId;
      if (!taskId || !request || !codeSessions?.enabled(request)) return base;
      const scoped = { ...base };
      delete scoped.taskId;
      if (codeSessions.hasTask(taskId, request.sessionId)) scoped.taskId = taskId;
      if (request.projectId) scoped.projectId = request.projectId;
      return scoped;
    }, registry: new ToolRegistry(), budget, principal, toolsForTurn, snapshot: (req, memory) => req.projectId ? memory : sessions.forSession(req.sessionId).store.freezePromptSnapshot(req.sessionId, memory), onUsage: record => d.logger.info('provider.cache_usage', { ...record }), onPrompt: prompt => { options.providers?.onPrompt?.(prompt); for (const event of prompt.events) d.logger.info(event.type, { ...event }); }, beforeTools: async () => { await d.permissions.open(); }, grants, grantUse: { markUsed: id => d.permissions.current()!.grants.markUsed(id), consumeOnce: (id, binding) => d.permissions.current()!.grants.consumeOnce(id, binding) }, approval: { request: async ask => (await d.permissions.open()).service.request(ask), begin: (answer, ask) => d.permissions.current()?.service.begin(answer, ask) ?? false }, audit, log: record => d.logger.info('turn.stage', { ...record }), resultStore: { async put(value) {
      const dir = join(d.home, 'state', 'tool-results'); await mkdir(dir, { recursive: true, mode: 0o700 });
      const id = randomUUID(); await writeFile(join(dir, `${id}.json`), JSON.stringify(value), { flag: 'wx', mode: 0o600 }); return `tool-result:${id}`;
    } } } : null;
    const provider = turnProviderOptions ? create(turnProviderOptions) : null;
    const complete = turnProviderOptions ? createEngineCompletion(options.createTurnProvider ?? createTurnProvider, turnProviderOptions) : null;
    const engineComplete: TurnComposition['engineComplete'] = async (agentId, params) => {
      const workspace = d.agents.workspaceOf(agentId);
      if (!d.agents.has(agentId) || !workspace) throw new RpcError('E_DENIED', 'engine agent attribution required', { reason: 'engine-agent-required' });
      if (!complete) throw new RpcError('E_NOT_AVAILABLE', 'engine LLM service is unavailable', { reason: 'llm-unavailable' });
      const signal = AbortSignal.any([params.signal ?? d.signal, d.signal]);
      signal.throwIfAborted();
      const record = (outcome: string) => d.audit.append({ at: d.clock(), actor: { user: `engine:v1:${agentId}`, host: 'core' }, action: 'engine.llm.complete', target: agentId, detail: { outcome } });
      record('started');
      try {
        const result = await runWithAgentScope(scopeFor(agentId, workspace), () => complete(agentId, { ...params, signal }));
        record('completed');
        return result;
      } catch (error) { record(signal.aborted ? 'cancelled' : 'refused'); throw error; }
    };
    voice.setDelegate(provider);
    wireExternalAgents(d, options, () => sessions, () => { if (!collab) throw new Error("collaboration unavailable"); return collab.worktreeStore; });
    const delegationTargets = [...(options.delegationTargets ?? []), ...(a2a ? [a2a.client.target] : [])];
    collab = budget ? isolated('collaboration', () => createCollab({ home: d.home, provisionWorktrees: true, path: join(d.home, 'state', 'collab.sqlite'), clock: d.clock, limits: () => d.config().collaboration.limits,
      teamPolicy: () => { const t = d.config().collaboration.teams; return { approval: t.approval, closedPaths: t.closedPaths, deployBranches: t.deployBranches }; },
      capacity: () => { const config = d.config(), cores = availableParallelism(); return { cores: config.supervisor.maxCores > 0 ? Math.min(cores, config.supervisor.maxCores) : cores, availableMemory: freemem(), totalMemory: totalmem(), settings: config.collaboration.teams.capacity }; },
      sessions: () => sessions.store, redact: liveLogsRedactionPort(secretValues, knownSecrets),
      toolView: id => d.agents.has(id) && d.config().agents[id]?.engine?.kind !== 'external' && !delegationTargets.some(target => target.accepts(id)) ? firstPartyToolNames() : [],
      runner: provider ? composedAgentRunner(provider, alsAgentScopePort(), d.home, delegationTargets, collabMemory({ memory, config: d.config, logger: d.logger }), options.projectWorktrees) : targetRunner([...delegationTargets, { kind: 'local', accepts: id => !delegationTargets.some(t => t.accepts(id)), async ack() { throw new Error('no-provider'); }, async run() { throw new Error('no-provider'); } }]),
      directory: { get: id => {
        const matches = options.delegationTargets?.filter(target => target.accepts(id)) ?? [];
        if (matches.length > 1) return null;
        if (a2a?.client.hasAgent(id) || matches.some(isA2aTarget)) return { id, state: 'active', targetKind: 'external', origin: 'a2a' };
        return d.agents.has(id) || matches.length === 1 ? { id, state: 'active' } : null;
      } },
      emit: { emit: event => d.logger.info(event.type, { projectId: event.projectId, traceId: event.traceId }) },
      logWarn: (msg, fields) => d.logger.warn(msg, fields),
      grants: { endTask: (taskId, by) => {
        const cur = d.permissions.current();
        if (cur) return cur.grants.endTask(taskId, by);
        void d.permissions.open().then(p => p.grants.endTask(taskId, by)).catch(err => d.logger.warn('grant task end failed', { err }));
        return 0;
      } },
      budget: { check(estimate) {
        const candidate = a2a?.client.hasAgent(estimate.agentId) ? { model: estimate.agentId, provider: 'a2a' } : Object.values(profiles)[0]?.[0]; if (!candidate) return { allowed: false, reason: 'token-budget' };
        const admission = budget.checkBeforeCall({ principal: 'collab-admission', agent: estimate.agentId, project: estimate.projectId, turn: estimate.chainId, model: candidate.model, provider: candidate.provider, estimatedInputTokens: estimate.tokens, maxOutputTokens: 2000 });
        if (admission.kind === 'refuse') return { allowed: false, reason: 'token-budget' };
        budget.releaseUnused(admission.reservationId); return { allowed: true };
      }, record: usage => d.logger.info('collab.usage', { ...usage }) },
    })) : null;
    const codeVerifier = sandboxVerifier(60000, { limitsHelper: join(d.home, 'bin', 'plur1bus-sandbox-limits'), maxTasks: () => d.config().tools.sandbox.maxTasks });
    if (collab) {
      disposers.push(() => collab.shutdown());
      const gate = new CodingGate({ path: join(d.home, 'state', 'coding-gate.sqlite'),
        git: (root, args) => {
          const row = collab!.worktreeStore.worktreeAt(root);
          if (!row) return gitText(root, args);
          if (!row.gitDir) throw new Error('provisioned Git metadata unavailable');
          return pinnedGit(row.gitDir, root, args);
        },
        isLocalReviewer: id => !collab!.isA2aAgent(id) && (d.agents.has(id) || !!options.delegationTargets?.some(target => target.accepts(id))),
        verifier: codeVerifier, audit: event => { d.audit.append({ at: d.clock(), actor: { user: 'core', host: 'core' }, action: 'coding.gate', target: 'task', detail: { ...event } }); } });
      disposers.push(() => gate.close());
      coding = { collab, gate, worktrees: options.projectWorktrees ?? { root: agentId => d.agents.workspaceOf(agentId) ?? null } };
    }
    const rewindProject = (sessionId: string, personId: string) => {
      const session = sessions?.forSession(sessionId).store.getSession(sessionId);
      const person = d.resolveCollaborationPerson?.(personId);
      return session && person && coding ? rewindProjectContext(session, person, coding.collab, coding.worktrees) : null;
    };
    sessions = openSessionService({ ...maintenance, rewindProject,
      autoRewindProjects: () => d.config().session.rewind.autoProjects,
      rewindFilesFactory: store => new RewindCheckpoints({ store, project: rewindProject, audit: d.audit, now: d.clock,
        fileProjects: () => d.config().session.rewind.fileProjects,
        retentionTurns: () => d.config().session.rewind.checkpointRetentionTurns,
        cardEnded: (projectId, cardId) => {
          if (!coding) return false;
          const card = coding.collab.boardStore.getCard(projectId, cardId);
          return card.archived || coding.collab.boardStore.columns(projectId)
            .some(column => column.id === card.columnId && column.titleKey === "project.board.done");
        },
        onCleanupError: () => d.logger.warn("rewind checkpoint cleanup incomplete"),
        approval: { request: async ask => (await d.permissions.open()).service.request(ask),
          begin: (answer, ask) => d.permissions.current()?.service.begin(answer, ask) ?? false } }),
      ...(d.maintenance ? { maintenance: d.maintenance } : {}), pruneConfidence: () => { const floor = (d.config().decision.confidence as Record<string, number> | undefined)?.pruning; return typeof floor === 'number' && Number.isFinite(floor) ? floor : DEFAULT_PRUNE_CONFIDENCE; }, laya: decisionPruningPort(decisions, (pair, signal) => {
      const service = sessions.forSession(pair.call.sessionId);
      const session = service.store.getSession(pair.call.sessionId);
      if (!session) throw new Error('pruning-session-unavailable');
      // Background request has no running turn; trace remains aggregate without transcript data.
      return { sessionId: session.id, agentId: session.agentId, principal: session.owner, signal, chat: { sessionId: session.id, agentId: session.agentId, principal: session.owner, role: 'decision', incognito: session.memoryMode === 'incognito', signal, summaries: [], memory: '', messages: [] } };
    }), dbPath: join(d.home, 'state', 'sessions.sqlite'), audit: d.audit, clock: d.clock, logger: d.logger, agents: d.agents, isStopping: d.isStopping, memory, provider: () => provider, notify: d.notify, signal: d.signal, onSessionEnd: id => {
      codeSessions?.sessionEnded(id);
      void hostctl.endSession(id).catch(err => d.logger.warn('hostctl session cleanup failed', { err }));
      const cur = d.permissions.current();
      if (cur) {
        try { cur.grants.endSession(id); } catch (err) { d.logger.warn('grant session end failed', { err }); }
        return;
      }
      void d.permissions.open().then(p => p.grants.endSession(id)).catch(err => d.logger.warn('grant session end failed', { err }));
    }, approver: async (ctx, params) => {
      const original = await d.approver?.(ctx, params) ?? { person: null, surface: 0 as const };
      const sessionId = (params as { sessionId?: unknown } | null)?.sessionId;
      return codeSessions && typeof sessionId === 'string' ? codeSessions.approver(ctx.connectionId, sessionId, original) : original;
    }, linked: caller => d.identity.resolve(caller) !== null, ...(d.onProvedTurn ? { onProvedTurn: d.onProvedTurn } : {}), ...(d.onMemoryFailure ? { onMemoryFailure: d.onMemoryFailure } : {}), onTurnTelemetry: observeTurn });
    codeSessions = new CodingSessions({ home: d.home, store: () => sessions.store,
      codingAgent: agentId => d.config().agents[agentId]?.coding === true,
      storeFor: id => sessions.forSession(id).store, ephemeral: () => sessions.ephemeral().store,
      agents: d.agents, roots: agentId => options.tools?.roots ?? [{ id: agentId, path: d.agents.workspaceOf(agentId) ?? join(d.home, 'agents', agentId, 'workspace') }],
      ...(options.tools?.deny ? { deny: options.tools.deny } : {}), grants, clock: d.clock, audit: d.audit,
      ...(coding ? { project: { collab: coding.collab, worktrees: coding.worktrees } } : {}),
      resolvePerson: id => d.resolveCollaborationPerson?.(id) ?? (id === LOCAL_OWNER.userId ? LOCAL_OWNER : null),
      linkedCaller: (who, caller) => { try { return who.userId === LOCAL_OWNER.userId && caller.channel === 'cli'
        ? !!ownerOf(caller) : d.identity.resolvePrincipals(deriveUserPrincipal(who.userId)).includes(ownerOf(caller)); } catch { return false; } },
      endTask: id => d.permissions.current()?.grants.endTask(id),
      endSession: id => { d.permissions.current()?.grants.endSession(id); },
      requestFolder: input => {
        const permissions = d.permissions.current();
        if (!permissions) throw new RpcError('E_NOT_AVAILABLE', 'permissions are not open');
        return permissions.service.requestCodeRoot(input);
      },
      folderRequest: (id, person) => d.permissions.current()?.service.get(id, person),
      cancelFolder: (id, person) => { d.permissions.current()?.service.cancel({ requestId: id, person }); },
      onCleanupError: error => d.logger.warn('coding task cleanup failed', { err: error }),
    });
    const codeActions = new CodingActions({ coding: codeSessions, storeFor: id => sessions.forSession(id).store,
      verifier: codeVerifier, redact: text => createRedactor({ secrets: [...registered, ...(d.secrets.redaction?.values() ?? [])] }).text(text) });
    const codeMethods = buildCodeSurface({ coding: codeSessions, actions: codeActions,
      surfaceOf: ctx => d.surfaceOf?.(authenticatedPrincipal(ctx), ctx) ?? 0, openPermissions: () => d.permissions.open(),
      ...(d.policyShadow ? { shadow: d.policyShadow } : {}) });
    let learn: LearnService | null = null;
    try {
      learn = composeLearning(d, turnProviderOptions, sessions, collab, toolsForTurn, options.createTurnProvider ?? createTurnProvider);
      const openedLearn = learn; disposers.push(() => openedLearn.close());
    } catch { d.logger.warn('dreams learning store unavailable'); }
    const skillProposals = new UnavailableSkillProposals();
    const skillReview = new SkillReview(skillProposals, { request: async ask => (await d.permissions.open()).service.request(ask), begin: (answer, ask) => d.permissions.current()?.service.begin(answer, ask) ?? false });
    const mining = new SkillMining(sessions.store, async scope => {
      if (!d.agents.has(scope.agentId)) throw new RpcError('E_AGENT_UNKNOWN', 'mining agent is not registered');
      const registry = await toolsForTurn({ sessionId: 'skill-mining-catalogue', agentId: scope.agentId, principal: scope.owner, summaries: [], memory: '', messages: [], signal: d.signal });
      return registry.entries().map(t => ({ name: t.name, version: toolEntry(t, JSON.stringify([scope.agentId, scope.owner])).version }));
    }, workflowEvidence, skillProposals);
    const promotions = collab ? new ChatPromotion({ path: join(d.home, 'state', 'chat-promotions.sqlite'), sessions: () => sessions, collab, now: d.clock, audit: event => { d.audit.append({ at: d.clock(), actor: { user: String(event.person), host: 'core' }, action: 'chat.promoted', target: 'project', detail: event }); } }) : null;
    if (promotions) disposers.push(() => promotions.close());
    const extMemory = externalMemory({
      memory,
      config: d.config,
      logger: d.logger,
      audit: d.audit,
      sensitivity: d.memorySensitivity,
    });
    const extTurns = createExternalTurnService({
      store: sessions.store,
      agents: d.agents,
      provider: () => provider,
      externalMemory: extMemory,
      logger: d.logger,
      audit: d.audit,
      notify: (e, s) => d.notify('session.event', { agentId: s.agentId, event: toWireEvent(e) }, { optIn: true }),
      now: d.clock,
    });
    disposers.push(() => extMemory.idle());
    disposers.push(() => extTurns.idle());
    let closed = false;
    const opened = sessions;
    return { learn, ingestChannelAttachments, codeSessions, a2a: a2a?.client, importSsh, cacheTelemetry: provider?.telemetry ?? null, budget, engineComplete, skillReview, mining, capabilities, refusedProviders: auth?.refused ?? [], discoveryCredentials: definition => auth?.credentialsForDiscovery(definition), voice, openai, sessions: opened, collab, chatModels, surfaceMethods: { ...codeMethods, ...a2a?.methods, ...extensions.methods, ...sshMethods, ...extTurns.methods, 'decision.status': async () => decisions.status(), 'decision.test': async (p: { agentId: string }, ctx) => {
      if (!d.agents.has(p.agentId)) throw new RpcError('E_AGENT_UNKNOWN', 'Unknown agent');
      const principal = deriveUserPrincipal(authenticatedPrincipal(ctx).userId);
      const result = await decisions.choice({ useCase: 'routing', state: '2', question: 'Is this integer even or odd?', options: [{ id: 'even', description: 'Divisible by two' }, { id: 'odd', description: 'Not divisible by two' }] }, { agentId: p.agentId, principal, cloudEligible: true, signal: AbortSignal.any([ctx.signal, d.signal]) });
      return { ok: result.ok && result.value.id === 'even', durationMs: result.elapsedMs, outcome: result.ok ? (result.value.id === 'even' ? 'accepted' : 'invalid') : result.reason, ...(result.ok ? { backend: result.backend } : {}) };
    }, ...(promotions ? promotionMethods(promotions) : {}), ...(coding ? codingMethods(coding) : {}), "models.test": async (p: { model: string }, ctx) => {
      if (!budget) throw new RpcError('E_NOT_AVAILABLE', 'Model budget unavailable');
      const person = authenticatedPrincipal(ctx).userId;
      const budgetPrincipal = deriveUserPrincipal(person);
      return testModel(p.model, profiles, selected => (options.createTurnProvider ?? createTurnProvider)({
        profiles: selected, profile: 'probe', profileForClass: () => 'probe', registry: new ToolRegistry(), budget,
        principal: () => budgetPrincipal, grants, approval: { async request() { throw new Error('tools-disabled'); } },
        localOnly: agentId => localOnlyFor(d.config(), agentId), isLocalProvider,
        log: () => {}, resultStore: { async put() { throw new Error('tools-disabled'); } }, maxTokens: 16, maxRounds: 1,
        system: ['Reply with OK. Do not call tools.'],
        router: { profileDefaults: auth?.resolved.defaults ?? {}, unsupportedProfiles: auth?.resolved.unsupported ?? {} },
      }), budgetPrincipal, Object.keys(d.config().agents)[0] ?? 'model-test', AbortSignal.any([ctx.signal, d.signal]), { localOnly: agentId => localOnlyFor(d.config(), agentId), isLocalProvider });
    }, ...mediaSurface.methods, ...mediaSearchMethods({ home: d.home, config: d.config, agents: d.agents }, mediaSearch) }, async close() {
      if (closed) return; closed = true;
      await collab?.shutdown();
      codeSessions?.close();
      await opened.close();
      for (const close of disposers.reverse()) try { await close(); } catch (e) { d.logger.warn('turn service shutdown failed', { err: e }); }
    } };
  } catch (e) {
    for (const close of disposers.reverse()) try { await close(); } catch (err) { d.logger.warn('turn service shutdown failed', { err }); }
    throw e;
  }
}
