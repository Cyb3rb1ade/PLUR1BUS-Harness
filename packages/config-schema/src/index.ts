export { MIN_CONTEXT_AGENT_ROLE } from "./apple-fm.ts";
import type { BehaviourSet } from "./behaviour.ts";
import { appleFmConfigErrors } from "./apple-fm.ts";
export { supportsConfigDisclosurePolicy } from "./disclosure-policy.ts";
export type { BehaviourSet, BehaviourLayer } from "./behaviour.ts";
import { privacyAcknowledgmentError, type PrivacyAcknowledgment } from "./privacy.ts";
export { privacyAcknowledgmentError } from "./privacy.ts";
export type { PrivacyAcknowledgment, PrivacyChoice } from "./privacy.ts";
import Ajv2020, { type ValidateFunction } from "ajv/dist/2020.js";
import addFormats from "ajv-formats";
import schemaJson from "../schema/config.schema.json" with { type: "json" };
import { configurationWarnings, type ConfigWarning } from "./sensitive.ts";
export { sensitiveOf, urlCredentialsOf, configurationWarnings, redactConfig } from "./sensitive.ts";
export { configTextSecretEntries } from "./sensitive.ts";
export { maskUrlCredentials } from "./url-credentials.ts";
export { secretReferenceOf } from "./sensitive.ts";
export { looksLikePastedKey } from "./secret-reference.ts";
export type { ConfigSchemaNode, ConfigSecretEntry, ConfigWarning, ConfigRedactionOptions } from "./sensitive.ts";

export const CONFIG_SCHEMA = schemaJson as Record<string, any>;
export const SCHEMA_VERSION = 1 as const;
/** Fixed MM-3a local support catalog, shared with Rust config ownership through the schema. */
export const MEDIA_MODEL_CATALOG = schemaJson["x-media-models"];

export interface MediaEmbeddingConfig {
  enabled: boolean; provider: string; privacyAck?: PrivacyAcknowledgment; model: string; dimensions: number;
  modalities: ("image" | "video" | "audio")[];
  image: { softTokens: number };
  video: { segmentSec: number; maxFrames: number; sceneDetect: boolean; softTokens: number };
  audio: { segmentSec: number; maxSeconds: number };
  dtypes: Record<"linux-x64" | "linux-arm64" | "darwin-arm64" | "win32-x64" | "win32-arm64", {
    text: "q8"; vision: "q8"; audio: "q8";
  }>;
  caption: { source: "prompt-then-user-then-auto" | "user-only" | "off"; provider?: string; privacyAck?: PrivacyAcknowledgment; maxChars: number; perSegment: boolean };
  backfill: "auto" | "manual";
}
type DeepPartial<T> = { [K in keyof T]?: T[K] extends object ? DeepPartial<T[K]> : T[K] };

export interface ModelRoutingPolicy { mode: 'fixed' | 'auto'; tiers: string[]; perTurn: boolean }
/** Sparse live per-agent override; an omitted mode uses prefer. */
export interface ToolUsePolicy { mode?: 'auto' | 'prefer' | 'require-first' }

/** Live activation of an installed MCP extension; an empty agent list exposes no tools. */
export interface McpServerConfig {
  enabled: boolean;
  agents: "all" | string[];
}

/** D124 classes govern work rounds and deadlines independently of the bounded return summary. */
export type CollaborationTaskClass = 'consult' | 'research' | 'review' | 'code-small' | 'code-large';
export interface CollaborationLimitsConfig {
  readHelpers: { perTurn: number; depth: number };
  writers: { perProject: number };
  consults: { perPairPerTurn: number };
  workTokens: number;
  taskClasses: Record<CollaborationTaskClass, { rounds: number; wallTimeMs: number; stallTimeMs: number }>;
}
export interface CollaborationTeamsConfig {
  approval: { auto: boolean };
  closedPaths: string[];
  deployBranches: string[];
  enabled: boolean;
  capacity: { coresPerWriter: number; memoryPerWriter: number; maxWriters?: number };
  disk: { minFreeBytes: number };
}

