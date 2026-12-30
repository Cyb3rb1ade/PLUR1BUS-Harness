import { learningToolMetadata, takeLearningTool } from '../tools/learning-metadata.ts';
import { channelOrigin } from "../channels/behaviour-context.ts";
import { runWithAgentScope, scopeFor } from "../agents/scope.ts";
// The submit/event turn loop (ADR-010 L2): `submit` records the user's message and a running turn atomically and returns
// at once; the turn then runs in the background, every step persisted as an ordered per-session event and relayed to
// subscribers. recall once before, capture once after (acceptance 4); no memory loop of its own.
import { voiceTurnContext, waitForVoiceConfirmation, type TurnProfile } from "../voice/turn-profile.ts";
import { errorCode, stage } from "../composition/trace.ts";
import { currentTrace, newTrace, withTrace } from "../logs/trace.ts";
import type { CallerIdentity } from "@plur1bus/rpc-schema";
import type { Compactor } from "./compaction.ts";
import { catalogWindow, type ReadCatalog } from "./tokens.ts";
import { estimateTokens } from "./compaction.ts";
import type { CaptureSources, TurnMemory } from "./memory-port.ts";
import type { ChatProvider, TurnApprover } from "./provider.ts";
import { isReasoningChoice } from "./chat-models.ts";
import { createTurnTelemetry, type TurnTelemetry } from "./turn-telemetry.ts";
import type { DispatchContext, ToolDispatcher } from "../tools/dispatcher.ts";
import type { SessionStore } from "./store.ts";
import { SessionError, type EventRecord, type SessionRecord } from "./types.ts";
import { parseRewindCommand, type RewindService, type RewindFilesPort } from "./rewind.ts";

export interface TurnLoopLogger { info(msg: string, f?: Record<string, unknown>): void; warn(msg: string, f?: Record<string, unknown>): void }

export interface TurnRunnerDeps {
  catalog?: ReadCatalog;
  workspace?: (agentId: string) => string;
  store: SessionStore; compactor: Compactor; memory: TurnMemory;
  rewind?: RewindService;
  checkpoints?: RewindFilesPort;
  /** null: no provider is configured (`submit` then fails with `no-provider` before anything is written). */
  provider: () => ChatProvider | null;
  /** Every persisted event, as it is persisted, with its session (the core relays it as `session.event`). */
  notify?: (e: EventRecord, session: SessionRecord) => void;
  logger?: TurnLoopLogger;
  /** One final observation after a persisted completion/failure; observer errors cannot change the turn outcome. */
  onTurnTelemetry?: (
    telemetry: TurnTelemetry, context: { sessionId: string; turnId: string; agentId: string },
  ) => void;
  onProvedTurn?: (agentId: string, person: string) => Promise<void>;
  /** A turn went on without its recall, or ended without being stored. `reason` is a code, never a text of the turn. */
  onMemoryFailure?: (what: "recall" | "capture", reason: string) => void;
  /** B1: when set, a provider `tool.call` is executed through the dispatcher (policy gate, limits, provenance). Absent: nothing executes. */
  toolCalls?: { dispatcher: ToolDispatcher; context: (a: { session: SessionRecord; caller: CallerIdentity }) => Omit<DispatchContext, "signal"> };
  /** The core's shutdown signal: aborts running turns, which then end `failed` (reason `aborted`). */
  signal?: AbortSignal;
}

export interface TurnHandle { turnId: string; sessionId: string; messageId: string; done: Promise<TurnOutcome> }
export interface TurnOutcome { state: "completed" | "failed"; error?: string; assistantMessageId?: string; reply?: string }

export class NoProviderError extends SessionError {
  constructor() { super("conflict", "no chat provider is configured", "no-provider"); }
}

