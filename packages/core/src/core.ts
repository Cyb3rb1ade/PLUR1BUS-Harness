import { learningLifecycle } from './dreams/learn/lifecycle.ts';
import { learnMethods } from './dreams/learn/methods.ts';
import { createAppleFmRuntime, type AppleFmRuntime } from "./composition/apple-fm.ts";
import { ToolsClient } from "./tools-service/client.ts";
import { ChannelHandoff } from "./channel-handoff/service.ts";
import { handoffMethods } from "./channel-handoff/rpc.ts";
import { DeliveryTargets } from "./delivery/service.ts";
import { deliveryMethods } from "./delivery/rpc.ts";
import { deliveryAllowed } from "./delivery/policy.ts";
import { buildEngineTestSurface, createEngineTestDiagnostics } from "./rpc/engine-test-surface.ts";
import { engineModelEndpoints } from "./composition/embedding-policy.ts";
import { hermesClientAuth } from "./rpc/hermes-client-auth.ts";
import { authorize } from "./rbac/authorize.ts";
import type { Principal } from "./rbac/types.ts";
import { buildMemoryModelsSurface } from "./rpc/memory-models-surface.ts";
import { assertEmbeddingChangeAllowed, embeddingChange, memoryModelStatus, storeHoldsTables } from "./embedding-migrate/selection.ts";
import { creationDigest } from "./agents/saga.ts";
import { LicenceLedger } from "./licences/ledger.ts";
import { buildLicenceSurface, LICENCE_RULES } from "./rpc/licence-surface.ts";
import { validateMediaChanges } from "./media-search/validate.ts";
import { buildChatSurface } from "./rpc/chat-surface.ts";
import { configuredDefaults } from './toolcall/host-eval-store.ts';
import { apiAdmission } from "./rpc/api-admission.ts";
import { apiIdentities } from "./rpc/api-identity.ts";
import { buildDoctorMethods, turnMemoryCheck, type TurnMemoryFailures } from "./doctor-report.ts";
import { buildTelemetryMethods } from "./rpc/telemetry-surface.ts";
import { buildVoiceSessionMethods } from "./rpc/voice-session-surface.ts";
import { createAuthSecretStore } from "./auth/secret-store.ts";
import { createWriter } from "./logs/writer.ts";
import { withRedaction } from "./logs/with-redaction.ts";
import { createD111Events } from "./discovery/events-logger.ts";
import { createPinnedClient, ScanError } from "./discovery/http.ts";
import type { DiscoveryProviderDefinition } from "./discovery/real-adapters.ts";
import { createHash, randomBytes, randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { hostname, userInfo } from "node:os";
import type { Engine, EngineStatus, HostServices, ModelsStatus } from "@cyb3rb1ade/plur1bus-memory/types/engine.js";
import { type HarnessConfig } from "@plur1bus/config-schema";
import { createSecretRedaction } from "./secrets/redaction.ts";
import { createRedactionFeed } from "./secrets/redaction-feed.ts";
import { loadConfigDisclosurePolicy, watchConfigDisclosurePolicy } from "./config-disclosure.ts";
import { logConfigWarnings } from "./config-warnings.ts";
import { connect, apiPrincipal, checkAdoptionNonce, createOrphanWatch, readRunToken, engineRunFiles, unitAddress, type OrphanWatch, type SecurePathOptions } from "@plur1bus/module-api";
import { RPC_VERSION, SCHEMA, buildCapabilities, precompileMethods, type CoreStatusResult, type JobsStatus, type ProcessState } from "@plur1bus/rpc-schema";
import { ActivityTracker } from "./activity.ts";
import { ADMIN_METHODS } from "./admin-ops.ts";
import { BACKUP_METHODS } from "./backup-ops.ts";
import { reapplyTombstonesAfterRestore, type LoadEngineReapply } from "./restore-reapply.ts";
import { createMigrationDriver, type MigrationDriver } from "./embedding-migrate/driver.ts";
import { createEnginePort } from "./embedding-migrate/engine-port.ts";
import { buildReembedMethods, REEMBED_METHODS } from "./embedding-migrate/rpc.ts";
import { createEngineCheckpointStore, createStateStore } from "./embedding-migrate/state.ts";
import { createConfigSwitchPort } from "./embedding-migrate/switch.ts";
import { reembedBatchBudget } from "./embedding-migrate/budget.ts";
import { blockRemote, reembedTargetPolicy, targetFromSpec } from "./embedding-migrate/target.ts";
import { createAgentRegistry, type AgentRegistry } from "./agents.ts";
import { CORE_FEATURES } from "./capabilities.ts";
import { flattenPatch, openConfigSource, type ConfigSource } from "./config-source.ts";
import { assertEngineContract } from "./engine.ts";
import { selectEngine } from "./engine/select.ts";
import { EngineClient } from "./engine/client.ts";
import { registerHostMethods } from "./engine/host-methods.ts";
import { canRunOwnJobs, engineJobGrantStatus, resolveEngineJobAuthorities } from "./engine/job-authority.ts";
import { isEngineContext } from "./engine/engine-principal.ts";
import { buildEngineConfig, checkEngineConfigLicences, checkEngineEgress } from "./engine-config.ts";
import { localOnlyFor, isLocalChatModel } from "./privacy/local-only.ts";
import { localOnlyCheck } from "./privacy/doctor.ts";
import { emailAuthChecks } from "./channels/email-auth-check.ts";
import { mapEngineEvent } from "./events-map.ts";
import { createHarnessHost } from "./host.ts";
import { acquireCoreLock } from "./lock.ts";
import { assertNoPendingMaintenance } from "./import/pending-maintenance.ts";
import { createImportMaintenanceHold } from "./import/maintenance-admission.ts";
import { createImportRuntime } from "./import/runtime.ts";
import { storeModelPreparation } from "./import/source-store-transfer.ts";
import { cleanupCompletedSource } from "./import/source-cleanup.ts";
import { type HarnessLogger, type Level } from "./logger.ts";
import { CURATION_METHODS } from "./memory-curation.ts";
import { MEMORY_OP_METHODS, requireAgent } from "./memory-ops.ts";
import { toolsPipeServerPid } from "./tools-service/pipe-peer.ts";
import { readNativeProfile, type NativeVerify } from "./audit/rpc.ts";
import { coreAddress, layout, resolveHome, type Layout } from "./paths.ts";
import { createPlatformCapabilities } from "./platform.ts";
import { a1CandidateMemory, type A1MemoryOperations } from "./dreams/producer.ts";
import { AGENT_CONTEXT_CLI, callerToPrincipal } from "./principal.ts";
import { startJournalReplay, type JournalReplay } from "./replay.ts";
import { RpcError } from "./rpc/errors.ts";
import { buildMethods } from "./rpc/methods.ts";
import { buildProjectBoardSurface, deliverBoardChange } from "./rpc/project-board-surface.ts";
import { buildCollabSurface } from "./rpc/collab-surface.ts";
import { buildIdentitySurface } from "./rpc/identity-surface.ts";
import { AdminStore } from "./identity/admin-store.ts";
import { deriveUserPrincipal } from "./identity/principals.ts";
import { MemorySensitivityStore, MemorySensitivityService, buildMemorySensitivityMethods } from "./memory-sensitivity/index.ts";
import { AgentLifecycle } from "./agents/lifecycle.ts";
import { activeAgents, lifecycleAdmission, lifecycleEngine } from "./agents/admission.ts";
import { registerAgentConfig, unregisterAgentConfig } from "./agents/config.ts";
import { readConfigFile, writeConfigAtomic } from "./config-load.ts";
import { agentCreation, agentReferenceErrors } from "./agents/create.ts";
import { agentRequiredSecrets } from "./agents/secrets.ts";
import { buildAgentCreationSurface, AGENT_CREATION_RULES } from "./rpc/agent-create-surface.ts";
import { exportAgent } from "./agents/export.ts";
import { agentExportSigner, exportSecretCanaries } from "./agents/signing.ts";
import { buildAdminSurface } from "./rpc/admin-surface.ts";
import { deliverBreakglassNotice } from "./rpc/breakglass-notices.ts";
import { openInbox, lateInboxPort, type InboxComposition } from "./composition/inbox.ts";
import { alwaysGrantsToInbox, approvalToInbox, jobFailedToInbox, pairingToInbox, channelToInbox, breakglassToInbox, buildInboxSurface, deliverInboxChange } from "./inbox/index.ts";
import { sessionUsage } from "./rpc/session-usage.ts";
import { breakglassMemory } from "./rpc/breakglass-memory.ts";
import { sessionWriteAccess } from "./rpc/session-access.ts";
import { memoryCallerAccess } from "./rpc/memory-caller-access.ts";
import { sessionTranscriptSurface } from "./rpc/session-overview.ts";
import { UserJobs } from "./user-jobs/index.ts";
import { attachUserJobMethods } from "./user-jobs/rpc.ts";
import { createBreakGlass } from "./rbac/break-glass.ts";
import { userPrincipalHash, validIdentity } from "./principal.ts";
import { buildAuthSurface } from "./rpc/auth-surface.ts";
import { buildChannelSurface } from "./rpc/channel-surface.ts";
import { openTurnComposition, type TurnComposition, type CompositionOptions } from "./composition/index.ts";
import type { ChatProvider } from "./session/provider.ts";
import { createLogsMethods } from "./logs/index.ts";
import { type SessionService } from "./session/service.ts";
import { LOCAL_OWNER, createJsonlAuditSink, guardMethods, type AuditSink, type PrincipalResolver } from "./rbac/index.ts";
import { authenticatedPrincipal } from "./rbac/guard.ts";
import { createRpcServer, type CallContext, type RpcServer } from "./rpc/server.ts";
import { sharedMemoryStatus } from "./shared-memory.ts";
import { projectModels, startWarmup, type Warmup } from "./warmup.ts";
import path from "node:path";
import { createDecisionShadow, SHADOW_BUDGET_MS } from "./shadow/compare.ts";
import { createEgress } from "./egress/index.ts";
import type { SearxngWebSearch } from "./sidecars/web-search.ts";
import { createConfiguredWebSearch } from "./sidecars/web-search-router.ts";
import { WebFailure } from "./tools/web/failure.ts";
import { createBudgetService, type BudgetService } from "./budget/index.ts";
import { createBridgeCoreSecretStore, createCoreSecretStore } from "./secrets/runtime.ts";
import { startExtensionSpawnSecrets } from "./extensions/spawn-secrets.ts";
import { composeImports } from "./composition/imports.ts";
import { installedExtensionSecretDefinition } from "./mcp/extension-metadata.ts";
import { createCatalogStore, type CatalogStore } from "./discovery/catalog-store.ts";
import { defaultDiscoveryAdapters, type DiscoveryAdapters } from "./discovery/defaults.ts";
import { createModelsScanJob } from "./discovery/job.ts";
import { loadMetadataTable, reenrichCatalog } from "./discovery/metadata.ts";
import { loadReasoningTable, resolveReasoning } from "./discovery/reasoning.ts";
import { createScanScheduler, type ScanScheduler } from "./discovery/scheduler.ts";
import { createDiscoveryService, type DiscoveryService } from "./discovery/service.ts";
import { createDreams, forgetRemovedAgent, readCandidateMemory, type Dreams } from "./dreams/index.ts";
import { createSystemJobs, type SystemJobs } from "./system-jobs/index.ts";
import { createMetrics, createMetricsServer, loadOrCreateMetricsToken, type Metrics, type MetricsServer } from "./metrics/index.ts";
import { createAuditWriter } from "./identity/audit.ts";
import { createAuditNotices, createAuditNoticeLogReader } from "./audit/notices.ts";
import { createAuditHealth, projectAuditStatus } from "./audit/health.ts";
import { createAuditChain, teeAuditSinks, type AuditChain } from "./audit/chain.ts";
import { createIdentityService, type IdentityService } from "./identity/service.ts";
import { approvalsDbPath } from "./approvals/db.ts";
import { secretStoreKeySource, secretStoreSigningKeySource } from "./approvals/keys.ts";
import { armKnowledgeUpdate, createKnowledgeUpdateJob } from "./knowledge/job.ts";
import { armApprovalsIntegrity, createApprovalsIntegrityJob } from "./approvals/integrity-job.ts";
import { createPermissionNotifier, type PermissionNotifier } from "./approvals/notify.ts";
import { grantRecordOf } from "./approvals/wire.ts";
import { openChannelSwitchboard, channelAgentId } from "./channels/core-host.ts";
import type { Switchboard } from "./channels/switchboard.ts";
import { createPermissionRuntime, type PermissionRuntime } from "./approvals/runtime.ts";
import type { ApprovalService } from "./approvals/service.ts";
import { createPolicyAudit } from "./policy/audit.ts";
import { connectionSurface, type ConnectionAttestation } from "./rbac/connection-surface.ts";
import { createAttestationService, helperFromEnv, nativeAttestationEnabled, type AttestProbe, type AttestResult, type AttestInput, type Attester, type HelperSpec } from "./attestation/index.ts";

/** G17: the replies a stop waits for before it closes the sockets. `memory.capture` is among them, so a stored reply
 *  is never cut off (the client would journal the text and the next core would store it a second time); the admin ops
 *  too, so an applied migration or a consumed vault nonce is never left unanswered. */
const DRAINED_METHODS = [...MEMORY_OP_METHODS, ...CURATION_METHODS, ...ADMIN_METHODS, ...BACKUP_METHODS, ...REEMBED_METHODS, "memory.capture", "approval.decide", "approval.cancel", "grant.create", "grant.revoke"] as const;
/** `core.status` is synchronous (B11 < 5 ms) and engine.status() is not. `engine.models` is read fresh on every call
 *  from the synchronous `engine.models.status()`. Only the async `EngineStatus` parts (`degraded`, from which
 *  `engine.ready` follows) are cached, stale-while-revalidate: a call finding the copy older than STATUS_CACHE_MS
 *  answers from it and starts one background refresh, so the next call sees the result. While a model probe runs
 *  the copy is refreshed every WARMING_REFRESH_MS as well (spec §6.3, S7). */
const STATUS_CACHE_MS = 1000;
const WARMING_REFRESH_MS = 250;
/** H3B-R2: the longest a stop waits for the journal replay's capture in flight; never more than half its budget, so
 *  the engine close keeps the rest (the whole stop stays inside the budget: plan criterion 4, the supervisor's kill
 *  deadline at budget + stop grace). */
const REPLAY_STOP_WAIT_MS = 5000;

export interface Core {
  start(): Promise<void>;
  stop(o?: { budgetMs?: number }): Promise<void>;
  status(): CoreStatusResult;
  readonly address: string; readonly token: string; readonly layout: Layout;
  /** The configuration the core runs now (B7); null before start() has read it. */
  currentConfig(): HarnessConfig | null;
  /** D3: the metric sinks (`turn`, `providerError`); the session and provider code record into them. */
  readonly metrics: Metrics;
  /** D109: the approval service (opens `state/approvals.sqlite` on first use). Rejects E_NOT_AVAILABLE before start() and after stop(). */
  approvalService(): Promise<ApprovalService>;
  /** In-process composition port; no collab RPC or RBAC surface is added. */
  collaboration(): import("./collab/service.ts").Collab | null;
  /** Festlegung 5: memory sensitivity marking and cache service. */
  memorySensitivity(): MemorySensitivityService | null;
}
type State = ProcessState & { since: number };

const AGENT_ID = /^[a-z0-9][a-z0-9_-]{0,63}$/; // rpc.schema.json $defs/AgentId
// engine.event's own name enum (rpc.schema.json): the deprecated verbatim forward never carries memory.proposal (G13).
const ENGINE_EVENT_NAMES: readonly string[] = (SCHEMA as any).$defs.notifications["engine.event"].properties.name.enum;

export interface CoreOptions {
  /** Inbox retention per person (defaults: 90 days, 1000 entries). */
  inbox?: { maxAgeDays?: number; maxEntries?: number };
  home?: string; instanceId?: string; testInternals?: Record<string, unknown>; clock?: () => number; logger?: HarnessLogger;
  /** Called (after the reply is written) when a client sends `core.shutdown`, in place of calling stop() directly.
   *  bin.ts routes it through the same stop-and-exit path as SIGTERM, so the process exits after an RPC stop too. */
  onShutdownRequested?: (budgetMs: number | undefined) => void;
  /** Supervised mode (S4): the spawner's end of this stream is the core's lifeline, watched once the core is ready.
   *  bin.ts passes process.stdin for `--lifeline stdin`. */
  lifeline?: NodeJS.ReadableStream;
  /** Called when the core has been orphaned for `supervisor.graceMs`, in place of calling stop() directly. */
  onOrphanGraceExpired?: () => void;
  /** Phase 4 seam (P4-10, `--behind-front-door`): this core runs as core-legacy behind the Rust front door, which spawned it
   *  and holds its `lifeline`. It listens on the `core-legacy` address, takes its credentials from the files the front door
   *  wrote into run/ for it (core-legacy.credentials: the owner and API tokens; core-legacy.token, which every core.auth
   *  must carry as `frontDoor`), holds run/core-legacy.lock instead of state/core.lock, writes only run/core-legacy.pid, stamps
   *  engine-models.json with the front door's identity, and stops at once when the front door goes (no grace; nothing can
   *  adopt it). `supervised`: the front door runs under the supervisor, so configuration comes from its `config.watch`. */
  behindFrontDoor?: "supervised" | "standalone";
  /** Phase 4 seam (P4-20 flip B1, `--secrets front-door`): the front door owns the secret store. This core's store is a
   *  client of the bridge (`secrets/bridge-store.ts`); it opens neither `state/secrets` nor the keyring. Only with
   *  `behindFrontDoor`. */
  secretsAtFrontDoor?: boolean;
  /** B7 (H3B-R8): load the configuration from the supervisor's `config.watch` (falling back to config.json), and
   *  follow its `config.changed`. bin.ts sets it for `--lifeline stdin`; absent, the core reads config.json once. */
  supervisorConfig?: { attempts?: number; connectTimeoutMs?: number };
  /** Test seam: options for the host's `securePath` (platform, execFile, ...), to drive the Windows ACL step on any host. */
  securePathOptions?: Omit<SecurePathOptions, "logger" | "runDir">;
  /** Test seam: sees the HostServices the engine is given. */
  inspectHost?: (host: HostServices) => void;
  /** Trusted in-process channel test seams; never accepted from RPC or config. */
  channels?: Pick<import("./channels/core-host.ts").CoreHostDeps, "bindings" | "adapterDeps" | "recheckMs">;
  /** Test seam: the engine's tombstone re-apply a backup restore's marker asks for (restore-reapply.ts); default: the engine's `lib/tombstone-reapply.js`, when it has one. */
  tombstoneReapply?: LoadEngineReapply;
  /** Legacy injected provider seam, adapted through composition; absent, configured provider definitions supply the pipeline. */
  chatProvider?: ChatProvider;
  composition?: CompositionOptions;
  /** M3 RBAC: who a call is made by, and where refusals are audited. Default: the token-authenticated local connection
   *  is the installation owner (R8) and refusals go to `<home>/logs/audit.log`. */
  rbac?: {
    resolve?: PrincipalResolver; audit?: AuditSink;
    /** Trusted person-directory lookup for scheduled work. Null means deleted/inactive; never supplied by RPC params. */
    resolvePerson?: (personId: string) => import("./rbac/types.ts").Principal | null;
    /** D109 §5: a server-side fact about a connection (desktop app, CLI on a TTY, fresh step-up) that raises a person to T3. Without it a token connection is T1 (#192); see rbac/connection-surface.ts. */
    attest?: (ctx: CallContext) => ConnectionAttestation | undefined;
  };
  /**
   * Issue #192 option C: one OS confirmation (Touch ID / Windows Hello / UAC consent / polkit) lifts a single approval of an
   * unattested local connection from T1 to T2. `helper` is the native `plur1bus-attest` binary (default: `PLUR1BUS_ATTEST_BIN`,
   * pinned, none in container mode; `null` = none); `attester` replaces the whole service (tests). No helper: attestation is
   * "unavailable" and every decision stays at its T1 limits.
   */
  attestation?: { helper?: HelperSpec | null; attester?: Attester };
  /** D112: model discovery adapters and options. */
  discovery?: Partial<DiscoveryAdapters> & {
    request?: typeof import("node:http").request;
    resolver?: import("./tools/web/guard.ts").Resolver;
    scheduler?: boolean;
    /** Test seam: custom catalog store for testing boot failures. Must not be set in production. */
    store?: CatalogStore;
  };
  /** M1b-3: the dreaming scheduler (ADR-009). `scheduler` forces it on or off; RULING: unset, it runs unless the core
   *  runs with test internals, so the system and soak tests never meet an importance- or cron-triggered dream. */
  dreams?: { scheduler?: boolean; clock?: import("./discovery/ports.ts").Clock; defaultTimezone?: string };
}

/** E4 `EngineStatus.jobs` onto the closed `$defs/JobsStatus` wire shape, flattened on purpose (ruling H3-R6): the
 *  breaker becomes `breakerOpen`, a last run keeps `outcome`, `reason` and `finishedAt`. */
function projectJobs(jobs: EngineStatus["jobs"] | undefined): JobsStatus | null {
  if (!jobs || !Array.isArray(jobs.agents)) return null;
  return {
    ledger: jobs.ledger === "ok" ? "ok" : "unavailable",
    agents: jobs.agents.map((a) => ({
      agentId: a.agentId, running: [...a.running], breakerOpen: a.breaker?.open === true, unreadableLines: a.unreadableLines,
      lastRuns: Object.fromEntries(Object.entries(a.lastRuns).flatMap(([job, r]) => (r
        ? [[job, { outcome: r.outcome, ...(typeof r.reason === "string" ? { reason: r.reason } : {}), finishedAt: Math.round(r.finishedAt) }]]
        : []))),
    })),
  };
}

/** P4-10: run/core-legacy.credentials, `{ core, api }`, which the front door wrote for this core alone before it spawned
 *  it. The public run/core.token and run/api-delegation.token appear only once this core is ready, right before the front
 *  door listens, as a TypeScript core writes them right before it listens. Never logged; an error names no value. */
function frontDoorCredentials(text: string): { core: string; api: string } {
  let v: unknown;
  try { v = JSON.parse(text); } catch { v = undefined; }
  const hex64 = (s: unknown): s is string => typeof s === "string" && /^[0-9a-f]{64}$/.test(s);
  const c = v as { core?: unknown; api?: unknown } | undefined;
  if (!c || !hex64(c.core) || !hex64(c.api)) throw new Error("run/core-legacy.credentials is not the front door's credentials file");
  return { core: c.core, api: c.api };
}

/** P4-10: `<pid> <instanceId>` of run/core.pid, which the front door wrote before it spawned this core. */
function frontDoorIdentity(corePid: string): { pid: number; instanceId: string } {
  const [pid, instanceId] = readFileSync(corePid, "utf8").trim().split(/\s+/);
  if (!/^[1-9][0-9]*$/.test(pid ?? "") || !instanceId) throw new Error("run/core.pid does not name the front door");
  return { pid: Number(pid), instanceId };
}

/** The caller the CLI sends (crates/plur1bus/src/identity.rs: host name, OS user), so the recall-path warm-up reads
 *  as the CLI principal. */
function cliCaller(): { channel: "cli"; accountId: string; userId: string } {
  let user = "";
  try { user = userInfo().username; } catch { /* no passwd entry */ }
  return { channel: "cli", accountId: hostname() || "localhost", userId: user || "user" };
}

export function createCore(o: CoreOptions): Core {
  const home = resolveHome({ ...(o.home ? { home: o.home } : {}) });
  const l = layout(home); const clock = o.clock ?? Date.now;
  const importHold = createImportMaintenanceHold(process.env.PLUR1BUS_IMPORT_MAINTENANCE);
  const instanceId = o.instanceId ?? randomUUID();
  // P4-10 seam (`behindFrontDoor`): the front door owns run/core.token, run/api-delegation.token and run/core.pid; before it
  // spawned this process it wrote run/core.pid, run/core-legacy.credentials and run/core-legacy.token, which this core
  // reads; it serves on its own address.
  const frontDoor = o.behindFrontDoor !== undefined;
  const supervisedSpawn = frontDoor ? o.behindFrontDoor === "supervised" : o.lifeline !== undefined || o.supervisorConfig !== undefined;
  const credentials = frontDoor ? frontDoorCredentials(readRunToken(home, path.join(l.run, "core-legacy.credentials"))) : undefined;
  const token = credentials?.core ?? randomBytes(32).toString("hex");
  const apiToken = credentials?.api ?? randomBytes(32).toString("hex");
  const frontDoorToken = frontDoor ? readRunToken(home, path.join(l.run, "core-legacy.token")) : undefined;
  const address = frontDoor ? unitAddress(home, "core-legacy") : coreAddress(home);
  // Behind the front door the lock goes to run/: state/ is a data root (backups, restores, the import's target
  // fingerprint), which knows only state/core.lock, the front door's.
  const coreLockPath = frontDoor ? path.join(l.run, "core-legacy.lock") : l.coreLock;
  const pidPath = frontDoor ? path.join(l.run, "core-legacy.pid") : l.corePid;
  const startedAt = clock();
  let activityCapacity = () => 1000;
  const activity = new ActivityTracker(clock, () => activityCapacity());
  let state: State = { state: "starting", since: startedAt };
  let server: RpcServer | null = null; let lock: { release(): void } | null = null;
  let engine: Engine | null = null; let logger: HarnessLogger | null = null; let agents: AgentRegistry | null = null;
  let journalBacklog = 0; let stopping: Promise<void> | null = null; let wroteRunFiles = false;
  let storeSchema: { current: string | null; expected: string } | null = null;
  let orphans: OrphanWatch | null = null;
  let source: ConfigSource | null = null;
  let coreSecretStore: ReturnType<typeof createCoreSecretStore> | null = null;
  let reembed: MigrationDriver | null = null;
  let warmup: Warmup | null = null;
  let scanScheduler: ScanScheduler | null = null;
  let discoveryWriter: ReturnType<typeof createWriter> | null = null;
  let unsubscribeConfigRedaction: (() => void) | null = null;
  let stopConfigDisclosure: (() => void) | null = null;
  const closeLogRedaction = () => {
    unsubscribeConfigRedaction?.(); unsubscribeConfigRedaction = null;
  };
  let coreWriter: Pick<ReturnType<typeof createWriter>, "updateLevels" | "currentLevels"> | null = null;
  let dreams: Dreams | null = null;
  let dreamsError: string | undefined;
  let inbox: InboxComposition | null = null; const inboxPort = lateInboxPort(() => inbox?.service ?? null);
  let modelLicences: LicenceLedger | null = null;
  let adminPeople: AdminStore | null = null; let agentLifecycle: AgentLifecycle | null = null;
  let memorySensitivity: MemorySensitivityService | null = null;
  let identity: IdentityService | null = null; // M3: humans, linked channel identities and pairing (`state/identity.sqlite`)
  let budget: BudgetService | null = null;
  let auditChain: AuditChain | null = null;
  let replay: JournalReplay | null = null;
  let retryJournalAfterEngineRecovery: (() => void) | undefined;
  let journalNeedsEngineRecovery = false;
  let webSearch: SearxngWebSearch | null = null;
  let metricsHttp: MetricsServer | null = null;
  let userJobs: UserJobs | null = null;
  let delivery: DeliveryTargets | null = null;
  let handoff: ChannelHandoff | null = null;
  let userJobsTimer: ReturnType<typeof setInterval> | null = null;
  let toolsService: ToolsClient | null = null;
  let sessions: SessionService | null = null;
  let turnComposition: TurnComposition | null = null;
  const turnMemory: TurnMemoryFailures = { recall: 0, capture: 0, last: null };
  let appleFm: AppleFmRuntime | null = null;
  let extensionSpawnSecrets: Awaited<ReturnType<typeof startExtensionSpawnSecrets>> | null = null;
  let importComposition: ReturnType<typeof composeImports> | null = null;
  let importRuntime: ReturnType<typeof createImportRuntime> | null = null;
  let permissions: PermissionRuntime | null = null; // D109: grants + approvals (`state/approvals.sqlite`), opened on first use
  let permissionNotifier: PermissionNotifier | null = null;
  let switchboard: Switchboard | null = null; // R3: the channel adapters (Discord, Slack, Matrix, Signal, E-mail), started and stopped by `channels.<id>.enabled`
  let engineStatus: EngineStatus | null = null; let engineStatusAt = 0; // performance.now() of the cached copy
  let statusRefresh: Promise<void> | null = null; let warmingTimer: NodeJS.Timeout | null = null;
  // H3-R22/R23: true from the start of the warm-up until its recall-path pass ends; engine.ready waits for it.
  let recallWarmPending = false;
  let statusClosed = false; // set by stop() and by a failed start: no refresh may re-arm the timer afterwards
  let beforeOrphan: State | null = null; // the state an orphaned core returns to on adoption
  let graceExpiredWhileStarting = false;
  // R19: the only signal a capture observes. Aborted at the start of stop(); never a client's disconnect or a wait timer.
  const shutdown = new AbortController();
  const capabilities = buildCapabilities(CORE_FEATURES, "core");
  const metrics = createMetrics({
    connections: () => server?.connectionCount() ?? 0,
    health: () => { const s = status(); return { ready: s.engine.ready, journalBacklog: s.journalBacklog ?? 0, agents: s.agents.length, uptimeSeconds: s.uptimeMs / 1000 }; },
  });

  const setState = (s: State) => { state = s; server?.notify("core.state", { process: s }); };
  /** The state behind an `orphaned`: orphaned is about the lifeline, not the engine's health. */
  const healthState = (): State => (state.state === "orphaned" && beforeOrphan ? beforeOrphan : state);

  const warmingNow = (s: EngineStatus) => s.models.embedder.warming || s.models.reranker.warming;
  function cacheEngineStatus(s: EngineStatus): void {
    if (statusClosed) return;
    engineStatus = s; engineStatusAt = performance.now();
    if (warmingTimer || stopping) return;
    // Polled while a probe runs, or until the first warm-up answered, so `models-warming` → null shows promptly.
    if (warmingNow(s) || (warmup !== null && s.degraded?.reason === "models-warming")
      || (retryJournalAfterEngineRecovery && s.degraded?.reason === "engine-unavailable")) {
      warmingTimer = setTimeout(() => { warmingTimer = null; refreshEngineStatus(); }, WARMING_REFRESH_MS);
      warmingTimer.unref();
    }
  }
  /** One engine.status() at a time; engine.status() never rejects, a closed engine is left to the stop path. */
  function refreshEngineStatus(): void {
    const eng = engine;
    if (!eng || statusRefresh || stopping || statusClosed) return;
    statusRefresh = eng.status()
      .then((s) => {
        if (stopping) return;
        cacheEngineStatus(s);
        if (!retryJournalAfterEngineRecovery) return;
        if (s.degraded?.reason === "engine-unavailable") {
          journalNeedsEngineRecovery = true;
        } else if (journalNeedsEngineRecovery) {
          journalNeedsEngineRecovery = false;
          retryJournalAfterEngineRecovery();
        }
      })
      .catch((err: unknown) => { logger?.debug("engine status refresh failed", { err }); })
      .finally(() => { statusRefresh = null; });
  }

  function status(): CoreStatusResult {
    if (engineStatus && performance.now() - engineStatusAt > STATUS_CACHE_MS) refreshEngineStatus();
    const es = engineStatus;
    const d = es?.degraded ?? null;
    let models: ModelsStatus | null = es?.models ?? null;
    try { if (engine && !statusClosed) models = engine.models.status(); } catch { /* keep the cached copy */ }
    const degraded = d ? { reason: d.reason, capability: d.capability, ...(typeof d.detail === "string" ? { detail: d.detail } : {}) }
      : recallWarmPending ? { reason: "models-warming", capability: "recall" } : null;
    const sharedMemory = sharedMemoryStatus(es);
    const jobs = projectJobs(es?.jobs);
    return {
      process: state, contract: engine?.contract ?? "", rpc: RPC_VERSION, instanceId, pid: process.pid, uptimeMs: Math.max(0, Math.round(clock() - startedAt)),
      engine: {
        // S7: `process` is the core's own health; the engine is ready only once its models are (degraded === null).
        ready: healthState().state === "ready" && es !== null && degraded === null, degraded,
        ...(models ? { models: projectModels(models) } : {}),
        ...(sharedMemory ? { sharedMemory } : {}),
        ...(storeSchema ? { storeSchema } : {}),
      },
      ...(toolsService ? { tools: toolsService.snapshot() } : {}),
      agents: (agents?.list() ?? []).map((agentId) => ({ agentId, activity: activity.get(agentId) })),
      // E4: the engine reads the journal through the host capability; the replay's count when it reports none.
      journalBacklog: es?.journal ? es.journal.entries : journalBacklog,
      ...(replay ? { journalReplay: replay.status() } : {}),
      ...(jobs ? { jobs } : {}),
      ...(webSearch ? { webSearch: webSearch.status() } : {}),
      ...(appleFm?.enabled() ? { providers: { "apple-fm": appleFm.metrics() } } : {}),
      ...(source ? { config: { revision: source.revision(), source: source.source, restartPending: source.restartPending() } } : {}),
      deprecationsUsed: server?.deprecationsUsed() ?? [],
    };
  }

  let hostClients: ReturnType<typeof hermesClientAuth> | null = null;
  async function start(): Promise<void> {
    try { await startCore(); }
    catch (error) {
      // This also covers failures before the main composition try block, including run/ ACL refusal.
      await step(logger, "Secret-Store close", async () => { await coreSecretStore?.close(); });
      await step(logger, "config watch close", async () => { stopConfigDisclosure?.(); closeLogRedaction(); await source?.close(); });
      if (!o.logger) await step(null, "startup logger close", () => logger?.close());
      throw error;
    }
  }
  async function startCore(): Promise<void> {
    let prepareImportBootstrap: ((signal: AbortSignal) => Promise<void>) | undefined;
    let importTargetPrepared = false;
    for (const d of [l.state, l.run, l.logs, l.agents, l.models, l.journal, l.catalog, l.systemJobs]) mkdirSync(d, { recursive: true, mode: 0o700 });
    // B7: startup diagnostics stay queued until configuration and readable Store values can mask every sink.
    const early: [Level, string, Record<string, unknown> | undefined][] = [];
    const at = (lvl: Level) => (msg: string, fields?: Record<string, unknown>) => { if (logger) logger[lvl](msg, fields); else early.push([lvl, msg, fields]); };
    const startupLog = { debug: at("debug"), info: at("info"), warn: at("warn"), error: at("error") };
    let prepareConfigChange: ((previous: HarnessConfig, next: HarnessConfig) => void | Promise<void>) | undefined;
    const cs = await openConfigSource({ layout: l, supervised: o.supervisorConfig !== undefined, logger: startupLog, ...o.supervisorConfig,
      prepareChange: (previous, next) => prepareConfigChange?.(previous, next) });
    activityCapacity = () => cs.current().activity?.maxEntries ?? 1000;
    source = cs;
    const config = cs.current(); // the configuration the engine is built from (core-class keys)
    const cfg = () => cs.current();
    const redaction = createSecretRedaction();
    const configGroup = Symbol("configuration");
    let configDisclosure = await loadConfigDisclosurePolicy(l.home);
    // Composition retains its initial snapshot (including provider profiles) until Core exits.
    // Module configuration belongs to supervised children and its declarations must remain refreshable.
    redaction.replaceGroup(Symbol("core-build"), configDisclosure.values({ ...config, modules: {} }));
    const registerDeclaredConfig = (next: HarnessConfig): void => {
      redaction.replaceGroup(configGroup, configDisclosure.values(next));
    };
    registerDeclaredConfig(config);
    registerDeclaredConfig(cs.current());
    const warningLog = { warn: at("warn") };
    logConfigWarnings(warningLog, configDisclosure.warnings(cs.current()));
    // First listener, before downstream listeners can log an accepted new value.
    unsubscribeConfigRedaction = cs.onChange((_previous, next) => {
      registerDeclaredConfig(next);
      logConfigWarnings(warningLog, configDisclosure.warnings(next));
    });
    let disclosureClosed = false;
    let policyChanges = Promise.resolve();
    const reloadDeclaredConfig = (next?: HarnessConfig): Promise<void> => {
      // File events and configuration candidates share one queue, so an older manifest read cannot replace a newer policy.
      const change = policyChanges.then(async () => {
        const policy = await loadConfigDisclosurePolicy(l.home);
        if (disclosureClosed) return;
        const accepted = next ?? cs.current();
        const values = policy.values(accepted);
        configDisclosure = policy;
        redaction.replaceGroup(configGroup, values);
        if (!next) logConfigWarnings(warningLog, policy.warnings(accepted));
      });
      policyChanges = change.catch(() => { /* A rejected candidate is reported by its config-source preparation. */ });
      return change;
    };
    prepareConfigChange = (_previous, next) => reloadDeclaredConfig(next);
    let refreshRequested = false, refreshRunning = false;
    const stopWatching = watchConfigDisclosurePolicy(l.home, () => {
      refreshRequested = true;
      if (refreshRunning || disclosureClosed) return;
      refreshRunning = true;
      void (async () => {
        try {
          while (refreshRequested && !disclosureClosed) { refreshRequested = false; await reloadDeclaredConfig(); }
        } catch {
          // The accepted snapshot and its pinned values remain protected when a candidate cannot be interpreted.
          at("warn")("module sensitivity reload failed; values remain private; repair module manifests");
        } finally { refreshRunning = false; }
      })();
    });
    stopConfigDisclosure = () => { disclosureClosed = true; stopWatching(); };
    shutdown.signal.throwIfAborted();
    const platform = createPlatformCapabilities({ logger: startupLog, runDir: l.run, ...o.securePathOptions });
    // The constructor's trusted engine seam is used by Core tests without mutating their process environment.
    // Explicit environment-selected modes still pass the normal R5 ALLOW_TEST_INTERNALS gate unchanged.
    const secretEnv = o.testInternals !== undefined && process.env.PLUR1BUS_SECRETS_KEYRING === undefined
      ? { ...process.env, PLUR1BUS_ALLOW_TEST_INTERNALS: "1", PLUR1BUS_SECRETS_KEYRING: "memory" } : process.env;
    const bridgeSecrets = frontDoor && o.secretsAtFrontDoor
      ? createBridgeCoreSecretStore({ layout: l, securePath: platform.securePath, clock, logger: startupLog, redaction,
          token: frontDoorToken!, frontDoorPid: frontDoorIdentity(l.corePid).pid })
      : undefined;
    const secretStore = bridgeSecrets ?? createCoreSecretStore({ layout: l, securePath: platform.securePath,
          fileFallback: () => cs.current().secrets.fileFallback.enabled, clock, logger: startupLog, redaction, env: secretEnv });
    coreSecretStore = secretStore;
    await secretStore.preloadRedaction();
    shutdown.signal.throwIfAborted();
    const startupSecrets = secretStore.startupStatus();
    appleFm = createAppleFmRuntime({ home: l.home, config: cfg, ...o.composition?.appleFm });
    const createdLog = o.logger ? null : (await import("./logs/bootstrap.ts")).createCoreLog({
      dir: l.logs, role: "core", source: { kind: "harness", id: "core", version: "0.1.0" },
      levels: { defaultLevel: config.core.logLevel }, maxBytes: config.logs.maxBytes, keep: config.logs.keep,
      now: clock, redactor: redaction.redactor(),
    });
    logger = o.logger ? withRedaction(o.logger, redaction.redactor()) : createdLog!;
    if (createdLog) coreWriter = createdLog;
    const log = logger;
    // Logger import/construction can itself enqueue diagnostics. Discard at the release boundary, with no await after it.
    if (!startupSecrets.safeToFlush) early.length = 0;
    if (startupSecrets.state === "unavailable") log.warn("Secret-Store unavailable", { reason: startupSecrets.reason ?? "backend-unavailable" });
    for (const [lvl, msg, fields] of early.splice(0)) log[lvl](msg, fields);
    // S11: run/ holds the tokens; on Windows chmod is no permission, so the user-SID ACL goes on through icacls.
    const runSecured = platform.securePath(l.run, { mode: 0o700 });
    // Audit M3: fail closed, supervised or not. run/ is where the token goes; when its ACL could not be set (icacls
    // blocked or failing on a home outside the user's private profile), the token would inherit whatever the parent
    // directory allows. A supervisor's own run/ ACL (HB5) reaches the core only through PLUR1BUS_RUN_ACL=inherited,
    // which the supervisor exports to its children only when its DACL took; securePath honours it above (no tool is
    // run, `applied: true`), so a refusal here means nobody secured run/. A supervisor whose secure_run_dir failed
    // exports nothing and deliberately falls back to the children's own securePath (plan H3b-b, Review Focus 5), so
    // the core must not assume the supervisor owns run/: supervised, it exits and the supervisor restarts it.
    if (!runSecured.applied && runSecured.reason === "acl-tool-unavailable") {
      const supervised = supervisedSpawn;
      const msg = "refusing to start: the access control list of run/ could not be restricted to this user (icacls failed or is blocked" + (supervised ? ", and the supervisor did not secure run/ either (no PLUR1BUS_RUN_ACL=inherited)" : "") + "), so the core would write its token into a directory that other accounts may read; fix icacls or use a private PLUR1BUS_HOME";
      log.error(msg, { run: l.run, supervised });
      throw new Error(msg);
    }
    toolsService = new ToolsClient({ home: l.home, supervised: supervisedSpawn, orphanGraceMs: config.supervisor.graceMs });
    platform.securePath(l.catalog, { mode: 0o700 });
    platform.securePath(l.systemJobs, { mode: 0o700 });
    const shadowEnabled = frontDoor && process.env.PLUR1BUS_INTERNAL_DECISION_SHADOW === "1";
    const fileRevision = (config: HarnessConfig): string => createHash("sha256").update(JSON.stringify(config)).digest("hex").slice(0, 16);
    let shadowFileRevision = shadowEnabled ? fileRevision(cs.current()) : null;
    const shadow = shadowEnabled ? createDecisionShadow({
      revision: () => cs.revision() ?? shadowFileRevision,
      native: async (sample, signal) => {
        const client = await connect({ address: coreAddress(home), token: frontDoorToken!,
          expectedServerPid: frontDoorIdentity(l.corePid).pid, signal,
          ...(process.platform === "win32" ? { serverPidOf: toolsPipeServerPid } : {}),
          callTimeoutMs: SHADOW_BUDGET_MS });
        try { return await client.call("bridge.shadow.compare", sample, SHADOW_BUDGET_MS); }
        finally { void client.close(); }
      },
      count: metrics.shadowDecision,
      warn: (message, fields) => log.warn(message, fields),
    }) : undefined;
    const egress = createEgress({ config: () => cs.current().egress, now: clock, ...(shadow ? { shadow } : {}), ...(o.discovery?.resolver ? { resolver: o.discovery.resolver } : {}) });

    // web.search (D95): the SearXNG sidecar plus the keyed providers (Brave, Tavily, Exa), chosen per agent from `modules.web-search`.
    // The sidecar's destination is configuration (sidecars.searxng) or the address the container layer injected; the keyed
    // providers go through the egress policy and read their key from the secret store per call. The trace carries lengths,
    // counts and failure codes, never a query or a key.
    webSearch = createConfiguredWebSearch({
      config: () => { const c = cs.current(); return { sidecars: c.sidecars, modules: c.modules, egress: c.egress }; }, env: process.env, now: clock, ...(o.discovery?.resolver ? { resolver: o.discovery.resolver } : {}),
      readSecret: async name => {
        try { const lease = await secretStore.lease({ kind: "core" }, name, { purpose: "web-search", profileId: "web-search", ttlMs: 5000 }); try { return lease.value; } finally { secretStore.revokeLease({ kind: "core" }, lease.leaseId); } }
        catch (e) { if (e && typeof e === "object" && "code" in e && e.code === "not-found") return null; throw new WebFailure("provider-failed", "the search API key could not be read from the secret store"); }
      },
      trace: (e) => log.debug("web.search", { provider: e.provider ?? "none", queryChars: e.queryChars, results: e.results ?? 0, ms: e.ms, ...(e.error ? { error: e.error } : {}) }),
    });
    orphans = createOrphanWatch({
      // P4-10: behind the front door the lifeline is the front door's, and nothing can adopt this core: no grace.
      graceMs: frontDoor ? 0 : config.supervisor.graceMs, clock,
      onOrphaned: (since) => {
        // A lifeline lost while starting is applied once the core is ready; one lost while stopping is irrelevant.
        if (state.state !== "ready" && state.state !== "degraded") return;
        beforeOrphan = state;
        setState({ state: "orphaned", since });
        log.warn("lifeline lost, core orphaned", { graceMs: cfg().supervisor.graceMs });
      },
      onReattached: () => {
        if (state.state === "starting") { graceExpiredWhileStarting = false; return; } // an adoption before ready is a live lifeline
        if (state.state !== "orphaned") return;
        const back = beforeOrphan ?? { state: "ready" as const, since: clock() }; beforeOrphan = null;
        setState({ ...back, since: clock() });
        log.info("lifeline re-attached", { state: back.state });
      },
      onGraceExpired: () => {
        if (state.state === "starting") { graceExpiredWhileStarting = true; return; } // acted on once the core is ready
        if (state.state !== "orphaned") return;
        graceExpired();
      },
    });
    const graceExpired = () => {
      log.warn("orphan grace expired, stopping", { graceMs: cfg().supervisor.graceMs });
      if (o.onOrphanGraceExpired) o.onOrphanGraceExpired(); else void stop();
    };
    // P4-10 (security review M3): behind the front door, a lifeline lost before ready means the front door is gone and
    // the kernel has freed its state/core.lock. This core then gives up its start at the next of these steps (before its
    // lock, after the engine opened, before it listens) instead of finishing it: the start fails and cleans up like any
    // failed start (bin.ts exits 1). A TypeScript core alone keeps the old rule (the grace is applied once it is ready).
    const abandonIfFrontDoorGone = () => {
      if (frontDoor && state.state === "starting" && orphans?.orphanedSince != null) {
        throw new Error("the front door is gone (its lifeline ended before this core was ready): start abandoned");
      }
    };
    // Watched from the start (S4), so an adoption during the engine start replaces the spawner's stdin, never the reverse.
    if (o.lifeline) orphans.watchStream(o.lifeline);
    // Spec §6.1 live keys: applied as they arrive. `core.recall.*`, `core.capture.waitMs`, `core.shutdownBudgetMs` and
    // `agents` are read per use; a `core`-class change waits for the supervisor's restart (restartPending).
    const watchedOrphans = orphans;
    cs.onChange((prev, next, plan) => {
      if (shadowEnabled) shadowFileRevision = fileRevision(next);
      if (plan.changed.some(k => k === "egress" || k.startsWith("egress."))) {
        const revision = shadow?.revision();
        server?.notify("egress.changed", revision ? { revision } : {});
      }
      if(plan.changed.some(k=>k==="privacy"||k.startsWith("privacy.")||/^agents\.[^.]+\.privacy(?:\.|$)/.test(k)))server?.notify("chat.models.changed",{at:clock(),reason:"privacy"});
      if (plan.changed.some(key => key === "appleFm" || key.startsWith("appleFm."))) {
        server?.notify("chat.models.changed", { at: clock(), reason: "catalog" });
      }
      if (next.core.logLevel !== prev.core.logLevel) log.setLevel(next.core.logLevel);
      if (next.logs.maxBytes !== prev.logs.maxBytes || next.logs.keep !== prev.logs.keep) log.setRotation({ maxBytes: next.logs.maxBytes, keep: next.logs.keep });
      if (!frontDoor && next.supervisor.graceMs !== prev.supervisor.graceMs) watchedOrphans.setGraceMs(next.supervisor.graceMs);
      if (plan.changed.some((k) => k.startsWith("models.scan.") || k.startsWith("appleFm") || k === "providers" || k.startsWith("providers.") || k === "privacy" || k.startsWith("privacy."))) scanScheduler?.replan();
      // An agent that left the configuration loses its dream schedule at once (forgetAgent refuses one the registry still lists).
      for (const id of Object.keys(prev.agents)) if (!Object.hasOwn(next.agents, id)) forgetRemovedAgent(dreams?.scheduler, id, log);
      if (discoveryWriter) discoveryWriter.updateLevels({ ...discoveryWriter.currentLevels(), defaultLevel: next.core.logLevel });
      discoveryWriter?.setRotation({ maxBytes: next.logs.maxBytes, keep: next.logs.keep });
      log.info("configuration changed", { revision: cs.revision(), changed: plan.changed, restartPending: cs.restartPending() });
      log.debug("live keys applied", { keys: plan.restart.live });
    });
    try {
      abandonIfFrontDoorGone();
      // P4-10 (security review M3): a core that is not behind the front door also takes run/core-legacy.lock, so it
      // never starts beside a legacy core that outlived its front door (see acquireCoreLock).
      lock = frontDoor ? acquireCoreLock(coreLockPath, instanceId) : acquireCoreLock(coreLockPath, instanceId, { legacy: path.join(l.run, "core-legacy.lock") });
      assertNoPendingMaintenance(l.home);
      // Under the supervisor the agents follow its configuration; on its own the core follows config.json's edits.
      // Decided per call (M7): a core that fell back to the file and later re-watched switches over, and back.
      const supervised = createAgentRegistry({ config: cfg }, l, logger);
      const fromFile = createAgentRegistry({ path: l.configPath }, l, logger);
      const pick = <T>(f: (r: AgentRegistry) => T): T => {
        if (cs.source === "supervisor") return f(supervised);
        try { return f(fromFile); } catch { return f(supervised); } // no readable config.json: what runs
      };
      const registry: AgentRegistry = {
        list: () => pick((r) => r.list()), has: (id) => pick((r) => r.has(id)),
        scaffold: (id) => supervised.scaffold(id), workspaceOf: (id) => pick((r) => r.workspaceOf(id)),
      };
      const lifecycle = new AgentLifecycle({ path: path.join(l.state, "agent-lifecycle.sqlite") }); agentLifecycle = lifecycle;
      const sensitivityStore = new MemorySensitivityStore({ path: path.join(l.state, "memory-sensitivity.sqlite") });
      memorySensitivity = new MemorySensitivityService({ store: sensitivityStore });
      const executionRegistry = activeAgents(registry, lifecycle);
      agents = registry;
      registry.list(); // trigger scaffold of initial agents via refresh()
      const engineConfig = buildEngineConfig(config, l);
      checkEngineConfigLicences(engineConfig,l);
      // Preflight feedback; host.fetch also enforces the live egress policy on every request.
      await checkEngineEgress(engineConfig, egress, (message, fields) => log.warn(message, fields));
      const unmapped = new Set<string>();
      const events = (name: string, payload: unknown) => {
        // ADR-016 §6: the harness-owned notification, projected onto its schema.
        const m = mapEngineEvent(name, payload);
        if (m) server?.notify(m.method, m.params, m.audience ? { audience: m.audience.map(agentId => ({ agentId })) } : {});
        else if (!unmapped.has(name)) { unmapped.add(name); logger?.debug("unmapped engine event", { name }); }
        // G13: the deprecated verbatim forward, only to subscriptions that name engine.event.
        if (ENGINE_EVENT_NAMES.includes(name)) {
          const agentId = (payload as { agentId?: unknown } | null)?.agentId;
          server?.notify("engine.event", { name, ...(typeof agentId === "string" && AGENT_ID.test(agentId) ? { agentId } : {}), payload }, { optIn: true });
        }
      };
      const engineTestDiagnostics = createEngineTestDiagnostics();
      const host = createHarnessHost({
        onPortFailure: engineTestDiagnostics.observe,
        layout: l, logger, config, currentConfig: cfg, engineConfig, agents: executionRegistry, events, clock, egress, secrets: secretStore,
        // Offered only while a supervisor watch is live (M7: also after a later re-watch).
        mutateConfig: (patch: Record<string, unknown>) => cs.set(flattenPatch("engine", patch)) ?? Promise.reject(new Error("no supervisor to change the configuration")),
        canMutateConfig: () => cs.source === "supervisor",
      });
      o.inspectHost?.(host);
      abandonIfFrontDoorGone();
      // The native Engine recovers under its writer lock before publishing its socket.
      // Keep the existing compatibility check for installations still using the Node pin.
      if (config.engine.implementation !== "rust") {
        await reapplyTombstonesAfterRestore({ layout: l, baseDbPath: String(engineConfig.baseDbPath), logger, ...(o.tombstoneReapply ? { load: o.tombstoneReapply } : {}) });
      }
      const { startDelayMs, ...engineInternals } = o.testInternals ?? {};
      const selectedEngine = selectEngine(config, host, engineConfig, o.testInternals ? engineInternals : undefined);
      const eng = lifecycleEngine(selectedEngine, lifecycle); engine = eng;
      assertEngineContract(eng);
      const es = await eng.status();
      abandonIfFrontDoorGone();
      cacheEngineStatus(es);
      storeSchema = es.storeSchema;
      if (storeSchema.current !== null && storeSchema.current !== storeSchema.expected) {
        logger.warn("store schema differs from the engine's expected version; run `plur1bus admin migrate`", { current: storeSchema.current, expected: storeSchema.expected });
      }
      activity.onChange((agentId, a) => server?.notify("agent.activity", { agentId, activity: a }, { audience: [{ agentId }] }));

      const discDefaults = defaultDiscoveryAdapters({ logger, runtime: {
        definitions: () => o.composition?.definitions ?? Object.fromEntries(Object.entries(cfg().providers).filter(([, value]) => !!value && typeof value === "object" && "wireFormat" in value)) as Record<string, DiscoveryProviderDefinition>,
        store: createAuthSecretStore(secretStore), egress, now: clock, credentialProvider: definition => turnComposition?.discoveryCredentials(definition), openai: () => turnComposition?.openai.auth,
      } });
      discoveryWriter = createWriter({ dir: l.logs, role: "core",
        source: { kind: "harness", id: "discovery", version: "0.1.0" },
        levels: { defaultLevel: config.core.logLevel }, now: clock, maxBytes: config.logs.maxBytes,
        keep: config.logs.keep, redactor: redaction.redactor() });
      const discProfiles = o.discovery?.profiles ?? { list: () => {
        const ordinary = discDefaults.profiles.list().filter(profile => profile.id !== "apple-fm");
        const managed = appleFm?.profile();
        return managed ? [...ordinary, managed] : ordinary;
      } };
      const discCredentials = o.discovery?.credentials ?? { resolve: async (id: string, origin: string) => {
        if (id === "apple-fm") {
          if (origin !== "http://apple-fm.invalid") throw new ScanError("failed:invalid", "credential_origin_mismatch");
          return null;
        }
        return discDefaults.credentials.resolve(id, origin);
      } };
      const discEvents = o.discovery?.events ?? createD111Events(discoveryWriter);
      const discClock = o.discovery?.clock ?? discDefaults.clock;
      const discRng = o.discovery?.rng ?? discDefaults.rng;
      const curatedTable = loadMetadataTable();
      const catalogStore = o.discovery?.store ?? createCatalogStore({
        path: l.catalogModels,
        tableRevision: curatedTable.revision,
        clock: discClock,
        securePath: platform.securePath,
        logger,
      });
      const loadRes = catalogStore.load();
      if (loadRes.file.tableRevision !== curatedTable.revision) {
        const vendorOf = (p: string) => discProfiles.list().find((x) => x.id === p)?.vendor;
        try {
          await catalogStore.mutate((c) => ({
            next: reenrichCatalog(c, curatedTable, vendorOf, logger ?? undefined),
            result: null,
          }));
        } catch {
          logger.warn("model.catalog.reenrich_failed");
        }
      }

      // M2 L8: the budget service. A store that cannot be opened (e.g. written by a newer core) must not take the
      // memory core down: budget.* then answers E_INTERNAL and callers that need a check fail closed.
      try {
        budget = createBudgetService({
          path: path.join(l.state, "budget.sqlite"), clock: { now: clock }, securePath: platform.securePath,
          events: (e) => logger?.warn(e.kind, { ...e }),
        });
      } catch (e) { logger.error("budget store unavailable", { err: e }); budget = null; }

      const discSettings = () => ({
        enabled: (cfg() as any).models?.scan?.enabled ?? true,
        intervalHours: (cfg() as any).models?.scan?.intervalHours ?? 24,
      });
      const discRoles = () => (cfg() as any).modelRoles ?? {};

      const discovery = createDiscoveryService({
        store: catalogStore,
        makeClient: options => {
          if (options.providerId === "apple-fm") {
            if (!appleFm) throw new ScanError("failed:network", "unavailable");
            return createPinnedClient({ ...options, socketPath: appleFm.socket.path,
              socketGuard: appleFm.guard, unixFetch: appleFm.fetch });
          }
          return createPinnedClient({ ...options, egress, ...(o.discovery?.request ? { request: o.discovery.request } : {}) });
        },
        profiles: discProfiles,
        credentials: discCredentials,
        events: discEvents,
        clock: discClock,
        rng: discRng,
        table: curatedTable,
        roles: discRoles,
        settings: discSettings,
        logger,
        onScanned: (p) => scanScheduler?.onScanned(p),
        // privacy.localOnly: cloud models stay in the list, marked locked, so the person sees why they cannot be chosen.
        modelLocked: (provider, profile, model) => localOnlyFor(cfg())
          && !isLocalChatModel(provider, model ?? (provider === "apple-fm" ? "system" : ""), profile?.baseUrl, cfg()),
        ...(o.discovery?.scanners ? { scanners: o.discovery.scanners } : {}),
      });
      discovery.onChanged((e) => server?.notify("models.changed", e));
      // Per-chat model choice: reasoning per model from the scan's API hint, else the curated table (cached per catalog change).
      const reasoningTable = loadReasoningTable();
      let catalogIndex: Map<string, import("./discovery/types.ts").CatalogModel> | null = null;
      discovery.onChanged(() => { catalogIndex = null; });
      const catalogEntry = (provider: string, model: string) => (catalogIndex ??= new Map(catalogStore.read().models.map(m => [JSON.stringify([m.provider, m.id]), m]))).get(JSON.stringify([provider, model]));
      const profileOf = (provider: string) => discProfiles.list().find(p => p.id === provider);
      const chatModels = {
        reasoning: (provider: string, model: string) => resolveReasoning({ vendor: profileOf(provider)?.vendor, id: model, api: catalogEntry(provider, model)?.api?.reasoning }, reasoningTable),
        catalog: (provider: string, model: string) => { const e = catalogEntry(provider, model); return provider === "apple-fm" && model === "system"
          ? { displayName: "Apple Foundation Models — system", status: appleFm?.available() ? "available" : "unavailable", contextWindow: 4096 }
          : e ? { displayName: e.displayName, status: e.status, ...(e.contextWindow ? { contextWindow: e.contextWindow } : {}) } : undefined; },
        endpoint: (provider: string) => profileOf(provider)?.baseUrl,
      };

      const ledgerPath = path.join(l.systemJobs, "ledger.jsonl");
      const systemJobs = createSystemJobs({
        ledgerPath,
        clock: discClock,
        securePath: platform.securePath,
        logger,
        engineHasJob: (name) => eng.jobs.list().some((j) => j.name === name),
        onFailed: run => jobFailedToInbox(inboxPort, run),
        onRecorded: run => { void delivery?.notify("system", run.job, undefined, run.outcome).catch(err => log.warn("delivery notify failed", { err })); },
      });
      systemJobs.register(createModelsScanJob(discovery, discSettings));
      const lastKnowledgeRun = systemJobs.history({ job: "knowledge.update", limit: 1 })[0]?.startedAt;
      systemJobs.register(createKnowledgeUpdateJob({ engine: eng, agents: () => executionRegistry.list(), now: clock,
        ...(lastKnowledgeRun === undefined ? {} : { lastRunAt: lastKnowledgeRun }) }));

      scanScheduler = createScanScheduler({
        service: discovery,
        store: catalogStore,
        systemRun: async (provider, trigger, signal) => {
          return await systemJobs.run("models.scan", { provider }, { trigger, signal });
        },
        clock: discClock,
        rng: discRng,
        settings: discSettings,
        logger,
      });

      // B5: the hash-chained audit file (logs/audit-chain*.jsonl). The core's own writers tee into it besides audit.log.
      let auditNotices: ReturnType<typeof createAuditNotices> | null = null;
      auditChain = createAuditChain({ dir: l.logs, securePath: (p) => platform.securePath(p), onRefusal: code => auditNotices?.refused(code) });
      const chain = auditChain;
      const auditHealth = createAuditHealth({ dir: l.logs, clock, securePath: platform.securePath });
      // Startup check: report-only. A broken or unreadable chain is logged (finding codes, files, line and seq numbers: no record content)
      // and never blocks the core from starting; `plur1bus audit verify` and the append refusals carry the enforcement.
      try {
        const startupAudit = chain.verify();
        if (!startupAudit.ok) log.error("audit chain integrity findings at startup", { findings: startupAudit.findings, findingsTotal: startupAudit.findingsTotal });
      } catch (e) {
        log.error("audit chain could not be verified at startup", { reason: e instanceof Error ? e.message : String(e) });
      }
      const identityLog = createAuditWriter({ file: path.join(l.logs, "audit.log"), securePath: platform.securePath, clock });
      identity = createIdentityService({
        dbPath: path.join(l.state, "identity.sqlite"), clock,
        audit: (e) => {
          identityLog(e); pairingToInbox(inboxPort, e);
          chain.append({ at: clock(), actor: e.actor ?? { user: "core", host: "core" }, action: e.action, target: e.target, detail: e.detail });
        },
      });

      // D109: who a connection is, where policy lines go, and the permission stores (opened on first use).
      const people = new AdminStore({ path: path.join(l.state, "admin.sqlite"), ownerId: LOCAL_OWNER.userId }); adminPeople = people;
      inbox = openInbox({ stateDir: l.state, clock, retention: { maxAgeDays: o.inbox?.maxAgeDays ?? config.inbox.retention.days, maxEntries: o.inbox?.maxEntries ?? config.inbox.retention.maxEntries }, admins: () => people.users().filter(u => !u.disabled && (u.role === "owner" || u.role === "admin")).map(u => u.id), legacyNotices: () => people.allNotices(),
        onPublished: kind => metrics.inboxPublished(kind), log: (m, f) => log.warn(m, f),
        onChange: c => { void deliverInboxChange(c, { subscriptions: () => server?.subscriptions() ?? [], principalOf: async id => resolvePrincipal({ requestId: "inbox", connectionId: id, signal: shutdown.signal }, "inbox.count", {}), notify: (m, p, opts) => { if (!shutdown.signal.aborted) server?.notify(m, p, opts); } }).catch(() => { log.debug("inbox event withheld"); }); } });
      const originalResolver: PrincipalResolver = o.rbac?.resolve ?? (() => LOCAL_OWNER);
      hostClients = hermesClientAuth(l.home, people, clock);
      const apiIdentity = apiIdentities(p => {
        if (!people.resolvePerson(p.userId)) return null;
        const current = o.rbac?.resolvePerson ? o.rbac.resolvePerson(p.userId) : { ...p, kind: "person" as const };
        if (!current || current.userId !== p.userId || current.kind !== "person") return null;
        return {
          ...people.resolve(current),
          kind: p.kind,
          ...(p.tokenScopes ? { tokenScopes: p.tokenScopes } : {}),
          ...(p.tokenId !== undefined ? { tokenId: p.tokenId } : {}),
          ...(p.binding !== undefined ? { binding: p.binding } : {}),
        };
      }, () => state.state === "stopping" || state.state === "stopped");
      const resolvePrincipal: PrincipalResolver = async (ctx, method, params) => {
        const forwarded = apiPrincipal(ctx);
        if (forwarded && people.person(forwarded.userId)?.disabled) throw new RpcError("E_DENIED", "person is disabled", { reason: "person-disabled" });
        const api = apiIdentity.resolve(ctx);
        if (api !== undefined) return api;
        const who = await originalResolver(ctx, method, params); return who && who.kind === "person" && people.person(who.userId)?.disabled ? null : who ? people.resolve(who) : who;
      };
      const nativeAttester = nativeAttestationEnabled(frontDoor, process.platform, process.env.PLUR1BUS_INTERNAL_ATTESTATION)
        ? (method: "approval.decide" | "grant.create"): Attester => {
          async function ask<T>(input: AttestInput, probe: boolean): Promise<T> {
            const client = await connect({ address: coreAddress(home), token: frontDoorToken!, expectedServerPid: frontDoorIdentity(l.corePid).pid });
            try { return await client.call<T>(method, { ...input, probe }, 90_000); }
            finally { await client.close(); }
          }
          return {
            attest: input => ask<AttestResult>(input, false).catch(() => ({ ok: false, reason: "failed" })),
            probe: async input => {
              if (input) try { return await ask<AttestProbe>(input, true); } catch { /* unavailable */ }
              return { available: false, reason: "unavailable" };
            },
          };
        } : undefined;
      const nativeVerify: NativeVerify | undefined = frontDoor && process.env.PLUR1BUS_INTERNAL_AUDIT_VERIFY === "1"
        ? async (pin, signal) => {
          const client = await connect({ address: coreAddress(home), token: frontDoorToken!,
            expectedServerPid: frontDoorIdentity(l.corePid).pid,
            ...(process.platform === "win32" ? { serverPidOf: toolsPipeServerPid } : {}) });
          try {
            return await readNativeProfile(params => client.call("audit.verify", params), pin, signal);
          }
          finally { await client.close(); }
        } : undefined;
      auditNotices = createAuditNotices({ port: inboxPort, clock,
        owners: () => people.users().filter(u => !u.disabled && u.role === "owner").map(u => u.id) });
      const auditNoticeLog = createAuditNoticeLogReader({ file: path.join(l.logs, "audit.log"), consume: auditNotices.record, onOversize: () => auditNotices?.refused("audit-unavailable") });
      let auditCatchup: ReturnType<typeof setTimeout> | undefined;
      const scanAuditNotices = (): void => {
        if (shutdown.signal.aborted) return;
        try {
          if (auditNoticeLog.scan() && auditCatchup === undefined) {
            auditCatchup = setTimeout(() => { auditCatchup = undefined; scanAuditNotices(); }, 0);
            auditCatchup.unref();
          }
        } catch { log.warn("audit notice log observation unavailable"); }
      };
      const checkAuditNotices = (): void => {
        if (shutdown.signal.aborted) return;
        try { auditNotices?.observe(auditHealth.status()); }
        catch { log.warn("audit notice observation unavailable"); }
        scanAuditNotices();
      };
      checkAuditNotices();
      const auditNoticeSweep = setInterval(checkAuditNotices, 30_000);
      auditNoticeSweep.unref(); shutdown.signal.addEventListener("abort", () => {
        clearInterval(auditNoticeSweep); clearTimeout(auditCatchup);
      }, { once: true });
      const rbacAudit = o.rbac?.audit ?? teeAuditSinks(createJsonlAuditSink(path.join(l.logs, "audit.log"), { securePath: (p) => platform.securePath(p) }), chain);
      const notifier = createPermissionNotifier({
        subscriptions: () => server?.subscriptions() ?? [], notify: (m, p, opts) => server?.notify(m, p, opts),
        principalOf: async (connectionId, method) => resolvePrincipal({ requestId: "notify", connectionId, signal: shutdown.signal }, method, {}),
        grantRecordOf: (id, person) => permissions?.current()?.grants.inspect({ person }).find((v) => v.grant.id === id),
        now: clock, log: (msg, fields) => log.debug(msg, fields),
      });
      permissionNotifier = notifier;
      const board = switchboard = openChannelSwitchboard({
        observed: (msg, person, sessionId) => handoff?.observe(msg, person, sessionId),
        command: async (msg, person, send) => {
          if (delivery?.confirmMessage(msg, person)) return true;
          if (msg.text.trim().toLowerCase() !== '/web') return false;
          let text: string;
          try { if (!handoff) throw new Error(); text = handoff.issueMessage(msg, person); }
          catch { text = (cfg().channels as unknown as Record<string, {locale?: string}>)[msg.channel]?.locale === 'de' ? 'Web-Fortsetzung nicht verfügbar. Bitte im eigenen DM verwenden; die Web-Adresse muss eingerichtet sein.' : 'Web continuation unavailable. Use your own DM; the Web address must be configured.'; }
          try { await send({ chatId: msg.chatId, text }); } catch { log.warn("channel.handoff.send.failed", { channel: msg.channel }); } return true;
        },
        ...(o.channels ?? {}),
        ingestAttachments: input => turnComposition?.ingestChannelAttachments(input)
          ?? Promise.reject(new RpcError("E_NOT_AVAILABLE", "channel upload storage is unavailable")),
        layout: l, config: cs, secrets: secretStore, identity: () => identity, personActive: id => !people.person(id)?.disabled,
        personRole: id => people.role(id, id === LOCAL_OWNER.userId ? "owner" : "member"),
        sessions: () => sessions, agents: registry, permissions: () => permissions,
        clock, log: { info: (m, f) => log.info(m, f), warn: (m, f) => { channelToInbox(inboxPort, m, f); log.warn(m, f); }, error: (m, f) => log.error(m, f) },
      });
      permissions = createPermissionRuntime({
        maxGrantDays: () => cfg().approvals?.maxGrantDays ?? 90,
        // The switchboard sees approval requests next to the RPC notifier: a channel chat shows its own prompt.
        dbPath: approvalsDbPath(l.home), keys: secretStoreKeySource(secretStore), signing: secretStoreSigningKeySource(secretStore), clock: { now: clock }, events: { emit: (n, p) => { notifier.events.emit(n, p); board.approvalEvents.emit(n, p); approvalToInbox(inboxPort, n, p); } },
        audit: createPolicyAudit({ sink: rbacAudit, clock: { now: clock }, redactor: secretStore.redaction.redactor() }), securePath: platform.securePath,
        onOpen: (p) => {
          p.grants.setNotify((change, grant, state) => notifier.grantChanged(change, grantRecordOf(grant, state)));
          alwaysGrantsToInbox(inboxPort, p.grants.inspect().map((v) => v.grant), clock());
        },
      });
      const perms = permissions;
      const currentJobPerson = (id: string) => {
        const current = people.resolvePerson(id);
        if (!current || !o.rbac?.resolvePerson) return current;
        const verified = o.rbac.resolvePerson(id);
        return verified?.kind === "person" && verified.userId === id ? people.resolve(verified) : null;
      };
      const issueOwnerJobs = async (id: string, reason: import("./grants/store.ts").AutoJobReason) => {
        const owner = people.agentOwner(id);
        if (!owner || !canRunOwnJobs(currentJobPerson(owner), id)) return;
        const { grants } = await perms.open();
        if (shutdown.signal.aborted || people.agentOwner(id) !== owner || !canRunOwnJobs(currentJobPerson(owner), id)) return;
        const issued = grants.issueOwnerJobs(owner, id, reason);
        if (issued) inboxPort.publish({ userId: owner, kind: "system", severity: "info", titleKey: "inbox.grant.engineOwner",
          params: { agent: id, revoke: `plur1bus grant revoke ${issued.id}` }, ref: { route: "/grants", objectId: issued.id },
          dedupeKey: `engine-owner-grant:${issued.id}` });
      };
      const admitJobPrincipals = async (agentId: string, job: string, dryRun: boolean, signal: AbortSignal) => {
        const grants = dryRun ? perms.current()?.grants : (await perms.open()).grants;
        signal.throwIfAborted();
        shutdown.signal.throwIfAborted();
        return grants ? resolveEngineJobAuthorities({
          agents: executionRegistry, ownerOf: id => people.agentOwner(id), resolvePerson: currentJobPerson,
          identity: identityService, grants, now: clock(),
        }, agentId, job) : [];
      };

      // No store yet: nothing to verify, so no start run (and no ledger row); the first scheduled run is a day away.
      const approvalsStorePresent = existsSync(approvalsDbPath(l.home));
      systemJobs.register(createApprovalsIntegrityJob({
        clock: { now: clock },
        deferFirstRun: !approvalsStorePresent,
        present: () => existsSync(approvalsDbPath(l.home)),
        verify: async () => (await perms.open()).service.verify(),
        onOk: () => {
          const p = perms.current();
          if (!p) return;
          p.grants.announceDue();
          alwaysGrantsToInbox(inboxPort, p.grants.inspect().map(v => v.grant), clock());
        },
      }));
      if (approvalsStorePresent) void systemJobs.run("approvals.integrity", {}, { trigger: "harness" }).catch(err => log.warn("approvals.integrity at start failed", { err }));
      armApprovalsIntegrity(systemJobs, {
        now: clock,
        setTimer: (fn, ms) => {
          const t = setTimeout(() => { void fn(); }, ms);
          t.unref?.();
          return t;
        },
      });
      try { turnComposition = await openTurnComposition({ learningMetrics: metrics, securePath: platform.securePath, home: l.home, appleFm, systemJobs, ...(shadow ? { policyShadow: shadow } : {}), mediaHostFetchReady: typeof host.fetch === "function", supervised: o.supervisorConfig !== undefined, config: cfg, configChanges: listener => cs.onChange(() => listener()), engine: eng, agents: executionRegistry, memoryAgents: registry, logger: log,
        maintenance: { held: () => importHold.held, onRelease: callback => importHold.onRelease(callback) },
        voiceConfigSource: changes => cs.set(changes), importConfigSource: changes => cs.set(changes), inbox: inboxPort, resolvePrincipal,
        surfaceOf: (principal, ctx) => connectionSurface({ principal, now: clock(), attestation: o.rbac?.attest?.(ctx) }),
        resolveCollaborationPerson: id => people.resolvePerson(id), secrets: secretStore, memorySensitivity: () => memorySensitivity, egress, permissions: perms, audit: rbacAudit, identity, clock, signal: shutdown.signal, webSearch: webSearch.search,
        // D109 §5: the submitting connection's approver and surface, derived by the core; a non-person can still chat (tool-less or
        // grant-covered turns) and is refused with a typed error only when a call needs a person's approval.
        approver: async (ctx, params) => { const principal = await resolvePrincipal(ctx, "session.submit", params); return { person: principal && principal.kind === "person" ? principal.userId : null, surface: connectionSurface({ principal, now: clock(), attestation: o.rbac?.attest?.(ctx) }) }; },
        isStopping: () => state.state === "stopping" || state.state === "stopped", notify: (method, params, opts) => {
          const event=(params as {event?:{sessionId?:string}}).event;
          const session=event?.sessionId?sessions?.forSession(event.sessionId).store.getSession(event.sessionId):null;
          const person=session?personOf(session.owner):undefined;
          server?.notify(method,params,person?{...opts,audience:[{personId:person}]}:opts);
        },
        onProvedTurn: async (agentId, person) => {
          if (!(selectedEngine instanceof EngineClient) || !canRunOwnJobs(currentJobPerson(person), agentId)) return;
          const { grants } = await perms.open();
          if (shutdown.signal.aborted || !canRunOwnJobs(currentJobPerson(person), agentId)) return;
          grants.renewJobGrantsFromTurn(person, agentId);
          if (people.agentOwner(agentId) === person) await issueOwnerJobs(agentId, "owner-returned");
        },
        onMemoryFailure: (what, reason) => { turnMemory[what] += 1; turnMemory.last = `${what}: ${reason}`; },
        // The installation owner's terminal: with the Node engine its direct calls and what they stored keep the CLI caller's key (rpc/methods.ts,
        // `provedPerson`), so the owner's chats read it too, unless that caller is linked to a human and so belongs to them.
        ownerTerminal: () => selectedEngine instanceof EngineClient || identity?.resolve(cliCaller()) ? null : userPrincipalHash(cliCaller()),
        onStoredCapture: agentId => dreams?.scheduler.recordCapture(agentId), onTurnTelemetry: usage => metrics.turnTelemetry(usage), ...(o.chatProvider ? { provider: o.chatProvider } : {}),
        ...(o.composition ? { options: o.composition } : {}), chatModels,
      });
      sessions = turnComposition.sessions; } catch (e) { logger.error("session composition unavailable", { err: e }); sessions = null; }


      // M2: the re-embedding migration (plan/run/status/abort); its switch is one config.set on the supervisor.
      const reembedEnginePort = createEnginePort(eng, selectedEngine instanceof EngineClient);
      const reembedStore = selectedEngine instanceof EngineClient
        ? createEngineCheckpointStore(l.state, selectedEngine.reembeddingCheckpoint) : createStateStore(l.state);
      const migration = createMigrationDriver({
        engine: reembedEnginePort, store: reembedStore, logger: log,
        switchPort: createConfigSwitchPort({ layout: l, config: { current: () => cs.current(), set: (c) => cs.set(c) } }),
        // A cloud target: the turn call budget pauses the run at a hard token limit.
        budget: () => { const b = turnComposition?.budget; return b ? reembedBatchBudget(b) : null; },
        // Before a run continues: the rules may have changed since the plan (privacy.localOnly, acknowledgment, egress).
        admitRun: async (c) => {
          const t = targetFromSpec({ provider: c.target.provider, model: c.target.model, dimensions: c.target.dimensions, ...blockRemote(c) }, { ...reembedTargetPolicy(cfg()), ...(c.remote?.privacyAck ? { privacyAck: c.remote.privacyAck } : {}) });
          if (t.ok && !t.local) await checkEngineEgress({ embedding: t.block }, egress, (message, fields) => log.warn(message, fields));
        },
      });
      reembed = migration;
      const identityService = identity;
      const ownership = (a: import("./rbac/types.ts").Principal, params?: unknown): string[] => {
        const canonical = deriveUserPrincipal(a.userId);
        let linked: string[] = []; try { linked = identityService.resolvePrincipals(canonical); } catch { /* bootstrap owner has no identity row */ }
        const caller = (params as { caller?: import("@plur1bus/rpc-schema").CallerIdentity } | undefined)?.caller;
        if (caller && (caller.channel !== "cli" || !validIdentity(caller.userId) || !validIdentity(caller.accountId))) throw new RpcError("E_DENIED", "caller identity is not valid", { reason: "principal-invalid" });
        // Existing local CLI sessions use the OS caller hash. Only the installation token owner gets that compatibility path.
        return [...new Set([canonical, ...linked, ...(a.userId === LOCAL_OWNER.userId && caller?.channel === "cli" ? [userPrincipalHash(caller)] : [])])];
      };
      const personOf = (owner: string): string | undefined => {
        for (const id of new Set([LOCAL_OWNER.userId, ...people.users().map(u => u.id), ...identityService.list({}).humans.map(h => h.id)]))
          if (ownership({ userId: id, role: people.role(id), kind: "person" }).includes(owner)) return id;
        return undefined;
      };
      const breakglass = createBreakGlass({ clock, audit: rbacAudit, requireNotification: true,
        limits: () => cfg().breakglass ?? { reasonMinChars: 10, reasonMaxChars: 500, maxWindowMinutes: 60 },
        notify: notice => {
          people.notice(notice); breakglassToInbox(inboxPort, notice);
          void deliverBreakglassNotice(notice, { subscriptions: () => server?.subscriptions() ?? [], principalOf: async id => resolvePrincipal({ requestId: "notice", connectionId: id, signal: shutdown.signal }, "breakglass.notices", {}), notify: (m,p,options) => server?.notify(m,p,options), stopped: () => shutdown.signal.aborted }).catch(() => { log.debug("break-glass live notice withheld; durable inbox retained"); });
        },
      });
      // The one break-glass registry: a lapsed grant is unusable at once, and its `break-glass.expired` audit line is written by whoever asks next or, when
      // nobody does, by this timer (it used to be the API's second registry's). A failing audit sink keeps the grant listed; the next sweep retries.
      const breakglassSweep = setInterval(() => { if (!shutdown.signal.aborted) try { breakglass.sweep(); } catch { log.debug("break-glass sweep postponed"); } }, 30_000);
      breakglassSweep.unref(); shutdown.signal.addEventListener("abort", () => clearInterval(breakglassSweep), { once: true });
      const signer = agentExportSigner(secretStore);
      const licenceLedger = modelLicences = new LicenceLedger(path.join(l.state, "model-licences.sqlite"), rbacAudit, clock);
      importComposition = composeImports({ home: l.home, config: cs, engine: eng, secrets: secretStore,
        ...(o.testInternals ? { testInternals: o.testInternals } : {}),
        licences: licenceLedger, audit: rbacAudit, resolvePrincipal, clock, signal: shutdown.signal,
        ...(turnComposition?.importSsh ? { ssh: turnComposition.importSsh } : {}),
        progress: (event, personId) => server?.notify("import.progress", event, { audience: [{ personId }] }) });
      const imported = importComposition;
      importRuntime = createImportRuntime({ home: l.home, heldRunId: () => importHold.runId, resolvePrincipal,
        person: id => people.resolvePerson(id), model: imported.model,
        runningModel: () => eng.embedding.identities()[0]?.model,
        prepareTarget: async signal => {
          const check = () => { shutdown.signal.throwIfAborted(); signal.throwIfAborted(); };
          if (selectedEngine instanceof EngineClient && (await eng.status()).degraded?.reason === "engine-unavailable") {
            throw new Error("Import engine is unavailable");
          }
          for (const id of executionRegistry.list()) {
            check();
            const store = await eng.open(id);
            try { check(); } finally { await store.close(); check(); }
          }
          check();
          if (importHold.held && !prepareImportBootstrap) throw new Error("Import bootstrap is not ready");
          await prepareImportBootstrap?.(signal);
          check();
        },
        release: runId => importHold.release(runId),
        cleanupSource: async plan => { await cleanupCompletedSource({ home: l.home, plan }); },
        driver: (control, plan) => createMigrationDriver({ engine: reembedEnginePort, store: reembedStore, logger: log,
          switchPort: createConfigSwitchPort({ layout: l, config: { current: () => cs.current(),
            set: changes => {
              const block = changes.find(change => change.key === "engine.embedding")?.value as { local?: { model?: string; dimensions?: number } } | undefined;
              const prepare = plan.sourceEmbedding && block?.local?.model && block.local.dimensions
                ? [storeModelPreparation(block.local.model, block.local.dimensions)] : [];
              return cs.setDuringImport?.(control, [...changes, ...prepare]) ?? null;
            } } }),
        }),
      });
      const reservedAgents = new Map<string, Awaited<ReturnType<typeof eng.open>>>();
      const creation = agentCreation({ config: cfg, layout: l, clock, audit: rbacAudit,
        people: () => [...new Set([LOCAL_OWNER.userId, ...people.users().map(u => u.id), ...identityService.list({}).humans.map(h => h.id)])],
        setRight: (id, userId, right) => people.setRight(id, userId, right),
        clearRights: id => { for (const { userId } of people.rights(id)) people.setRight(id, userId, null); },
        recordOwner: (id, person) => {
          if (!people.assignAgentOwner(id, person) && people.agentOwner(id) !== person) {
            throw new RpcError("E_STORAGE", "agent owner assignment failed");
          }
        },
        rollbackOwner: (id, person) => people.clearAgentOwner(id, person),
        agentCreated: async id => {
          if (cfg().engine.implementation === "rust") await issueOwnerJobs(id, "agent-created");
        },
        ready: id => { lifecycle.set(id,{ paused:false }); },
        isDeleted: id => lifecycle.state(id).deleted,
        setDeleted: (id, deleted) => { lifecycle.set(id, deleted ? { deleted: true, archived: true } : { deleted: false, archived: false, paused: false }); },
        reserve: async id => { lifecycle.set(id,{ paused:true }); const store = await eng.open(id); reservedAgents.set(id, store); },
        release: async id => { const store = reservedAgents.get(id); if (store) { await store.close(); reservedAgents.delete(id); } },
        removeConfig: async (id, expected) => {
          if (o.supervisorConfig !== undefined) {
            if (cs.source !== "supervisor") throw new RpcError("E_NOT_AVAILABLE", "supervisor configuration unavailable");
            await unregisterAgentConfig(l, id, expected);
          } else {
            const latest = readConfigFile(l.configPath), agents = { ...latest.agents };
            if (agents[id] && creationDigest(agents[id]) !== creationDigest(expected)) throw new RpcError("E_CONFLICT", "agent config changed during provisioning");
            delete agents[id];
            writeConfigAtomic(l.configPath, { ...latest, agents });
          }
          await cs.resubscribe();
        },
        secrets: async () => (await secretStore.list({ kind: "owner", id: "core" })).map(s => s.name),
        requiredSecrets: agent => agentRequiredSecrets(cfg(), agent),
        pause: id => { lifecycle.set(id, { paused: true }); },
        set: async (id, agent) => {
          if (o.supervisorConfig !== undefined) {
            if (cs.source !== "supervisor") throw new RpcError("E_NOT_AVAILABLE", "supervisor configuration unavailable");
            await registerAgentConfig(l, id, agent);
          } else {
            const latest = readConfigFile(l.configPath);
            if (Object.hasOwn(latest.agents, id)) throw new RpcError("E_AGENT_EXISTS", "agent already exists");
            const errors = agentReferenceErrors(latest, agent);
            if (errors.length) throw new RpcError("E_INVALID_PARAMS", errors[0]!.message, { detail: errors[0]!.field });
            writeConfigAtomic(l.configPath, { ...latest, agents: { ...latest.agents, [id]: agent } });
          }
          await cs.resubscribe();
        },
        importMemory: async (id, cards, hash, who) => {
          if (!cards.length) return;
          const p = callerToPrincipal({ channel: "cli", accountId: "admin-import", userId: who.userId }, id, l.workspaceDir(id)).principal;
          p.user = deriveUserPrincipal(who.userId);
          const result = await eng.memory.import({ agentId: id, principal: p, cards: cards.map((c: any) => ({ idempotencyKey: `${hash}:${c.id}`, text: c.text, scope: c.scope, provenance: "imported", sourceRef: `agent-export:${hash}`, ...(typeof c.createdAt === "number" ? { createdAt: c.createdAt } : {}) })) }, p, { origin: "system", background: false });
          if (result.rejected) throw new RpcError("E_STORAGE", "memory cards were rejected");
        },
      });
      await creation.recover();
      const issueExistingOwnerJobs = async (reason: import("./grants/store.ts").AutoJobReason) => {
        for (const agent of executionRegistry.list()) {
          people.backfillAgentOwner(agent);
          await issueOwnerJobs(agent, reason);
        }
      };
      if (config.engine.implementation === "rust" && !importHold.held) {
        try { await issueExistingOwnerJobs("rust-core-start"); }
        catch { log.warn("background grant issuance unavailable"); }
      }
      cs.onChange((previous, next) => {
        if (previous.engine.implementation !== "rust" && next.engine.implementation === "rust" && !importHold.held) {
          void issueExistingOwnerJobs("engine-switched-to-rust").catch(() => log.warn("background grant issuance unavailable"));
        }
      });
      const rightsChanged = (userId: string): void => { server?.notify("api.account.changed", { userId }, { audience: apiIdentity.services().map(connectionId => ({ connectionId })) }); };
      const adminSurface = buildAdminSurface({ ownerAssigned: async id => {
        if (cfg().engine.implementation === "rust") {
          try { await issueOwnerJobs(id, "rust-core-start"); }
          catch { log.warn("background grant issuance unavailable"); }
        }
      }, onAgentDeleted: id => { people.clearAgentOwner(id); forgetRemovedAgent(dreams?.scheduler, id, log); }, rightsChanged, people, lifecycle, identity: identityService, sessions: () => sessions?.store ?? null, breakglass, ownership, clock, audit: rbacAudit, sessionUsage: ids => sessionUsage(path.join(l.state, "budget.sqlite"), ids),
        agents: () => cfg().agents,
        export: async (id, who) => {
          const root = l.agentDir(id), workspace = registry.workspaceOf(id);
          if (!workspace) throw new RpcError("E_NOT_FOUND", "agent workspace not found");
          const principal = callerToPrincipal({ channel: "cli", accountId: "admin-export", userId: who.userId }, id, workspace).principal;
          principal.user = deriveUserPrincipal(who.userId);
          const memory = await eng.memory.list({ since: 0, limit: 100 }, principal, { origin: "user", background: false });
          if (memory.truncated) throw new RpcError("E_NOT_AVAILABLE", "engine memory listing is truncated", { reason: "memory-export-truncated" });
          return exportAgent({ root, agentId: id, config: cfg().agents[id], memories: memory.items, rights: Object.fromEntries(people.rights(id).map(r => [r.userId, r.right])), requiredSecrets: agentRequiredSecrets(cfg(), cfg().agents[id]!), signer, secrets: await exportSecretCanaries(secretStore), knownSecrets: () => secretStore.redaction.snapshot() });
        },
        // No `erase`: the pinned engine has no hard-erasure API. The handler records/refuses before any mutation.
      });
      delivery = new DeliveryTargets({
        path: path.join(l.state, 'delivery.sqlite'), clock, audit: rbacAudit, identity: () => identity,
        resolve: id => {
          if (people.person(id)?.disabled) return null;
          const current = o.rbac?.resolvePerson ? o.rbac.resolvePerson(id) : id === LOCAL_OWNER.userId || identityService.list({}).humans.some(h => h.id === id) ? { kind: 'person' as const, userId: id, role: people.role(id, id === LOCAL_OWNER.userId ? 'owner' : 'member') } : null;
          return current?.kind === 'person' && current.userId === id ? people.resolve(current) : null;
        },
        allowed: who => deliveryAllowed(cfg(), who),
        target: who => { if (!switchboard) throw new Error('channel unavailable'); return switchboard.view.ownerTarget!(who.channel, { userId: who.userId, accountId: who.accountId }); },
        send: async (channel, chatId, text) => await switchboard?.view.sendTo(channel, { chatId, text }) ?? false,
      });
      userJobs = new UserJobs({
        validateDelivery: (id, person, agentId) => { if (!delivery) throw new Error("delivery unavailable"); delivery.validate(id, person, agentId); },
        path: path.join(l.state, "user-jobs.sqlite"), clock, audit: rbacAudit,
        isStopping: () => shutdown.signal.aborted,
        agentExists: id => registry.has(id) && !lifecycle.state(id).deleted, agents: () => registry.list().filter(id => !lifecycle.state(id).deleted),
        resolve: personId => {
          if (people.person(personId)?.disabled) return null;
          if (o.rbac?.resolvePerson) { const current = o.rbac.resolvePerson(personId); return current ? people.resolve(current) : null; }
          if (personId !== LOCAL_OWNER.userId && !identityService.list({}).humans.some(h => h.id === personId)) return null;
          return people.resolve({ kind: "person", userId: personId, role: people.role(personId, personId === LOCAL_OWNER.userId ? "owner" : "member") });
        },
        displayName: id => identityService.list({}).humans.find(h => h.id === id)?.displayName ?? id,
        budgetBlocked: agentId => !budget || budget.status({ agentId }).limits.some(limit => limit.state === "hard"),
        onRecorded: run => log.info("recurring job completed", { jobId: run.jobId, runAs: run.runAs, trigger: run.trigger, outcome: run.outcome }),
        notify: run => {
          const draft = { kind: "job-failed" as const, severity: "warning" as const, titleKey: "inbox.jobFailed", params: { job: run.job, reason: run.outcome }, ref: { route: "/recurring", objectId: run.jobId }, dedupeKey: `user-job:${run.runId}` };
          inboxPort.publish({ ...draft, audience: "admins" });
          if (run.outcome === "skipped_no_rights") inboxPort.publish({ ...draft, userId: run.runAs });
        },
        submitTurn: async (job, person) => {
          if (!sessions) return "failed";
          if (!executionRegistry.has(job.agentId)) return "skipped_agent_inactive";
          if (job.deliveryTarget) delivery!.validate(job.deliveryTarget, person.userId, job.agentId);
          const session = sessions.store.createSession({ kind: "direct", agentId: job.agentId, owner: deriveUserPrincipal(person.userId), scope: "user", title: job.name });
          const handle = sessions.runner.submit({ session, caller: { channel: "cli", accountId: "recurring", userId: person.userId }, text: job.prompt, approver: { person: person.userId, surface: 0 }, recurring: { jobId: job.id, jobName: job.name, runAs: person.userId, trigger: "recurring" } });
          const result = await handle.done;
          const outcome = result.error === "approval-timeout" ? "approval_timeout" : result.state === "completed" ? "completed" : result.error === "budget-exceeded" ? "skipped_budget" : "failed";
          if (outcome === 'completed' && job.deliveryTarget) {
            const reply = sessions.store.listMessages(session.id).filter(m => m.role === 'assistant').at(-1)?.text;
            if (reply) await delivery!.deliver(job.deliveryTarget, person.userId, job.agentId, reply);
          }
          return outcome;
        },
      });
      handoff = new ChannelHandoff({ path: path.join(l.state, 'channel-handoff.sqlite'), store: () => sessions?.store ?? null, identity: () => identity,
        resolve: id => {
          if (people.person(id)?.disabled) return null;
          const current = o.rbac?.resolvePerson ? o.rbac.resolvePerson(id) : identityService.list({}).humans.some(h => h.id === id) ? { kind: 'person' as const, userId: id, role: people.role(id, 'member') } : null;
          return current?.kind === 'person' && current.userId === id ? people.resolve(current) : null;
        }, clock, audit: rbacAudit, agentId: () => channelAgentId(executionRegistry), baseUrl: () => cfg().core.webHandoffBaseUrl });
      const rawMethods = {
        ...learnMethods(() => turnComposition?.learn ?? null, name => guardedMethods[name]!),
        ...buildTelemetryMethods({ clock, budget: () => budget, cacheTelemetry: () => turnComposition?.cacheTelemetry ?? null, sessionsAvailable: () => sessions !== null,
          sessionAgent: (id) => { try { return sessions?.forSession(id).store.getSession(id)?.agentId ?? null; } catch { return null; } } }),
        ...(memorySensitivity ? buildMemorySensitivityMethods({
          service: memorySensitivity,
          isStopping: () => state.state === "stopping" || state.state === "stopped",
          engine: eng,
          audit: rbacAudit,
          clock,
        }) : {}),
        ...handoffMethods(() => handoff),
        ...deliveryMethods(() => delivery),
        ...buildMethods({ hostEvalHome: l.home,
        memorySensitivity: () => memorySensitivity,
        engine: eng, config: cfg, agents: registry, activity, logger, status, clock, journalBacklog: () => journalBacklog, captureSignal: shutdown.signal,
        isStopping: () => state.state === "stopping" || state.state === "stopped",
        // Deferred so the core.shutdown reply is written before the server closes its connections.
        shutdown: (budgetMs) => {
          setImmediate(() => { if (o.onShutdownRequested) o.onShutdownRequested(budgetMs); else void stop(budgetMs !== undefined ? { budgetMs } : {}); });
        },
        adopt,
        // B15: an applied admin.migrate changes the store's marker; core.status reads it from here.
        onMigrated: async () => {
          const s = await eng.status();
          storeSchema = s.storeSchema;
          cacheEngineStatus(s);
        },
        systemJobs,
        discovery,
        dreams: () => dreams?.scheduler ?? null,
        dreamsError: () => dreamsError,
        identity, principalOf: resolvePrincipal,
        backup: { layout: l, baseDbPath: String(engineConfig.baseDbPath), ...(selectedEngine instanceof EngineClient ? { native: selectedEngine.backup } : {}) },
        auditChain,
        ...(nativeVerify ? { nativeVerify } : {}),
        auditVerified: ok => auditHealth.verified(ok),
        reembed: buildReembedMethods({ driver: migration, isStopping: () => state.state === "stopping" || state.state === "stopped", logger: log, targetPolicy: () => reembedTargetPolicy(cfg()), egress }),
        ...(budget ? { budget } : {}),
        egress,
        // Every connection that passed `core.auth` holds `run/core.token`, which only this OS user can read: it is the
        // owner. There is no weaker caller on this socket today; per-connection principals arrive with M3's users and
        // D109's surface trust, and this is the one place they plug in. The store refuses anything but `owner`, and an owner
        // that carries a `surface` must have `MIN_SECRET_SURFACE` to write, delete or reveal: the level is the connection's own
        // (T1 for a token connection, which is where the CLI and the web UI arrive; an attestation can only raise it).
        secrets: { store: secretStore, config: cfg, principalOf: async (ctx, method, params) => {
          const p = await resolvePrincipal(ctx, method, params);
          return p?.kind === "person" && p.role === "owner" ? { kind: "owner", id: p.userId, surface: connectionSurface({ principal: p, now: clock(), attestation: o.rbac?.attest?.(ctx) }) } : { kind: "agent" };
        } },
        permissions: {
          permissions: () => perms.open(), principalOf: resolvePrincipal, clock,
          jobGrantsEnabled: () => cfg().engine.implementation === "rust",
          surfaceOf: (principal, ctx) => connectionSurface({ principal, now: clock(), attestation: o.rbac?.attest?.(ctx) }),
          requireOsConfirmation: () => cfg().approvals?.requireOsConfirmation ?? true,
          ...(nativeAttester ? { nativeAttester } : {}),
          attester: o.attestation?.attester ?? createAttestationService({ helper: o.attestation?.helper !== undefined ? o.attestation.helper : helperFromEnv(process.env), audit: createPolicyAudit({ sink: rbacAudit, clock: { now: clock }, redactor: secretStore.redaction.redactor() }), now: clock }),
          requireAgent: (agentId) => { requireAgent(registry, agentId); }, notify: { grantChanged: notifier.grantChanged, confirmationChanged: notifier.confirmationChanged },
          onGrantsInspected: (grants, now) => alwaysGrantsToInbox(inboxPort, grants, now),
        },
        }),
        ...(sessions?.methods ?? {}),
        ...(turnComposition?.surfaceMethods ?? {}),
        ...importComposition.methods,
        ...importRuntime.methods,
        ...(turnComposition?.voice.v3.methods ?? {}),
        ...buildVoiceSessionMethods({ config: cfg, broker: () => turnComposition?.voice.broker, hasAgent: id => registry.has(id), clock, audit: rbacAudit,
          surface: (principal, ctx) => connectionSurface({ principal, now: clock(), attestation: o.rbac?.attest?.(ctx) }) }),
        ...buildInboxSurface(() => inbox?.service ?? null),
        ...buildProjectBoardSurface(() => turnComposition?.collab ?? null, event => { void deliverBoardChange(event, () => turnComposition?.collab ?? null, { subscriptions: () => server?.subscriptions() ?? [], resolve: async connectionId => resolvePrincipal({ requestId: "board-event", connectionId, signal: shutdown.signal }, "project.card.list", {}), notify: (m, p, opts) => { if (!shutdown.signal.aborted) server?.notify(m, p, opts); } }).catch(() => { log.debug("project board event withheld"); }); }),
        ...buildCollabSurface(() => turnComposition?.collab ?? null, id => registry.has(id) || turnComposition?.a2a?.hasAgent(id) === true),
        ...buildIdentitySurface(() => identity),
        ...(await import("./rpc/device-surface.ts")).createDeviceSurface({ state: l.state, clock, signal: shutdown.signal, revoked: userId => server?.notify("api.account.changed", {userId}, {audience:apiIdentity.services().map(connectionId=>({connectionId}))}), personVersion: id => { const p=people.person(id); return p && !p.disabled ? p.version : null; }, audit: rbacAudit, securePath: p => platform.securePath(p), notifyTrust: (event,owners) => server?.notify("devices.trust.next",event,{audience:owners.map(personId=>({personId}))}) }),
        ...adminSurface,
        ...buildEngineTestSurface({ embedding: eng.embedding, config: () => engineConfig, diagnostics: engineTestDiagnostics }),
        // The API runs model.licence.check before every web config.set: another embedding identity is written only while the
        // store holds no table (a populated store moves with memory reembed).
        ...buildLicenceSurface(licenceLedger, cfg, async changes => {
          assertEmbeddingChangeAllowed({ current: cfg(), changes, layout: l, active: engineConfig, holdsTables: () => storeHoldsTables(String(engineConfig.baseDbPath)) });
          await validateMediaChanges(cfg(), changes);
        }),
        ...buildMemoryModelsSurface({
          status: () => memoryModelStatus(engineConfig, cfg(), storeHoldsTables(String(engineConfig.baseDbPath))),
          check: async changes => {
            await validateMediaChanges(cfg(), changes);
            return embeddingChange({ current: cfg(), changes, layout: l, active: engineConfig, holdsTables: () => storeHoldsTables(String(engineConfig.baseDbPath)), acceptances: licenceLedger.list() });
          },
          canSwitch: () => typeof reembedEnginePort.validate === "function",
        }),
        ...sessionTranscriptSurface({ sessions: () => sessions?.store ?? null, lookup: id => sessions?.forSession(id).store ?? null, breakglass, ownership, personOf }),
        ...buildAuthSurface(() => turnComposition?.openai.auth ?? null),
        ...buildAgentCreationSurface(creation),
        ...buildChannelSurface({ config: cfg, source: cs, secrets: secretStore, identity: () => identity, registry: () => switchboard?.view ?? null, audit: rbacAudit, clock,
          redactor: secretStore.redaction.redactor(), knownValueRedactor: secretStore.redaction.redactor({ secretsOnly: true }) }),
        // D4 / D111: logs.query / logs.tail / logs.levels over <home>/logs; RBAC-guarded below (RPC_RULES).
        ...createLogsMethods({
          dir: l.logs, signal: shutdown.signal, redactor: secretStore.redaction.redactor(),
          ...(coreWriter ? { writer: {
            currentLevels: () => coreWriter!.currentLevels(),
            updateLevels(s) { coreWriter?.updateLevels(s); discoveryWriter?.updateLevels(s); },
          } } : {}),
          audit: rbacAudit, now: clock,
          actor: (ctx) => { try { const p = authenticatedPrincipal(ctx); return { user: p.userId, host: "rpc" }; } catch { return { user: "unknown", host: "rpc" }; } },
        }),
      };
      Object.assign(rawMethods, buildChatSurface({ sessions: () => sessions, models: () => turnComposition?.chatModels ?? null, agents: executionRegistry, audit: rbacAudit, now: clock, approver: async (ctx,p) => { const who = await resolvePrincipal(ctx,"chat.submit",p); return { person: who?.kind === "person" ? who.userId : null, surface: connectionSurface({ principal: who, now: clock(), attestation: o.rbac?.attest?.(ctx) }) }; } }));
      Object.assign(rawMethods, sessionWriteAccess({ methods: rawMethods, sessions: () => sessions?.store ?? null, lookup: id => sessions?.forSession(id).store ?? null, ownership, validateCaller: true }));
      const listAgents = rawMethods["agent.list"], agentStatus = rawMethods["agent.status"];
      rawMethods["agent.list"] = async (p, ctx) => { const r = await listAgents!(p,ctx) as { agents: { agentId: string }[] }; return { ...r, agents: r.agents.filter(a => !lifecycle.state(a.agentId).deleted).map(a => ({ ...a, lifecycle: lifecycle.state(a.agentId) })) }; };
      rawMethods["agent.status"] = async (p, ctx) => { if (lifecycle.state(p.agentId).deleted) throw new RpcError("E_NOT_FOUND", "agent not found"); return { ...await agentStatus!(p,ctx) as object, lifecycle: lifecycle.state(p.agentId) }; };
      Object.assign(rawMethods, breakglassMemory({ methods: rawMethods, engine: eng, identity: identityService, breakglass, workspace: id => registry.workspaceOf(id) }));
      // The other caller-taking memory ops (forget, correct, share, state, propose, proposals.*) act as the principal derived from `caller`: bind it to the authenticated person like memory.list/show and session.*.
      Object.assign(rawMethods, memoryCallerAccess({ methods: rawMethods, ownership, resolve: resolvePrincipal }));
      let initialDoctorCheck: (() => Promise<unknown>) | undefined;
      Object.assign(rawMethods, buildDoctorMethods({ home: l.home, clock, sandboxRequired: () => cfg().tools.sandbox.required, sandboxMaxTasks: () => cfg().tools.sandbox.maxTasks, toolEvalDefaults: () => configuredDefaults(cfg()), redactor: secretStore.redaction.redactor({ pii: true }), capabilityStatus: () => turnComposition?.capabilities.status(), turnTelemetry: () => metrics.turnTelemetrySummary(), miningStatus: () => turnComposition?.mining.status(), compositionChecks: () => (turnComposition?.refusedProviders ?? []).map(r => ({ id: `providers.${r.provider.toLowerCase().replace(/[^a-z0-9._-]/g, "-").slice(0, 80)}`, status: "fail" as const, summary: `turn provider ${r.provider} refused (${r.code}): ${r.reason}` })), scheduleInitial: start => { initialDoctorCheck = start; }, coreChecks: () => [localOnlyCheck(cfg()), turnMemoryCheck(turnMemory), ...emailAuthChecks(cfg()), { id: "tools.service", status: toolsService?.snapshot().ready ? "ok" as const : "fail" as const, summary: toolsService?.snapshot().ready ? "Native tools service is ready." : "Native tools service is unavailable; Core turns continue." }] }));
      Object.assign(rawMethods, attachUserJobMethods({ ...rawMethods }, userJobs, resolvePrincipal));
      // events.subscribe is handled in the shared transport; this guard still supplies its admission/audit.
      rawMethods["events.subscribe"] = async () => ({});
      const publicStatus = rawMethods["core.status"]!;
      rawMethods["core.status"] = async (params, ctx) => {
        const result = await publicStatus(params, ctx) as object;
        const principal = await resolvePrincipal(ctx, "core.status", params);
        const projected = projectAuditStatus(result, principal, () => auditHealth.status());
        return principal?.kind === 'person' && principal.role === 'owner'
          ? { ...projected, learning: turnComposition?.learn?.store.health(clock()) ?? null } : projected;
      };
      if (selectedEngine instanceof EngineClient) {
        const diary = rawMethods["dreams.diary"];
        if (diary) rawMethods["dreams.diary"] = async (params, ctx) => {
          const person = await resolvePrincipal(ctx, "dreams.diary", params);
          if (person?.kind !== "person" || people.agentOwner(params.agentId) !== person.userId) {
            throw new RpcError("E_DENIED", "the diary belongs to the agent owner", { reason: "agent-owner-required" });
          }
          return diary(params, ctx);
        };
        const coreStatus = rawMethods["core.status"]!;
        rawMethods["core.status"] = async (params, ctx) => {
          const result = await coreStatus(params, ctx) as object;
          const principal = await resolvePrincipal(ctx, "core.status", params);
          if (principal?.kind !== "person") return result;
          return { ...result, backgroundWork: backgroundWork(principal) };
        };
        const backgroundWork = (principal: Principal) => executionRegistry.list().filter(agent => canRunOwnJobs(principal, agent))
          .map(agent => engineJobGrantStatus(perms.current()?.grants, principal.userId, agent, clock(), people.agentOwner(agent)));
        const jobsList = rawMethods["jobs.list"]!;
        rawMethods["jobs.list"] = async (params, ctx) => {
          const result = await jobsList(params, ctx) as object;
          if (params?.kind !== "user") return result;
          const person = await resolvePrincipal(ctx, "jobs.list", params);
          return person?.kind === "person" ? { ...result, backgroundWork: backgroundWork(person) } : result;
        };
      }
      const guardedMethods = guardMethods(apiAdmission(lifecycleAdmission(learningLifecycle(rawMethods, () => turnComposition?.learn ?? null, id => { try { return identity?.getLink(id).humanId; } catch { return undefined; } }), lifecycle, id => sessions?.forSession(id).store.getSession(id)?.agentId), resolvePrincipal, () => cfg().engine.implementation === "rust"), { resolve: resolvePrincipal, audit: rbacAudit, now: clock, rules: { ...AGENT_CREATION_RULES, ...LICENCE_RULES }, jobGrantsEnabled: () => cfg().engine.implementation === "rust" });
      registerHostMethods(guardedMethods, { host, egress, secrets: secretStore, agents: executionRegistry,
        canCompleteFor: id => selectedEngine instanceof EngineClient && selectedEngine.canCompleteFor(id),
        jobAuthorities: admitJobPrincipals,
        jobAuthority: async (agentId, job, dryRun, signal) => {
          const principals = await admitJobPrincipals(agentId, job, dryRun, signal);
          return principals.length === 1 ? principals[0]! : null;
        },
        complete: (agentId, params) => {
          if (!turnComposition) return Promise.reject(new RpcError("E_NOT_AVAILABLE", "engine LLM service is unavailable", { reason: "llm-unavailable" }));
          return turnComposition.engineComplete(agentId, { ...params, signal: AbortSignal.any([params.signal ?? shutdown.signal, shutdown.signal]) });
        },
      });
      const methods = importHold.methods(guardedMethods);
      const subscribe = methods["events.subscribe"]!;
      methods["events.subscribe"] = async (p, ctx) => {
        if (isEngineContext(ctx) && p.agentId === undefined && Array.isArray(p.names) && p.names.length === 1 && p.names[0] === "egress.changed") return {};
        // The API's credential-only control link watches account revocations, never agent events.
        if (apiPrincipal(ctx) === null && p.agentId === undefined && Array.isArray(p.names) && p.names.length === 1 && p.names[0] === "api.account.changed") return {};
        return subscribe(p, ctx);
      };
      // P4-12 flip A2 (docs/phase4/bridge.md): the front door has committed a change of a person's role or status itself
      // and asks for what follows the TypeScript handler here. Outside the guard: the call carries no principal; module-api
      // dispatches it on the front door's control link only.
      if (frontDoor) methods["legacy.account.changed"] = async (p) => {
        if (p.rights) rightsChanged(p.userId);
        if (p.learning) turnComposition?.learn?.reconcile({});
        return {};
      };
      // P4-20 flip B2 (docs/phase4/bridge.md): the front door owns the secret store and has changed it itself (a native
      // `secret.set` or `secret.delete`), or a native call left effects for this core. The leases of the name held here
      // are void, the value is masked from now on and the change listeners are told, before the front door answers its
      // caller. Only while this core's store is the bridge's client; nothing here logs the call.
      if (bridgeSecrets) methods["legacy.secret.changed"] = async (p) => {
        bridgeSecrets.changedByFrontDoor(p.name, p.name === undefined ? undefined : p.secret);
        return {};
      };
      // P4-20 flip A (docs/phase4/bridge.md): the front door mirrors this core's redaction registry by asking for its
      // changes, so that it masks its own lines and the records of a native `logs.query` with the same values. The answer
      // carries the values; nothing here logs it. Served on the control link only, like every `legacy.*` method.
      if (frontDoor) {
        const feed = createRedactionFeed({ redaction: secretStore.redaction, signal: shutdown.signal });
        methods["legacy.redaction.changes"] = async (p) => feed.changes(p);
      }
      server = createRpcServer({
        engineToken: () => { try { return readRunToken(l.home, engineRunFiles(l.home).token); } catch { return undefined; } },
        canReadAgent: async (ctx, agentId) => authorize(await resolvePrincipal(ctx, "events.subscribe", { agentId }), "agent.read", { kind: "agent", agentId }, { now: clock() }).effect === "allow",
        address, token, apiToken, ...(frontDoorToken !== undefined ? { frontDoorToken } : {}), authorizeClient: hostClients.authorize, apiPrincipalOf: apiIdentity.forwarded, onApiAuthenticated: apiIdentity.authenticated, apiPersonOfConnection: async (connectionId, p) => { const who = apiIdentity.resolve({ requestId: "audience", connectionId, signal: shutdown.signal }); return who?.kind === "person" && who.userId === p.userId ? who.userId : null; }, personOfConnection: async connectionId => { const p = await resolvePrincipal({ requestId: "audience", connectionId, signal: shutdown.signal }, "events.subscribe", {}); return p?.kind === "person" ? p.userId : null; }, hello: () => ({ contract: eng.contract, rpc: RPC_VERSION, instanceId, pid: process.pid, capabilities }), methods, logger,
        onConnectionClosed: (id) => { turnComposition?.codeSessions?.connectionClosed(id); apiIdentity.closed(id); orphans?.connectionClosed(id); void turnComposition?.voice.v3.connectionClosed(id); },
        onCall: (method, result) => metrics.rpcCall(method, result),
      });

      abandonIfFrontDoorGone();
      wroteRunFiles = true;
      if (!frontDoor) {
        writeFileSync(l.coreToken, token, { mode: 0o600 });
        writeFileSync(path.join(l.run, "api-delegation.token"), apiToken, { mode: 0o600 });
        platform.securePath(path.join(l.run, "api-delegation.token"));
      }
      // P4-10: behind the front door, privacy.rs matches this file against run/core.pid, which names the front door.
      const published = frontDoor ? frontDoorIdentity(l.corePid) : { pid: process.pid, instanceId };
      // A private, credential-free description of the bound endpoints lets Rust reject unsafe live transitions.
      const engineModelsPath = path.join(l.run, "engine-models.json");
      const endpoints = engineModelEndpoints(engineConfig as Record<string, unknown>).map(e => {
        let endpoint: string | null = null;
        try { if (e.endpoint) endpoint = new URL(e.endpoint).origin; } catch { /* unknown is fail closed */ }
        return { role: e.role, endpoint };
      });
      writeFileSync(engineModelsPath, JSON.stringify({ version: 1, pid: published.pid, instanceId: published.instanceId, endpoints }), { mode: 0o600 });
      platform.securePath(engineModelsPath);
      writeFileSync(pidPath, `${process.pid} ${instanceId}\n`, { mode: 0o600 }); // S6
      if (!frontDoor) platform.securePath(l.coreToken);
      platform.securePath(pidPath);
      if (selectedEngine instanceof EngineClient) await selectedEngine.publishChannels();
      toolsService.start();
      extensionSpawnSecrets = await startExtensionSpawnSecrets({ home: l.home, token, store: secretStore,
        definition: name => installedExtensionSecretDefinition(l.home, name) });
      await importComposition?.listen(token);
      await server.listen();
      if (config.metrics.enabled) {
        // D3: a metrics endpoint that cannot start (port taken) never keeps the core from starting.
        try {
          const mh = createMetricsServer({ token: loadOrCreateMetricsToken(path.join(l.state, "metrics.token"), platform.securePath), port: config.metrics.port, render: () => metrics.render(), logger });
          await mh.listen(); metricsHttp = mh;
        } catch (err) { logger.warn("metrics endpoint unavailable", { err }); }
      }
      // Test seam (Task 2 review M2), honoured only with PLUR1BUS_ALLOW_TEST_INTERNALS=1: holds the listening core in
      // `starting`, so the lifeline paths before ready (grace expired while starting, adoption before ready) stay testable.
      if (typeof startDelayMs === "number" && process.env.PLUR1BUS_ALLOW_TEST_INTERNALS === "1") await new Promise((r) => setTimeout(r, startDelayMs));
      const ready: State = { state: "ready", since: clock() };
      // A lifeline lost during the engine start orphaned the core before it was ready; its grace may already have run out.
      if (orphans.orphanedSince !== null) { beforeOrphan = ready; setState({ state: "orphaned", since: orphans.orphanedSince }); }
      else setState(ready);
      const backgroundLogger = logger;
      const backgroundScan = scanScheduler;
      let dreamsPrepared = false;
      const prepareDreams = () => {
        if (dreamsPrepared) return;
        dreamsPrepared = true;
        const logger = backgroundLogger;
        // M1b-3: a dreams store that cannot open must not take the memory service down; `dreams.*` then answers not-available.
        try {
          // A1 is optional until the Controller pins Engine contract 1.18.0; each surface opens only behind its flag (RE-D167).
          // These are public host operations under the agent's existing principal,
          // never calls made by a model or a background AgentContext.
          const dreamMemory = eng.memory as typeof eng.memory & A1MemoryOperations;
          const dreamContext = { origin: "system", background: false } as const;
          const dreamPrincipal = (agentId: string) => {
            const ws = executionRegistry.workspaceOf(agentId);
            if (!ws) throw new Error(`dreams agent workspace unavailable: ${agentId}`);
            return callerToPrincipal(cliCaller(), agentId, ws).principal;
          };
          dreams = createDreams({
            engine: selectedEngine instanceof EngineClient ? { jobs: {
              list: () => eng.jobs.list(),
              run: (job, agentId, options) => {
                const name = job as import("@cyb3rb1ade/plur1bus-memory/types/engine.js").JobName;
                if (!lifecycle.usable(agentId)) return eng.jobs.run(name, agentId, options);
                return selectedEngine.runJob(name, agentId, options);
              },
            } } : eng, layout: l, clock: o.dreams?.clock ?? discClock, logger, agents: executionRegistry, securePath: platform.securePath,
            // Agent-private public cards plus A1's persistent recall counters when
            // available. Missing A1 keeps promotion closed, never maintenance. A
            // truncated corpus fails closed after the independent jobs ran.
            // Stats and promotion read the engine's flags per run (RE-D167), never once at Core start.
            candidateMemory: a1CandidateMemory(eng, dreamMemory, agentId => ({ principal: dreamPrincipal(agentId), context: dreamContext }), async agentId => {
              const ws = executionRegistry.workspaceOf(agentId);
              if (!ws) return [];
              return readCandidateMemory(query => dreamMemory.list(query, dreamPrincipal(agentId), dreamContext));
            }),
            scheduler: { nativeJobDues: selectedEngine instanceof EngineClient,
              ...(selectedEngine instanceof EngineClient ? { diaryPath: (id: string) => {
                const owner = people.agentOwner(id);
                return owner ? path.join(l.state, "dream-diaries", id,
                  createHash("sha256").update(deriveUserPrincipal(owner)).digest("hex"), "DREAMS.md") : null;
              } } : {}), ...(turnComposition?.learn ? { learn: turnComposition.learn } : {}), ...(o.dreams?.defaultTimezone ? { defaultTimezone: o.dreams.defaultTimezone } : {}), onEvent: event => { if (event.name === 'run.finished') void delivery?.notify('dreams', event.phase ?? 'unknown', event.agentId, String(event.outcome)).catch(err => log.warn("delivery notify failed", { err })); } },
          });
          if (turnComposition?.learn) { const scheduler = dreams.scheduler; turnComposition.learn.setAdmission(work => scheduler.runJob(work)); }
        } catch (err) { dreams = null; dreamsError = String((err as Error)?.message ?? err).slice(0, 300); logger.error("dreaming scheduler unavailable", { err }); }
      };
      // Complete local constructors and lazy read-pool initialization while the authenticated maintenance generation
      // is held. memory.list by time opens the same agent read pool without loading models or calling an embedder.
      // These legitimate bootstrap writes belong to the final rollback proof, before public admission opens.
      prepareImportBootstrap = async signal => {
        const check = () => { shutdown.signal.throwIfAborted(); signal.throwIfAborted(); };
        check();
        prepareDreams();
        check();
        dreams?.scheduler.syncAgents();
        check();
        for (const agentId of executionRegistry.list()) {
          check();
          const ws = executionRegistry.workspaceOf(agentId);
          if (!ws) throw new Error("Import agent workspace is unavailable");
          await eng.memory.list({ since: 0, limit: 1 }, callerToPrincipal(cliCaller(), agentId, ws).principal, AGENT_CONTEXT_CLI);
          check();
        }
        importTargetPrepared = true;
      };
      const startImportBackground = async () => {
      const logger = backgroundLogger;
      if (shutdown.signal.aborted) throw new Error("Core is stopping");
      armKnowledgeUpdate(systemJobs, {
        now: clock,
        setTimer: (fn, ms) => {
          const timer = setTimeout(() => { void fn(); }, ms);
          timer.unref();
          return { cancel: () => clearTimeout(timer) };
        },
      }, shutdown.signal, log);
      if (o.discovery?.scheduler !== false) backgroundScan.start();
      prepareDreams();
      if (o.dreams?.scheduler ?? o.testInternals === undefined) void dreams?.start().catch((err) => logger.error("dreaming scheduler failed to start", { err }));
      logger.info("core ready", { instanceId, address, supervised: o.lifeline !== undefined, ...(frontDoor ? { behindFrontDoor: true } : {}) });
      void initialDoctorCheck?.().catch(() => {});
      const runUserJobs = () => { if (userJobs && !shutdown.signal.aborted) void userJobs.tick().catch(() => log.warn("recurring scheduler failed")); };
      userJobsTimer = setInterval(runUserJobs, 30_000); userJobsTimer.unref(); runUserJobs();
      // Spec §6.3: the models load in the background, after `ready` (B8 measures the socket, not the models).
      recallWarmPending = true;
      warmup = startWarmup({
        engine: eng, logger, signal: shutdown.signal, onDone: () => refreshEngineStatus(),
        // H3-R23: a read-only pass per agent registered now (memory.list + rerank, never engine.recall); agents added
        // later are not warmed (their first recall pays the cold path). Not agent activity, emits no events.
        // After restoration no target initialization is allowed: opening the writable read pool can append a Lance
        // bootstrap transaction. Model loading remains enabled; normal startup and prepared imports warm the full path.
        ...(!importHold.held || importTargetPrepared ? { recallPath: {
          agents: () => executionRegistry.list(),
          principal: (agentId: string) => {
            const ws = registry.workspaceOf(agentId);
            return ws ? callerToPrincipal(cliCaller(), agentId, ws).principal : null;
          },
        } } : {}),
        // The memory ops' RPC validators compile here, not in the first client call's end-to-end budget (spec §6.4).
        onRecallDone: () => {
          try { precompileMethods(["memory.recall", "memory.capture"]); } catch (err) { logger?.debug("rpc validator warm-up failed", { err }); }
          recallWarmPending = false; refreshEngineStatus();
        },
      });
      try { await switchboard?.start(); } catch (e) { logger.error("channels did not start", { err: e }); } // a channel problem never stops the core
      // B2 (I2): the journal replays in the background once the socket accepts connections, so the CLI's captures go
      // live instead of journaling while it is read; drainJournal re-runs the pass for any line that still arrived
      // during one. A stop aborts it between lines (shutdown.signal).
      const runReplay = () => startJournalReplay({
        dir: l.journal, agents: executionRegistry, engine: eng, logger, clock, signal: shutdown.signal,
        parallelAgents: selectedEngine instanceof EngineClient,
        // ADR-012 §7: with the Rust engine a direct call acts as the person its connection proves (rpc/methods.ts, `identity`).
        // A line has no connection. Only this OS user can have written it (journal.ts) and only this OS user can read
        // run/core.token, so it is the person of a local connection, unless the line itself names another OS user.
        ...(selectedEngine instanceof EngineClient ? { personOf: async (caller) => {
          if (caller.userId !== cliCaller().userId) return null;
          const who = await resolvePrincipal({ requestId: "journal", connectionId: "journal", signal: shutdown.signal }, "memory.capture", {});
          return who?.kind === "person" ? who.userId : null;
        } } : {}),
        // The cached engine status predates the replay (its journal count included the lines just replayed).
        onDone: (r) => { journalBacklog = r.kept; refreshEngineStatus(); },
      });
      if (selectedEngine instanceof EngineClient) {
        retryJournalAfterEngineRecovery = () => {
          void (replay?.done ?? Promise.resolve()).then(() => {
            if (!shutdown.signal.aborted && !journalNeedsEngineRecovery) replay = runReplay();
          });
        };
      }
      replay = runReplay();
      };
      if (!importHold.defer(startImportBackground)) await startImportBackground();
      refreshEngineStatus(); // the probes now run: `warming` starts the WARMING_REFRESH_MS poll
      if (graceExpiredWhileStarting && state.state === "orphaned") graceExpired();
    } catch (e) {
      // Cleanup never replaces the original start error.
      const log = logger;
      log.error("core start failed", { err: e });
      shutdown.abort(new Error("core start failed"));
      await step(log, "import runtime close", async () => { await importRuntime?.close(); importRuntime = null; });
      await step(log, "import source secrets close", async () => { await importComposition?.close(); importComposition = null; });
      statusClosed = true; warmup?.abort(); if (warmingTimer) { clearTimeout(warmingTimer); warmingTimer = null; }
      orphans?.dispose();
      await step(log, "config watch", async () => { stopConfigDisclosure?.(); await source?.close(); });
      await step(log, "channels stop", async () => { await switchboard?.stop(); }); switchboard = null;
      if (userJobsTimer) { clearInterval(userJobsTimer); userJobsTimer = null; }
      await step(log, "sessions close", async () => { await turnComposition?.close(); turnComposition = null; }); sessions = null;
      await step(log, "extension spawn secrets close", async () => {
        await extensionSpawnSecrets?.close(); extensionSpawnSecrets = null;
      });
      await userJobs?.drain(); userJobs?.close(); userJobs = null; delivery?.close(); delivery = null; handoff?.close(); handoff = null;
      await step(log, "permissions close", async () => { permissionNotifier?.close(); await permissions?.close(); }); permissions = null; permissionNotifier = null;
      await step(log, "budget close", () => { budget?.close(); budget = null; });
      await step(log, "tools close", async () => { await toolsService?.close(); });
      await step(log, "engine close", async () => { await engine?.close({ budgetMs: 5_000 }); }); engine = null;
      await step(log, "metrics close", async () => { await metricsHttp?.close(); }); metricsHttp = null;
      await step(log, "admin stores close", () => { inbox?.close(); inbox = null; modelLicences?.close(); modelLicences = null; adminPeople?.close(); adminPeople = null; hostClients?.close(); hostClients = null; agentLifecycle?.close(); agentLifecycle = null; memorySensitivity?.close(); memorySensitivity = null; });
      await step(log, "identity close", () => { identity?.close(); identity = null; });
      await step(log, "server close", async () => { await server?.close({ graceMs: 1000 }); }); server = null;
      await step(log, "lock release", () => { lock?.release(); }); lock = null;
      await step(log, "run files", () => removeRunFiles());
      state = { state: "stopped", since: clock(), reason: "start-failed" };
      await step(log, "discovery logger close", () => { closeLogRedaction(); discoveryWriter?.close(); discoveryWriter = null; });
      if (!o.logger) await step(null, "logger close", () => log.close());
      throw e;
    }
  }

  /** `core.adopt` (S3, S4): the nonce must equal the current run/supervisor.token, compared in constant time. */
  function adopt(nonce: string, connectionId: string): CoreStatusResult {
    if (state.state === "stopping" || state.state === "stopped") throw new RpcError("E_NOT_AVAILABLE", "core is stopping", { reason: "stopping" });
    const check = checkAdoptionNonce(l.supervisorToken, nonce);
    if (!check.ok) {
      logger?.warn("adoption refused", { connectionId, tokenFile: check.tokenFile });
      throw new RpcError("E_UNAUTHORIZED", "adoption refused", { reason: "adopt-nonce" });
    }
    // P4-10: behind the front door the nonce and the caller's rights are checked here, but the lifeline is the front door's.
    if (!frontDoor) orphans?.watchConnection(connectionId);
    logger?.info("adopted", { connectionId, state: state.state });
    // B7: the adopting supervisor may run another configuration than the one this core follows.
    void source?.resubscribe();
    return status();
  }

  function removeRunFiles(): void {
    if (!wroteRunFiles) return; // a refused core never touches the running core's token and pid
    rmSync(path.join(l.run, "engine-models.json"), { force: true }); rmSync(pidPath, { force: true });
    if (!frontDoor) { rmSync(l.coreToken, { force: true }); rmSync(path.join(l.run, "api-delegation.token"), { force: true }); } // the front door's (P4-10)
    wroteRunFiles = false;
  }

  /** Runs one shutdown step: a failure is logged and collected, never propagated. */
  async function step(log: HarnessLogger | null, name: string, fn: () => unknown, errors?: unknown[]): Promise<void> {
    try { await fn(); } catch (err) { errors?.push(err); try { log?.error(`stop step failed: ${name}`, { err }); } catch { /* logger gone */ } }
  }

  function stop(so: { budgetMs?: number } = {}): Promise<void> { // not async: every call returns the one settled promise
    if (stopping) return stopping;
    stopping = (async () => {
      const t0 = performance.now(); const budgetMs = so.budgetMs ?? 30_000;
      const remaining = () => Math.max(0, budgetMs - (performance.now() - t0));
      // G17: from here on isStopping() refuses new memory ops; the engine drains its side, then the server waits (in
      // what is left of the budget) for those replies to be written before it ends the sockets.
      setState({ state: "stopping", since: clock() });
      statusClosed = true;
      scanScheduler?.stop();
      // Dreams stop before the engine closes under them; a run the engine cannot interrupt gets a bounded wait.
      await step(logger, "dreams", async () => {
        const d = dreams; dreams = null;
        if (!d) return;
        let timer: NodeJS.Timeout | null = null;
        await Promise.race([d.stop(), new Promise<void>((res) => { timer = setTimeout(res, Math.min(5_000, budgetMs / 4)); })]);
        if (timer) clearTimeout(timer);
      });
      warmup?.abort(); // first: the warm-up's wait ends before the engine closes under it
      if (warmingTimer) { clearTimeout(warmingTimer); warmingTimer = null; }
      shutdown.abort(new Error("core stopping"));
      await step(logger, "import runtime close", async () => { await importRuntime?.close(); importRuntime = null; });
      await step(logger, "import source secrets close", async () => { await importComposition?.close(); importComposition = null; });
      await step(logger, "extension spawn secrets close", async () => {
        await extensionSpawnSecrets?.close(); extensionSpawnSecrets = null;
      });
      orphans?.dispose(); // closing connections from here on is the stop itself, not a lost lifeline
      const errors: unknown[] = [];
      await step(logger, "config watch", async () => { stopConfigDisclosure?.(); await source?.close(); }, errors);
      // H3B-R2: the abort acts between lines; the capture in flight gets a bounded wait before the engine closes. A
      // replay still running then leaves its `.replaying-<pid>` file for the next start, and logs nothing more.
      await step(logger, "journal replay", async () => {
        if (!replay) return;
        let timer: NodeJS.Timeout | null = null;
        const waited = await Promise.race([
          replay.done.then(() => true),
          new Promise<boolean>((res) => { timer = setTimeout(() => res(false), Math.min(REPLAY_STOP_WAIT_MS, budgetMs / 2)); }),
        ]);
        if (timer) clearTimeout(timer);
        if (!waited) logger?.warn("journal replay still running at stop; its file stays for the next start", { replayed: replay.status().replayed });
        replay.abandon(); // after a finished replay only detaches its logger
      }, errors);
      // M1b-2c: the shutdown abort above ends running turns (failed, `aborted`); they finish their writes before the engine closes.
      await step(logger, "channels stop", async () => { await switchboard?.stop(); switchboard = null; }, errors); // adapters first: no inbound message may reach a closing session store
      if (userJobsTimer) { clearInterval(userJobsTimer); userJobsTimer = null; }
      await step(logger, "sessions close", async () => { await turnComposition?.close(); turnComposition = null; sessions = null; }, errors);
      await step(logger, "Secret-Store close", async () => { await coreSecretStore?.close(); }, errors);
      // A re-embedding run in flight ends at its next batch boundary (aborted, resumable) before the engine closes under it.
      await step(logger, "re-embedding run", async () => { await reembed?.stop(Math.min(REPLAY_STOP_WAIT_MS, budgetMs / 2)); }, errors);
      await step(logger, "tools close", async () => { await toolsService?.close(); }, errors);
      await step(logger, "engine close", async () => { await engine?.close({ budgetMs: remaining() }); }, errors);
      await step(logger, "admin stores close", () => { inbox?.close(); inbox = null; modelLicences?.close(); modelLicences = null; adminPeople?.close(); adminPeople = null; hostClients?.close(); hostClients = null; agentLifecycle?.close(); agentLifecycle = null; memorySensitivity?.close(); memorySensitivity = null; }, errors);
      await userJobs?.drain(); userJobs?.close(); userJobs = null; delivery?.close(); delivery = null; handoff?.close(); handoff = null;
      await step(logger, "identity close", () => { identity?.close(); identity = null; }, errors);
      await step(logger, "budget close", () => { budget?.close(); budget = null; }, errors);
      await step(logger, "rpc drain", async () => {
        if (!server) return;
        const r = await server.drain({ methods: DRAINED_METHODS, budgetMs: remaining() });
        if (!r.drained) logger?.warn("memory ops still pending at close", { pending: r.pending });
      }, errors);
      // After the drain: a decision in flight is answered before the database closes; calls still waiting end as not approved.
      await step(logger, "permissions close", async () => { permissionNotifier?.close(); await permissions?.close(); }, errors);
      await step(logger, "metrics close", async () => { await metricsHttp?.close(); metricsHttp = null; }, errors);
      await step(logger, "server close", async () => { await server?.close({ graceMs: 1000 }); }, errors);
      await step(logger, "lock release", () => { lock?.release(); lock = null; }, errors);
      await step(logger, "run files", () => removeRunFiles(), errors);
      setState({ state: "stopped", since: clock(), ...(errors.length ? { reason: "stop-step-failed" } : {}) });
      await step(logger, "log", () => logger?.info("core stopped", { instanceId, failedSteps: errors.length, ...(errors.length ? { firstError: errors[0] } : {}) }));
      await step(logger, "discovery logger close", () => { closeLogRedaction(); discoveryWriter?.close(); discoveryWriter = null; });
      if (!o.logger) await step(null, "logger close", () => logger?.close());
    })();
    return stopping;
  }

  const approvalService = async (): Promise<ApprovalService> => {
    if (!permissions) throw new RpcError("E_NOT_AVAILABLE", "the core is not running", { reason: "stopping" });
    return (await permissions.open()).service;
  };
  return { start, stop, status, address, token, layout: l, currentConfig: () => source?.current() ?? null, metrics, approvalService, collaboration: () => turnComposition?.collab ?? null, memorySensitivity: () => memorySensitivity };
}