export interface LearnTargetConfig { enabled?: boolean; owner?: string; agentId?: string; focus?: string }
export interface LearnSettings { checkpointDays?: number; windowDays?: number; maxSessions?: number; maxTokens?: number;
  agents?: Record<string, LearnTargetConfig>; projects?: Record<string, LearnTargetConfig>; installation?: LearnTargetConfig }
export interface HarnessConfig {
  dreams?: { learn?: LearnSettings };
  appleFm: { enabled: boolean };
  a2aClient?: { enabled: boolean; timeoutMs: number; maxCardBytes: number; maxRequestBytes: number; maxReplyBytes: number; maxPeers: number; peerCalls: number; turnCalls: number; peerTokens: number; turnTokens: number };
  import?: { ssh?: { connections?: Record<string, {
    host: string; port: number; user: string; roots: string[]; allowPrivate: boolean;
    hostKey?: { sha256: string; algorithm?: string };
  }> } };
  collaboration: { fanoutEnabled: boolean; limits: CollaborationLimitsConfig; teams: CollaborationTeamsConfig };
  remote?: {publish:"local"|"tailnet"|"network";tls:"self-signed"|"company-ca";publicOrigin?:string;bind:{address?:string;port?:number;allowPublicInterface?:boolean};allowSubnets:string[];noticeAck?:{by:string;at:number;version:1}};
  approvals?: { maxGrantDays: number; requireOsConfirmation: boolean };
  breakglass?: { reasonMinChars: number; reasonMaxChars: number; maxWindowMinutes: number };
  activity?: { maxEntries: number };
  inbox: { retention: { days: number; maxEntries: number } };
  containers?: { runtime: "auto" | "apple" | "docker"; image?: string; stateVolume: string; bindAddress: string; apiPort?: number; healthTimeoutMs: number };
  sidecars?: Record<string, { mode: "bundled" | "remote" | "off"; url?: string; caBundle?: string; fingerprint?: string; timeoutMs: number }>;
  $schema?: string;
  schemaVersion: 1;
  session: { rewind: { autoProjects: string[]; fileProjects: string[]; checkpointRetentionTurns: number }; compaction: { softRatio: number; hardRatio: number; summaryMaxTokens: number; maxMessageTokens: number; summarizer: "llm" | "digest"; prune: { enabled: boolean; keepLastTurns: number; decider: "laya" | "heuristic" | "off"; maxMs: number; batchSize: number } } };
  tools: { sandbox: { required: boolean; maxTasks: number }; hostctl: { enabled: boolean; shell: { allowed: boolean; default: "bash" | "zsh" | "pwsh" }; exec: { timeoutMs: number }; output: { maxBytes: number }; env: { allow: string[] }; denyPatterns: string[]; search: { maxResults: number } } };
  core: { webHandoffBaseUrl: string; logLevel: "debug" | "info" | "warn" | "error"; recall: { softBudgetMs: number; hardBudgetMs: number; capChars: number }; capture: { waitMs: number }; shutdownBudgetMs: number };
  supervisor: { graceMs: number; healthIntervalMs: number; maxCores: number };
  logs: { maxBytes: number; keep: number };
  metrics: { enabled: boolean; port: number };
  agents: Record<string, { coding?: boolean; skills?: { blocked?: string[]; pinned?: string[]; applyAt?: "next-turn" | "next-session" }; createdAt?: string; behaviour?: BehaviourSet; displayName?: string; persona?: string; model?: string; modelPolicy?: ModelRoutingPolicy; toolUse?: ToolUsePolicy; channels?: string[]; voice?: VoiceV3Override; memory?: { mediaEmbedding?: DeepPartial<MediaEmbeddingConfig> }; privacy?: { localOnly?: boolean }; engine?: { kind: "external"; connector: "claude-code" | "codex" | "goose" | "agy"; maxTurns?: number; timeoutMs?: number }; memoryExposure?: { collab?: { recall?: { workspace?: boolean; user?: boolean; agentPrivate?: boolean }; capture?: boolean }; mcp?: { recall?: { workspace?: boolean; user?: boolean; agentPrivate?: boolean }; capture?: boolean }; a2a?: { recall?: { workspace?: boolean; user?: boolean; agentPrivate?: boolean }; capture?: boolean } }; mcpServer?: { exposed?: boolean; allowedGroups?: readonly string[] } }>;
  memory: { embedding?: { privacyAck?: PrivacyAcknowledgment }; reranker?: { privacyAck?: PrivacyAcknowledgment }; mediaEmbedding: MediaEmbeddingConfig };
  /** Installation-wide privacy switches (privacy.localOnly: no model call leaves the machine). */
  privacy: { localOnly: boolean; localEndpoints: string[] };
  embedding: { useClass: "general" | "research" | "commercial"; acceptedNcLicence: boolean; acceptedNcLicenceAt?: string };
  engine: Record<string, unknown> & { baseDbPathOverride?: string; implementation?: "node" | "rust" };
  mcp: { servers: Record<string, McpServerConfig> };
  mcpServer?: { enabled?: boolean };
  providers: Record<string, unknown>;
  auth?: { requireSecondFactor?:"remote"|"always"|"never"; openai: { clientRegistration: "dynamic_on_authorize"; storeBackend: "auto" | "keyring"; loopbackTimeoutMs: number; httpTimeoutMs: number; refreshSkewSeconds: number; liveHandleTtlSeconds: number; voiceDailySeconds: number; voiceCapacity: number; federated: { command?: string; file?: string; args: string[]; environment: Record<string, string> } } };
  oauth: Record<string, unknown>;
  decision: Record<string, unknown>;
  modelRoles: Record<string, string>;
  modelProfiles: Record<string, ModelProfile>;
  models: { scan: { enabled: boolean; intervalHours: number } };
  secrets: { fileFallback: { enabled: boolean } };
  egress: { allowHosts: string[]; allowPorts: number[]; allowLoopback: boolean };
  channels: {
    discord: ChannelCommonConfig & { tokenSecret: string; applicationId?: string; intents: string[] };
    slack: ChannelCommonConfig & { botTokenSecret: string; appTokenSecret: string; teamId?: string };
    buzz: { enabled: boolean; relays: string[]; privateKeySecret: string; senderAllowlist: string[]; locale: "de" | "en" };
    matrix: ChannelCommonConfig & { homeserverUrl?: string; userId?: string; accessTokenSecret: string; deviceId?: string; autoJoin: "allowlist" | "never"; e2ee?: { mode: "off" | "memory"; unverifiedDevices: "reject" | "allow" } };
    signal: ChannelCommonConfig & { account?: string; endpoint: { socketPath?: string; host?: string; port?: number }; allowRemoteEndpoint: boolean };
    email: {
      enabled: boolean; address?: string; displayName?: string; dmAllowlist: string[]; maxAttachmentBytes: number; requireAuthPass: boolean; locale: "en" | "de";
      imap: MailServerConfig & { folder: string; idle: boolean; pollIntervalSec: number };
      smtp: MailServerConfig;
    };
    telegram: {
      enabled: boolean;
      tokenSecret: string;
      allowlist: (string | number)[];
      userAllowlist?: (string | number)[];
      mode: "polling" | "webhook";
      webhook?: { url: string; secret: string; maxBodyBytes?: number };
      botId?: number;
      botUsername?: string;
      groupPolicy: "addressed" | "all";
      maxMediaBytes: number;
      pollTimeoutSec: number;
      maxSendRetries: number;
    };
  };
  modules: Record<string, Record<string, unknown> & { enabled: boolean }>;
  voice: VoiceConfig;
  media?: { video?: { maxBytes?: number; embedMetadata?: boolean; adapters?: Record<string, { model: string; textToVideo?: boolean; imageToVideo?: boolean; videoToVideo?: boolean; durationSeconds?: [number,number]; resolutions?: string[]; aspects?: string[]; fps?: number[]; audio?: boolean; inputSchema?: Record<string,unknown> }> } };
}