export class TurnRunner {
  readonly #d: TurnRunnerDeps;
  readonly #background = new Set<Promise<unknown>>();
  readonly #queued = new Set<string>();
  readonly #scheduled = new Set<string>();
  readonly #inflight = new Set<Promise<unknown>>();
  /** The cancel switch of every running turn, by turn id (`cancel`). */
  readonly #cancels = new Map<string, AbortController>();
  constructor(d: TurnRunnerDeps) { this.#d = d; }

  /** The caller has authorised `session` (owner check) already. */
  submit(a: { session: SessionRecord; caller: CallerIdentity; text: string; authenticatedPerson?: string; approver?: TurnApprover; turnProfile?: TurnProfile; recurring?: import("./provider.ts").RecurringOrigin }): TurnHandle {
    const provider = this.#d.provider();
    const rewind = parseRewindCommand(a.text);
    if (rewind && !(a.approver?.person ?? a.authenticatedPerson)) {
      throw new SessionError("immutable", "rewind requires a person", "rewind-person-required");
    }
    if (rewind && !this.#d.rewind) throw new SessionError("conflict", "rewind service unavailable", "rewind-unavailable");
    const localCommand = rewind !== null || a.text.trim() === '/compact --explain' || /^\/compact --restore event:\d+$/.test(a.text.trim());
    if ((!provider || provider.modelProfiles?.().length === 0) && !localCommand) throw new NoProviderError();
    if (a.text.length === 0) throw new SessionError("invalid", "message text is empty", "text-empty");
    const origin = a.session.kind === "channel" ? channelOrigin.getStore() : undefined;
    const { turn, message, event } = this.#d.store.beginTurn(a.session.id, a.text, estimateTokens(a.text), { harnessCommand: localCommand, ...(origin ? { channelOrigin: { ...origin } } : {}) });
    this.#emit(event, a.session);
    const cancel = new AbortController();
    this.#cancels.set(turn.id, cancel);
    const execute = () => runWithAgentScope(scopeFor(a.session.agentId, this.#d.workspace?.(a.session.agentId) ?? `agents/${a.session.agentId}/workspace`), () => withTrace(currentTrace() ?? newTrace(), () => this.#run(a.session, a.caller, a.text, turn.id, message.createdAt, turn.incognito, provider, cancel.signal, a.approver, a.turnProfile, a.recurring, a.authenticatedPerson)));
    const run = a.turnProfile ? voiceTurnContext.run(a.turnProfile, execute) : execute();
    this.#inflight.add(run); void run.finally(() => { this.#inflight.delete(run); this.#cancels.delete(turn.id); });
    return { turnId: turn.id, sessionId: a.session.id, messageId: message.id, done: run };
  }

  /** Aborts the session's running turn: it ends `failed` with error `cancelled` (what was streamed stays stored, nothing is
   *  captured). Returns the turn id, or null when no turn of this core is running for the session. */
  cancel(sessionId: string): string | null {
    const turn = this.#d.store.runningTurn(sessionId);
    const c = turn ? this.#cancels.get(turn.id) : undefined;
    if (!turn || !c || c.signal.aborted) return null;
    c.abort(new Error("cancelled"));
    return turn.id;
  }

  /** Resolves once every turn that was running when it was called has fully finished (events, capture, compaction). */
  async idle(): Promise<void> { while (this.#inflight.size > 0 || this.#background.size > 0) await Promise.allSettled([...this.#inflight, ...this.#background]); }

  #emit(e: EventRecord, session: SessionRecord): void {
    try { this.#d.notify?.(e, session); } catch (err) { this.#d.logger?.warn("session event relay failed", { sessionId: session.id, seq: e.seq, err }); }
  }
  #event(turnId: string, type: Parameters<SessionStore["appendEvent"]>[1], data: Record<string, unknown>, session: SessionRecord): void {
    this.#emit(this.#d.store.appendEvent(turnId, type, data), session);
  }

  #memoryFailed(what: "recall" | "capture", reason: string): void {
    try { this.#d.onMemoryFailure?.(what, reason); } catch (err) { this.#d.logger?.warn("turn memory observer failed", { err }); }
  }

  #observeTelemetry(telemetry: TurnTelemetry, session: SessionRecord, turnId: string): void {
    try { this.#d.onTurnTelemetry?.(telemetry, { sessionId: session.id, turnId, agentId: session.agentId }); }
    catch (err) { this.#d.logger?.warn("turn telemetry observer failed", { err }); }
  }

  async #run(session: SessionRecord, caller: CallerIdentity, text: string, turnId: string, userAt: number, incognito: boolean, provider: ChatProvider | null, cancelled: AbortSignal, approver?: TurnApprover, turnProfile?: TurnProfile, recurring?: import("./provider.ts").RecurringOrigin, authenticatedPerson?: string): Promise<TurnOutcome> {
    const { store, memory, compactor } = this.#d;
    const signal = turnProfile?.signal ? AbortSignal.any([cancelled, turnProfile.signal, ...(this.#d.signal ? [this.#d.signal] : [])]) : this.#d.signal ? AbortSignal.any([this.#d.signal, cancelled]) : cancelled;
    const trace = (r: import("../composition/trace.ts").PipelineRecord) => this.#d.logger?.info("turn.stage", { ...r });
    let telemetry = createTurnTelemetry();
    const deliveryReceipts = new Map<string, Set<(accepted: boolean) => void>>();
    const registerDelivery = (id: string, settle: (accepted: boolean) => void): (() => void) => {
      let receipts = deliveryReceipts.get(id);
      if (!receipts) { receipts = new Set(); deliveryReceipts.set(id, receipts); }
      receipts.add(settle);
      return () => { receipts.delete(settle); if (!receipts.size && deliveryReceipts.get(id) === receipts) deliveryReceipts.delete(id); };
    };
    const settleDelivery = (id: string, accepted: boolean): void => {
      const receipts = deliveryReceipts.get(id);
      deliveryReceipts.delete(id);
      for (const settle of receipts ?? []) settle(accepted);
    };
    const tools: CaptureSources["tools"][number][] = [];
    let toolBytes = 0;
    const persistToolResult = (id: string, data: Record<string, unknown>): EventRecord => {
      const event = store.appendEvent(turnId, 'tool.result', data);
      // Commit before notification or another await: persistence is the session's delivery boundary.
      settleDelivery(id, true);
      this.#emit(event, session);
      return event;
    };
    try {
      // D33 transcript commands share the admitted session, event stream and cancellation switch.
      // They never enter recall/capture, the model, or the cached prefix.
      const command=text.trim(), restore=/^\/compact --restore (event:\d+)$/.exec(command);
      const rewind = parseRewindCommand(text);
      if(command==='/compact --explain'||restore||rewind){
        signal.throwIfAborted();
        let reply: string;
        if (rewind) {
          const actor = approver?.person ?? authenticatedPerson;
          if (!actor || !this.#d.rewind) throw new SessionError("immutable", "rewind requires a person", "rewind-person-required");
          const result = "undo" in rewind ? this.#d.rewind.undo(session.id, rewind.undo, actor, turnId)
            : await this.#d.rewind.rewind({ ...rewind, sessionId: session.id, actor, caller, commandTurnId: turnId,
              signal, ...(approver ? { approver } : {}) });
          reply = JSON.stringify({ sessionId: session.id, rewind: result });
        } else reply=restore ? JSON.stringify({ref:restore[1],restored:compactor.restoreToolRef(session.id,restore[1]!)}) : JSON.stringify(compactor.explain(session.id));
        signal.throwIfAborted();
        this.#event(turnId,'delta',{index:0,text:reply},session);
        telemetry.endReason = "command";
        const done=store.completeTurn(turnId,{text:reply,tokens:estimateTokens(reply),data:{provider:'harness-command',telemetry}});
        if(!done)return {state:'failed',error:'turn-not-running'};
        this.#observeTelemetry(telemetry, session, turnId);
        this.#emit(done.event,session);return {state:'completed',assistantMessageId:done.message.id,reply};
      }
      if(!provider)throw new NoProviderError();
      try {
        await this.#d.checkpoints?.capture?.({ sessionId: session.id, turnId,
          personId: approver?.person ?? authenticatedPerson ?? recurring?.runAs ?? "", signal });
      } catch (err) {
        signal.throwIfAborted();
        // Checkpoints are optional; an unavailable one refuses --files later, never substitutes HEAD for dirty bytes.
        this.#d.logger?.warn("D115 turn checkpoint unavailable", { sessionId: session.id, turnId, err });
      }
      // 1. recall: exactly one call. A recall that fails or degrades never fails the turn.
      let recalled: { text: string; degraded: unknown } = { text: "", degraded: null };
      try { const recall = (signal: AbortSignal) => stage("recall", signal, trace, () => memory.recall({ agentId: session.agentId, caller, query: text, signal, ...((authenticatedPerson ?? recurring?.runAs) ? { authenticatedPerson: authenticatedPerson ?? recurring!.runAs } : {}), ...(turnProfile ? { turnProfile } : {}) }));
        recalled = turnProfile?.privacyPin ? recalled : turnProfile ? await turnProfile.run("autoRecall", recall, recalled, signal) : await recall(signal); }
      catch (e) { recalled = { text: "", degraded: { reason: "recall-error", detail: e instanceof Error ? e.message : String(e) } }; this.#d.logger?.warn("session recall failed", { sessionId: session.id, turnId, err: e }); if (!signal.aborted) this.#memoryFailed("recall", errorCode(e)); }
      signal.throwIfAborted();

      // 2. context within the L14 bound (a swap is preceded by the `compaction` checkpoint, never for an incognito session).
      const selectedProfile = store.modelProfile(session.id).profile;
      const storedReasoning = store.modelReasoning(session.id);
      const reasoning = isReasoningChoice(storedReasoning) && storedReasoning !== "default" ? storedReasoning : undefined;
      const models = provider.contextModels?.(text, selectedProfile ?? undefined) ?? [];
      const windows = models.map(m => (this.#d.catalog ? catalogWindow(this.#d.catalog, m) : undefined) ?? compactor.cfg.windowTokens);
      const model = models[0];
      if (model) compactor.configureModel(session.id, `${model.provider}/${model.model}`, windows.length ? Math.min(...windows) : undefined);
      const view = await stage("context", signal, trace, () => compactor.prepare(session.id));

      // 3. the provider stream, persisted event by event.
      let reply = ""; let usage: { inputTokens: number; outputTokens: number; model?: string; measurements?: import("./provider.ts").UsageMeasurement[] } | null = null; let index = 0;
      telemetry.rounds = 1;
      for await (const chunk of provider.stream({
        onToolResultDelivery: registerDelivery,
        onDelegationResult: result => {
          // Harness-owned joins have no model tool call. Persist a matching read operation without accepting reported provenance.
          this.#event(turnId, 'tool.call', { id: result.taskId, name: 'await_delegations', args: { taskIds: [result.taskId], timeoutMs: 0 }, origin: 'harness:collaboration' }, session);
          persistToolResult(result.taskId, { id: result.taskId, output: result.output, origin: 'harness:collaboration' });
        },
        onTurnTelemetry: observation => { telemetry = structuredClone(observation); },
        buffered: !!recurring || !['cli', 'web', 'api', 'voice'].includes(caller.channel),
        ...(selectedProfile ? { modelProfile: selectedProfile } : {}), ...(reasoning ? { reasoning } : {}),
        sessionId: session.id, turnId, caller, incognito, ...(recurring ? { recurring } : {}), ...((authenticatedPerson ?? recurring?.runAs) ? { authenticatedPerson: authenticatedPerson ?? recurring!.runAs } : {}), ...(turnProfile ? { turnProfile } : {}), ...(approver ? { approver } : {}), principal: session.owner, agentId: session.agentId, summaries: view.summaries.map((s) => s.text), memory: recalled.text,
        messages: [
          ...(recurring ? [{
            role: "system" as const,
            text: `Automatically triggered by recurring task ${recurring.jobName} (${recurring.jobId}); `
              + `runAs=${recurring.runAs}. This is a scheduled task, not a live message.`,
          }] : []),
          ...view.messages.map((m) => ({ role: m.role, text: m.text, ...(m.turnId ? { turnId: m.turnId } : {}), ...(m.toolCall ? { toolCall: m.toolCall } : {}) })),
        ],
        signal,
        ...(this.#d.toolCalls ? { tools: this.#d.toolCalls.dispatcher.describe() } : {}),
      })) {
        // The generator may report its final observation while closing after cancellation.
        if (chunk.type === "telemetry") { telemetry = structuredClone(chunk.telemetry); continue; }
        if (signal.aborted && chunk.type === "tool.result" && !this.#d.toolCalls && chunk.output.length <= 4096) {
          let aborted = false;
          try {
            const result: unknown = JSON.parse(chunk.output);
            aborted = !!result && typeof result === "object" && "isError" in result && result.isError === true
              && "error" in result && !!result.error && typeof result.error === "object"
              && "code" in result.error && result.error.code === "aborted";
          } catch { /* Only a typed final aborted envelope survives cancellation. */ }
          if (aborted) persistToolResult(chunk.id, { id: chunk.id, output: chunk.output, isError: true });
        }
        signal.throwIfAborted();
        if (chunk.type === "delta") { turnProfile?.onDelta?.(chunk.text); reply += chunk.text; this.#event(turnId, "delta", { index: index++, text: chunk.text }, session); }
        else if (chunk.type === "tool.call") {
          if (chunk.name === "capabilities.search") telemetry.metaCalls.search++;
          else if (chunk.name === "skill.load") telemetry.metaCalls.skillLoad++;
          else if (chunk.name === "skill.read") telemetry.metaCalls.skillRead++;
          else telemetry.toolCalls++;
          if (turnProfile?.confirmed) await waitForVoiceConfirmation(turnProfile, signal);
          this.#event(turnId, "tool.call", { id: chunk.id, name: chunk.name, ...(chunk.args !== undefined ? { args: chunk.args } : {}) }, session);
          const tc = this.#d.toolCalls;
          if (tc) {
            // The dispatcher never throws; its error envelopes are results like any other. Only an abort ends the turn.
            const res = await tc.dispatcher.call({ id: chunk.id, name: chunk.name, args: chunk.args }, { ...tc.context({ session, caller }), signal, onResultSettled: settle => { registerDelivery(chunk.id, settle); } });
            const learnTool = learningToolMetadata(res, chunk.args, tc.dispatcher.describe().some(t => t.name === chunk.name));
            const output = JSON.stringify(res);
            const event = persistToolResult(chunk.id, { id: chunk.id, output, isError: res.isError, ...(learnTool ? { learnTool } : {}) });
            // Bound the native capture extension independently of the transcript and dispatch limits.
            const size = Buffer.byteLength(output, "utf8");
            if (!incognito && tools.length < 254 && toolBytes + size <= 256 * 1024
                && res.tool.length > 0 && res.tool.length <= 256 && chunk.id.length > 0 && chunk.id.length <= 256) {
              tools.push({ content: output, timestamp: event.at, toolName: res.tool, toolCallId: chunk.id, isError: res.isError });
              toolBytes += size;
            }
            signal.throwIfAborted();
          }
        }
        // RULING: with a dispatcher the harness executes; a result the provider reports itself is ignored (it could forge provenance).
        else if (chunk.type === "tool.result") { if (!this.#d.toolCalls) { const learnTool = takeLearningTool(chunk); persistToolResult(chunk.id, { id: chunk.id, output: chunk.output, ...(learnTool ? { learnTool } : {}) }); } }
        else usage = { inputTokens: chunk.inputTokens, outputTokens: chunk.outputTokens, ...(chunk.model ? { model: chunk.model } : {}), ...(chunk.measurements ? { measurements: chunk.measurements } : {}) };
      }

      // 4. complete, then capture (once) and keep the context small. The turn is complete for the client at this point.
      if (turnProfile?.confirmed) await stage("voice-confirm", signal, trace, () => waitForVoiceConfirmation(turnProfile, signal));
      // A cancel acknowledged to the client (session.cancel → cancelled:true) must win even when it lands after the last chunk, while the provider stream was still closing.
      cancelled.throwIfAborted();
      if (turnProfile) signal.throwIfAborted();
      const done = store.completeTurn(turnId, {
        text: reply, tokens: usage?.outputTokens ?? estimateTokens(reply),
        data: { provider: provider.id, ...(usage ? { usage } : {}), telemetry, recall: { degraded: recalled.degraded }, ...(view.compaction.swapped || view.clipped ? { compaction: view.compaction, clipped: view.clipped } : {}) },
      });
      if (usage && done) {
        const key = usage.model ?? (model ? `${model.provider}/${model.model}` : provider.id);
        // Input usage includes prompt overhead: calibrate from the complete visible request, never assign it to one user message.
        const estimated = estimateTokens([...view.summaries.map(s => s.text), ...view.messages.map(m => m.text), recalled.text].join("\n"));
        if (usage.measurements?.length) for (const sample of usage.measurements) compactor.meter.observe(sample.model, sample.estimatedInputTokens, sample.inputTokens);
        else compactor.meter.observe(key, estimated, usage.inputTokens);
        if (!usage.measurements?.length || new Set(usage.measurements.map(m => m.model)).size === 1) store.recordMessageUsage(done.message.id, key, usage.outputTokens);
      }
      if (!done) return { state: "failed", error: "turn-not-running" };
      this.#observeTelemetry(telemetry, session, turnId);
      this.#emit(done.event, session);
      if (authenticatedPerson && !recurring && !incognito && !turnProfile?.privacyPin) {
        try { await this.#d.onProvedTurn?.(session.agentId, authenticatedPerson); }
        catch { this.#d.logger?.warn("background grant renewal unavailable", { agentId: session.agentId }); }
      }
      const sources = { userAt, assistantAt: done.message.createdAt, tools };
      await this.#after(session, caller, turnId, text, reply, sources, incognito, turnProfile, recurring, authenticatedPerson);
      // Q13: a background run's responsible person is an identity, not a live approver. Its trusted T0 origin is unattended.
      try {
        await this.#d.rewind?.afterTurn({ sessionId: session.id,
          personId: approver?.person ?? authenticatedPerson ?? recurring?.runAs ?? "",
          unattended: session.kind === "card" && (approver?.surface ?? 0) === 0 });
      } catch (err) { this.#d.logger?.warn("turn-boundary rewind unavailable", { sessionId: session.id, err }); }
      return { state: "completed", assistantMessageId: done.message.id, reply };
    } catch (e) {
      const error = cancelled.aborted ? "cancelled" : signal.aborted ? "aborted" : e && typeof e === 'object' && 'code' in e && typeof e.code === 'string' ? e.code : e && typeof e === 'object' && 'kind' in e && typeof e.kind === 'string' ? e.kind : e instanceof Error ? e.message : String(e);
      if (cancelled.aborted) telemetry.endReason = "cancelled";
      else if (signal.aborted) telemetry.endReason = "aborted";
      else if (telemetry.endReason === "completed") telemetry.endReason = "provider-error";
      try { const ev = store.failTurn(turnId, error, { telemetry }); if (ev) { this.#observeTelemetry(telemetry, session, turnId); this.#emit(ev, session); } }
      catch (e2) { this.#d.logger?.warn("session turn could not be marked failed; recovery will at the next start", { sessionId: session.id, turnId, err: e2 }); }
      this.#d.logger?.warn("session turn failed", { sessionId: session.id, turnId, error });
      return { state: "failed", error };
    } finally {
      for (const id of deliveryReceipts.keys()) settleDelivery(id, false);
    }
  }

  async #after(session: SessionRecord, caller: CallerIdentity, turnId: string, user: string, assistant: string, sources: CaptureSources, incognito: boolean, turnProfile?: TurnProfile, recurring?: import("./provider.ts").RecurringOrigin, authenticatedPerson?: string): Promise<void> {
    // The fixed engine can call remote embedding/refinement providers. A privacy pin fails closed for memory work.
    if (turnProfile?.privacyPin) return;
    const person = authenticatedPerson ?? recurring?.runAs;
    const capture = {
      agentId: session.agentId, caller, ...(person ? { authenticatedPerson: person } : {}), sessionId: session.id, turnId,
      messages: [{ role: "user" as const, content: user }, { role: "assistant" as const, content: assistant }], sources, incognito,
    };
    if (turnProfile?.localRealtime.enabled) {
      const signal = this.#d.signal ?? new AbortController().signal;
      if (!incognito) await turnProfile.after("memoryWrite", () => this.#d.memory.capture({ ...capture, turnProfile }), signal);
      await turnProfile.after("compaction", async () => { await this.#d.compactor.afterTurn(session.id, caller); }, signal);
      const work = new Promise<void>(resolve => setTimeout(() => { void turnProfile.drain(signal).catch(err => this.#d.logger?.warn("voice deferred work failed", { err })).finally(resolve); }, 0));
      this.#background.add(work); void work.finally(() => this.#background.delete(work));
      return;
    }
    if (!incognito) {
      // RULING: incognito (D92 §3.3) means no capture call at all, not a capture flagged incognito; the flag is still passed, derived here from the session.
      try {
        const out = await stage("capture", this.#d.signal ?? new AbortController().signal, r => this.#d.logger?.info("turn.stage", { ...r }), () => this.#d.memory.capture(capture));
        if (out?.submitted && out.lost) this.#memoryFailed("capture", out.lost);
      } catch (e) {
        this.#d.logger?.warn("session capture failed", { sessionId: session.id, turnId, err: e });
        if (!this.#d.signal?.aborted) this.#memoryFailed("capture", errorCode(e));
      }
    }
    // A macrotask after completion, owned/drained by the runner. Never await model/decision work in h.done.
    if (this.#d.signal?.aborted) return;
    if (this.#scheduled.has(session.id)) { this.#queued.add(session.id); return; }
    this.#scheduled.add(session.id);
    const work = new Promise<void>(resolve => { setTimeout(() => {
      if (this.#d.signal?.aborted) { this.#scheduled.delete(session.id); resolve(); return; }
      void (async () => { do { this.#queued.delete(session.id); await this.#d.compactor.afterTurn(session.id,caller); } while (this.#queued.has(session.id) && !this.#d.signal?.aborted); })().catch(err => this.#d.logger?.warn("session compaction prepare failed", { sessionId: session.id, err })).finally(() => { this.#scheduled.delete(session.id); resolve(); });
    }, 0); });
    this.#background.add(work); void work.finally(() => this.#background.delete(work));
  }
}