export type VoiceFeatureMode = "on" | "deferred" | "off";
export interface VoiceFeatureConfig { mode?: VoiceFeatureMode; maxMs?: number }
export type VoiceV3FeatureName = "autoRecall" | "promptEnrichment" | "reranker" | "decisionService" | "postTurnRefine" | "memoryWrite" | "compaction" | "toolSchemas";
export interface VoiceV3FeatureSetting { mode: "on" | "deferred" | "off" | "reduced"; maxMs?: number }
export interface VoiceV3Realtime { enabled: boolean; endpointingMs: number; speculative: boolean; ackSound: boolean; features: Record<VoiceV3FeatureName, VoiceV3FeatureSetting> }
export interface VoiceV3Override extends Partial<Omit<VoiceV3Realtime, "features">> { language?: "de" | "en"; profile?: "fast" | "quality"; features?: Partial<Record<VoiceV3FeatureName, VoiceV3FeatureSetting>> }
export const VOICE_V3_FEATURES = ["autoRecall", "promptEnrichment", "reranker", "decisionService", "postTurnRefine", "memoryWrite", "compaction", "toolSchemas"] as const;
/** Matches the V2 feature runner's 50 ms fallback. Disabled switches consume no budget. */
export function voiceBudgetFailure(features: Record<VoiceV3FeatureName, VoiceV3FeatureSetting>, budgetMs: number): { feature: VoiceV3FeatureName; totalMs: number } | null {
  let totalMs = 0;
  for (const feature of VOICE_V3_FEATURES) {
    const setting = features[feature];
    if (setting.mode !== "off") totalMs += setting.maxMs ?? 50;
    if (totalMs > budgetMs) return { feature, totalMs };
  }
  return null;
}
export interface VoiceConfig {
  v3: { language: "de" | "en"; profile: "fast" | "quality"; selectedProfiles: Record<"de" | "en", "fast" | "quality">; profiles: Record<"de" | "en", Record<"fast" | "quality", string>>; budgetMs: number; realtime: VoiceV3Realtime };
  providers: {
    elevenlabs: { enabled: boolean; apiKeyRef?: string; region: "default" | "us" | "eu" | "in"; baseUrl?: string; defaultVoice?: string; defaultModel?: string; defaultSttModel?: string; zeroRetention: boolean };
    xai: { enabled: boolean; apiKeyRef?: string; baseUrl?: string; defaultVoice?: string; defaultModel?: string };
    gemini: { enabled: boolean; apiKeyRef?: string; baseUrl?: string; defaultVoice?: string; defaultModel?: string };
    polly: { enabled: boolean; region?: string; credentials: { profile?: string }; defaultVoice?: string; defaultModel?: string };
  };
  local: {
    language?: string;
    profile: "fast" | "quality";
    perAgent: Record<string, { language?: string; profile?: "fast" | "quality" }>;
    catalogOverride?: Record<string, unknown>;
    modelsDir?: string;
    /** `<model id>@<licence id>` -> ISO date-time of the owner's confirmation (per model and licence, never global). */
    acceptedLicences: Record<string, string>;
  };
  localRealtime: {
    enabled: boolean;
    endpointingMs: number;
    speculativeTurnStart: boolean;
    ackSound: boolean;
    sentenceChunking: { maxWords: number };
    features: Record<"autoRecall" | "reranker" | "recallMultiIdentity" | "promptEnrichment" | "decisionService" | "postTurnRefine" | "memoryWrite" | "compaction", VoiceFeatureConfig>;
    toolSchemas: "reduced" | "full";
    auditDetail: "minimal" | "full";
    perAgent: Record<string, VoiceLocalRealtimeOverride>;
  };
}

/** `voice.localRealtime.perAgent.<id>`: the same keys as `voice.localRealtime`, all optional. */
export interface VoiceLocalRealtimeOverride {
  enabled?: boolean;
  endpointingMs?: number;
  speculativeTurnStart?: boolean;
  ackSound?: boolean;
  sentenceChunking?: { maxWords?: number };
  features?: Partial<Record<"autoRecall" | "reranker" | "recallMultiIdentity" | "promptEnrichment" | "decisionService" | "postTurnRefine" | "memoryWrite" | "compaction", VoiceFeatureConfig>>;
  toolSchemas?: "reduced" | "full";
  auditDetail?: "minimal" | "full";
}

/** Keys every chat channel shares (`channels.<id>.*`); secrets are referenced by name, never held here. */
export interface ChannelCommonConfig {
  enabled: boolean;
  allowlist: string[];
  dmAllowlist: string[];
  userAllowlist?: string[];
  replyPolicy: "mention" | "always" | "allowlist";
  maxMediaBytes: number;
  locale: "en" | "de";
}

export interface MailServerConfig { host?: string; port: number; security: "tls" | "starttls"; user?: string; passwordSecret: string }

export interface ModelProfile {
  displayName?: string;
  strategy: "fallback" | "moa";
  /** Priority order is list order; `weight` (default 1) is the relative share for moa. */
  candidates: { model: string; weight: number }[];
  aggregator?: string;
  params: { temperature?: number; topP?: number; maxTokens?: number };
  cache: { hint: "auto" | "none" | "prefer"; ttlSeconds?: number };
}

export type RestartClass = "live" | "core" | `module:${string}`;

const ajv = new ((Ajv2020 as any).default ?? Ajv2020)({ strict: true, allErrors: true, useDefaults: true, strictSchema: false });
((addFormats as any).default ?? addFormats)(ajv);
ajv.addKeyword("x-restart"); ajv.addKeyword("x-reserved"); ajv.addKeyword("x-tier");
ajv.addKeyword("x-media-models");
ajv.addKeyword({ keyword: "x-sensitive", schemaType: "boolean" });
ajv.addKeyword({ keyword: "x-url-credentials", schemaType: "boolean" });
ajv.addKeyword({ keyword: "x-value-schema", schemaType: "object" });
ajv.addKeyword({ keyword: "x-unknown-members", schemaType: "string", metaSchema: { enum: ["sensitive", "public"] } });
ajv.addKeyword({ keyword: "x-text-credentials", schemaType: "string", metaSchema: { const: "parts" } });
const validateFn: ValidateFunction = ajv.compile(CONFIG_SCHEMA);

/** Defaults are produced by validating an empty object with useDefaults — one source of truth. */
export function defaults(): HarnessConfig {
  const seed: Record<string, unknown> = { $schema: CONFIG_SCHEMA.$id, schemaVersion: 1 };
  const r = validate(seed);
  if (!r.ok) throw new Error(`schema defaults do not validate: ${r.errors.join("; ")}`);
  return r.config;
}

export const INLINE_CAPTURE_PATH = "/engine/captureChunkingJev/apiKey";

/** Report the forbidden member before any validator or diagnostic traverses its value. */
export function inlineCaptureCredentialPath(config: unknown): string | undefined {
  const options = (config as { engine?: { captureChunkingJev?: unknown } } | null)?.engine?.captureChunkingJev;
  if (options !== null && typeof options === "object" && Object.hasOwn(options, "apiKey")) {
    return INLINE_CAPTURE_PATH;
  }
}

/**
 * Inspect a successfully parsed JSON file before reusing its bytes. JSON.parse
 * keeps only the last occurrence of a key. Track just the two object parents,
 * including repeated or escaped names, without recursing into arbitrary values.
 */
export function inlineCaptureJsonPath(text: string): string | undefined {
  if (!text.includes('"apiKey"') && !text.includes("\\u")) return;
  const names = ["engine", "captureChunkingJev", "apiKey"];
  let depth = 0, matched = 0;
  for (let i = 0; i < text.length; i++) {
    const char = text[i];
    if (char === "{" || char === "[") { depth++; continue; }
    if (char === "}" || char === "]") {
      if (matched && depth === matched + 1) matched--;
      depth--;
      continue;
    }
    if (char !== '"') continue;
    const start = i;
    while (++i < text.length && text[i] !== '"') {
      if (text[i] === "\\") i++;
    }
    if (depth !== matched + 1) continue;
    const name = names[matched]!;
    if (i - start - 1 > 6 * name.length) continue;
    let next = i + 1;
    while (next < text.length && /\s/.test(text[next]!)) next++;
    if (text[next] !== ":" || JSON.parse(text.slice(start, i + 1)) !== name) continue;
    if (matched === names.length - 1) return INLINE_CAPTURE_PATH;
    while (++next < text.length && /\s/.test(text[next]!)) { /* skip JSON whitespace */ }
    if (text[next] === "{") matched++;
  }
}

/** Inspect the replacement key and its parents without visiting the rejected value. */
export function inlineCaptureChangePath(key: string, value: unknown): string | undefined {
  if (key === "engine") return inlineCaptureCredentialPath({ engine: value });
  if (key === "engine.captureChunkingJev") return inlineCaptureCredentialPath({ engine: { captureChunkingJev: value } });
  if (key === "engine.captureChunkingJev.apiKey" || key.startsWith("engine.captureChunkingJev.apiKey.")) {
    return INLINE_CAPTURE_PATH;
  }
}

export function validate(value: unknown, options: { catalog?: unknown } = {}): { ok: true; config: HarnessConfig; warnings?: ConfigWarning[] } | { ok: false; errors: string[] } {
  const forbidden = inlineCaptureCredentialPath(value);
  if (forbidden) return { ok: false, errors: [forbidden] };
  const copy = structuredClone(value);
  const appleErrors = appleFmConfigErrors(copy, options.catalog);
  if (appleErrors.length) return { ok: false, errors: appleErrors };
  if (validateFn(copy)) {
    const c = (copy as HarnessConfig).session.compaction;
    if (c.softRatio >= c.hardRatio) return { ok: false, errors: ["/session/compaction softRatio must be below hardRatio"] };
    const cfg = copy as HarnessConfig;
    // Cross-field rule shared with crates/plur1bus-config (validate): a soft budget above the hard one can never be reached.
    if (cfg.core.recall.softBudgetMs > cfg.core.recall.hardBudgetMs) return { ok: false, errors: ["/core/recall softBudgetMs must not exceed hardBudgetMs"] };
    if (cfg.breakglass && cfg.breakglass.reasonMinChars > cfg.breakglass.reasonMaxChars) return { ok: false, errors: ["/breakglass reasonMinChars must not exceed reasonMaxChars"] };
    const mediaLayers = [["/memory/mediaEmbedding", cfg.memory.mediaEmbedding], ...Object.entries(cfg.agents).map(([id, agent]) => {
      const override = agent.memory?.mediaEmbedding;
      return [`/agents/${id}/memory/mediaEmbedding`, { ...cfg.memory.mediaEmbedding, ...override, caption: { ...cfg.memory.mediaEmbedding.caption, ...override?.caption } }];
    })] as [string, MediaEmbeddingConfig][];
    for (const [path, media] of mediaLayers) {
      if (!media.enabled) continue;
      // Loading existing schema-valid media selections is tolerant. Catalog support is
      // checked on relevant writes; the runtime uses documented local defaults for legacy entries.
      for (const [suffix, provider, ack, local] of [
        ["", media.provider, media.privacyAck, ["local", "local-transformers", "egemma2", "off"].includes(media.provider)],
        ["/caption", media.caption.provider, media.caption.privacyAck, !media.caption.provider || ["local", "off"].includes(media.caption.provider) || media.caption.source === "off"],
      ] as const) {
        if (!provider) continue;
        const failure = privacyAcknowledgmentError({ function: suffix ? "caption" : "media", provider, local, ack });
        if (failure) return { ok: false, errors: [`${path}${suffix}/privacyAck ${failure.code}: ${failure.reason}`] };
      }
    }
    const base = cfg.voice.v3.realtime.features;
    const layers = [["/voice/v3/realtime", base], ...Object.entries(cfg.agents).map(([id, agent]) => [`/agents/${id}/voice`, Object.fromEntries(VOICE_V3_FEATURES.map(name => [name, { ...base[name], ...agent.voice?.features?.[name] }]))])] as [string, Record<VoiceV3FeatureName, VoiceV3FeatureSetting>][];
    for (const [path, features] of layers) {
      const failure = voiceBudgetFailure(features, cfg.voice.v3.budgetMs);
      if (failure) return { ok: false, errors: [`${path}/features/${failure.feature} exceeds voice.v3.budgetMs (${failure.totalMs} ms)`] };
      for (const name of VOICE_V3_FEATURES) if (name !== "toolSchemas" && features[name].mode === "reduced") return { ok: false, errors: [`${path}/features/${name} reduced is only supported for toolSchemas`] };
    }
    const warnings = configurationWarnings(cfg);
    return { ok: true, config: cfg, ...(warnings.length ? { warnings } : {}) };
  }
  // allErrors collects every violation: bound the list so a hostile or broken file cannot produce a megabyte message.
  const all = (validateFn.errors ?? []).map((e) => `${e.instancePath || "/"} ${e.message ?? ""}${e.params && "additionalProperty" in e.params ? ` (${(e.params as any).additionalProperty})` : ""}`.trim());
  const errors = all.slice(0, MAX_ERRORS);
  if (all.length > MAX_ERRORS) errors.push(`... and ${all.length - MAX_ERRORS} more`);
  return { ok: false, errors };
}
const MAX_ERRORS = 50;

/** Nearest ancestor declaring `x-restart` wins; `$key` in it is the key segment that matched that
 * node (`modules.fixture.greeting` → `module:fixture`, B13). */
export function restartClassOf(keyPath: string): RestartClass {
  let node: any = CONFIG_SCHEMA;
  let cls: RestartClass = "core"; // unknown → the conservative class
  if (node["x-restart"]) cls = node["x-restart"];
  for (const part of keyPath.split(".")) {
    const next = node?.properties?.[part] ?? (node?.additionalProperties && typeof node.additionalProperties === "object" ? node.additionalProperties : undefined);
    if (!next) break;
    node = next;
    if (node["x-restart"]) cls = String(node["x-restart"]).replace("$key", part) as RestartClass;
  }
  return cls;
}

function diff(a: unknown, b: unknown, path: string[], out: string[]): void {
  // Check if both are plain objects (non-null, non-array)
  const aIsObj = a && typeof a === "object" && !Array.isArray(a);
  const bIsObj = b && typeof b === "object" && !Array.isArray(b);

  if (aIsObj && bIsObj) {
    // Both are objects, recurse into all keys
    const allKeys = new Set([...Object.keys(a as Record<string, unknown>), ...Object.keys(b as Record<string, unknown>)]);
    for (const k of allKeys) {
      diff((a as Record<string, unknown>)[k], (b as Record<string, unknown>)[k], [...path, k], out);
    }
  } else {
    // At least one is not an object, compare values
    if (JSON.stringify(a) !== JSON.stringify(b)) {
      if (path.length > 0) {
        out.push(path.join("."));
      }
    }
  }
}

export function restartPlan(before: unknown, after: unknown): { changed: string[]; restart: { live: string[]; core: boolean; modules: string[] } } {
  const changed: string[] = [];
  diff(before, after, [], changed);
  changed.sort();

  const restart = { live: [] as string[], core: false, modules: [] as string[] };
  for (const key of changed) {
    const cls = restartClassOf(key);
    if (cls === "live") restart.live.push(key);
    else if (cls === "core") restart.core = true;
    else { const m = cls.slice("module:".length); if (!restart.modules.includes(m)) restart.modules.push(m); }
  }
  return { changed, restart };
}

export type Tier = "basic" | "advanced";

/** The `restartClassOf` walk, but resolving `x-tier` instead: nearest ancestor declaring `x-tier`
 * wins, root default `"advanced"` (the conservative class — more settings hidden, not fewer). */
export function tierOf(keyPath: string): Tier {
  let node: any = CONFIG_SCHEMA;
  let tier: Tier = "advanced";
  if (node["x-tier"]) tier = node["x-tier"];
  for (const part of keyPath.split(".")) {
    const next = node?.properties?.[part] ?? (node?.additionalProperties && typeof node.additionalProperties === "object" ? node.additionalProperties : undefined);
    if (!next) break;
    node = next;
    if (node["x-tier"]) tier = node["x-tier"];
  }
  return tier;
}

/** An annotated node (declares `x-tier`) is kept whole iff its tier equals `tier`; an unannotated
 * container is recursed through `properties` and kept iff at least one child is kept, with
 * `properties` reduced and `required` filtered to the kept keys. Returns `undefined` when the
 * whole node is dropped. */
function filterSchemaNode(node: any, tier: Tier): any {
  if (node && typeof node === "object" && "x-tier" in node) {
    return node["x-tier"] === tier ? node : undefined;
  }
  if (node && typeof node === "object" && node.properties) {
    const properties: Record<string, any> = {};
    for (const [k, v] of Object.entries<any>(node.properties)) {
      const kept = filterSchemaNode(v, tier);
      if (kept !== undefined) properties[k] = kept;
    }
    if (Object.keys(properties).length === 0) return undefined;
    const out: Record<string, any> = { ...node, properties };
    if (Array.isArray(node.required)) out.required = node.required.filter((k: string) => k in properties);
    else delete out.required;
    return out;
  }
  return undefined;
}

/** The root keeps `$schema`, `$id`, `title`, `type`, `additionalProperties` and its filtered
 * `properties`/`required` (see `filterSchemaNode`). */
export function filterSchemaByTier(schema: Record<string, any>, tier: Tier): Record<string, any> {
  const properties: Record<string, any> = {};
  for (const [k, v] of Object.entries<any>(schema.properties ?? {})) {
    const kept = filterSchemaNode(v, tier);
    if (kept !== undefined) properties[k] = kept;
  }
  const out: Record<string, any> = {};
  for (const k of ["$schema", "$id", "title", "type", "additionalProperties"]) {
    if (k in schema) out[k] = schema[k];
  }
  out.properties = properties;
  out.required = Array.isArray(schema.required) ? schema.required.filter((k: string) => k in properties) : [];
  return out;
}

/** Walks the config value tree with the same schema decisions as `filterSchemaNode`: an annotated
 * schema node keeps the value iff its tier matches `tier`; an unannotated container recurses;
 * a key the schema does not describe (or whose schema node is neither annotated nor a container)
 * is dropped. Returns `{ keep: false }` when nothing under this node survives. */
function filterConfigNode(schemaNode: any, value: unknown, tier: Tier): { keep: true; value: unknown } | { keep: false } {
  if (schemaNode && typeof schemaNode === "object" && "x-tier" in schemaNode) {
    return schemaNode["x-tier"] === tier ? { keep: true, value } : { keep: false };
  }
  if (schemaNode && typeof schemaNode === "object" && schemaNode.properties && value && typeof value === "object" && !Array.isArray(value)) {
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries<any>(schemaNode.properties)) {
      if (!(k in (value as Record<string, unknown>))) continue;
      const r = filterConfigNode(v, (value as Record<string, unknown>)[k], tier);
      if (r.keep) out[k] = r.value;
    }
    return Object.keys(out).length > 0 ? { keep: true, value: out } : { keep: false };
  }
  return { keep: false };
}

export function filterConfigByTier(config: unknown, tier: Tier): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  if (config && typeof config === "object") {
    for (const [k, v] of Object.entries<any>(CONFIG_SCHEMA.properties ?? {})) {
      if (!(k in (config as Record<string, unknown>))) continue;
      const r = filterConfigNode(v, (config as Record<string, unknown>)[k], tier);
      if (r.keep) out[k] = r.value;
    }
  }
  return out;
}

/** Migrations vN → vN+1 register here; version 1 has none. */
const MIGRATIONS: Record<number, (c: any) => any> = {};

/** RULING (C4): `modelProfiles` is additive with a default, so it needs no schemaVersion bump (the Rust
 * validator and every v1 reader keep working). Existing configs get an explicit empty map so the file on
 * disk shows the key; idempotent, and a config that already has the key is returned untouched. */
function addModelProfiles(c: any): boolean {
  if (c && typeof c === "object" && !Array.isArray(c) && !("modelProfiles" in c)) { c.modelProfiles = {}; return true; }
  return false;
}

export function migrate(value: unknown): { config: unknown; from: number; to: number; applied: boolean } {
  const from = Number((value as any)?.schemaVersion ?? 0);
  let config = structuredClone(value) as any; let v = from;
  while (MIGRATIONS[v]) { config = MIGRATIONS[v]!(config); v += 1; config.schemaVersion = v; }
  const additive = from === 1 && v === 1 && addModelProfiles(config);
  return { config, from, to: v, applied: v !== from || additive };
}
