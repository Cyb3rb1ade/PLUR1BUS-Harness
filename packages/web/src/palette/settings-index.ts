// The settings catalogue behind the palette's "Settings" group: a static subset of `packages/config-schema/schema/config.schema.json`
// (the schema of config.json, `config.get` / `config.set` in docs/rpc.md; docs/config.md for the tiers). Runtime consumers import only
// the browser-safe config-schema/policy entry point. test/palette-index.test.ts reads the schema and rejects catalogue drift.
//
// What is real: key, type, tier, sensitivity, URL-credential policy and help text, all copied from the schema. A key is listed when it is a leaf or carries an
// `x-tier` (objects such as `agents` or `modules` are edited as a whole). `help` is the node's own `description`, else its nearest
// ancestor's (so `metrics.port` carries the description of `metrics`). `$schema` and `schemaVersion` are not settings.
// Sensitivity and URL-credential flags inherit from their container; sensitive string-array items also protect the collection widget.
// What is NOT available: localised labels. The schema has no titles, so the label is derived from the last key segment
// (`softBudgetMs` -> "Soft budget ms") and help stays in the schema's English. A localised catalogue needs schema titles or an
// owner-approved UI catalogue (follow-up).
import type { ConfigSchemaNode } from "@plur1bus/config-schema/policy";

export type SettingSpec = { readonly key: string; readonly type: string; readonly tier: "basic" | "advanced"; readonly sensitive?: boolean; readonly urlCredentials?: boolean; readonly help?: string };

export const SETTINGS: readonly SettingSpec[] = [
  { key: "dreams", type: "object", tier: "advanced", help: "Harness-owned dreaming and learning configuration." },
  { key: "dreams.learn", type: "object", tier: "advanced", help: "Optional shadow learning; all memory changes require human review. Only the owner may change these settings." },
  { key: "dreams.learn.windowDays", type: "integer", tier: "advanced", help: "Completed-session lookback window in days, ending at UTC midnight." },
  { key: "dreams.learn.checkpointDays", type: "integer", tier: "advanced", help: "Maximum retention of unfinished learning extraction checkpoints in days." },
  { key: "dreams.learn.maxSessions", type: "integer", tier: "advanced", help: "Maximum authorized sessions included in one learning run." },
  { key: "dreams.learn.maxTokens", type: "integer", tier: "advanced", help: "Maximum input and output token budget per learning run; an integer count, not a credential." },
  { key: "dreams.learn.agents", type: "object", tier: "advanced", help: "Per-agent learning targets keyed by agent ID." },
  { key: "dreams.learn.projects", type: "object", tier: "advanced", help: "Per-project learning targets keyed by project ID." },
  { key: "dreams.learn.installation", type: "object", tier: "advanced", help: "Content-free installation tool-error aggregation target." },
  { key: "dreams.learn.installation.enabled", type: "boolean", tier: "advanced", help: "Opt in to scheduled learning for this target; disabled by default." },
  { key: "dreams.learn.installation.owner", type: "string", tier: "advanced", help: "Human identity ID whose current source and destination rights govern the run." },
  { key: "dreams.learn.installation.agentId", type: "string", tier: "advanced", help: "Configured agent route used for this project or installation target." },
  { key: "dreams.learn.installation.focus", type: "string", tier: "advanced", help: "Optional owner-written focus for isolated extraction; not an additional permission." },
  { key: "import.ssh", type: "object", tier: "advanced", help: "Owner-managed SSH source identity and endpoint configuration." },
  { key: "import.ssh.connections", type: "object", tier: "advanced", help: "Owner-managed named SSH source connections." },
  { key: "collaboration.fanoutEnabled", type: "boolean", tier: "advanced", help: "Enable collaboration fan-out only after owner review of the equal-token-budget evaluation." },
  { key: "collaboration.teams", type: "object", tier: "advanced", help: "D124 capacity facts; team scheduling remains disabled until its scheduler, reviews and merge queue land." },
  { key: "collaboration.teams.enabled", type: "boolean", tier: "advanced", help: "Enable coding teams when team scheduling, review and merge support is installed; off by default." },
  { key: "collaboration.teams.capacity.coresPerWriter", type: "integer", tier: "advanced", help: "Allowed CPU cores estimated per local writer." },
  { key: "collaboration.teams.capacity.memoryPerWriter", type: "integer", tier: "advanced", help: "Available memory in bytes estimated per local writer." },
  { key: "collaboration.teams.capacity.maxWriters", type: "integer", tier: "advanced", help: "Explicit soft-capacity override. Exceeding measured CPU or memory capacity emits a warning. The numeric bound preserves JSON safe integers, without an operational writer ceiling." },
  { key: "collaboration.teams.disk.minFreeBytes", type: "integer", tier: "advanced", help: "Hard floor before creating a worktree. Cannot be disabled; the provisioner-backed team scheduler enforces it." },
  { key: "collaboration.teams.approval", type: "object", tier: "advanced", help: "Default team approval policy; a project lead confirms the scope." },
  { key: "collaboration.teams.approval.auto", type: "boolean", tier: "advanced", help: "Permit automatic section merge only under an approved auto scope and lane gates." },
  { key: "collaboration.teams.closedPaths", type: "array", tier: "advanced", help: "Additional closed-lane path globs. Built-in protected path classes always apply." },
  { key: "collaboration.teams.deployBranches", type: "array", tier: "advanced", help: "Additional deploying target branches. Workflow-derived deployment rules always apply." },
  { key: "collaboration.limits", type: "object", tier: "advanced", help: "D124 collaboration limits. Project settings can only narrow these installation limits." },
  { key: "collaboration.limits.readHelpers.perTurn", type: "integer", tier: "advanced", help: "Read helper starts per calling turn." },
  { key: "collaboration.limits.readHelpers.depth", type: "integer", tier: "advanced", help: "Maximum read-only delegation depth." },
  { key: "collaboration.limits.writers.perProject", type: "integer", tier: "advanced", help: "Concurrent writers per project. Hardware capacity is a soft bound; there is no fixed writer ceiling. The numeric bound preserves JSON safe integers." },
  { key: "collaboration.limits.consults.perPairPerTurn", type: "integer", tier: "advanced", help: "Consult starts per agent pair per calling turn." },
  { key: "collaboration.limits.workTokens", type: "integer", tier: "advanced", help: "Standalone delegation work allocation when no smaller explicit allocation is supplied. Includes acceptance and return repair; independent of the 2000-token return cap." },
  { key: "collaboration.limits.taskClasses.consult.rounds", type: "integer", tier: "advanced", help: "Maximum model rounds for this delegation." },
  { key: "collaboration.limits.taskClasses.consult.wallTimeMs", type: "integer", tier: "advanced", help: "Maximum elapsed milliseconds for the delegation." },
  { key: "collaboration.limits.taskClasses.consult.stallTimeMs", type: "integer", tier: "advanced", help: "Maximum milliseconds without progress before cancelling the delegation." },
  { key: "collaboration.limits.taskClasses.research.rounds", type: "integer", tier: "advanced", help: "Maximum model rounds for this delegation." },
  { key: "collaboration.limits.taskClasses.research.wallTimeMs", type: "integer", tier: "advanced", help: "Maximum elapsed milliseconds for the delegation." },
  { key: "collaboration.limits.taskClasses.research.stallTimeMs", type: "integer", tier: "advanced", help: "Maximum milliseconds without progress before cancelling the delegation." },
  { key: "collaboration.limits.taskClasses.review.rounds", type: "integer", tier: "advanced", help: "Maximum model rounds for this delegation." },
  { key: "collaboration.limits.taskClasses.review.wallTimeMs", type: "integer", tier: "advanced", help: "Maximum elapsed milliseconds for the delegation." },
  { key: "collaboration.limits.taskClasses.review.stallTimeMs", type: "integer", tier: "advanced", help: "Maximum milliseconds without progress before cancelling the delegation." },
  { key: "collaboration.limits.taskClasses.code-small.rounds", type: "integer", tier: "advanced", help: "Maximum model rounds for this delegation." },
  { key: "collaboration.limits.taskClasses.code-small.wallTimeMs", type: "integer", tier: "advanced", help: "Maximum elapsed milliseconds for the delegation." },
  { key: "collaboration.limits.taskClasses.code-small.stallTimeMs", type: "integer", tier: "advanced", help: "Maximum milliseconds without progress before cancelling the delegation." },
  { key: "collaboration.limits.taskClasses.code-large.rounds", type: "integer", tier: "advanced", help: "Maximum model rounds for this delegation." },
  { key: "collaboration.limits.taskClasses.code-large.wallTimeMs", type: "integer", tier: "advanced", help: "Maximum elapsed milliseconds for the delegation." },
  { key: "collaboration.limits.taskClasses.code-large.stallTimeMs", type: "integer", tier: "advanced", help: "Maximum milliseconds without progress before cancelling the delegation." },
  { key: "approvals.maxGrantDays", type: "integer", tier: "advanced", help: "Always-grant idle lifetime in days. Explicit shorter expiries still apply." },
  { key: "approvals.requireOsConfirmation", type: "boolean", tier: "advanced", help: "Allow the required OS confirmation for an otherwise untrusted local decision. False disables this lift; it never bypasses surface trust." },
  { key: "breakglass.reasonMinChars", type: "integer", tier: "advanced", help: "Minimum trimmed break-glass reason length." },
  { key: "breakglass.reasonMaxChars", type: "integer", tier: "advanced", help: "Maximum trimmed break-glass reason length." },
  { key: "breakglass.maxWindowMinutes", type: "integer", tier: "advanced", help: "Maximum break-glass window in minutes." },
  { key: "inbox.retention.days", type: "integer", tier: "advanced", help: "Maximum age of an inbox entry in days." },
  { key: "inbox.retention.maxEntries", type: "integer", tier: "advanced", help: "Maximum number of inbox entries retained per person." },
  { key: "containers", type: "object", tier: "advanced", help: "Container distribution library settings. Installer/runtime wiring is separate from the core." },
  { key: "containers.runtime", type: "enum", tier: "advanced", help: "Preferred runtime; auto prefers Apple container on supported Apple Silicon macOS." },
  { key: "containers.image", type: "string", tier: "advanced", help: "Harness image reference; production installations should use an immutable digest." },
  { key: "containers.stateVolume", type: "string", tier: "advanced", help: "Runtime-managed state volume; never use a macOS virtiofs bind for SQLite state." },
  { key: "containers.bindAddress", type: "string", tier: "advanced", help: "Host address a published harness port is bound to (Docker `-p ADDR:HOST:CONTAINER`, Apple `--publish ADDR:HOST:CONTAINER`). Loopback by default. A private LAN, tailnet or unique-local address is accepted for a company network, with a security warning at install and in `container status`; the runtime refuses public and wildcard addresses. Only takes effect together with `containers.apiPort`: without it nothing is published." },
  { key: "containers.apiPort", type: "integer", tier: "advanced", help: "Host port on which the harness API port (18700 inside the container) is published at `containers.bindAddress`. Absent: nothing is published. The API is never public and stays behind authentication." },
  { key: "containers.healthTimeoutMs", type: "integer", tier: "advanced", help: "Time allowed for a stack service to pass its health gate." },
  { key: "sidecars", type: "object", tier: "advanced", help: "Optional sidecars keyed by id. Core consumers read configuration only; runtime wiring is separate." },
  { key: "remote", type: "object", tier: "advanced", help: "Remote listeners: tailnet by default, network requires TLS and an audited notice acknowledgment." },
  { key: "remote.publish", type: "string", tier: "advanced", help: "Exposure mode; tailnet by default, network requires TLS and notice confirmation." },
  { key: "remote.tls", type: "string", tier: "advanced", help: "TLS material source for the network listener." },
  { key: "remote.publicOrigin", type: "string", tier: "advanced", urlCredentials: true, help: "Exact HTTPS origin advertised to remote clients and used for Origin and RP validation." },
  { key: "remote.bind", type: "object", tier: "advanced", help: "Network TLS listener address and port." },
  { key: "remote.bind.address", type: "string", tier: "advanced", help: "Literal interface IP for the network TLS listener." },
  { key: "remote.bind.port", type: "integer", tier: "advanced", help: "Network TLS listener port." },
  { key: "remote.bind.allowPublicInterface", type: "boolean", tier: "advanced", help: "Explicit permission to bind an interface with a publicly routable address." },
  { key: "remote.allowSubnets", type: "array", tier: "advanced", help: "Client CIDRs matched against the actual network socket before TLS." },
  { key: "remote.noticeAck", type: "object", tier: "advanced", help: "Audited identity, time and current version of the explicit security notice confirmation." },
  { key: "remote.noticeAck.by", type: "string", tier: "advanced", help: "Authenticated person who confirmed the network security notice." },
  { key: "remote.noticeAck.at", type: "integer", tier: "advanced", help: "Confirmation time in epoch milliseconds." },
  { key: "remote.noticeAck.version", type: "integer", tier: "advanced", help: "Security notice text version confirmed by this person." },
  { key: "activity.maxEntries", type: "integer", tier: "advanced", help: "Maximum retained agent activity transitions." },
  { key: "tools.sandbox.maxTasks", type: "integer", tier: "advanced", help: "Most tasks (processes and threads) the programs of one sandboxed run may have together, counted in that run's own user namespace (Linux 5.14 or newer, not as root); bubblewrap's own init process is not counted. Applies to agent tool processes and, on Linux, to the coding-gate verifier. 0 turns the cap off. macOS denies forking in the tool sandbox regardless. Doctor shows whether the cap holds." },
  { key: "tools.sandbox.required", type: "boolean", tier: "advanced", help: "Require OS sandbox for agent processes. Owner-only false explicitly permits unsandboxed execution, audited before each spawn." },
  { key: "tools.hostctl.enabled", type: "boolean", tier: "advanced", help: "Register local hostctl tools." },
  { key: "tools.hostctl.shell.allowed", type: "boolean", tier: "advanced", help: "Allow proc.shell after normal D109 approval." },
  { key: "tools.hostctl.shell.default", type: "string", tier: "advanced", help: "Shell executable; set pwsh on Windows." },
  { key: "tools.hostctl.exec.timeoutMs", type: "integer", tier: "advanced", help: "Maximum process lifetime in milliseconds." },
  { key: "tools.hostctl.output.maxBytes", type: "integer", tier: "advanced", help: "Maximum file content or retained process output bytes." },
  { key: "tools.hostctl.env.allow", type: "array", tier: "advanced", help: "Environment names eligible for inheritance; secrets and injection variables remain blocked." },
  { key: "tools.hostctl.denyPatterns", type: "array", tier: "advanced", help: "Additional case-insensitive literal command substrings to refuse." },
  { key: "tools.hostctl.search.maxResults", type: "integer", tier: "advanced", help: "Maximum matches per search." },
  { key: "core.webHandoffBaseUrl", type: "string", tier: "advanced", urlCredentials: true, help: "Explicit Web UI address for external channel continuation links. Empty disables /web links; HTTPS except loopback HTTP. No credentials, query or fragment." },
  { key: "core.logLevel", type: "enum", tier: "advanced", help: "Minimum severity written to the core log." },
  { key: "core.impl", type: "enum", tier: "advanced", help: "Phase 4 (P4-10), opt-in until the flip: which core serves run/core.sock. `ts` runs the TypeScript core alone (the default). `rust` runs the Rust front door (plur1bus-core), which owns the socket, the token, the run files and the core lock and relays every call it does not serve yet to the TypeScript core running behind it (core-legacy). The environment variable PLUR1BUS_CORE_IMPL overrides this key when it is set (tests). A change restarts the core. `rust` needs a developer build: plur1bus-core is not shipped yet, so setting it is refused while no plur1bus-core binary is found (reason core-binary-missing), and a core that cannot find it at a restart stays down until `plur1bus config set core.impl ts`." },
  { key: "core.recall.softBudgetMs", type: "integer", tier: "advanced", help: "Soft target duration for a recall, in milliseconds; must not exceed hardBudgetMs." },
  { key: "core.recall.hardBudgetMs", type: "integer", tier: "advanced", help: "Maximum duration allowed for a recall before it is aborted, in milliseconds; must not be below softBudgetMs." },
  { key: "core.recall.capChars", type: "integer", tier: "advanced", help: "Maximum number of characters returned by a recall." },
  { key: "core.capture.waitMs", type: "integer", tier: "advanced", help: "Maximum time to wait for a memory capture, in milliseconds." },
  { key: "core.shutdownBudgetMs", type: "integer", tier: "advanced", help: "Maximum time the core spends on graceful shutdown, in milliseconds." },
  { key: "supervisor.graceMs", type: "integer", tier: "advanced", help: "Grace period given to a child process to exit during shutdown, in milliseconds." },
  { key: "supervisor.healthIntervalMs", type: "integer", tier: "advanced", help: "Interval between child-process health checks, in milliseconds." },
  { key: "supervisor.maxCores", type: "integer", tier: "advanced", help: "Maximum number of CPU cores every PLUR1BUS process (supervisor, core, API, modules and the programs they start) may run on; 0, or a value at or above the host's core count, uses every core. Applied at once through CPU affinity on Linux and Windows; macOS cannot bind processes to cores, so it has no effect there. `plur1bus daemon status` shows the cores the supervisor detected." },
  { key: "metrics.enabled", type: "boolean", tier: "advanced", help: "Whether to expose the read-only Prometheus metrics endpoint." },
  { key: "metrics.port", type: "integer", tier: "advanced", help: "Loopback port used by the metrics endpoint." },
  { key: "logs.maxBytes", type: "integer", tier: "advanced", help: "Maximum size of each log file before rotation, in bytes." },
  { key: "logs.keep", type: "integer", tier: "advanced", help: "Number of rotated log files to retain." },
  { key: "agents", type: "object", tier: "basic", help: "Per-agent settings keyed by a lowercase agent identifier." },
  { key: "extensions.allowUnsigned", type: "boolean", tier: "advanced", help: "Whether unsigned extension packages may be installed." },
  { key: "extensions.trashDays", type: "integer", tier: "advanced", help: "Number of days uninstalled extensions are retained in the trash." },
  { key: "extensions.limits.packageBytes", type: "integer", tier: "advanced", help: "Maximum size of an extension package, in bytes." },
  { key: "extensions.limits.skillBytes", type: "integer", tier: "advanced", help: "Maximum size of an installed skill folder, in bytes." },
  { key: "embedding.useClass", type: "enum", tier: "basic", help: "Intended use of the embedding model: general, research, or commercial." },
  { key: "embedding.acceptedNcLicence", type: "boolean", tier: "advanced", help: "Whether the owner has accepted the model's non-commercial licence terms." },
  { key: "embedding.acceptedNcLicenceAt", type: "string", tier: "advanced", help: "Date-time when the non-commercial licence was accepted." },
  { key: "memory.embedding.privacyAck", type: "object", tier: "advanced", help: "Privacy acknowledgment for this function and selected provider; does not override the effective “Only local models” policy (`privacy.localOnly` and `agents.<id>.privacy.localOnly`); local endpoint origins are configured in `privacy.localEndpoints`. Writes require a trusted person and audit in the authenticated transport." },
  { key: "memory.embedding.privacyAck.provider", type: "string", tier: "advanced", help: "Exactly the provider confirmed for this function." },
  { key: "memory.embedding.privacyAck.acknowledgedAt", type: "string", tier: "advanced", help: "When this function-specific privacy acknowledgment was recorded." },
  { key: "memory.embedding.privacyAck.by", type: "string", tier: "advanced", help: "Person id that recorded this acknowledgment." },
  { key: "memory.embedding.privacyAck.endpoint", type: "string", tier: "advanced", urlCredentials: true, help: "Exact configured endpoint, when the provider has one." },
  { key: "memory.reranker.privacyAck", type: "object", tier: "advanced", help: "Privacy acknowledgment for this function and selected provider; does not override the effective “Only local models” policy (`privacy.localOnly` and `agents.<id>.privacy.localOnly`); local endpoint origins are configured in `privacy.localEndpoints`. Writes require a trusted person and audit in the authenticated transport." },
  { key: "memory.reranker.privacyAck.provider", type: "string", tier: "advanced", help: "Exactly the provider confirmed for this function." },
  { key: "memory.reranker.privacyAck.acknowledgedAt", type: "string", tier: "advanced", help: "When this function-specific privacy acknowledgment was recorded." },
  { key: "memory.reranker.privacyAck.by", type: "string", tier: "advanced", help: "Person id that recorded this acknowledgment." },
  { key: "memory.reranker.privacyAck.endpoint", type: "string", tier: "advanced", urlCredentials: true, help: "Exact configured endpoint, when the provider has one." },
  { key: "memory.mediaEmbedding", type: "object", tier: "basic", help: "Media index (image, video, audio) with its own provider, independent of the text embedding. Captions land in the text index." },
  { key: "memory.mediaEmbedding.enabled", type: "boolean", tier: "basic", help: "Whether the separate media index (image, video, audio) is used." },
  { key: "memory.mediaEmbedding.provider", type: "string", tier: "basic", help: "Embedding provider id for the media index, or \"off\". Chosen independently of the text embedding provider." },
  { key: "memory.mediaEmbedding.privacyAck", type: "object", tier: "advanced", help: "Privacy acknowledgment for this function and selected provider; does not override the effective “Only local models” policy (`privacy.localOnly` and `agents.<id>.privacy.localOnly`); local endpoint origins are configured in `privacy.localEndpoints`. Writes require a trusted person and audit in the authenticated transport." },
  { key: "memory.mediaEmbedding.privacyAck.provider", type: "string", tier: "advanced", help: "Exactly the provider confirmed for this function." },
  { key: "memory.mediaEmbedding.privacyAck.acknowledgedAt", type: "string", tier: "advanced", help: "When this function-specific privacy acknowledgment was recorded." },
  { key: "memory.mediaEmbedding.privacyAck.by", type: "string", tier: "advanced", help: "Person id that recorded this acknowledgment." },
  { key: "memory.mediaEmbedding.privacyAck.endpoint", type: "string", tier: "advanced", urlCredentials: true, help: "Exact configured endpoint, when the provider has one." },
  { key: "memory.mediaEmbedding.model", type: "string", tier: "basic", help: "Model id used for the media index; the same model may serve text and media, the indexes stay separate." },
  { key: "memory.mediaEmbedding.dimensions", type: "integer", tier: "advanced", help: "Vector dimensions of the media index; must be supported by the model (EmbeddingGemma: 768, 512, 256 or 128)." },
  { key: "memory.mediaEmbedding.modalities", type: "array", tier: "basic", help: "Media kinds that are indexed." },
  { key: "memory.mediaEmbedding.image", type: "object", tier: "advanced", help: "Image preprocessing token budget (owner E3)." },
  { key: "memory.mediaEmbedding.image.softTokens", type: "integer", tier: "advanced", help: "Soft token budget per photo; changing it changes the media vector space." },
  { key: "memory.mediaEmbedding.dtypes", type: "object", tier: "advanced", help: "Pinned encoder precision per platform (owner E2): q8 until a separate measured decision. Audio always uses q8." },
  { key: "memory.mediaEmbedding.dtypes.linux-x64", type: "object", tier: "advanced", help: "Encoder precision on linux-x64." },
  { key: "memory.mediaEmbedding.dtypes.linux-x64.text", type: "string", tier: "advanced", help: "Pinned text encoder precision." },
  { key: "memory.mediaEmbedding.dtypes.linux-x64.vision", type: "string", tier: "advanced", help: "Pinned vision encoder precision." },
  { key: "memory.mediaEmbedding.dtypes.linux-x64.audio", type: "string", tier: "advanced", help: "Pinned audio encoder precision." },
  { key: "memory.mediaEmbedding.dtypes.linux-arm64", type: "object", tier: "advanced", help: "Encoder precision on linux-arm64." },
  { key: "memory.mediaEmbedding.dtypes.linux-arm64.text", type: "string", tier: "advanced", help: "Pinned text encoder precision." },
  { key: "memory.mediaEmbedding.dtypes.linux-arm64.vision", type: "string", tier: "advanced", help: "Pinned vision encoder precision." },
  { key: "memory.mediaEmbedding.dtypes.linux-arm64.audio", type: "string", tier: "advanced", help: "Pinned audio encoder precision." },
  { key: "memory.mediaEmbedding.dtypes.darwin-arm64", type: "object", tier: "advanced", help: "Encoder precision on darwin-arm64." },
  { key: "memory.mediaEmbedding.dtypes.darwin-arm64.text", type: "string", tier: "advanced", help: "Pinned text encoder precision." },
  { key: "memory.mediaEmbedding.dtypes.darwin-arm64.vision", type: "string", tier: "advanced", help: "Pinned vision encoder precision." },
  { key: "memory.mediaEmbedding.dtypes.darwin-arm64.audio", type: "string", tier: "advanced", help: "Pinned audio encoder precision." },
  { key: "memory.mediaEmbedding.dtypes.win32-x64", type: "object", tier: "advanced", help: "Encoder precision on win32-x64." },
  { key: "memory.mediaEmbedding.dtypes.win32-x64.text", type: "string", tier: "advanced", help: "Pinned text encoder precision." },
  { key: "memory.mediaEmbedding.dtypes.win32-x64.vision", type: "string", tier: "advanced", help: "Pinned vision encoder precision." },
  { key: "memory.mediaEmbedding.dtypes.win32-x64.audio", type: "string", tier: "advanced", help: "Pinned audio encoder precision." },
  { key: "memory.mediaEmbedding.dtypes.win32-arm64", type: "object", tier: "advanced", help: "Encoder precision on win32-arm64." },
  { key: "memory.mediaEmbedding.dtypes.win32-arm64.text", type: "string", tier: "advanced", help: "Pinned text encoder precision." },
  { key: "memory.mediaEmbedding.dtypes.win32-arm64.vision", type: "string", tier: "advanced", help: "Pinned vision encoder precision." },
  { key: "memory.mediaEmbedding.dtypes.win32-arm64.audio", type: "string", tier: "advanced", help: "Pinned audio encoder precision." },
  { key: "memory.mediaEmbedding.video.segmentSec", type: "integer", tier: "advanced", help: "Length of one video segment in seconds." },
  { key: "memory.mediaEmbedding.video.maxFrames", type: "integer", tier: "advanced", help: "Maximum number of frames embedded per video; capped by the model limit." },
  { key: "memory.mediaEmbedding.video.sceneDetect", type: "boolean", tier: "advanced", help: "Whether frames are picked at scene changes instead of a fixed interval." },
  { key: "memory.mediaEmbedding.video.softTokens", type: "integer", tier: "advanced", help: "Soft token budget per video frame (owner E3); changing it changes the media vector space." },
  { key: "memory.mediaEmbedding.audio.segmentSec", type: "integer", tier: "advanced", help: "Length of one audio segment in seconds; the model silently truncates above 30 (owner E8)." },
  { key: "memory.mediaEmbedding.audio.maxSeconds", type: "integer", tier: "advanced", help: "Maximum audio duration in seconds that is indexed; longer media is truncated." },
  { key: "memory.mediaEmbedding.caption.source", type: "string", tier: "advanced", help: "Caption order: generation prompt, then user caption or alt text, then automatic captioning; user-only skips automatic captions; off disables captions." },
  { key: "memory.mediaEmbedding.caption.provider", type: "string", tier: "advanced", help: "Caption provider id, or \"off\". Unset means local when the media embedding is local; with a cloud embedding setup asks." },
  { key: "memory.mediaEmbedding.caption.privacyAck", type: "object", tier: "advanced", help: "Privacy acknowledgment for this function and selected provider; does not override the effective “Only local models” policy (`privacy.localOnly` and `agents.<id>.privacy.localOnly`); local endpoint origins are configured in `privacy.localEndpoints`. Writes require a trusted person and audit in the authenticated transport." },
  { key: "memory.mediaEmbedding.caption.privacyAck.provider", type: "string", tier: "advanced", help: "Exactly the provider confirmed for this function." },
  { key: "memory.mediaEmbedding.caption.privacyAck.acknowledgedAt", type: "string", tier: "advanced", help: "When this function-specific privacy acknowledgment was recorded." },
  { key: "memory.mediaEmbedding.caption.privacyAck.by", type: "string", tier: "advanced", help: "Person id that recorded this acknowledgment." },
  { key: "memory.mediaEmbedding.caption.privacyAck.endpoint", type: "string", tier: "advanced", urlCredentials: true, help: "Exact configured endpoint, when the provider has one." },
  { key: "memory.mediaEmbedding.caption.maxChars", type: "integer", tier: "advanced", help: "Maximum caption length in characters." },
  { key: "memory.mediaEmbedding.caption.perSegment", type: "boolean", tier: "advanced", help: "Whether video and audio get one caption per segment instead of one per medium." },
  { key: "memory.mediaEmbedding.backfill", type: "string", tier: "advanced", help: "Whether existing media are indexed automatically in the background (auto) or only on request (manual)." },
  { key: "engine", type: "object", tier: "advanced", help: "Pass-through to the engine's EngineConfig (57 keys, see docs/config-engine-keys.md). Every key here is class core until the engine declares readAt: live (engine PR E5)." },
  { key: "engine.implementation", type: "string", tier: "advanced", help: "Memory engine implementation. Rust is experimental and requires the separately running engine process; unavailable engines leave the Core running and recall reports engine-unavailable." },
  { key: "engine.neo", type: "object", tier: "advanced", help: "Neo append bounds and scheduled retention configuration; retention is never performed during append." },
  { key: "engine.neo.maxRecords", type: "integer", tier: "advanced", help: "Emergency append ceiling; archive before truncation. Native acquisition supports at most 50000 rows." },
  { key: "engine.neo.appendDedupeTailRecords", type: "integer", tier: "advanced", help: "Replay-deduplication tail, independent of maxRecords; persistent identity indexes remain authoritative." },
  { key: "engine.neo.retention", type: "object", tier: "advanced", help: "Scheduled maintenance only (RY-A/N2); no retention in the append path." },
  { key: "engine.neo.retention.days", type: "integer", tier: "advanced", help: "Minimum age in days for scheduled retention; append never uses this age to remove records." },
  { key: "engine.neo.retention.softMaxRecords", type: "integer", tier: "advanced", help: "Scheduled retention considers old, unprotected records only above this live-record count." },
  { key: "engine.schicht15", type: "object", tier: "advanced", help: "Curated knowledge promotion settings passed to the Engine." },
  { key: "engine.schicht15.maxPromotionsPerRun", type: "integer", tier: "advanced", help: "Maximum memories promoted by one knowledge-update run; 0 means unlimited." },
  { key: "engine.baseDbPathOverride", type: "string", tier: "advanced", help: "Testing/advanced only; default <home>/state/lancedb. An absolute path (POSIX, drive letter or UNC); a blank value keeps the default." },
  { key: "mcp", type: "object", tier: "advanced", help: "Installed MCP extension activation and per-agent tool visibility (X2)." },
  { key: "mcp.servers", type: "object", tier: "advanced", help: "Activation settings keyed by the installed MCP extension name." },
  { key: "mcpServer", type: "object", tier: "advanced", help: "Harness MCP server for foreign hosts (M6-A): exposes harness functions, memory and skills behind agent-bound tokens." },
  { key: "mcpServer.enabled", type: "boolean", tier: "advanced", help: "Allow foreign MCP hosts to connect to the harness MCP server." },
  { key: "a2a", type: "object", tier: "advanced", help: "A2A configuration, including registered external peers." },
  { key: "a2a.peers", type: "array", tier: "advanced", help: "Configured external A2A peers." },
  { key: "a2aClient", type: "object", tier: "advanced", help: "Outbound A2A client. Pins live in the private peer registry; no credentials or foreign card text belong in configuration." },
  { key: "a2aClient.enabled", type: "boolean", tier: "advanced", help: "Enable the outbound A2A client. Peer registration and explicit trust use Owner-only RPC." },
  { key: "a2aClient.timeoutMs", type: "integer", tier: "advanced", help: "Network deadline per outbound A2A HTTP request, including its same-origin redirects." },
  { key: "a2aClient.maxCardBytes", type: "integer", tier: "advanced", help: "Maximum raw UTF-8 bytes of a signed foreign agent card." },
  { key: "a2aClient.maxRequestBytes", type: "integer", tier: "advanced", help: "Maximum raw JSON request bytes sent to a peer." },
  { key: "a2aClient.maxReplyBytes", type: "integer", tier: "advanced", help: "Maximum raw JSON response bytes accepted from a peer." },
  { key: "a2aClient.maxPeers", type: "integer", tier: "advanced", help: "Maximum registered outbound peers. Existing pins remain removable when lowered." },
  { key: "a2aClient.peerCalls", type: "integer", tier: "advanced", help: "Maximum outgoing HTTP requests to one peer in one authenticated turn, including card reads." },
  { key: "a2aClient.turnCalls", type: "integer", tier: "advanced", help: "Maximum outgoing A2A HTTP requests across peers in one authenticated turn." },
  { key: "a2aClient.peerTokens", type: "integer", tier: "advanced", help: "Per-peer per-turn communicated-token bound, conservatively measured in UTF-8 request and reply bytes. Hidden peer usage is not metered." },
  { key: "a2aClient.turnTokens", type: "integer", tier: "advanced", help: "Communicated-token bound across all peers in one turn, measured in UTF-8 request and reply bytes." },
  { key: "a2aServer", type: "object", tier: "advanced", help: "Harness A2A server exposure configuration." },
  { key: "a2aServer.enabled", type: "boolean", tier: "advanced", help: "Allow foreign A2A peers to connect to the harness A2A server." },
  { key: "a2aServer.legacy03", type: "boolean", tier: "advanced", help: "Opt-in to legacy A2A 0.3 dotted method names." },
  { key: "a2aServer.defaultAgentId", type: "string", tier: "advanced", help: "Default agent id to expose when none is specified." },
  { key: "a2aServer.signingKey", type: "object", tier: "advanced", help: "Private key for signing agent cards." },
  { key: "a2aServer.signingKey.privateKeySecret", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret holding the agent card signing private key; never the key itself." },
  { key: "a2aServer.signingKey.kid", type: "string", tier: "advanced", help: "Key identifier for the signing key." },
  { key: "providers", type: "object", tier: "basic", help: "Reserved namespace for model-provider configuration; apple-fm is synthesized and cannot be declared here (reserved-provider-id). Non-validating privacy metadata follows the existing auth, MCP and media consumers." },
  { key: "auth.requireSecondFactor", type: "string", tier: "advanced", help: "Require TOTP or WebAuthn for Owner and Admin on remote listeners by default; always or never are explicit overrides." },
  { key: "auth.openai.loopbackTimeoutMs", type: "integer", tier: "advanced", help: "Loopback login deadline." },
  { key: "auth.openai.httpTimeoutMs", type: "integer", tier: "advanced", help: "Bounded OpenAI HTTP deadline." },
  { key: "auth.openai.refreshSkewSeconds", type: "integer", tier: "advanced", help: "Refresh before expiration, plus up to 15 seconds of jitter." },
  { key: "auth.openai.liveHandleTtlSeconds", type: "integer", tier: "advanced", help: "GPT-Live Harness handle redemption lifetime." },
  { key: "auth.openai.voiceDailySeconds", type: "integer", tier: "advanced", help: "Per-person and per-agent daily voice ceiling." },
  { key: "auth.openai.voiceCapacity", type: "integer", tier: "advanced", help: "Maximum concurrent voice sessions, no greater than the provider tier." },
  { key: "auth.openai.clientRegistration", type: "string", tier: "advanced", help: "OpenAI-issued registration per person and workspace; no borrowed client IDs." },
  { key: "auth.openai.storeBackend", type: "string", tier: "advanced", help: "Use the existing secret service. auto permits only its explicitly enabled encrypted-file fallback." },
  { key: "auth.openai.federated", type: "object", tier: "advanced", help: "External bearer supplier: one executable or file, explicit arguments and environment." },
  { key: "auth.openai.federated.command", type: "string", tier: "advanced", help: "Executable that prints a fresh federated token as JSON on stdout (run without a shell). Mutually exclusive with file." },
  { key: "auth.openai.federated.file", type: "string", tier: "advanced", sensitive: true, help: "File holding the federated token and its expiry, re-read on refresh. Mutually exclusive with command." },
  { key: "auth.openai.federated.args", type: "array", tier: "advanced", sensitive: true, help: "Arguments passed to command, one array element per argument (no shell interpolation)." },
  { key: "auth.openai.federated.environment", type: "object", tier: "advanced", sensitive: true, help: "Extra environment variables for command; only these and the built-in allowlist are passed." },
  { key: "oauth", type: "object", tier: "advanced", sensitive: true, help: "Reserved namespace for OAuth configuration." },
  { key: "decision", type: "object", tier: "advanced", help: "Decision service contract (ADR-015). Selection does not install or activate an unavailable backend." },
  { key: "decision.systemOne", type: "object", tier: "advanced", help: "System One backends. Both are disabled until explicitly enabled; credentials alone do not enable a backend." },
  { key: "decision.systemOne.jev", type: "object", tier: "advanced", help: "Cloud System One. Content also requires trusted caller admission; never arbitrary tool or triage text." },
  { key: "decision.systemOne.jev.enabled", type: "boolean", tier: "advanced", help: "Explicit opt-in for Jev; does not authorize cloud content by itself." },
  { key: "decision.systemOne.jev.model", type: "string", tier: "advanced", help: "Pinned documented System One model id." },
  { key: "decision.systemOne.jev.secretRef", type: "string", tier: "advanced", sensitive: true, help: "Secret-store name for the API key. No inline values." },
  { key: "decision.systemOne.kev", type: "object", tier: "advanced", help: "Local Kev preparation. Native spike admission remains mandatory and is not configurable here." },
  { key: "decision.systemOne.kev.enabled", type: "boolean", tier: "advanced", help: "Explicit opt-in; remains unavailable until the native spike gate passes." },
  { key: "decision.systemOne.kev.model", type: "string", tier: "advanced", help: "Explicit model name accepted by the local System One server." },
  { key: "decision.systemOne.kev.endpoint", type: "string", tier: "advanced", urlCredentials: true, help: "Literal loopback System One endpoint; localhost and remote addresses are refused." },
  { key: "decision.backend", type: "enum", tier: "advanced", help: "Preferred backend. role preserves the existing decision model role; auto selects only installed and eligible backends." },
  { key: "decision.timeoutMs", type: "integer", tier: "advanced", help: "Overall request deadline in milliseconds, including all fallback attempts. The caller may impose a shorter deadline." },
  { key: "decision.budgets", type: "object", tier: "advanced", help: "Maximum milliseconds per use case, also bounded by timeoutMs and the remaining caller budget." },
  { key: "decision.budgets.triage", type: "integer", tier: "advanced", help: "Maximum triage decision time in milliseconds." },
  { key: "decision.budgets.routing", type: "integer", tier: "advanced", help: "Maximum routing decision time in milliseconds." },
  { key: "decision.budgets.pruning", type: "integer", tier: "advanced", help: "Maximum pruning decision time in milliseconds." },
  { key: "decision.budgets.skills", type: "integer", tier: "advanced", help: "Maximum skills decision time in milliseconds." },
  { key: "decision.budgets.placement", type: "integer", tier: "advanced", help: "Maximum placement decision time in milliseconds." },
  { key: "decision.budgets.zoom", type: "integer", tier: "advanced", help: "Maximum zoom decision time in milliseconds." },
  { key: "decision.budgets.compaction", type: "integer", tier: "advanced", help: "Maximum compaction decision time in milliseconds." },
  { key: "decision.confidence", type: "object", tier: "advanced", help: "Minimum calibrated confidence per use case. An uncertain answer invokes the conservative consumer fallback." },
  { key: "decision.confidence.triage", type: "number", tier: "advanced", help: "Minimum confidence for triage. Consumer safety rules and stricter D116 thresholds still apply." },
  { key: "decision.confidence.routing", type: "number", tier: "advanced", help: "Minimum confidence for routing. Consumer safety rules and stricter D116 thresholds still apply." },
  { key: "decision.confidence.pruning", type: "number", tier: "advanced", help: "Minimum confidence for pruning. Consumer safety rules and stricter D116 thresholds still apply." },
  { key: "decision.confidence.skills", type: "number", tier: "advanced", help: "Minimum confidence for skills. Consumer safety rules and stricter D116 thresholds still apply." },
  { key: "decision.confidence.placement", type: "number", tier: "advanced", help: "Minimum confidence for placement. Consumer safety rules and stricter D116 thresholds still apply." },
  { key: "decision.confidence.zoom", type: "number", tier: "advanced", help: "Minimum confidence for zoom. Consumer safety rules and stricter D116 thresholds still apply." },
  { key: "decision.confidence.compaction", type: "number", tier: "advanced", help: "Minimum confidence for compaction. Consumer safety rules and stricter D116 thresholds still apply." },
  { key: "decision.classProfiles", type: "object", tier: "advanced", help: "Existing D105 model-class to provider-profile mapping. Session stability and explicit model overrides are owned by the caller." },
  { key: "decision.classProfiles.small", type: "string", tier: "advanced", help: "Provider profile for the small model class." },
  { key: "decision.classProfiles.medium", type: "string", tier: "advanced", help: "Provider profile for the medium model class." },
  { key: "decision.classProfiles.large", type: "string", tier: "advanced", help: "Provider profile for the large model class." },
  { key: "decision.classProfiles.frontier", type: "string", tier: "advanced", help: "Provider profile for the frontier model class." },
  { key: "modelRoles", type: "object", tier: "basic", help: "Model identifiers assigned to the supported functional roles. The summarize role is the model that writes session compaction summaries (a profile name or provider/model); when it is unset, compaction falls back to its deterministic digest. The embedding and rerank roles are still accepted but select no model: the memory engine takes its models from engine.embedding and engine.reranker." },
  { key: "modelProfiles", type: "object", tier: "advanced", help: "Named model profiles (C4): an ordered candidate list with weights for fallback or mixture-of-agents (moa) use, plus sampling parameters and cache hints. Data only; selection is the router's job. List order is priority order." },
  { key: "models.scan.enabled", type: "boolean", tier: "advanced", help: "Whether periodic model discovery scans are enabled." },
  { key: "models.scan.intervalHours", type: "integer", tier: "advanced", help: "Hours between periodic model discovery scans." },
  { key: "secrets.fileFallback.enabled", type: "boolean", tier: "advanced", help: "Use the encrypted file store (AES-256-GCM, machine-bound key file next to it) when the OS keyring is unavailable. Off until the owner decides ADR-005 Q3." },
  { key: "egress.allowHosts", type: "array", tier: "advanced", help: "Exact names, `*.suffix` (subdomains of any depth, not the apex), `*` (any name, never an IP literal) or an exact canonical IP literal (IPv6 in brackets)." },
  { key: "egress.allowPorts", type: "array", tier: "advanced", help: "Destination ports allowed for outgoing requests." },
  { key: "egress.modelDownloads", type: "object", tier: "advanced", help: "Named exception for credential-free GET/HEAD model artifact downloads. Ordinary provider/web traffic stays under allowHosts. Remove a host or disable to block subsequent downloads; DNS pinning and private-address refusal always apply." },
  { key: "egress.modelDownloads.enabled", type: "boolean", tier: "advanced", help: "Permit the named public model-catalog download policy. Turn off for an offline installation." },
  { key: "egress.modelDownloads.allowHosts", type: "array", tier: "advanced", help: "Exact catalogue/CDN hosts admitted for engine model files; no wildcards or inference endpoints." },
  { key: "egress.allowLoopback", type: "boolean", tier: "advanced", help: "Allow http(s) to loopback hosts (localhost, 127.0.0.0/8, ::1) that are also listed in allowHosts. A public name that resolves to loopback stays refused." },
  { key: "privacy.localOnly", type: "boolean", tier: "basic", help: "Only local models: every model or inference endpoint must be loopback (localhost, 127.0.0.0/8, ::1) or listed in privacy.localEndpoints. A cloud provider is refused with E_DENIED reason local-only, never silently replaced by another model. Web tools (web.fetch, web.search) are not model calls and are not affected. An agent can override it with agents.<id>.privacy.localOnly." },
  { key: "privacy.localEndpoints", type: "array", tier: "advanced", urlCredentials: true, help: "Self-hosted model servers outside loopback that count as local for privacy.localOnly (for example your own Ollama or vLLM server in the home network), as exact origins scheme://host[:port]. LAN addresses are not local unless listed here." },
  { key: "session.rewind.autoProjects", type: "array", tier: "advanced", help: "Projects that permit automatic rewind after three failed edit/test cycles on unattended D115 cards. Interactive sessions only propose; no file restore is automatic." },
  { key: "session.rewind.fileProjects", type: "array", tier: "advanced", help: "Projects that permit tracked-file checkpoints and separately approved file rewind on D115 card sessions. Empty disables capture and file restore." },
  { key: "session.rewind.checkpointRetentionTurns", type: "integer", tier: "advanced", help: "Keep private file-checkpoint refs only within this many recent session turns. Archived sessions and completed cards release their refs earlier." },
  { key: "session.compaction.softRatio", type: "number", tier: "advanced", help: "Prepare a summary above this fraction of the model context window." },
  { key: "session.compaction.hardRatio", type: "number", tier: "advanced", help: "Swap prepared summary above this fraction. Must exceed softRatio." },
  { key: "session.compaction.summaryMaxTokens", type: "integer", tier: "advanced", help: "Maximum summary tokens; also capped to 15 percent of the catalogue window." },
  { key: "session.compaction.maxMessageTokens", type: "integer", tier: "advanced", help: "Maximum tokens per context message; originals stay in the transcript." },
  { key: "session.compaction.summarizer", type: "string", tier: "advanced", help: "Background summarize role; unavailable model or refused budget uses deterministic digest." },
  { key: "session.compaction.prune.enabled", type: "boolean", tier: "advanced", help: "Enable post-turn tool-output pruning." },
  { key: "session.compaction.prune.keepLastTurns", type: "integer", tier: "advanced", help: "Never hide tool pairs in the latest N turns." },
  { key: "session.compaction.prune.decider", type: "string", tier: "advanced", help: "Local CPU Laya first, conservative heuristic if unavailable; off disables pruning." },
  { key: "session.compaction.prune.maxMs", type: "integer", tier: "advanced", help: "Total decision time budget. Timeout retains original context." },
  { key: "session.compaction.prune.batchSize", type: "integer", tier: "advanced", help: "Maximum tool pairs in one decision request." },
  { key: "channels.discord.enabled", type: "boolean", tier: "advanced", help: "Whether the discord channel is started. Off by default; nothing connects until this is true." },
  { key: "channels.discord.tokenSecret", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret holding the Discord bot token. The value never appears in config or logs." },
  { key: "channels.discord.applicationId", type: "string", tier: "advanced", help: "Discord application id (needed to register slash commands). Taken from the gateway READY event when omitted." },
  { key: "channels.discord.intents", type: "array", tier: "advanced", help: "Gateway intents to request. MESSAGE_CONTENT is privileged and must also be enabled in the developer portal." },
  { key: "channels.discord.allowlist", type: "array", tier: "advanced", help: "Guild channel, thread or DM channel ids that may talk to the bot. Empty allows nothing, inbound and outbound." },
  { key: "channels.discord.dmAllowlist", type: "array", tier: "advanced", help: "Sender ids that may write to the bot in a direct message. Empty allows no direct messages." },
  { key: "channels.discord.userAllowlist", type: "array", tier: "advanced", help: "When present, only these senders are heard in groups. Also names the senders that need no mention under replyPolicy `allowlist`." },
  { key: "channels.discord.replyPolicy", type: "enum", tier: "advanced", help: "When the bot answers in a group: `mention` only when addressed or replied to, `always` every message of an allowed chat, `allowlist` every message from userAllowlist members and the rest only when addressed. Direct messages are always answered when allowed." },
  { key: "channels.discord.maxMediaBytes", type: "integer", tier: "advanced", help: "Largest attachment accepted or sent, in bytes (checked before and during download and before upload)." },
  { key: "channels.discord.locale", type: "enum", tier: "advanced", help: "Language of the bot's own messages (pairing replies, refusals, approval prompts)." },
  { key: "channels.slack.enabled", type: "boolean", tier: "advanced", help: "Whether the slack channel is started. Off by default; nothing connects until this is true." },
  { key: "channels.slack.botTokenSecret", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret holding the Slack bot token (xoxb-…)." },
  { key: "channels.slack.appTokenSecret", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret holding the Slack app-level token (xapp-…) with the connections:write scope, used for Socket Mode." },
  { key: "channels.slack.teamId", type: "string", tier: "advanced", help: "Slack workspace id; events from other workspaces are ignored when set." },
  { key: "channels.slack.allowlist", type: "array", tier: "advanced", help: "Slack channel, group or conversation ids that may talk to the bot. Empty allows nothing, inbound and outbound." },
  { key: "channels.slack.dmAllowlist", type: "array", tier: "advanced", help: "Sender ids that may write to the bot in a direct message. Empty allows no direct messages." },
  { key: "channels.slack.userAllowlist", type: "array", tier: "advanced", help: "When present, only these senders are heard in groups. Also names the senders that need no mention under replyPolicy `allowlist`." },
  { key: "channels.slack.replyPolicy", type: "enum", tier: "advanced", help: "When the bot answers in a group: `mention` only when addressed or replied to, `always` every message of an allowed chat, `allowlist` every message from userAllowlist members and the rest only when addressed. Direct messages are always answered when allowed." },
  { key: "channels.slack.maxMediaBytes", type: "integer", tier: "advanced", help: "Largest attachment accepted or sent, in bytes (checked before and during download and before upload)." },
  { key: "channels.slack.locale", type: "enum", tier: "advanced", help: "Language of the bot's own messages (pairing replies, refusals, approval prompts)." },
  { key: "channels.buzz", type: "object", tier: "advanced", help: "NIP-17 text-only direct messages. Disabled by default." },
  { key: "channels.buzz.enabled", type: "boolean", tier: "advanced", help: "Start Buzz." },
  { key: "channels.buzz.relays", type: "array", tier: "advanced", urlCredentials: true, help: "Permitted wss relays; ws only for literal loopback." },
  { key: "channels.buzz.privateKeySecret", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret holding the Buzz private key; never the key itself." },
  { key: "channels.buzz.senderAllowlist", type: "array", tier: "advanced", help: "Allowed hex or npub sender keys." },
  { key: "channels.buzz.locale", type: "string", tier: "advanced", help: "Local command language." },
  { key: "channels.matrix.e2ee", type: "object", tier: "advanced", help: "Experimental E2EE. Memory mode is NOT persistent: restart loses keys and requires device verification again." },
  { key: "channels.matrix.e2ee.mode", type: "string", tier: "advanced", help: "Disabled by default. Memory is experimental and loses keys after restart." },
  { key: "channels.matrix.e2ee.unverifiedDevices", type: "string", tier: "advanced", help: "Reject and report unverified devices by default. Allow is an explicit owner experiment." },
  { key: "channels.matrix.enabled", type: "boolean", tier: "advanced", help: "Whether the matrix channel is started. Off by default; nothing connects until this is true." },
  { key: "channels.matrix.homeserverUrl", type: "string", tier: "advanced", urlCredentials: true, help: "Base URL of the Matrix homeserver. Must be https, or http for a loopback host." },
  { key: "channels.matrix.userId", type: "string", tier: "advanced", help: "Matrix id of the bot account, for example @bot:example.org." },
  { key: "channels.matrix.accessTokenSecret", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret holding the bot account's access token." },
  { key: "channels.matrix.deviceId", type: "string", tier: "advanced", help: "Device id of the access token, when the homeserver requires it to be stated." },
  { key: "channels.matrix.autoJoin", type: "enum", tier: "advanced", help: "Which room invites the bot accepts: `allowlist` joins only invites from allowed rooms or senders, `never` joins nothing." },
  { key: "channels.matrix.allowlist", type: "array", tier: "advanced", help: "Room ids that may talk to the bot. Empty allows nothing, inbound and outbound." },
  { key: "channels.matrix.dmAllowlist", type: "array", tier: "advanced", help: "Sender ids that may write to the bot in a direct message. Empty allows no direct messages." },
  { key: "channels.matrix.userAllowlist", type: "array", tier: "advanced", help: "When present, only these senders are heard in groups. Also names the senders that need no mention under replyPolicy `allowlist`." },
  { key: "channels.matrix.replyPolicy", type: "enum", tier: "advanced", help: "When the bot answers in a group: `mention` only when addressed or replied to, `always` every message of an allowed chat, `allowlist` every message from userAllowlist members and the rest only when addressed. Direct messages are always answered when allowed." },
  { key: "channels.matrix.maxMediaBytes", type: "integer", tier: "advanced", help: "Largest attachment accepted or sent, in bytes (checked before and during download and before upload)." },
  { key: "channels.matrix.locale", type: "enum", tier: "advanced", help: "Language of the bot's own messages (pairing replies, refusals, approval prompts)." },
  { key: "channels.signal.enabled", type: "boolean", tier: "advanced", help: "Whether the signal channel is started. Off by default; nothing connects until this is true." },
  { key: "channels.signal.account", type: "string", tier: "advanced", help: "The bot's Signal number in E.164 form, as registered in signal-cli." },
  { key: "channels.signal.endpoint.socketPath", type: "string", tier: "advanced", help: "Unix socket path of the signal-cli daemon. Use this or host and port." },
  { key: "channels.signal.endpoint.host", type: "string", tier: "advanced", help: "TCP host of the signal-cli daemon. Non-loopback hosts need allowRemoteEndpoint because the protocol is plaintext." },
  { key: "channels.signal.endpoint.port", type: "integer", tier: "advanced", help: "TCP port of the signal-cli daemon." },
  { key: "channels.signal.allowRemoteEndpoint", type: "boolean", tier: "advanced", help: "Allow a non-loopback TCP endpoint. The JSON-RPC link is unencrypted; only use it on a trusted network." },
  { key: "channels.signal.allowlist", type: "array", tier: "advanced", help: "Signal group (base64 group id) or number ids that may talk to the bot. Empty allows nothing, inbound and outbound." },
  { key: "channels.signal.dmAllowlist", type: "array", tier: "advanced", help: "Sender ids that may write to the bot in a direct message. Empty allows no direct messages." },
  { key: "channels.signal.userAllowlist", type: "array", tier: "advanced", help: "When present, only these senders are heard in groups. Also names the senders that need no mention under replyPolicy `allowlist`." },
  { key: "channels.signal.replyPolicy", type: "enum", tier: "advanced", help: "When the bot answers in a group: `mention` only when addressed or replied to, `always` every message of an allowed chat, `allowlist` every message from userAllowlist members and the rest only when addressed. Direct messages are always answered when allowed." },
  { key: "channels.signal.maxMediaBytes", type: "integer", tier: "advanced", help: "Largest attachment accepted or sent, in bytes (checked before and during download and before upload)." },
  { key: "channels.signal.locale", type: "enum", tier: "advanced", help: "Language of the bot's own messages (pairing replies, refusals, approval prompts)." },
  { key: "channels.email.enabled", type: "boolean", tier: "advanced", help: "Whether the email channel is started. Off by default; nothing connects until this is true." },
  { key: "channels.email.address", type: "string", tier: "advanced", help: "Mailbox address of the bot; used as From and to recognise its own mail." },
  { key: "channels.email.displayName", type: "string", tier: "advanced", help: "Display name used in the From header." },
  { key: "channels.email.imap.host", type: "string", tier: "advanced", help: "IMAP server host name." },
  { key: "channels.email.imap.port", type: "integer", tier: "advanced", help: "IMAP server port." },
  { key: "channels.email.imap.security", type: "enum", tier: "advanced", help: "Transport security: `tls` for implicit TLS, `starttls` for an upgrade before any credential is sent. Plain text is not offered." },
  { key: "channels.email.imap.user", type: "string", tier: "advanced", help: "IMAP login name." },
  { key: "channels.email.imap.passwordSecret", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret holding the IMAP password or app password." },
  { key: "channels.email.imap.folder", type: "string", tier: "advanced", help: "IMAP folder to watch." },
  { key: "channels.email.imap.idle", type: "boolean", tier: "advanced", help: "Use IMAP IDLE when the server offers it; otherwise, or when false, poll." },
  { key: "channels.email.imap.pollIntervalSec", type: "integer", tier: "advanced", help: "Seconds between polls when IDLE is not used." },
  { key: "channels.email.smtp.host", type: "string", tier: "advanced", help: "SMTP server host name." },
  { key: "channels.email.smtp.port", type: "integer", tier: "advanced", help: "SMTP server port." },
  { key: "channels.email.smtp.security", type: "enum", tier: "advanced", help: "Transport security: `tls` for implicit TLS, `starttls` for an upgrade before any credential is sent. Plain text is not offered." },
  { key: "channels.email.smtp.user", type: "string", tier: "advanced", help: "SMTP login name." },
  { key: "channels.email.smtp.passwordSecret", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret holding the SMTP password or app password." },
  { key: "channels.email.dmAllowlist", type: "array", tier: "advanced", help: "Sender addresses that may write to the bot: an exact address or `*@domain`. Empty allows nobody." },
  { key: "channels.email.maxAttachmentBytes", type: "integer", tier: "advanced", help: "Largest attachment accepted or sent, in bytes." },
  { key: "channels.email.authServId", type: "string", tier: "advanced", help: "Authserv-id of the mail server that delivers into the bot mailbox. Only Authentication-Results headers from this server are read; without it every SPF/DKIM/DMARC result counts as none." },
  { key: "channels.email.requireAuthPass", type: "boolean", tier: "advanced", help: "Drop mail whose Authentication-Results do not show a pass (dmarc, or spf and dkim). The channel only reads the verdict; it does not verify mail itself." },
  { key: "channels.email.locale", type: "enum", tier: "advanced", help: "Language of the bot's own messages (pairing replies, refusals, approval prompts)." },
  { key: "channels.telegram.enabled", type: "boolean", tier: "advanced", help: "Whether the Telegram channel is started. Off by default; nothing connects until this is true." },
  { key: "channels.telegram.tokenSecret", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret holding the Telegram bot token. The value never appears in config or logs." },
  { key: "channels.telegram.allowlist", type: "array", tier: "advanced", sensitive: true, help: "Decimal chat IDs (users, groups, supergroups) that may talk to the bot. Empty allows nothing, inbound and outbound." },
  { key: "channels.telegram.userAllowlist", type: "array", tier: "advanced", sensitive: true, help: "When present, only these numeric user IDs are heard in groups and direct chats." },
  { key: "channels.telegram.mode", type: "enum", tier: "advanced", help: "Connection transport: `polling` for long polling (default), or `webhook` for host HTTP webhook dispatch." },
  { key: "channels.telegram.webhook", type: "object", tier: "advanced", help: "Webhook mode parameters (required when mode is `webhook`)." },
  { key: "channels.telegram.webhook.url", type: "string", tier: "advanced", urlCredentials: true, help: "HTTPS webhook URL Telegram will deliver updates to." },
  { key: "channels.telegram.webhook.secret", type: "string", tier: "advanced", sensitive: true, help: "Secret token sent in the X-Telegram-Bot-Api-Secret-Token header (1..256 alphanumeric/dash/underscore chars)." },
  { key: "channels.telegram.webhook.maxBodyBytes", type: "integer", tier: "advanced", help: "Maximum accepted request body size in bytes." },
  { key: "channels.telegram.botId", type: "integer", tier: "advanced", help: "Explicit bot user ID override (normally discovered via getMe)." },
  { key: "channels.telegram.botUsername", type: "string", tier: "advanced", help: "Explicit bot username override without @ (normally discovered via getMe)." },
  { key: "channels.telegram.groupPolicy", type: "enum", tier: "advanced", help: "When the bot answers in a group: `addressed` accepts mentions, replies or bot commands; `all` accepts all group messages." },
  { key: "channels.telegram.maxMediaBytes", type: "integer", tier: "advanced", help: "Largest attachment accepted or sent, in bytes (1..20 MiB)." },
  { key: "channels.telegram.pollTimeoutSec", type: "integer", tier: "advanced", help: "Long polling timeout in seconds (1..60)." },
  { key: "channels.telegram.maxSendRetries", type: "integer", tier: "advanced", help: "Maximum retries on 429 rate limit or transient network errors." },
  { key: "voice.v3.language", type: "enum", tier: "advanced", help: "Voice V3 language." },
  { key: "voice.v3.profile", type: "enum", tier: "advanced", help: "Voice V3 profile." },
  { key: "voice.v3.profiles", type: "object", tier: "advanced", help: "Voice V3 profiles." },
  { key: "voice.v3.profiles.de", type: "object", tier: "advanced", help: "Voice V3 de." },
  { key: "voice.v3.profiles.de.fast", type: "string", tier: "advanced", help: "Voice V3 fast." },
  { key: "voice.v3.profiles.de.quality", type: "string", tier: "advanced", help: "Voice V3 quality." },
  { key: "voice.v3.profiles.en", type: "object", tier: "advanced", help: "Voice V3 en." },
  { key: "voice.v3.profiles.en.fast", type: "string", tier: "advanced", help: "Voice V3 fast." },
  { key: "voice.v3.profiles.en.quality", type: "string", tier: "advanced", help: "Voice V3 quality." },
  { key: "voice.v3.budgetMs", type: "integer", tier: "advanced", help: "Voice V3 budgetMs." },
  { key: "voice.v3.realtime", type: "object", tier: "advanced", help: "Voice V3 realtime." },
  { key: "voice.v3.realtime.enabled", type: "boolean", tier: "advanced", help: "Voice V3 enabled." },
  { key: "voice.v3.realtime.endpointingMs", type: "integer", tier: "advanced", help: "Voice V3 endpointingMs." },
  { key: "voice.v3.realtime.speculative", type: "boolean", tier: "advanced", help: "Voice V3 speculative." },
  { key: "voice.v3.realtime.ackSound", type: "boolean", tier: "advanced", help: "Voice V3 ackSound." },
  { key: "voice.v3.realtime.features", type: "object", tier: "advanced", help: "Voice V3 features." },
  { key: "voice.v3.realtime.features.autoRecall", type: "object", tier: "advanced", help: "Voice V3 autoRecall." },
  { key: "voice.v3.realtime.features.autoRecall.mode", type: "enum", tier: "advanced", help: "Voice V3 mode." },
  { key: "voice.v3.realtime.features.autoRecall.maxMs", type: "integer", tier: "advanced", help: "Voice V3 maxMs." },
  { key: "voice.v3.realtime.features.promptEnrichment", type: "object", tier: "advanced", help: "Voice V3 promptEnrichment." },
  { key: "voice.v3.realtime.features.promptEnrichment.mode", type: "enum", tier: "advanced", help: "Voice V3 mode." },
  { key: "voice.v3.realtime.features.promptEnrichment.maxMs", type: "integer", tier: "advanced", help: "Voice V3 maxMs." },
  { key: "voice.v3.realtime.features.reranker", type: "object", tier: "advanced", help: "Voice V3 reranker." },
  { key: "voice.v3.realtime.features.reranker.mode", type: "enum", tier: "advanced", help: "Voice V3 mode." },
  { key: "voice.v3.realtime.features.reranker.maxMs", type: "integer", tier: "advanced", help: "Voice V3 maxMs." },
  { key: "voice.v3.realtime.features.decisionService", type: "object", tier: "advanced", help: "Voice V3 decisionService." },
  { key: "voice.v3.realtime.features.decisionService.mode", type: "enum", tier: "advanced", help: "Voice V3 mode." },
  { key: "voice.v3.realtime.features.decisionService.maxMs", type: "integer", tier: "advanced", help: "Voice V3 maxMs." },
  { key: "voice.v3.realtime.features.postTurnRefine", type: "object", tier: "advanced", help: "Voice V3 postTurnRefine." },
  { key: "voice.v3.realtime.features.postTurnRefine.mode", type: "enum", tier: "advanced", help: "Voice V3 mode." },
  { key: "voice.v3.realtime.features.postTurnRefine.maxMs", type: "integer", tier: "advanced", help: "Voice V3 maxMs." },
  { key: "voice.v3.realtime.features.memoryWrite", type: "object", tier: "advanced", help: "Voice V3 memoryWrite." },
  { key: "voice.v3.realtime.features.memoryWrite.mode", type: "enum", tier: "advanced", help: "Voice V3 mode." },
  { key: "voice.v3.realtime.features.memoryWrite.maxMs", type: "integer", tier: "advanced", help: "Voice V3 maxMs." },
  { key: "voice.v3.realtime.features.compaction", type: "object", tier: "advanced", help: "Voice V3 compaction." },
  { key: "voice.v3.realtime.features.compaction.mode", type: "enum", tier: "advanced", help: "Voice V3 mode." },
  { key: "voice.v3.realtime.features.compaction.maxMs", type: "integer", tier: "advanced", help: "Voice V3 maxMs." },
  { key: "voice.v3.realtime.features.toolSchemas", type: "object", tier: "advanced", help: "Voice V3 toolSchemas." },
  { key: "voice.v3.realtime.features.toolSchemas.mode", type: "enum", tier: "advanced", help: "Voice V3 mode." },
  { key: "voice.v3.realtime.features.toolSchemas.maxMs", type: "integer", tier: "advanced", help: "Voice V3 maxMs." },
  { key: "voice.v3.selectedProfiles.de", type: "enum", tier: "advanced", help: "Selected profile for de." },
  { key: "voice.v3.selectedProfiles.en", type: "enum", tier: "advanced", help: "Selected profile for en." },
  { key: "voice.providers.elevenlabs.enabled", type: "boolean", tier: "advanced", help: "Whether ElevenLabs may be used. Off until enabled and given an apiKeyRef." },
  { key: "voice.providers.elevenlabs.apiKeyRef", type: "string", tier: "advanced", sensitive: true, help: "Secret-store reference holding the ElevenLabs API key." },
  { key: "voice.providers.elevenlabs.region", type: "enum", tier: "advanced", help: "Data-residency region: default (global), us, eu or in. Ignored when baseUrl is set." },
  { key: "voice.providers.elevenlabs.baseUrl", type: "string", tier: "advanced", urlCredentials: true, help: "Override of the API base URL (https only, or loopback for a local relay)." },
  { key: "voice.providers.elevenlabs.defaultVoice", type: "string", tier: "advanced", help: "Voice id used when a request names none." },
  { key: "voice.providers.elevenlabs.defaultModel", type: "string", tier: "advanced", help: "Text-to-speech model id used when a request names none; discovery lists the available ones." },
  { key: "voice.providers.elevenlabs.defaultSttModel", type: "string", tier: "advanced", help: "Speech-to-text model id used when a request names none." },
  { key: "voice.providers.elevenlabs.zeroRetention", type: "boolean", tier: "advanced", help: "Ask ElevenLabs not to log or retain request content (enable_logging=false), where the account plan allows it." },
  { key: "voice.providers.xai.enabled", type: "boolean", tier: "advanced", help: "Whether Grok Voice may be used. Off until enabled and given an apiKeyRef." },
  { key: "voice.providers.xai.apiKeyRef", type: "string", tier: "advanced", sensitive: true, help: "Secret-store reference holding the xAI API key." },
  { key: "voice.providers.xai.baseUrl", type: "string", tier: "advanced", urlCredentials: true, help: "Override of the API base URL (https only, or loopback for a local relay)." },
  { key: "voice.providers.xai.defaultVoice", type: "string", tier: "advanced", help: "Voice used when a session names none." },
  { key: "voice.providers.xai.defaultModel", type: "string", tier: "advanced", help: "Realtime model id used when a session names none; found by discovery when empty." },
  { key: "voice.providers.gemini.enabled", type: "boolean", tier: "advanced", help: "Whether Gemini Live may be used. Off until enabled and given an apiKeyRef." },
  { key: "voice.providers.gemini.apiKeyRef", type: "string", tier: "advanced", sensitive: true, help: "Secret-store reference holding the Gemini API key." },
  { key: "voice.providers.gemini.baseUrl", type: "string", tier: "advanced", urlCredentials: true, help: "Override of the API base URL (https only, or loopback for a local relay)." },
  { key: "voice.providers.gemini.defaultVoice", type: "string", tier: "advanced", help: "Prebuilt voice name used when a session names none." },
  { key: "voice.providers.gemini.defaultModel", type: "string", tier: "advanced", help: "Live model id used when a session names none; native-audio models are found by discovery when empty." },
  { key: "voice.providers.polly.enabled", type: "boolean", tier: "advanced", help: "Whether Polly may be used. Off until enabled." },
  { key: "voice.providers.polly.region", type: "string", tier: "advanced", help: "AWS region for Polly; the SDK's own default applies when empty." },
  { key: "voice.providers.polly.credentials.profile", type: "string", tier: "advanced", help: "Name of the AWS shared-config profile (including SSO profiles); the default chain applies when empty." },
  { key: "voice.providers.polly.defaultVoice", type: "string", tier: "advanced", help: "Voice id used when a request names none." },
  { key: "voice.providers.polly.defaultModel", type: "string", tier: "advanced", help: "Polly engine (standard, neural, long-form, generative) used when a request names none." },
  { key: "voice.local.language", type: "string", tier: "advanced", help: "Language of the local voice (catalog code such as de or en). Empty: the system language when the catalog has it, else en." },
  { key: "voice.local.profile", type: "enum", tier: "advanced", help: "Local model tier: fast (streaming recogniser, small voice) or quality (larger models)." },
  { key: "voice.local.perAgent", type: "object", tier: "advanced", help: "Per-agent override of language and tier, keyed by agent identifier." },
  { key: "voice.local.catalogOverride", type: "object", tier: "advanced", sensitive: true, help: "Data that adds or replaces catalog models and languages (adding a language is data, not code). Same shape as the built-in catalog." },
  { key: "voice.local.modelsDir", type: "string", tier: "advanced", help: "Directory for downloaded voice models. Empty: a directory under the harness data directory." },
  { key: "voice.local.acceptedLicences", type: "object", tier: "advanced", help: "Licences the owner confirmed, one entry per model: the key is the model id, an @ sign and the licence id (for example kroko-de@CC-BY-SA), the value the date-time of the confirmation. A model under a non-commercial or unconfirmed licence is downloaded and used only with its own entry; a new model or a changed licence needs a new confirmation." },
  { key: "voice.localRealtime.enabled", type: "boolean", tier: "advanced", help: "Whether the local real-time profile applies. When off, every feature runs without a time budget." },
  { key: "voice.localRealtime.endpointingMs", type: "integer", tier: "advanced", help: "Silence after speech, in milliseconds, before the user's turn counts as finished." },
  { key: "voice.localRealtime.speculativeTurnStart", type: "boolean", tier: "advanced", help: "Start the agent turn on the final transcript before the silence window ends, and cancel it if the user keeps talking." },
  { key: "voice.localRealtime.ackSound", type: "boolean", tier: "advanced", help: "Play a short acknowledgement sound when the user's turn ends." },
  { key: "voice.localRealtime.sentenceChunking.maxWords", type: "integer", tier: "advanced", help: "Maximum words in one spoken chunk; longer sentences are cut at a comma when possible." },
  { key: "voice.localRealtime.features.autoRecall", type: "object", tier: "advanced", help: "Automatic memory recall before the answer." },
  { key: "voice.localRealtime.features.autoRecall.mode", type: "enum", tier: "advanced", help: "on: runs before the answer within maxMs; deferred: runs after the turn; off: does not run." },
  { key: "voice.localRealtime.features.autoRecall.maxMs", type: "integer", tier: "advanced", help: "Time budget in milliseconds for an on feature; the feature is skipped when it takes longer." },
  { key: "voice.localRealtime.features.reranker", type: "object", tier: "advanced", help: "Reranking of recalled memories." },
  { key: "voice.localRealtime.features.reranker.mode", type: "enum", tier: "advanced", help: "on: runs before the answer within maxMs; deferred: runs after the turn; off: does not run." },
  { key: "voice.localRealtime.features.reranker.maxMs", type: "integer", tier: "advanced", help: "Time budget in milliseconds for an on feature; the feature is skipped when it takes longer." },
  { key: "voice.localRealtime.features.recallMultiIdentity", type: "object", tier: "advanced", help: "Recall across several linked identities." },
  { key: "voice.localRealtime.features.recallMultiIdentity.mode", type: "enum", tier: "advanced", help: "on: runs before the answer within maxMs; deferred: runs after the turn; off: does not run." },
  { key: "voice.localRealtime.features.recallMultiIdentity.maxMs", type: "integer", tier: "advanced", help: "Time budget in milliseconds for an on feature; the feature is skipped when it takes longer." },
  { key: "voice.localRealtime.features.promptEnrichment", type: "object", tier: "advanced", help: "Prompt enrichment with short context." },
  { key: "voice.localRealtime.features.promptEnrichment.mode", type: "enum", tier: "advanced", help: "on: runs before the answer within maxMs; deferred: runs after the turn; off: does not run." },
  { key: "voice.localRealtime.features.promptEnrichment.maxMs", type: "integer", tier: "advanced", help: "Time budget in milliseconds for an on feature; the feature is skipped when it takes longer." },
  { key: "voice.localRealtime.features.decisionService", type: "object", tier: "advanced", help: "Decision-model call before the answer." },
  { key: "voice.localRealtime.features.decisionService.mode", type: "enum", tier: "advanced", help: "on: runs before the answer within maxMs; deferred: runs after the turn; off: does not run." },
  { key: "voice.localRealtime.features.decisionService.maxMs", type: "integer", tier: "advanced", help: "Time budget in milliseconds for an on feature; the feature is skipped when it takes longer." },
  { key: "voice.localRealtime.features.postTurnRefine", type: "object", tier: "advanced", help: "Refinement work after the answer has been spoken." },
  { key: "voice.localRealtime.features.postTurnRefine.mode", type: "enum", tier: "advanced", help: "on: runs before the answer within maxMs; deferred: runs after the turn; off: does not run." },
  { key: "voice.localRealtime.features.postTurnRefine.maxMs", type: "integer", tier: "advanced", help: "Time budget in milliseconds for an on feature; the feature is skipped when it takes longer." },
  { key: "voice.localRealtime.features.memoryWrite", type: "object", tier: "advanced", help: "Memory capture of the turn." },
  { key: "voice.localRealtime.features.memoryWrite.mode", type: "enum", tier: "advanced", help: "on: runs before the answer within maxMs; deferred: runs after the turn; off: does not run." },
  { key: "voice.localRealtime.features.memoryWrite.maxMs", type: "integer", tier: "advanced", help: "Time budget in milliseconds for an on feature; the feature is skipped when it takes longer." },
  { key: "voice.localRealtime.features.compaction", type: "object", tier: "advanced", help: "Conversation compaction." },
  { key: "voice.localRealtime.features.compaction.mode", type: "enum", tier: "advanced", help: "on: runs before the answer within maxMs; deferred: runs after the turn; off: does not run." },
  { key: "voice.localRealtime.features.compaction.maxMs", type: "integer", tier: "advanced", help: "Time budget in milliseconds for an on feature; the feature is skipped when it takes longer." },
  { key: "voice.localRealtime.toolSchemas", type: "enum", tier: "advanced", help: "Tool schemas given to the model in real-time turns: reduced (smaller prompt, faster) or full." },
  { key: "voice.localRealtime.auditDetail", type: "enum", tier: "advanced", help: "Detail of the audit record for real-time turns: minimal or full." },
  { key: "voice.localRealtime.perAgent", type: "object", tier: "advanced", help: "Per-agent override of any localRealtime key (same shape, no defaults), keyed by agent identifier." },
  { key: "modules", type: "object", tier: "advanced", help: "Per-module settings, keyed by module name (B13). A change restarts only that module; `enabled: false` keeps it stopped." },
  { key: "media.video.maxBytes", type: "integer", tier: "advanced", help: "Maximum stored video bytes, default 512 MiB." },
  { key: "media.video.embedMetadata", type: "boolean", tier: "advanced", help: "Global prompt embedding default, overridden by agent and call preferences." },
  { key: "media.video.adapters.openrouter.model", type: "string", tier: "advanced", help: "Configured video model ID. No image-model fallback." },
  { key: "media.video.adapters.openrouter.textToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts a text prompt for video generation." },
  { key: "media.video.adapters.openrouter.imageToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts a starting image." },
  { key: "media.video.adapters.openrouter.videoToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts an uploaded video for editing or extension." },
  { key: "media.video.adapters.openrouter.durationSeconds", type: "array", tier: "advanced", help: "Inclusive minimum and maximum supported clip duration in seconds." },
  { key: "media.video.adapters.openrouter.resolutions", type: "array", tier: "advanced", help: "Supported provider resolution tiers or pixel dimensions." },
  { key: "media.video.adapters.openrouter.aspects", type: "array", tier: "advanced", help: "Supported aspect ratio strings." },
  { key: "media.video.adapters.openrouter.fps", type: "array", tier: "advanced", help: "Supported output frame rates; omit when not selectable." },
  { key: "media.video.adapters.openrouter.audio", type: "boolean", tier: "advanced", help: "The selected protocol supports an audio generation switch." },
  { key: "media.video.adapters.openrouter.inputSchema", type: "object", tier: "advanced", help: "Published model input properties for fal; Replicate discovers them from the model/version." },
  { key: "media.video.adapters.replicate.model", type: "string", tier: "advanced", help: "Configured video model ID. No image-model fallback." },
  { key: "media.video.adapters.replicate.textToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts a text prompt for video generation." },
  { key: "media.video.adapters.replicate.imageToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts a starting image." },
  { key: "media.video.adapters.replicate.videoToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts an uploaded video for editing or extension." },
  { key: "media.video.adapters.replicate.durationSeconds", type: "array", tier: "advanced", help: "Inclusive minimum and maximum supported clip duration in seconds." },
  { key: "media.video.adapters.replicate.resolutions", type: "array", tier: "advanced", help: "Supported provider resolution tiers or pixel dimensions." },
  { key: "media.video.adapters.replicate.aspects", type: "array", tier: "advanced", help: "Supported aspect ratio strings." },
  { key: "media.video.adapters.replicate.fps", type: "array", tier: "advanced", help: "Supported output frame rates; omit when not selectable." },
  { key: "media.video.adapters.replicate.audio", type: "boolean", tier: "advanced", help: "The selected protocol supports an audio generation switch." },
  { key: "media.video.adapters.replicate.inputSchema", type: "object", tier: "advanced", help: "Published model input properties for fal; Replicate discovers them from the model/version." },
  { key: "media.video.adapters.fal.model", type: "string", tier: "advanced", help: "Configured video model ID. No image-model fallback." },
  { key: "media.video.adapters.fal.textToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts a text prompt for video generation." },
  { key: "media.video.adapters.fal.imageToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts a starting image." },
  { key: "media.video.adapters.fal.videoToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts an uploaded video for editing or extension." },
  { key: "media.video.adapters.fal.durationSeconds", type: "array", tier: "advanced", help: "Inclusive minimum and maximum supported clip duration in seconds." },
  { key: "media.video.adapters.fal.resolutions", type: "array", tier: "advanced", help: "Supported provider resolution tiers or pixel dimensions." },
  { key: "media.video.adapters.fal.aspects", type: "array", tier: "advanced", help: "Supported aspect ratio strings." },
  { key: "media.video.adapters.fal.fps", type: "array", tier: "advanced", help: "Supported output frame rates; omit when not selectable." },
  { key: "media.video.adapters.fal.audio", type: "boolean", tier: "advanced", help: "The selected protocol supports an audio generation switch." },
  { key: "media.video.adapters.fal.inputSchema", type: "object", tier: "advanced", help: "Published model input properties for fal; Replicate discovers them from the model/version." },
  { key: "media.video.adapters.xai.model", type: "string", tier: "advanced", help: "Configured video model ID. No image-model fallback." },
  { key: "media.video.adapters.xai.textToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts a text prompt for video generation." },
  { key: "media.video.adapters.xai.imageToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts a starting image." },
  { key: "media.video.adapters.xai.videoToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts an uploaded video for editing or extension." },
  { key: "media.video.adapters.xai.durationSeconds", type: "array", tier: "advanced", help: "Inclusive minimum and maximum supported clip duration in seconds." },
  { key: "media.video.adapters.xai.resolutions", type: "array", tier: "advanced", help: "Supported provider resolution tiers or pixel dimensions." },
  { key: "media.video.adapters.xai.aspects", type: "array", tier: "advanced", help: "Supported aspect ratio strings." },
  { key: "media.video.adapters.xai.fps", type: "array", tier: "advanced", help: "Supported output frame rates; omit when not selectable." },
  { key: "media.video.adapters.xai.audio", type: "boolean", tier: "advanced", help: "The selected protocol supports an audio generation switch." },
  { key: "media.video.adapters.xai.inputSchema", type: "object", tier: "advanced", help: "Published model input properties for fal; Replicate discovers them from the model/version." },
  { key: "media.video.adapters.openai.model", type: "string", tier: "advanced", help: "Configured video model ID. No image-model fallback." },
  { key: "media.video.adapters.openai.textToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts a text prompt for video generation." },
  { key: "media.video.adapters.openai.imageToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts a starting image." },
  { key: "media.video.adapters.openai.videoToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts an uploaded video for editing or extension." },
  { key: "media.video.adapters.openai.durationSeconds", type: "array", tier: "advanced", help: "Inclusive minimum and maximum supported clip duration in seconds." },
  { key: "media.video.adapters.openai.resolutions", type: "array", tier: "advanced", help: "Supported provider resolution tiers or pixel dimensions." },
  { key: "media.video.adapters.openai.aspects", type: "array", tier: "advanced", help: "Supported aspect ratio strings." },
  { key: "media.video.adapters.openai.fps", type: "array", tier: "advanced", help: "Supported output frame rates; omit when not selectable." },
  { key: "media.video.adapters.openai.audio", type: "boolean", tier: "advanced", help: "The selected protocol supports an audio generation switch." },
  { key: "media.video.adapters.openai.inputSchema", type: "object", tier: "advanced", help: "Published model input properties for fal; Replicate discovers them from the model/version." },
  { key: "media.video.adapters.google.model", type: "string", tier: "advanced", help: "Configured video model ID. No image-model fallback." },
  { key: "media.video.adapters.google.textToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts a text prompt for video generation." },
  { key: "media.video.adapters.google.imageToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts a starting image." },
  { key: "media.video.adapters.google.videoToVideo", type: "boolean", tier: "advanced", help: "The selected model accepts an uploaded video for editing or extension." },
  { key: "media.video.adapters.google.durationSeconds", type: "array", tier: "advanced", help: "Inclusive minimum and maximum supported clip duration in seconds." },
  { key: "media.video.adapters.google.resolutions", type: "array", tier: "advanced", help: "Supported provider resolution tiers or pixel dimensions." },
  { key: "media.video.adapters.google.aspects", type: "array", tier: "advanced", help: "Supported aspect ratio strings." },
  { key: "media.video.adapters.google.fps", type: "array", tier: "advanced", help: "Supported output frame rates; omit when not selectable." },
  { key: "media.video.adapters.google.audio", type: "boolean", tier: "advanced", help: "The selected protocol supports an audio generation switch." },
  { key: "media.video.adapters.google.inputSchema", type: "object", tier: "advanced", help: "Published model input properties for fal; Replicate discovers them from the model/version." },
  { key: "media.adapters.openai.enabled", type: "boolean", tier: "advanced", help: "Unset: on once `apiKeyRef` resolves to a secret. `false` keeps the adapter off whatever the key." },
  { key: "media.adapters.openai.apiKeyRef", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret that holds the API key (a handle, never the key itself). Store the key with `plur1bus secret set <name>`, value on stdin." },
  { key: "media.adapters.openai.baseUrl", type: "string", tier: "advanced", urlCredentials: true, help: "Override the provider endpoint (an absolute http(s) URL, checked when the adapter is built). https only; plain http is accepted for loopback test servers." },
  { key: "media.adapters.openai.model", type: "string", tier: "advanced", help: "Model identifier sent to the provider." },
  { key: "media.adapters.openai.timeoutMs", type: "integer", tier: "advanced", help: "Upper bound for one generation, including polling, in milliseconds." },
  { key: "media.adapters.openai.maxConcurrent", type: "integer", tier: "advanced", help: "How many requests this adapter runs at once; further jobs wait." },
  { key: "media.adapters.google.enabled", type: "boolean", tier: "advanced", help: "Unset: on once `apiKeyRef` resolves to a secret. `false` keeps the adapter off whatever the key." },
  { key: "media.adapters.google.apiKeyRef", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret that holds the API key (a handle, never the key itself). Store the key with `plur1bus secret set <name>`, value on stdin." },
  { key: "media.adapters.google.baseUrl", type: "string", tier: "advanced", urlCredentials: true, help: "Override the provider endpoint (an absolute http(s) URL, checked when the adapter is built). https only; plain http is accepted for loopback test servers." },
  { key: "media.adapters.google.model", type: "string", tier: "advanced", help: "Model identifier sent to the provider." },
  { key: "media.adapters.google.timeoutMs", type: "integer", tier: "advanced", help: "Upper bound for one generation, including polling, in milliseconds." },
  { key: "media.adapters.google.maxConcurrent", type: "integer", tier: "advanced", help: "How many requests this adapter runs at once; further jobs wait." },
  { key: "media.adapters.xai.enabled", type: "boolean", tier: "advanced", help: "Unset: on once `apiKeyRef` resolves to a secret. `false` keeps the adapter off whatever the key." },
  { key: "media.adapters.xai.apiKeyRef", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret that holds the API key (a handle, never the key itself). Store the key with `plur1bus secret set <name>`, value on stdin." },
  { key: "media.adapters.xai.baseUrl", type: "string", tier: "advanced", urlCredentials: true, help: "Override the provider endpoint (an absolute http(s) URL, checked when the adapter is built). https only; plain http is accepted for loopback test servers." },
  { key: "media.adapters.xai.model", type: "string", tier: "advanced", help: "Model identifier sent to the provider." },
  { key: "media.adapters.xai.timeoutMs", type: "integer", tier: "advanced", help: "Upper bound for one generation, including polling, in milliseconds." },
  { key: "media.adapters.xai.maxConcurrent", type: "integer", tier: "advanced", help: "How many requests this adapter runs at once; further jobs wait." },
  { key: "media.adapters.openrouter.enabled", type: "boolean", tier: "advanced", help: "Unset: on once `apiKeyRef` resolves to a secret. `false` keeps the adapter off whatever the key." },
  { key: "media.adapters.openrouter.apiKeyRef", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret that holds the API key (a handle, never the key itself). Store the key with `plur1bus secret set <name>`, value on stdin." },
  { key: "media.adapters.openrouter.baseUrl", type: "string", tier: "advanced", urlCredentials: true, help: "Override the provider endpoint (an absolute http(s) URL, checked when the adapter is built). https only; plain http is accepted for loopback test servers." },
  { key: "media.adapters.openrouter.model", type: "string", tier: "advanced", help: "Model identifier sent to the provider." },
  { key: "media.adapters.openrouter.timeoutMs", type: "integer", tier: "advanced", help: "Upper bound for one generation, including polling, in milliseconds." },
  { key: "media.adapters.openrouter.maxConcurrent", type: "integer", tier: "advanced", help: "How many requests this adapter runs at once; further jobs wait." },
  { key: "media.adapters.replicate.enabled", type: "boolean", tier: "advanced", help: "Unset: on once `apiKeyRef` resolves to a secret. `false` keeps the adapter off whatever the key." },
  { key: "media.adapters.replicate.apiKeyRef", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret that holds the API key (a handle, never the key itself). Store the key with `plur1bus secret set <name>`, value on stdin." },
  { key: "media.adapters.replicate.baseUrl", type: "string", tier: "advanced", urlCredentials: true, help: "Override the provider endpoint (an absolute http(s) URL, checked when the adapter is built). https only; plain http is accepted for loopback test servers." },
  { key: "media.adapters.replicate.model", type: "string", tier: "advanced", help: "Model identifier sent to the provider." },
  { key: "media.adapters.replicate.timeoutMs", type: "integer", tier: "advanced", help: "Upper bound for one generation, including polling, in milliseconds." },
  { key: "media.adapters.replicate.maxConcurrent", type: "integer", tier: "advanced", help: "How many requests this adapter runs at once; further jobs wait." },
  { key: "media.adapters.fal.enabled", type: "boolean", tier: "advanced", help: "Unset: on once `apiKeyRef` resolves to a secret. `false` keeps the adapter off whatever the key." },
  { key: "media.adapters.fal.apiKeyRef", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret that holds the API key (a handle, never the key itself). Store the key with `plur1bus secret set <name>`, value on stdin." },
  { key: "media.adapters.fal.baseUrl", type: "string", tier: "advanced", urlCredentials: true, help: "Override the provider endpoint (an absolute http(s) URL, checked when the adapter is built). https only; plain http is accepted for loopback test servers." },
  { key: "media.adapters.fal.model", type: "string", tier: "advanced", help: "Model identifier sent to the provider." },
  { key: "media.adapters.fal.timeoutMs", type: "integer", tier: "advanced", help: "Upper bound for one generation, including polling, in milliseconds." },
  { key: "media.adapters.fal.maxConcurrent", type: "integer", tier: "advanced", help: "How many requests this adapter runs at once; further jobs wait." },
  { key: "media.adapters.together.enabled", type: "boolean", tier: "advanced", help: "Unset: on once `apiKeyRef` resolves to a secret. `false` keeps the adapter off whatever the key." },
  { key: "media.adapters.together.apiKeyRef", type: "string", tier: "advanced", sensitive: true, help: "Name of the secret that holds the API key (a handle, never the key itself). Store the key with `plur1bus secret set <name>`, value on stdin." },
  { key: "media.adapters.together.baseUrl", type: "string", tier: "advanced", urlCredentials: true, help: "Override the provider endpoint (an absolute http(s) URL, checked when the adapter is built). https only; plain http is accepted for loopback test servers." },
  { key: "media.adapters.together.model", type: "string", tier: "advanced", help: "Model identifier sent to the provider." },
  { key: "media.adapters.together.timeoutMs", type: "integer", tier: "advanced", help: "Upper bound for one generation, including polling, in milliseconds." },
  { key: "media.adapters.together.maxConcurrent", type: "integer", tier: "advanced", help: "How many requests this adapter runs at once; further jobs wait." },
  { key: "media.adapters.drawthings.enabled", type: "boolean", tier: "advanced", help: "Use Draw Things for image generation." },
  { key: "media.adapters.drawthings.host", type: "string", tier: "advanced", help: "Host of the Draw Things API. A host other than loopback also needs `allowLan`." },
  { key: "media.adapters.drawthings.port", type: "integer", tier: "advanced", help: "Port of the Draw Things API." },
  { key: "media.adapters.drawthings.allowLan", type: "boolean", tier: "advanced", help: "Allow a private-network host (LAN, Tailscale). The traffic is plain http and carries no key." },
  { key: "media.adapters.drawthings.model", type: "string", tier: "advanced", help: "Model file name as shown in Draw Things." },
  { key: "media.adapters.drawthings.timeoutMs", type: "integer", tier: "advanced", help: "Upper bound for one generation in milliseconds." },
  { key: "media.adapters.drawthings.maxConcurrent", type: "integer", tier: "advanced", help: "How many requests run at once; the app renders one at a time." },
  { key: "media.adapters.coreml.enabled", type: "boolean", tier: "advanced", help: "Use the Core ML helper for image generation." },
  { key: "media.adapters.coreml.binary", type: "string", tier: "advanced", help: "Absolute path of the `media-coreml` executable." },
  { key: "media.adapters.coreml.modelsDir", type: "string", tier: "advanced", help: "Directory with compiled Core ML model folders (split-einsum or original)." },
  { key: "media.adapters.coreml.model", type: "string", tier: "advanced", help: "Name of a model folder inside `modelsDir`." },
  { key: "media.adapters.coreml.computeUnits", type: "string", tier: "advanced", help: "Where inference runs. `auto` lets the helper choose from the model's attention variant (split-einsum: Neural Engine, original: GPU)." },
  { key: "media.adapters.coreml.scheduler", type: "string", tier: "advanced", help: "Diffusion scheduler name understood by the helper; unset uses the helper default." },
  { key: "media.adapters.coreml.timeoutMs", type: "integer", tier: "advanced", help: "Upper bound for one generation in milliseconds." },
  { key: "appleFm", type: "object", tier: "advanced", help: "Use Apple's on-device model for small decisions and short summaries on supported Macs." },
  { key: "appleFm.enabled", type: "boolean", tier: "advanced", help: "Enable Apple Foundation Models after Apple Intelligence is ready and the model licence has been accepted." },
];

// Structural policy uses the shared schema format, retaining public members, unknown-member rules and reference definitions.
// It describes values without adding editable widgets or palette targets.
export const CONFIG_POLICY_SCHEMA: ConfigSchemaNode = {
  "type": "object",
  "required": [
    "schemaVersion"
  ],
  "x-secret-reference-policy": {
    "storeNamePattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
    "envNamePattern": "^[A-Za-z_][A-Za-z0-9_]*$",
    "tokenPrefixPattern": "(?:^|[/:.])(?:sk[-_]|gh[pousr]_|github_pat_|xox)",
    "maxNameLength": 96,
    "entropyMinLength": 32,
    "entropyMinBits": 4.5,
    "hexMinLength": 32,
    "hexMinEntropyBits": 3
  },
  "x-unknown-members": "sensitive",
  "properties": {
    "dreams": {
      "type": "object",
      "properties": {
        "learn": {
          "type": "object",
          "properties": {
            "windowDays": {
              "type": "integer"
            },
            "checkpointDays": {
              "type": "integer"
            },
            "maxSessions": {
              "type": "integer"
            },
            "maxTokens": {
              "type": "integer"
            },
            "agents": {
              "type": "object",
              "additionalProperties": {
                "type": "object",
                "properties": {
                  "enabled": {
                    "type": "boolean"
                  },
                  "owner": {
                    "type": "string",
                    "maxLength": 128
                  },
                  "agentId": {
                    "type": "string",
                    "maxLength": 128
                  },
                  "focus": {
                    "type": "string",
                    "maxLength": 4000
                  }
                },
                "additionalProperties": false
              }
            },
            "projects": {
              "type": "object",
              "additionalProperties": {
                "type": "object",
                "properties": {
                  "enabled": {
                    "type": "boolean"
                  },
                  "owner": {
                    "type": "string",
                    "maxLength": 128
                  },
                  "agentId": {
                    "type": "string",
                    "maxLength": 128
                  },
                  "focus": {
                    "type": "string",
                    "maxLength": 4000
                  }
                },
                "additionalProperties": false
              }
            },
            "installation": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "owner": {
                  "type": "string",
                  "maxLength": 128
                },
                "agentId": {
                  "type": "string",
                  "maxLength": 128
                },
                "focus": {
                  "type": "string",
                  "maxLength": 4000
                }
              },
              "additionalProperties": false
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "import": {
      "type": "object",
      "required": [],
      "properties": {
        "ssh": {
          "type": "object",
          "required": [],
          "properties": {
            "connections": {
              "type": "object",
              "additionalProperties": {
                "type": "object",
                "required": [
                  "host",
                  "user",
                  "roots",
                  "port",
                  "allowPrivate"
                ],
                "properties": {
                  "host": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 253
                  },
                  "port": {
                    "type": "integer"
                  },
                  "user": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 128
                  },
                  "roots": {
                    "type": "array",
                    "items": {
                      "type": "string",
                      "minLength": 1,
                      "maxLength": 4096
                    }
                  },
                  "allowPrivate": {
                    "type": "boolean"
                  },
                  "hostKey": {
                    "type": "object",
                    "required": [
                      "sha256"
                    ],
                    "properties": {
                      "sha256": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": 50,
                        "pattern": "^SHA256:[A-Za-z0-9+/]{43}$"
                      },
                      "algorithm": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": 128
                      }
                    },
                    "additionalProperties": false
                  }
                },
                "additionalProperties": false
              }
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "collaboration": {
      "type": "object",
      "properties": {
        "fanoutEnabled": {
          "type": "boolean"
        },
        "teams": {
          "type": "object",
          "properties": {
            "enabled": {
              "type": "boolean"
            },
            "capacity": {
              "type": "object",
              "properties": {
                "coresPerWriter": {
                  "type": "integer"
                },
                "memoryPerWriter": {
                  "type": "integer"
                },
                "maxWriters": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "disk": {
              "type": "object",
              "properties": {
                "minFreeBytes": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "approval": {
              "type": "object",
              "required": [],
              "properties": {
                "auto": {
                  "type": "boolean"
                }
              },
              "additionalProperties": false
            },
            "closedPaths": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256,
                "pattern": "^(?:[A-Za-z0-9_.@+\\-]+|\\*|\\*\\*)(?:/(?:[A-Za-z0-9_.@+\\-]+|\\*|\\*\\*))*$"
              }
            },
            "deployBranches": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              }
            }
          },
          "additionalProperties": false
        },
        "limits": {
          "type": "object",
          "properties": {
            "readHelpers": {
              "type": "object",
              "properties": {
                "perTurn": {
                  "type": "integer"
                },
                "depth": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "writers": {
              "type": "object",
              "properties": {
                "perProject": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "consults": {
              "type": "object",
              "properties": {
                "perPairPerTurn": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "workTokens": {
              "type": "integer"
            },
            "taskClasses": {
              "type": "object",
              "properties": {
                "consult": {
                  "type": "object",
                  "properties": {
                    "rounds": {
                      "type": "integer"
                    },
                    "wallTimeMs": {
                      "type": "integer"
                    },
                    "stallTimeMs": {
                      "type": "integer"
                    }
                  },
                  "additionalProperties": false
                },
                "research": {
                  "type": "object",
                  "properties": {
                    "rounds": {
                      "type": "integer"
                    },
                    "wallTimeMs": {
                      "type": "integer"
                    },
                    "stallTimeMs": {
                      "type": "integer"
                    }
                  },
                  "additionalProperties": false
                },
                "review": {
                  "type": "object",
                  "properties": {
                    "rounds": {
                      "type": "integer"
                    },
                    "wallTimeMs": {
                      "type": "integer"
                    },
                    "stallTimeMs": {
                      "type": "integer"
                    }
                  },
                  "additionalProperties": false
                },
                "code-small": {
                  "type": "object",
                  "properties": {
                    "rounds": {
                      "type": "integer"
                    },
                    "wallTimeMs": {
                      "type": "integer"
                    },
                    "stallTimeMs": {
                      "type": "integer"
                    }
                  },
                  "additionalProperties": false
                },
                "code-large": {
                  "type": "object",
                  "properties": {
                    "rounds": {
                      "type": "integer"
                    },
                    "wallTimeMs": {
                      "type": "integer"
                    },
                    "stallTimeMs": {
                      "type": "integer"
                    }
                  },
                  "additionalProperties": false
                }
              },
              "additionalProperties": false
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "approvals": {
      "type": "object",
      "properties": {
        "maxGrantDays": {
          "type": "integer"
        },
        "requireOsConfirmation": {
          "type": "boolean"
        }
      },
      "additionalProperties": false
    },
    "breakglass": {
      "type": "object",
      "properties": {
        "reasonMinChars": {
          "type": "integer"
        },
        "reasonMaxChars": {
          "type": "integer"
        },
        "maxWindowMinutes": {
          "type": "integer"
        }
      },
      "additionalProperties": false
    },
    "inbox": {
      "type": "object",
      "properties": {
        "retention": {
          "type": "object",
          "properties": {
            "days": {
              "type": "integer"
            },
            "maxEntries": {
              "type": "integer"
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "containers": {
      "type": "object",
      "properties": {
        "runtime": {
          "enum": [
            "auto",
            "apple",
            "docker"
          ]
        },
        "image": {
          "type": "string",
          "minLength": 1,
          "maxLength": 512
        },
        "stateVolume": {
          "type": "string",
          "pattern": "^[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$"
        },
        "bindAddress": {
          "type": "string",
          "anyOf": [
            {
              "type": "string",
              "maxLength": 15
            },
            {
              "type": "string",
              "maxLength": 45
            }
          ]
        },
        "apiPort": {
          "type": "integer"
        },
        "healthTimeoutMs": {
          "type": "integer"
        }
      },
      "additionalProperties": false
    },
    "sidecars": {
      "type": "object",
      "additionalProperties": {
        "type": "object",
        "properties": {
          "mode": {
            "enum": [
              "bundled",
              "remote",
              "off"
            ]
          },
          "url": {
            "type": "string",
            "maxLength": 2048,
            "pattern": "^(https?|valkey|redis)://[^/@#]+(?:/[^#]*)?$",
            "x-url-credentials": true
          },
          "caBundle": {
            "type": "string",
            "minLength": 1,
            "maxLength": 65536
          },
          "fingerprint": {
            "type": "string",
            "pattern": "^sha256:[0-9a-f]{64}$"
          },
          "timeoutMs": {
            "type": "integer"
          }
        },
        "additionalProperties": false,
        "allOf": [
          {},
          {}
        ]
      }
    },
    "remote": {
      "type": "object",
      "properties": {
        "publish": {
          "type": "string",
          "enum": [
            "local",
            "tailnet",
            "network"
          ]
        },
        "tls": {
          "type": "string",
          "enum": [
            "self-signed",
            "company-ca"
          ]
        },
        "publicOrigin": {
          "type": "string",
          "maxLength": 512,
          "x-url-credentials": true
        },
        "bind": {
          "type": "object",
          "properties": {
            "address": {
              "type": "string",
              "maxLength": 128
            },
            "port": {
              "type": "integer"
            },
            "allowPublicInterface": {
              "type": "boolean"
            }
          },
          "additionalProperties": false
        },
        "allowSubnets": {
          "type": "array",
          "items": {
            "type": "string",
            "maxLength": 64
          }
        },
        "noticeAck": {
          "type": "object",
          "required": [
            "by",
            "at",
            "version"
          ],
          "properties": {
            "by": {
              "type": "string",
              "minLength": 1,
              "maxLength": 128
            },
            "at": {
              "type": "integer"
            },
            "version": {
              "type": "integer",
              "const": 1
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "$schema": {
      "type": "string",
      "maxLength": 2048
    },
    "activity": {
      "type": "object",
      "properties": {
        "maxEntries": {
          "type": "integer"
        }
      },
      "additionalProperties": false
    },
    "schemaVersion": {
      "const": 1
    },
    "tools": {
      "type": "object",
      "properties": {
        "sandbox": {
          "type": "object",
          "properties": {
            "maxTasks": {
              "type": "integer"
            },
            "required": {
              "type": "boolean"
            }
          },
          "additionalProperties": false
        },
        "hostctl": {
          "type": "object",
          "properties": {
            "enabled": {
              "type": "boolean"
            },
            "shell": {
              "type": "object",
              "properties": {
                "allowed": {
                  "type": "boolean"
                },
                "default": {
                  "type": "string",
                  "enum": [
                    "bash",
                    "zsh",
                    "pwsh"
                  ]
                }
              },
              "additionalProperties": false
            },
            "exec": {
              "type": "object",
              "properties": {
                "timeoutMs": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "output": {
              "type": "object",
              "properties": {
                "maxBytes": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "env": {
              "type": "object",
              "properties": {
                "allow": {
                  "type": "array",
                  "items": {
                    "type": "string",
                    "maxLength": 128
                  }
                }
              },
              "additionalProperties": false
            },
            "denyPatterns": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 1024
              }
            },
            "search": {
              "type": "object",
              "properties": {
                "maxResults": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "core": {
      "type": "object",
      "properties": {
        "webHandoffBaseUrl": {
          "type": "string",
          "maxLength": 2048,
          "pattern": "^(?:$|https://[^/?#@]+(?:/[^?#]*)?|http://(?:127\\.0\\.0\\.1|\\[::1\\]|localhost)(?::[0-9]{1,5})?(?:/[^?#]*)?)$",
          "x-url-credentials": true
        },
        "logLevel": {
          "enum": [
            "debug",
            "info",
            "warn",
            "error"
          ]
        },
        "impl": {
          "enum": [
            "ts",
            "rust"
          ]
        },
        "recall": {
          "type": "object",
          "properties": {
            "softBudgetMs": {
              "type": "integer"
            },
            "hardBudgetMs": {
              "type": "integer"
            },
            "capChars": {
              "type": "integer"
            }
          },
          "additionalProperties": false
        },
        "capture": {
          "type": "object",
          "properties": {
            "waitMs": {
              "type": "integer"
            }
          },
          "additionalProperties": false
        },
        "shutdownBudgetMs": {
          "type": "integer"
        }
      },
      "additionalProperties": false
    },
    "supervisor": {
      "type": "object",
      "properties": {
        "graceMs": {
          "type": "integer"
        },
        "healthIntervalMs": {
          "type": "integer"
        },
        "maxCores": {
          "type": "integer"
        }
      },
      "additionalProperties": false
    },
    "metrics": {
      "type": "object",
      "properties": {
        "enabled": {
          "type": "boolean"
        },
        "port": {
          "type": "integer"
        }
      },
      "additionalProperties": false
    },
    "logs": {
      "type": "object",
      "properties": {
        "maxBytes": {
          "type": "integer"
        },
        "keep": {
          "type": "integer"
        },
        "otlp": {
          "type": "object",
          "properties": {
            "endpoint": {
              "type": "string",
              "x-url-credentials": true
            },
            "headers": {
              "type": "object",
              "x-sensitive": true,
              "additionalProperties": {
                "type": "string"
              }
            }
          }
        }
      },
      "additionalProperties": false
    },
    "agents": {
      "type": "object",
      "additionalProperties": {
        "type": "object",
        "properties": {
          "coding": {
            "type": "boolean"
          },
          "behaviour": {
            "type": "object",
            "properties": {
              "default": {
                "type": "object",
                "properties": {
                  "reply": {
                    "type": "object",
                    "properties": {
                      "policy": {
                        "type": "string",
                        "enum": [
                          "always",
                          "on-mention",
                          "never"
                        ]
                      }
                    },
                    "additionalProperties": false
                  },
                  "memory": {
                    "type": "object",
                    "properties": {
                      "capture": {
                        "type": "string",
                        "enum": [
                          "full",
                          "provenance-only",
                          "none"
                        ]
                      },
                      "allowedScopes": {
                        "type": "array",
                        "items": {
                          "enum": [
                            "agent-private",
                            "workspace",
                            "user"
                          ]
                        }
                      },
                      "captureOtherSpeakers": {
                        "type": "boolean"
                      },
                      "requireLinkedPrincipalForUserScope": {
                        "type": "boolean"
                      }
                    },
                    "additionalProperties": false
                  },
                  "commands": {
                    "type": "object",
                    "properties": {
                      "allow": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      },
                      "deny": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      }
                    },
                    "additionalProperties": false
                  },
                  "tools": {
                    "type": "object",
                    "properties": {
                      "allow": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      },
                      "deny": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      }
                    },
                    "additionalProperties": false
                  },
                  "capabilities": {
                    "type": "object",
                    "properties": {
                      "allow": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      },
                      "deny": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      }
                    },
                    "additionalProperties": false
                  },
                  "rateLimits": {
                    "type": "object",
                    "properties": {
                      "repliesPerHour": {
                        "type": "integer"
                      },
                      "editsPerMinute": {
                        "type": "integer"
                      },
                      "maxReplyChars": {
                        "type": "integer"
                      }
                    },
                    "additionalProperties": false
                  }
                },
                "additionalProperties": false
              },
              "direct": {
                "type": "object",
                "properties": {
                  "reply": {
                    "type": "object",
                    "properties": {
                      "policy": {
                        "type": "string",
                        "enum": [
                          "always",
                          "on-mention",
                          "never"
                        ]
                      }
                    },
                    "additionalProperties": false
                  },
                  "memory": {
                    "type": "object",
                    "properties": {
                      "capture": {
                        "type": "string",
                        "enum": [
                          "full",
                          "provenance-only",
                          "none"
                        ]
                      },
                      "allowedScopes": {
                        "type": "array",
                        "items": {
                          "enum": [
                            "agent-private",
                            "workspace",
                            "user"
                          ]
                        }
                      },
                      "captureOtherSpeakers": {
                        "type": "boolean"
                      },
                      "requireLinkedPrincipalForUserScope": {
                        "type": "boolean"
                      }
                    },
                    "additionalProperties": false
                  },
                  "commands": {
                    "type": "object",
                    "properties": {
                      "allow": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      },
                      "deny": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      }
                    },
                    "additionalProperties": false
                  },
                  "tools": {
                    "type": "object",
                    "properties": {
                      "allow": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      },
                      "deny": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      }
                    },
                    "additionalProperties": false
                  },
                  "capabilities": {
                    "type": "object",
                    "properties": {
                      "allow": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      },
                      "deny": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      }
                    },
                    "additionalProperties": false
                  },
                  "rateLimits": {
                    "type": "object",
                    "properties": {
                      "repliesPerHour": {
                        "type": "integer"
                      },
                      "editsPerMinute": {
                        "type": "integer"
                      },
                      "maxReplyChars": {
                        "type": "integer"
                      }
                    },
                    "additionalProperties": false
                  }
                },
                "additionalProperties": false
              },
              "group": {
                "type": "object",
                "properties": {
                  "reply": {
                    "type": "object",
                    "properties": {
                      "policy": {
                        "type": "string",
                        "enum": [
                          "always",
                          "on-mention",
                          "never"
                        ]
                      }
                    },
                    "additionalProperties": false
                  },
                  "memory": {
                    "type": "object",
                    "properties": {
                      "capture": {
                        "type": "string",
                        "enum": [
                          "full",
                          "provenance-only",
                          "none"
                        ]
                      },
                      "allowedScopes": {
                        "type": "array",
                        "items": {
                          "enum": [
                            "agent-private",
                            "workspace",
                            "user"
                          ]
                        }
                      },
                      "captureOtherSpeakers": {
                        "type": "boolean"
                      },
                      "requireLinkedPrincipalForUserScope": {
                        "type": "boolean"
                      }
                    },
                    "additionalProperties": false
                  },
                  "commands": {
                    "type": "object",
                    "properties": {
                      "allow": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      },
                      "deny": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      }
                    },
                    "additionalProperties": false
                  },
                  "tools": {
                    "type": "object",
                    "properties": {
                      "allow": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      },
                      "deny": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      }
                    },
                    "additionalProperties": false
                  },
                  "capabilities": {
                    "type": "object",
                    "properties": {
                      "allow": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      },
                      "deny": {
                        "type": "array",
                        "items": {
                          "type": "string",
                          "minLength": 1,
                          "maxLength": 128,
                          "pattern": "^[a-zA-Z0-9_.*/-]+$"
                        }
                      }
                    },
                    "additionalProperties": false
                  },
                  "rateLimits": {
                    "type": "object",
                    "properties": {
                      "repliesPerHour": {
                        "type": "integer"
                      },
                      "editsPerMinute": {
                        "type": "integer"
                      },
                      "maxReplyChars": {
                        "type": "integer"
                      }
                    },
                    "additionalProperties": false
                  }
                },
                "additionalProperties": false
              },
              "byChannelKind": {
                "type": "object",
                "additionalProperties": {
                  "type": "object",
                  "properties": {
                    "reply": {
                      "type": "object",
                      "properties": {
                        "policy": {
                          "type": "string",
                          "enum": [
                            "always",
                            "on-mention",
                            "never"
                          ]
                        }
                      },
                      "additionalProperties": false
                    },
                    "memory": {
                      "type": "object",
                      "properties": {
                        "capture": {
                          "type": "string",
                          "enum": [
                            "full",
                            "provenance-only",
                            "none"
                          ]
                        },
                        "allowedScopes": {
                          "type": "array",
                          "items": {
                            "enum": [
                              "agent-private",
                              "workspace",
                              "user"
                            ]
                          }
                        },
                        "captureOtherSpeakers": {
                          "type": "boolean"
                        },
                        "requireLinkedPrincipalForUserScope": {
                          "type": "boolean"
                        }
                      },
                      "additionalProperties": false
                    },
                    "commands": {
                      "type": "object",
                      "properties": {
                        "allow": {
                          "type": "array",
                          "items": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 128,
                            "pattern": "^[a-zA-Z0-9_.*/-]+$"
                          }
                        },
                        "deny": {
                          "type": "array",
                          "items": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 128,
                            "pattern": "^[a-zA-Z0-9_.*/-]+$"
                          }
                        }
                      },
                      "additionalProperties": false
                    },
                    "tools": {
                      "type": "object",
                      "properties": {
                        "allow": {
                          "type": "array",
                          "items": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 128,
                            "pattern": "^[a-zA-Z0-9_.*/-]+$"
                          }
                        },
                        "deny": {
                          "type": "array",
                          "items": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 128,
                            "pattern": "^[a-zA-Z0-9_.*/-]+$"
                          }
                        }
                      },
                      "additionalProperties": false
                    },
                    "capabilities": {
                      "type": "object",
                      "properties": {
                        "allow": {
                          "type": "array",
                          "items": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 128,
                            "pattern": "^[a-zA-Z0-9_.*/-]+$"
                          }
                        },
                        "deny": {
                          "type": "array",
                          "items": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 128,
                            "pattern": "^[a-zA-Z0-9_.*/-]+$"
                          }
                        }
                      },
                      "additionalProperties": false
                    },
                    "rateLimits": {
                      "type": "object",
                      "properties": {
                        "repliesPerHour": {
                          "type": "integer"
                        },
                        "editsPerMinute": {
                          "type": "integer"
                        },
                        "maxReplyChars": {
                          "type": "integer"
                        }
                      },
                      "additionalProperties": false
                    }
                  },
                  "additionalProperties": false
                }
              },
              "byBotConnection": {
                "type": "object",
                "additionalProperties": {
                  "type": "object",
                  "properties": {
                    "reply": {
                      "type": "object",
                      "properties": {
                        "policy": {
                          "type": "string",
                          "enum": [
                            "always",
                            "on-mention",
                            "never"
                          ]
                        }
                      },
                      "additionalProperties": false
                    },
                    "memory": {
                      "type": "object",
                      "properties": {
                        "capture": {
                          "type": "string",
                          "enum": [
                            "full",
                            "provenance-only",
                            "none"
                          ]
                        },
                        "allowedScopes": {
                          "type": "array",
                          "items": {
                            "enum": [
                              "agent-private",
                              "workspace",
                              "user"
                            ]
                          }
                        },
                        "captureOtherSpeakers": {
                          "type": "boolean"
                        },
                        "requireLinkedPrincipalForUserScope": {
                          "type": "boolean"
                        }
                      },
                      "additionalProperties": false
                    },
                    "commands": {
                      "type": "object",
                      "properties": {
                        "allow": {
                          "type": "array",
                          "items": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 128,
                            "pattern": "^[a-zA-Z0-9_.*/-]+$"
                          }
                        },
                        "deny": {
                          "type": "array",
                          "items": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 128,
                            "pattern": "^[a-zA-Z0-9_.*/-]+$"
                          }
                        }
                      },
                      "additionalProperties": false
                    },
                    "tools": {
                      "type": "object",
                      "properties": {
                        "allow": {
                          "type": "array",
                          "items": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 128,
                            "pattern": "^[a-zA-Z0-9_.*/-]+$"
                          }
                        },
                        "deny": {
                          "type": "array",
                          "items": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 128,
                            "pattern": "^[a-zA-Z0-9_.*/-]+$"
                          }
                        }
                      },
                      "additionalProperties": false
                    },
                    "capabilities": {
                      "type": "object",
                      "properties": {
                        "allow": {
                          "type": "array",
                          "items": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 128,
                            "pattern": "^[a-zA-Z0-9_.*/-]+$"
                          }
                        },
                        "deny": {
                          "type": "array",
                          "items": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 128,
                            "pattern": "^[a-zA-Z0-9_.*/-]+$"
                          }
                        }
                      },
                      "additionalProperties": false
                    },
                    "rateLimits": {
                      "type": "object",
                      "properties": {
                        "repliesPerHour": {
                          "type": "integer"
                        },
                        "editsPerMinute": {
                          "type": "integer"
                        },
                        "maxReplyChars": {
                          "type": "integer"
                        }
                      },
                      "additionalProperties": false
                    }
                  },
                  "additionalProperties": false
                }
              }
            },
            "additionalProperties": false
          },
          "voice": {
            "type": "object",
            "required": [],
            "properties": {
              "language": {
                "enum": [
                  "de",
                  "en"
                ]
              },
              "profile": {
                "enum": [
                  "fast",
                  "quality"
                ]
              },
              "enabled": {
                "type": "boolean"
              },
              "endpointingMs": {
                "type": "integer"
              },
              "speculative": {
                "type": "boolean"
              },
              "ackSound": {
                "type": "boolean"
              },
              "features": {
                "type": "object",
                "required": [],
                "properties": {
                  "autoRecall": {
                    "type": "object",
                    "required": [
                      "mode"
                    ],
                    "properties": {
                      "mode": {
                        "enum": [
                          "on",
                          "deferred",
                          "off",
                          "reduced"
                        ]
                      },
                      "maxMs": {
                        "type": "integer"
                      }
                    },
                    "additionalProperties": false
                  },
                  "promptEnrichment": {
                    "type": "object",
                    "required": [
                      "mode"
                    ],
                    "properties": {
                      "mode": {
                        "enum": [
                          "on",
                          "deferred",
                          "off",
                          "reduced"
                        ]
                      },
                      "maxMs": {
                        "type": "integer"
                      }
                    },
                    "additionalProperties": false
                  },
                  "reranker": {
                    "type": "object",
                    "required": [
                      "mode"
                    ],
                    "properties": {
                      "mode": {
                        "enum": [
                          "on",
                          "deferred",
                          "off",
                          "reduced"
                        ]
                      },
                      "maxMs": {
                        "type": "integer"
                      }
                    },
                    "additionalProperties": false
                  },
                  "decisionService": {
                    "type": "object",
                    "required": [
                      "mode"
                    ],
                    "properties": {
                      "mode": {
                        "enum": [
                          "on",
                          "deferred",
                          "off",
                          "reduced"
                        ]
                      },
                      "maxMs": {
                        "type": "integer"
                      }
                    },
                    "additionalProperties": false
                  },
                  "postTurnRefine": {
                    "type": "object",
                    "required": [
                      "mode"
                    ],
                    "properties": {
                      "mode": {
                        "enum": [
                          "on",
                          "deferred",
                          "off",
                          "reduced"
                        ]
                      },
                      "maxMs": {
                        "type": "integer"
                      }
                    },
                    "additionalProperties": false
                  },
                  "memoryWrite": {
                    "type": "object",
                    "required": [
                      "mode"
                    ],
                    "properties": {
                      "mode": {
                        "enum": [
                          "on",
                          "deferred",
                          "off",
                          "reduced"
                        ]
                      },
                      "maxMs": {
                        "type": "integer"
                      }
                    },
                    "additionalProperties": false
                  },
                  "compaction": {
                    "type": "object",
                    "required": [
                      "mode"
                    ],
                    "properties": {
                      "mode": {
                        "enum": [
                          "on",
                          "deferred",
                          "off",
                          "reduced"
                        ]
                      },
                      "maxMs": {
                        "type": "integer"
                      }
                    },
                    "additionalProperties": false
                  },
                  "toolSchemas": {
                    "type": "object",
                    "required": [
                      "mode"
                    ],
                    "properties": {
                      "mode": {
                        "enum": [
                          "on",
                          "deferred",
                          "off",
                          "reduced"
                        ]
                      },
                      "maxMs": {
                        "type": "integer"
                      }
                    },
                    "additionalProperties": false
                  }
                },
                "additionalProperties": false
              }
            },
            "additionalProperties": false
          },
          "privacy": {
            "type": "object",
            "properties": {
              "localOnly": {
                "type": "boolean"
              }
            },
            "additionalProperties": false
          },
          "memoryExposure": {
            "type": "object",
            "properties": {
              "collab": {
                "type": "object",
                "properties": {
                  "recall": {
                    "type": "object",
                    "properties": {
                      "workspace": {
                        "type": "boolean"
                      },
                      "user": {
                        "type": "boolean"
                      },
                      "agentPrivate": {
                        "type": "boolean"
                      }
                    },
                    "additionalProperties": false
                  },
                  "capture": {
                    "type": "boolean"
                  }
                },
                "additionalProperties": false
              },
              "mcp": {
                "type": "object",
                "properties": {
                  "recall": {
                    "type": "object",
                    "properties": {
                      "workspace": {
                        "type": "boolean"
                      },
                      "user": {
                        "type": "boolean"
                      },
                      "agentPrivate": {
                        "type": "boolean"
                      }
                    },
                    "additionalProperties": false
                  },
                  "capture": {
                    "type": "boolean"
                  }
                },
                "additionalProperties": false
              },
              "a2a": {
                "type": "object",
                "properties": {
                  "recall": {
                    "type": "object",
                    "properties": {
                      "workspace": {
                        "type": "boolean"
                      },
                      "user": {
                        "type": "boolean"
                      },
                      "agentPrivate": {
                        "type": "boolean"
                      }
                    },
                    "additionalProperties": false
                  },
                  "capture": {
                    "type": "boolean"
                  }
                },
                "additionalProperties": false
              }
            },
            "additionalProperties": false
          },
          "persona": {
            "type": "string",
            "maxLength": 4000
          },
          "toolUse": {
            "type": "object",
            "properties": {
              "mode": {
                "enum": [
                  "auto",
                  "prefer",
                  "require-first"
                ]
              }
            },
            "additionalProperties": false
          },
          "modelPolicy": {
            "type": "object",
            "properties": {
              "mode": {
                "enum": [
                  "fixed",
                  "auto"
                ]
              },
              "tiers": {
                "type": "array",
                "items": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 128,
                  "pattern": "\\S"
                }
              },
              "perTurn": {
                "type": "boolean"
              }
            },
            "additionalProperties": false,
            "allOf": [
              {}
            ]
          },
          "model": {
            "type": "string",
            "minLength": 1,
            "maxLength": 128
          },
          "engine": {
            "type": "object",
            "required": [
              "kind",
              "connector"
            ],
            "properties": {
              "kind": {
                "const": "external"
              },
              "connector": {
                "enum": [
                  "claude-code",
                  "codex",
                  "goose",
                  "agy"
                ]
              },
              "maxTurns": {
                "type": "integer"
              },
              "timeoutMs": {
                "type": "integer"
              }
            },
            "additionalProperties": false
          },
          "channels": {
            "type": "array",
            "items": {
              "type": "string",
              "minLength": 1,
              "maxLength": 32
            }
          },
          "createdAt": {
            "type": "string",
            "maxLength": 64
          },
          "displayName": {
            "type": "string",
            "maxLength": 128
          },
          "skills": {
            "type": "object",
            "properties": {
              "blocked": {
                "type": "array",
                "items": {
                  "type": "string",
                  "maxLength": 128
                }
              },
              "pinned": {
                "type": "array",
                "items": {
                  "type": "string",
                  "maxLength": 128
                }
              },
              "applyAt": {
                "enum": [
                  "next-turn",
                  "next-session"
                ]
              }
            },
            "additionalProperties": false
          },
          "memory": {
            "type": "object",
            "properties": {
              "mediaEmbedding": {
                "type": "object",
                "properties": {
                  "enabled": {
                    "type": "boolean"
                  },
                  "provider": {
                    "type": "string",
                    "maxLength": 128
                  },
                  "privacyAck": {
                    "type": "object",
                    "required": [
                      "provider",
                      "acknowledgedAt",
                      "by"
                    ],
                    "properties": {
                      "provider": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": 128
                      },
                      "acknowledgedAt": {
                        "type": "string",
                        "maxLength": 64
                      },
                      "by": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": 256
                      },
                      "endpoint": {
                        "type": "string",
                        "maxLength": 2048,
                        "x-url-credentials": true
                      }
                    },
                    "additionalProperties": false
                  },
                  "model": {
                    "type": "string",
                    "maxLength": 256
                  },
                  "dimensions": {
                    "type": "integer"
                  },
                  "modalities": {
                    "type": "array",
                    "items": {
                      "type": "string",
                      "enum": [
                        "image",
                        "video",
                        "audio"
                      ]
                    }
                  },
                  "image": {
                    "type": "object",
                    "properties": {
                      "softTokens": {
                        "type": "integer",
                        "x-sensitive": false
                      }
                    },
                    "additionalProperties": false
                  },
                  "dtypes": {
                    "type": "object",
                    "properties": {
                      "linux-x64": {
                        "type": "object",
                        "properties": {
                          "text": {
                            "type": "string",
                            "enum": [
                              "q8"
                            ]
                          },
                          "vision": {
                            "type": "string",
                            "enum": [
                              "q8"
                            ]
                          },
                          "audio": {
                            "type": "string",
                            "enum": [
                              "q8"
                            ]
                          }
                        },
                        "additionalProperties": false
                      },
                      "linux-arm64": {
                        "type": "object",
                        "properties": {
                          "text": {
                            "type": "string",
                            "enum": [
                              "q8"
                            ]
                          },
                          "vision": {
                            "type": "string",
                            "enum": [
                              "q8"
                            ]
                          },
                          "audio": {
                            "type": "string",
                            "enum": [
                              "q8"
                            ]
                          }
                        },
                        "additionalProperties": false
                      },
                      "darwin-arm64": {
                        "type": "object",
                        "properties": {
                          "text": {
                            "type": "string",
                            "enum": [
                              "q8"
                            ]
                          },
                          "vision": {
                            "type": "string",
                            "enum": [
                              "q8"
                            ]
                          },
                          "audio": {
                            "type": "string",
                            "enum": [
                              "q8"
                            ]
                          }
                        },
                        "additionalProperties": false
                      },
                      "win32-x64": {
                        "type": "object",
                        "properties": {
                          "text": {
                            "type": "string",
                            "enum": [
                              "q8"
                            ]
                          },
                          "vision": {
                            "type": "string",
                            "enum": [
                              "q8"
                            ]
                          },
                          "audio": {
                            "type": "string",
                            "enum": [
                              "q8"
                            ]
                          }
                        },
                        "additionalProperties": false
                      },
                      "win32-arm64": {
                        "type": "object",
                        "properties": {
                          "text": {
                            "type": "string",
                            "enum": [
                              "q8"
                            ]
                          },
                          "vision": {
                            "type": "string",
                            "enum": [
                              "q8"
                            ]
                          },
                          "audio": {
                            "type": "string",
                            "enum": [
                              "q8"
                            ]
                          }
                        },
                        "additionalProperties": false
                      }
                    },
                    "additionalProperties": false
                  },
                  "video": {
                    "type": "object",
                    "properties": {
                      "segmentSec": {
                        "type": "integer"
                      },
                      "maxFrames": {
                        "type": "integer"
                      },
                      "sceneDetect": {
                        "type": "boolean"
                      },
                      "softTokens": {
                        "type": "integer",
                        "x-sensitive": false
                      }
                    },
                    "additionalProperties": false
                  },
                  "audio": {
                    "type": "object",
                    "properties": {
                      "segmentSec": {
                        "type": "integer"
                      },
                      "maxSeconds": {
                        "type": "integer"
                      }
                    },
                    "additionalProperties": false
                  },
                  "caption": {
                    "type": "object",
                    "properties": {
                      "source": {
                        "type": "string",
                        "enum": [
                          "prompt-then-user-then-auto",
                          "user-only",
                          "off"
                        ]
                      },
                      "provider": {
                        "type": "string",
                        "maxLength": 128
                      },
                      "privacyAck": {
                        "type": "object",
                        "required": [
                          "provider",
                          "acknowledgedAt",
                          "by"
                        ],
                        "properties": {
                          "provider": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 128
                          },
                          "acknowledgedAt": {
                            "type": "string",
                            "maxLength": 64
                          },
                          "by": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 256
                          },
                          "endpoint": {
                            "type": "string",
                            "maxLength": 2048,
                            "x-url-credentials": true
                          }
                        },
                        "additionalProperties": false
                      },
                      "maxChars": {
                        "type": "integer"
                      },
                      "perSegment": {
                        "type": "boolean"
                      }
                    },
                    "additionalProperties": false
                  },
                  "backfill": {
                    "type": "string",
                    "enum": [
                      "auto",
                      "manual"
                    ]
                  }
                },
                "additionalProperties": false
              }
            },
            "additionalProperties": false
          },
          "mcpServer": {
            "type": "object",
            "properties": {
              "exposed": {
                "type": "boolean"
              },
              "groups": {
                "type": "array",
                "items": {
                  "type": "string",
                  "maxLength": 64,
                  "pattern": "^[a-z][a-z0-9_-]{0,63}$"
                }
              }
            },
            "additionalProperties": false
          },
          "a2aServer": {
            "type": "object",
            "properties": {
              "exposed": {
                "type": "boolean"
              },
              "name": {
                "type": "string",
                "maxLength": 128
              },
              "description": {
                "type": "string",
                "maxLength": 1024
              }
            },
            "additionalProperties": false
          }
        },
        "additionalProperties": false
      }
    },
    "extensions": {
      "type": "object",
      "properties": {
        "allowUnsigned": {
          "type": "boolean"
        },
        "trashDays": {
          "type": "integer"
        },
        "limits": {
          "type": "object",
          "properties": {
            "packageBytes": {
              "type": "integer"
            },
            "skillBytes": {
              "type": "integer"
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "embedding": {
      "type": "object",
      "properties": {
        "useClass": {
          "enum": [
            "general",
            "research",
            "commercial"
          ]
        },
        "acceptedNcLicence": {
          "type": "boolean"
        },
        "acceptedNcLicenceAt": {
          "type": "string",
          "maxLength": 64
        }
      },
      "additionalProperties": false
    },
    "memory": {
      "type": "object",
      "properties": {
        "embedding": {
          "type": "object",
          "properties": {
            "privacyAck": {
              "type": "object",
              "required": [
                "provider",
                "acknowledgedAt",
                "by"
              ],
              "properties": {
                "provider": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 128
                },
                "acknowledgedAt": {
                  "type": "string",
                  "maxLength": 64
                },
                "by": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 256
                },
                "endpoint": {
                  "type": "string",
                  "maxLength": 2048,
                  "x-url-credentials": true
                }
              },
              "additionalProperties": false
            }
          },
          "additionalProperties": false
        },
        "reranker": {
          "type": "object",
          "properties": {
            "privacyAck": {
              "type": "object",
              "required": [
                "provider",
                "acknowledgedAt",
                "by"
              ],
              "properties": {
                "provider": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 128
                },
                "acknowledgedAt": {
                  "type": "string",
                  "maxLength": 64
                },
                "by": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 256
                },
                "endpoint": {
                  "type": "string",
                  "maxLength": 2048,
                  "x-url-credentials": true
                }
              },
              "additionalProperties": false
            }
          },
          "additionalProperties": false
        },
        "mediaEmbedding": {
          "type": "object",
          "properties": {
            "enabled": {
              "type": "boolean"
            },
            "provider": {
              "type": "string",
              "maxLength": 128
            },
            "privacyAck": {
              "type": "object",
              "required": [
                "provider",
                "acknowledgedAt",
                "by"
              ],
              "properties": {
                "provider": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 128
                },
                "acknowledgedAt": {
                  "type": "string",
                  "maxLength": 64
                },
                "by": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 256
                },
                "endpoint": {
                  "type": "string",
                  "maxLength": 2048,
                  "x-url-credentials": true
                }
              },
              "additionalProperties": false
            },
            "model": {
              "type": "string",
              "maxLength": 256
            },
            "dimensions": {
              "type": "integer"
            },
            "modalities": {
              "type": "array",
              "items": {
                "type": "string",
                "enum": [
                  "image",
                  "video",
                  "audio"
                ]
              }
            },
            "image": {
              "type": "object",
              "properties": {
                "softTokens": {
                  "type": "integer",
                  "x-sensitive": false
                }
              },
              "additionalProperties": false
            },
            "dtypes": {
              "type": "object",
              "properties": {
                "linux-x64": {
                  "type": "object",
                  "properties": {
                    "text": {
                      "type": "string",
                      "enum": [
                        "q8"
                      ]
                    },
                    "vision": {
                      "type": "string",
                      "enum": [
                        "q8"
                      ]
                    },
                    "audio": {
                      "type": "string",
                      "enum": [
                        "q8"
                      ]
                    }
                  },
                  "additionalProperties": false
                },
                "linux-arm64": {
                  "type": "object",
                  "properties": {
                    "text": {
                      "type": "string",
                      "enum": [
                        "q8"
                      ]
                    },
                    "vision": {
                      "type": "string",
                      "enum": [
                        "q8"
                      ]
                    },
                    "audio": {
                      "type": "string",
                      "enum": [
                        "q8"
                      ]
                    }
                  },
                  "additionalProperties": false
                },
                "darwin-arm64": {
                  "type": "object",
                  "properties": {
                    "text": {
                      "type": "string",
                      "enum": [
                        "q8"
                      ]
                    },
                    "vision": {
                      "type": "string",
                      "enum": [
                        "q8"
                      ]
                    },
                    "audio": {
                      "type": "string",
                      "enum": [
                        "q8"
                      ]
                    }
                  },
                  "additionalProperties": false
                },
                "win32-x64": {
                  "type": "object",
                  "properties": {
                    "text": {
                      "type": "string",
                      "enum": [
                        "q8"
                      ]
                    },
                    "vision": {
                      "type": "string",
                      "enum": [
                        "q8"
                      ]
                    },
                    "audio": {
                      "type": "string",
                      "enum": [
                        "q8"
                      ]
                    }
                  },
                  "additionalProperties": false
                },
                "win32-arm64": {
                  "type": "object",
                  "properties": {
                    "text": {
                      "type": "string",
                      "enum": [
                        "q8"
                      ]
                    },
                    "vision": {
                      "type": "string",
                      "enum": [
                        "q8"
                      ]
                    },
                    "audio": {
                      "type": "string",
                      "enum": [
                        "q8"
                      ]
                    }
                  },
                  "additionalProperties": false
                }
              },
              "additionalProperties": false
            },
            "video": {
              "type": "object",
              "properties": {
                "segmentSec": {
                  "type": "integer"
                },
                "maxFrames": {
                  "type": "integer"
                },
                "sceneDetect": {
                  "type": "boolean"
                },
                "softTokens": {
                  "type": "integer",
                  "x-sensitive": false
                }
              },
              "additionalProperties": false
            },
            "audio": {
              "type": "object",
              "properties": {
                "segmentSec": {
                  "type": "integer"
                },
                "maxSeconds": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "caption": {
              "type": "object",
              "properties": {
                "source": {
                  "type": "string",
                  "enum": [
                    "prompt-then-user-then-auto",
                    "user-only",
                    "off"
                  ]
                },
                "provider": {
                  "type": "string",
                  "maxLength": 128
                },
                "privacyAck": {
                  "type": "object",
                  "required": [
                    "provider",
                    "acknowledgedAt",
                    "by"
                  ],
                  "properties": {
                    "provider": {
                      "type": "string",
                      "minLength": 1,
                      "maxLength": 128
                    },
                    "acknowledgedAt": {
                      "type": "string",
                      "maxLength": 64
                    },
                    "by": {
                      "type": "string",
                      "minLength": 1,
                      "maxLength": 256
                    },
                    "endpoint": {
                      "type": "string",
                      "maxLength": 2048,
                      "x-url-credentials": true
                    }
                  },
                  "additionalProperties": false
                },
                "maxChars": {
                  "type": "integer"
                },
                "perSegment": {
                  "type": "boolean"
                }
              },
              "additionalProperties": false
            },
            "backfill": {
              "type": "string",
              "enum": [
                "auto",
                "manual"
              ]
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "engine": {
      "type": "object",
      "properties": {
        "implementation": {
          "type": "string",
          "enum": [
            "node",
            "rust"
          ]
        },
        "neo": {
          "type": "object",
          "properties": {
            "maxRecords": {
              "type": "integer"
            },
            "appendDedupeTailRecords": {
              "type": "integer"
            },
            "retention": {
              "type": "object",
              "properties": {
                "days": {
                  "type": "integer"
                },
                "softMaxRecords": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "corpusDefaultWorkspaceKey": {
              "type": "string",
              "x-sensitive": false
            },
            "workspaces": {
              "type": "array",
              "items": {
                "type": "object",
                "properties": {
                  "workspaceKey": {
                    "type": "string",
                    "x-sensitive": false
                  },
                  "legacyKeys": {
                    "type": "array",
                    "items": {
                      "type": "string"
                    }
                  }
                }
              }
            }
          },
          "additionalProperties": true
        },
        "schicht15": {
          "type": "object",
          "properties": {
            "maxPromotionsPerRun": {
              "type": "integer"
            },
            "apiKey": {
              "type": [
                "string",
                "object"
              ],
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupEngineSecretReference"
              },
              "properties": {
                "source": {
                  "type": "string",
                  "enum": [
                    "env",
                    "store",
                    "file",
                    "exec"
                  ]
                },
                "provider": {
                  "type": "string"
                },
                "id": {
                  "type": "string"
                }
              },
              "additionalProperties": false
            },
            "apiKeyRef": {
              "type": "string",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupSecretName"
              }
            },
            "headers": {
              "type": "object",
              "x-sensitive": true,
              "additionalProperties": {
                "type": "string"
              }
            },
            "baseUrl": {
              "type": "string",
              "x-url-credentials": true
            }
          },
          "additionalProperties": true
        },
        "baseDbPathOverride": {
          "type": "string",
          "maxLength": 4096,
          "pattern": "^(?:[ \\t\\r\\n]*$|/|[A-Za-z]:[\\\\/]|\\\\\\\\)"
        },
        "embedding": {
          "type": "object",
          "properties": {
            "apiKey": {
              "type": [
                "string",
                "object"
              ],
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupEngineSecretReference"
              },
              "properties": {
                "source": {
                  "type": "string",
                  "enum": [
                    "env",
                    "store",
                    "file",
                    "exec"
                  ]
                },
                "provider": {
                  "type": "string"
                },
                "id": {
                  "type": "string"
                }
              },
              "additionalProperties": false
            },
            "fallback": {
              "type": "object",
              "properties": {
                "apiKey": {
                  "type": [
                    "string",
                    "object"
                  ],
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupEngineSecretReference"
                  },
                  "properties": {
                    "source": {
                      "type": "string",
                      "enum": [
                        "env",
                        "store",
                        "file",
                        "exec"
                      ]
                    },
                    "provider": {
                      "type": "string"
                    },
                    "id": {
                      "type": "string"
                    }
                  },
                  "additionalProperties": false
                },
                "baseUrl": {
                  "type": "string",
                  "x-url-credentials": true
                },
                "model": {
                  "type": "string"
                }
              }
            },
            "apiKeyRef": {
              "type": "string",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupSecretName"
              }
            },
            "apiKeyEnv": {
              "type": "string",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/secretEnvironmentName"
              }
            },
            "baseUrl": {
              "type": "string",
              "x-url-credentials": true
            },
            "routes": {
              "type": "array",
              "items": {
                "type": "object",
                "properties": {
                  "provider": {
                    "type": "object",
                    "properties": {
                      "apiKey": {
                        "type": [
                          "string",
                          "object"
                        ],
                        "x-sensitive": true,
                        "x-secret-reference": {
                          "$ref": "#/$defs/backupEngineSecretReference"
                        },
                        "properties": {
                          "source": {
                            "type": "string",
                            "enum": [
                              "env",
                              "store",
                              "file",
                              "exec"
                            ]
                          },
                          "provider": {
                            "type": "string"
                          },
                          "id": {
                            "type": "string"
                          }
                        },
                        "additionalProperties": false
                      },
                      "apiKeyRef": {
                        "type": "string",
                        "x-sensitive": true,
                        "x-secret-reference": {
                          "$ref": "#/$defs/backupSecretName"
                        }
                      },
                      "apiKeyEnv": {
                        "type": "string",
                        "x-sensitive": true,
                        "x-secret-reference": {
                          "$ref": "#/$defs/secretEnvironmentName"
                        }
                      },
                      "baseUrl": {
                        "type": "string",
                        "x-url-credentials": true
                      },
                      "fallback": {
                        "type": "object",
                        "properties": {
                          "apiKey": {
                            "type": [
                              "string",
                              "object"
                            ],
                            "x-sensitive": true,
                            "x-secret-reference": {
                              "$ref": "#/$defs/backupEngineSecretReference"
                            },
                            "properties": {
                              "source": {
                                "type": "string",
                                "enum": [
                                  "env",
                                  "store",
                                  "file",
                                  "exec"
                                ]
                              },
                              "provider": {
                                "type": "string"
                              },
                              "id": {
                                "type": "string"
                              }
                            },
                            "additionalProperties": false
                          },
                          "baseUrl": {
                            "type": "string",
                            "x-url-credentials": true
                          }
                        }
                      }
                    }
                  },
                  "identity": {
                    "type": "object",
                    "properties": {
                      "model": {
                        "type": "string"
                      },
                      "tokenCap": {
                        "type": "integer"
                      }
                    }
                  }
                }
              }
            },
            "local": {
              "type": "object",
              "properties": {
                "maxTokens": {
                  "type": "integer"
                },
                "model": {
                  "type": "string"
                }
              }
            },
            "model": {
              "type": "string"
            }
          }
        },
        "reranker": {
          "type": "object",
          "properties": {
            "apiKey": {
              "type": [
                "string",
                "object"
              ],
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupEngineSecretReference"
              },
              "properties": {
                "source": {
                  "type": "string",
                  "enum": [
                    "env",
                    "store",
                    "file",
                    "exec"
                  ]
                },
                "provider": {
                  "type": "string"
                },
                "id": {
                  "type": "string"
                }
              },
              "additionalProperties": false
            },
            "apiKeyRef": {
              "type": "string",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupSecretName"
              }
            },
            "apiKeyEnv": {
              "type": "string",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/secretEnvironmentName"
              }
            },
            "baseUrl": {
              "type": "string",
              "x-url-credentials": true
            }
          }
        },
        "merging": {
          "type": "object",
          "properties": {
            "apiKey": {
              "type": [
                "string",
                "object"
              ],
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupEngineSecretReference"
              },
              "properties": {
                "source": {
                  "type": "string",
                  "enum": [
                    "env",
                    "store",
                    "file",
                    "exec"
                  ]
                },
                "provider": {
                  "type": "string"
                },
                "id": {
                  "type": "string"
                }
              },
              "additionalProperties": false
            },
            "apiKeyRef": {
              "type": "string",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupSecretName"
              }
            },
            "headers": {
              "type": "object",
              "x-sensitive": true,
              "additionalProperties": {
                "type": "string"
              }
            },
            "baseUrl": {
              "type": "string",
              "x-url-credentials": true
            },
            "model": {
              "type": "string"
            }
          }
        },
        "skillMiner": {
          "type": "object",
          "properties": {
            "apiKey": {
              "type": [
                "string",
                "object"
              ],
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupEngineSecretReference"
              },
              "properties": {
                "source": {
                  "type": "string",
                  "enum": [
                    "env",
                    "store",
                    "file",
                    "exec"
                  ]
                },
                "provider": {
                  "type": "string"
                },
                "id": {
                  "type": "string"
                }
              },
              "additionalProperties": false
            },
            "apiKeyRef": {
              "type": "string",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupSecretName"
              }
            },
            "headers": {
              "type": "object",
              "x-sensitive": true,
              "additionalProperties": {
                "type": "string"
              }
            },
            "baseUrl": {
              "type": "string",
              "x-url-credentials": true
            }
          }
        },
        "criticalPush": {
          "type": "object",
          "properties": {
            "apiKey": {
              "type": [
                "string",
                "object"
              ],
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupEngineSecretReference"
              },
              "properties": {
                "source": {
                  "type": "string",
                  "enum": [
                    "env",
                    "store",
                    "file",
                    "exec"
                  ]
                },
                "provider": {
                  "type": "string"
                },
                "id": {
                  "type": "string"
                }
              },
              "additionalProperties": false
            },
            "apiKeyRef": {
              "type": "string",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupSecretName"
              }
            },
            "headers": {
              "type": "object",
              "x-sensitive": true,
              "additionalProperties": {
                "type": "string"
              }
            },
            "baseUrl": {
              "type": "string",
              "x-url-credentials": true
            }
          }
        },
        "emotion": {
          "type": "object",
          "properties": {
            "t3": {
              "type": "object",
              "properties": {
                "apiKey": {
                  "type": [
                    "string",
                    "object"
                  ],
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupEngineSecretReference"
                  },
                  "properties": {
                    "source": {
                      "type": "string",
                      "enum": [
                        "env",
                        "store",
                        "file",
                        "exec"
                      ]
                    },
                    "provider": {
                      "type": "string"
                    },
                    "id": {
                      "type": "string"
                    }
                  },
                  "additionalProperties": false
                },
                "apiKeyRef": {
                  "type": "string",
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupSecretName"
                  }
                },
                "baseUrl": {
                  "type": "string",
                  "x-url-credentials": true
                },
                "encodingMaxTokens": {
                  "type": "integer"
                }
              }
            }
          }
        },
        "captureChunkingJev": {
          "type": "object",
          "properties": {
            "apiKeyEnv": {
              "type": "string",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/secretEnvironmentName"
              }
            }
          }
        },
        "reminders": {
          "type": "object",
          "properties": {
            "webhookUrl": {
              "type": "string",
              "x-sensitive": true
            }
          }
        },
        "recall": {
          "type": "object",
          "properties": {
            "adaptiveBudget": {
              "type": "object",
              "properties": {
                "tokenBudgetPct": {
                  "type": "number"
                }
              }
            },
            "semanticCompression": {
              "type": "object",
              "properties": {
                "tokenBudget": {
                  "type": "integer"
                }
              }
            }
          }
        }
      },
      "additionalProperties": true,
      "allOf": [
        {
          "properties": {
            "captureChunkingJev": {}
          }
        }
      ]
    },
    "mcp": {
      "type": "object",
      "properties": {
        "servers": {
          "type": "object",
          "additionalProperties": {
            "type": "object",
            "properties": {
              "enabled": {
                "type": "boolean"
              },
              "agents": {
                "oneOf": [
                  {
                    "const": "all"
                  },
                  {
                    "type": "array",
                    "items": {
                      "type": "string",
                      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
                    }
                  }
                ]
              }
            },
            "additionalProperties": false
          }
        }
      },
      "additionalProperties": false
    },
    "mcpServer": {
      "type": "object",
      "properties": {
        "enabled": {
          "type": "boolean"
        }
      },
      "additionalProperties": false
    },
    "a2a": {
      "type": "object",
      "properties": {
        "peers": {
          "type": "array",
          "items": {
            "type": "object",
            "required": [
              "id",
              "keySha256",
              "grants"
            ],
            "properties": {
              "id": {
                "type": "string",
                "maxLength": 64,
                "pattern": "^[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$"
              },
              "keySha256": {
                "type": "string",
                "maxLength": 64,
                "pattern": "^[0-9a-f]{64}$",
                "x-sensitive": false
              },
              "grants": {
                "type": "object",
                "additionalProperties": {
                  "type": "array",
                  "items": {
                    "type": "string",
                    "enum": [
                      "card.read",
                      "task.send",
                      "task.read",
                      "task.cancel",
                      "task.push"
                    ],
                    "maxLength": 32
                  }
                }
              }
            },
            "additionalProperties": false
          }
        }
      },
      "additionalProperties": false
    },
    "a2aClient": {
      "type": "object",
      "properties": {
        "enabled": {
          "type": "boolean"
        },
        "timeoutMs": {
          "type": "integer"
        },
        "maxCardBytes": {
          "type": "integer"
        },
        "maxRequestBytes": {
          "type": "integer"
        },
        "maxReplyBytes": {
          "type": "integer"
        },
        "maxPeers": {
          "type": "integer"
        },
        "peerCalls": {
          "type": "integer"
        },
        "turnCalls": {
          "type": "integer"
        },
        "peerTokens": {
          "type": "integer"
        },
        "turnTokens": {
          "type": "integer"
        }
      },
      "additionalProperties": false
    },
    "a2aServer": {
      "type": "object",
      "properties": {
        "enabled": {
          "type": "boolean"
        },
        "legacy03": {
          "type": "boolean"
        },
        "defaultAgentId": {
          "type": "string",
          "maxLength": 128
        },
        "signingKey": {
          "type": "object",
          "properties": {
            "privateKeySecret": {
              "type": "string",
              "minLength": 1,
              "maxLength": 128,
              "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupSecretName"
              }
            },
            "kid": {
              "type": "string",
              "maxLength": 128
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "providers": {
      "type": "object",
      "properties": {
        "media": {
          "type": "object",
          "properties": {
            "adapters": {
              "type": "array",
              "items": {
                "type": "object",
                "properties": {
                  "secretRef": {
                    "type": "string",
                    "x-sensitive": true,
                    "x-secret-reference": {
                      "$ref": "#/$defs/backupSecretName"
                    }
                  },
                  "baseUrl": {
                    "type": "string",
                    "x-url-credentials": true
                  },
                  "model": {
                    "type": "string"
                  },
                  "id": {
                    "type": "string"
                  }
                }
              }
            }
          }
        },
        "mcp": {
          "type": "object",
          "properties": {
            "servers": {
              "type": "array",
              "items": {
                "type": "object",
                "properties": {
                  "authSecret": {
                    "type": "string",
                    "x-sensitive": true,
                    "x-secret-reference": {
                      "$ref": "#/$defs/backupSecretName"
                    }
                  },
                  "transport": {
                    "type": "object",
                    "properties": {
                      "url": {
                        "type": "string",
                        "x-url-credentials": true
                      },
                      "headers": {
                        "type": "object",
                        "x-sensitive": true,
                        "additionalProperties": {
                          "type": "string"
                        }
                      },
                      "env": {
                        "type": "object",
                        "x-sensitive": true,
                        "x-text-credentials": "parts",
                        "additionalProperties": {
                          "type": "string"
                        }
                      },
                      "args": {
                        "type": "array",
                        "x-text-credentials": "parts",
                        "items": {
                          "type": "string",
                          "x-sensitive": true
                        }
                      },
                      "type": {
                        "type": "string"
                      },
                      "command": {
                        "type": "string"
                      }
                    }
                  },
                  "name": {
                    "type": "string"
                  }
                }
              }
            }
          }
        }
      },
      "additionalProperties": {
        "type": "object",
        "properties": {
          "apiKeyRef": {
            "type": "string",
            "x-sensitive": true,
            "x-secret-reference": {
              "$ref": "#/$defs/backupSecretName"
            }
          },
          "profile": {
            "type": "object",
            "properties": {
              "secret_ref": {
                "type": "string",
                "x-sensitive": true,
                "x-secret-reference": {
                  "$ref": "#/$defs/backupSecretName"
                }
              },
              "extra_headers": {
                "type": "object",
                "x-sensitive": true,
                "additionalProperties": {
                  "type": "string"
                }
              },
              "base_url": {
                "type": "string",
                "x-url-credentials": true
              },
              "authorizeUrl": {
                "type": "string",
                "x-url-credentials": true
              },
              "tokenUrl": {
                "type": "string",
                "x-url-credentials": true
              },
              "deviceUrl": {
                "type": "string",
                "x-url-credentials": true
              },
              "authorization_endpoint": {
                "type": "string",
                "x-url-credentials": true
              },
              "token_endpoint": {
                "type": "string",
                "x-url-credentials": true
              },
              "device_authorization_endpoint": {
                "type": "string",
                "x-url-credentials": true
              },
              "revocation_endpoint": {
                "type": "string",
                "x-url-credentials": true
              },
              "id": {
                "type": "string"
              },
              "display_name": {
                "type": "string"
              },
              "kind": {
                "type": "string"
              },
              "audience": {
                "type": "string"
              },
              "client_registration": {
                "type": "string"
              },
              "client_id": {
                "type": "string"
              },
              "pkce": {
                "type": "string"
              },
              "policy_status": {
                "type": "string"
              },
              "policy_source": {
                "type": "string"
              },
              "policy_checked": {
                "type": "string"
              },
              "auth_header_scheme": {
                "type": "string",
                "x-sensitive": false
              },
              "capabilities": {
                "type": "array",
                "items": {
                  "type": "string"
                }
              },
              "scopes": {
                "type": "array",
                "items": {
                  "type": "string"
                }
              },
              "person_bound": {
                "type": "boolean"
              },
              "redirect": {
                "type": "object",
                "properties": {
                  "type": {
                    "type": "string"
                  },
                  "port": {
                    "type": "integer"
                  }
                }
              },
              "refresh": {
                "type": "object",
                "properties": {
                  "mode": {
                    "type": "string"
                  },
                  "refresh_skew_seconds": {
                    "type": "integer"
                  }
                }
              }
            }
          },
          "entries": {
            "type": "array",
            "items": {
              "type": "object",
              "properties": {
                "secretRef": {
                  "type": "string",
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupSecretName"
                  }
                },
                "id": {
                  "type": "string"
                }
              }
            }
          },
          "wireFormat": {
            "type": "string"
          }
        }
      }
    },
    "auth": {
      "type": "object",
      "properties": {
        "requireSecondFactor": {
          "type": "string",
          "enum": [
            "remote",
            "always",
            "never"
          ]
        },
        "openai": {
          "type": "object",
          "properties": {
            "loopbackTimeoutMs": {
              "type": "integer"
            },
            "httpTimeoutMs": {
              "type": "integer"
            },
            "refreshSkewSeconds": {
              "type": "integer"
            },
            "liveHandleTtlSeconds": {
              "type": "integer"
            },
            "voiceDailySeconds": {
              "type": "integer"
            },
            "voiceCapacity": {
              "type": "integer"
            },
            "clientRegistration": {
              "type": "string",
              "enum": [
                "dynamic_on_authorize"
              ]
            },
            "storeBackend": {
              "type": "string",
              "enum": [
                "keyring",
                "auto"
              ]
            },
            "federated": {
              "type": "object",
              "properties": {
                "command": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 4096
                },
                "file": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 4096,
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/secretFileReference"
                  }
                },
                "args": {
                  "type": "array",
                  "x-text-credentials": "parts",
                  "items": {
                    "type": "string",
                    "maxLength": 4096,
                    "x-sensitive": true
                  }
                },
                "environment": {
                  "type": "object",
                  "x-sensitive": true,
                  "x-text-credentials": "parts",
                  "additionalProperties": {
                    "type": "string",
                    "maxLength": 32767
                  }
                }
              },
              "additionalProperties": false
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "oauth": {
      "type": "object",
      "additionalProperties": true
    },
    "decision": {
      "type": "object",
      "properties": {
        "systemOne": {
          "type": "object",
          "properties": {
            "jev": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "model": {
                  "type": "string",
                  "enum": [
                    "jev-1.13.0"
                  ]
                },
                "secretRef": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 128,
                  "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupSecretName"
                  }
                }
              },
              "additionalProperties": false
            },
            "kev": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "model": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 128,
                  "pattern": "^[A-Za-z0-9._/@-]+$"
                },
                "endpoint": {
                  "type": "string",
                  "maxLength": 256,
                  "pattern": "^https?://(?:127(?:\\.[0-9]{1,3}){3}|\\[::1\\])(?::[0-9]{1,5})?/v1/systemone$",
                  "x-url-credentials": true
                }
              },
              "additionalProperties": false,
              "allOf": [
                {}
              ]
            }
          },
          "additionalProperties": false
        },
        "backend": {
          "enum": [
            "role",
            "laya",
            "kev",
            "jev",
            "auto"
          ]
        },
        "timeoutMs": {
          "type": "integer"
        },
        "budgets": {
          "type": "object",
          "properties": {
            "triage": {
              "type": "integer"
            },
            "routing": {
              "type": "integer"
            },
            "pruning": {
              "type": "integer"
            },
            "skills": {
              "type": "integer"
            },
            "placement": {
              "type": "integer"
            },
            "zoom": {
              "type": "integer"
            },
            "compaction": {
              "type": "integer"
            }
          },
          "additionalProperties": false
        },
        "confidence": {
          "type": "object",
          "properties": {
            "triage": {
              "type": "number"
            },
            "routing": {
              "type": "number"
            },
            "pruning": {
              "type": "number"
            },
            "skills": {
              "type": "number"
            },
            "placement": {
              "type": "number"
            },
            "zoom": {
              "type": "number"
            },
            "compaction": {
              "type": "number"
            }
          },
          "additionalProperties": false
        },
        "classProfiles": {
          "type": "object",
          "properties": {
            "small": {
              "type": "string",
              "minLength": 1,
              "maxLength": 128,
              "pattern": "\\S"
            },
            "medium": {
              "type": "string",
              "minLength": 1,
              "maxLength": 128,
              "pattern": "\\S"
            },
            "large": {
              "type": "string",
              "minLength": 1,
              "maxLength": 128,
              "pattern": "\\S"
            },
            "frontier": {
              "type": "string",
              "minLength": 1,
              "maxLength": 128,
              "pattern": "\\S"
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "modelRoles": {
      "type": "object",
      "additionalProperties": {
        "type": "string",
        "maxLength": 256
      }
    },
    "modelProfiles": {
      "type": "object",
      "additionalProperties": {
        "type": "object",
        "required": [
          "candidates"
        ],
        "properties": {
          "displayName": {
            "type": "string",
            "minLength": 1,
            "maxLength": 120
          },
          "strategy": {
            "enum": [
              "fallback",
              "moa"
            ]
          },
          "candidates": {
            "type": "array",
            "items": {
              "type": "object",
              "required": [
                "model"
              ],
              "properties": {
                "model": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 200
                },
                "weight": {
                  "type": "number"
                }
              },
              "additionalProperties": false
            }
          },
          "aggregator": {
            "type": "string",
            "minLength": 1,
            "maxLength": 200
          },
          "params": {
            "type": "object",
            "properties": {
              "temperature": {
                "type": "number"
              },
              "topP": {
                "type": "number"
              },
              "maxTokens": {
                "type": "integer"
              }
            },
            "additionalProperties": false
          },
          "cache": {
            "type": "object",
            "properties": {
              "hint": {
                "enum": [
                  "auto",
                  "none",
                  "prefer"
                ]
              },
              "ttlSeconds": {
                "type": "integer"
              }
            },
            "additionalProperties": false
          }
        },
        "additionalProperties": false,
        "allOf": [
          {},
          {}
        ]
      }
    },
    "models": {
      "type": "object",
      "properties": {
        "scan": {
          "type": "object",
          "properties": {
            "enabled": {
              "type": "boolean"
            },
            "intervalHours": {
              "type": "integer"
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "secrets": {
      "type": "object",
      "properties": {
        "fileFallback": {
          "type": "object",
          "properties": {
            "enabled": {
              "type": "boolean"
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "egress": {
      "type": "object",
      "properties": {
        "allowHosts": {
          "type": "array",
          "items": {
            "type": "string",
            "minLength": 1,
            "maxLength": 253
          }
        },
        "allowPorts": {
          "type": "array",
          "items": {
            "type": "integer"
          }
        },
        "modelDownloads": {
          "type": "object",
          "properties": {
            "enabled": {
              "type": "boolean"
            },
            "allowHosts": {
              "type": "array",
              "items": {
                "enum": [
                  "huggingface.co",
                  "us.aws.cdn.hf.co"
                ]
              }
            }
          },
          "additionalProperties": false
        },
        "allowLoopback": {
          "type": "boolean"
        }
      },
      "additionalProperties": false
    },
    "privacy": {
      "type": "object",
      "properties": {
        "localOnly": {
          "type": "boolean"
        },
        "localEndpoints": {
          "type": "array",
          "x-url-credentials": true,
          "items": {
            "type": "string",
            "minLength": 8,
            "maxLength": 256,
            "pattern": "^https?://[^/?#@\\s]+/?$"
          }
        }
      },
      "additionalProperties": false
    },
    "session": {
      "type": "object",
      "properties": {
        "rewind": {
          "type": "object",
          "properties": {
            "autoProjects": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 128
              }
            },
            "fileProjects": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 128
              }
            },
            "checkpointRetentionTurns": {
              "type": "integer"
            }
          },
          "additionalProperties": false
        },
        "compaction": {
          "type": "object",
          "properties": {
            "softRatio": {
              "type": "number"
            },
            "hardRatio": {
              "type": "number"
            },
            "summaryMaxTokens": {
              "type": "integer"
            },
            "maxMessageTokens": {
              "type": "integer"
            },
            "summarizer": {
              "type": "string",
              "enum": [
                "llm",
                "digest"
              ]
            },
            "prune": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "keepLastTurns": {
                  "type": "integer"
                },
                "decider": {
                  "type": "string",
                  "enum": [
                    "laya",
                    "heuristic",
                    "off"
                  ]
                },
                "maxMs": {
                  "type": "integer"
                },
                "batchSize": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "channels": {
      "type": "object",
      "properties": {
        "discord": {
          "type": "object",
          "properties": {
            "enabled": {
              "type": "boolean"
            },
            "tokenSecret": {
              "type": "string",
              "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupSecretName"
              }
            },
            "applicationId": {
              "type": "string",
              "pattern": "^[0-9]{5,25}$"
            },
            "intents": {
              "type": "array",
              "items": {
                "enum": [
                  "GUILDS",
                  "GUILD_MESSAGES",
                  "DIRECT_MESSAGES",
                  "MESSAGE_CONTENT",
                  "GUILD_MESSAGE_REACTIONS",
                  "DIRECT_MESSAGE_REACTIONS"
                ]
              }
            },
            "allowlist": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              }
            },
            "dmAllowlist": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              }
            },
            "userAllowlist": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              }
            },
            "replyPolicy": {
              "enum": [
                "mention",
                "always",
                "allowlist"
              ]
            },
            "maxMediaBytes": {
              "type": "integer"
            },
            "locale": {
              "enum": [
                "en",
                "de"
              ]
            }
          },
          "additionalProperties": false
        },
        "slack": {
          "type": "object",
          "properties": {
            "enabled": {
              "type": "boolean"
            },
            "botTokenSecret": {
              "type": "string",
              "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupSecretName"
              }
            },
            "appTokenSecret": {
              "type": "string",
              "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupSecretName"
              }
            },
            "teamId": {
              "type": "string",
              "pattern": "^[A-Z0-9]{5,16}$"
            },
            "allowlist": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              }
            },
            "dmAllowlist": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              }
            },
            "userAllowlist": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              }
            },
            "replyPolicy": {
              "enum": [
                "mention",
                "always",
                "allowlist"
              ]
            },
            "maxMediaBytes": {
              "type": "integer"
            },
            "locale": {
              "enum": [
                "en",
                "de"
              ]
            }
          },
          "additionalProperties": false
        },
        "buzz": {
          "type": "object",
          "properties": {
            "enabled": {
              "type": "boolean"
            },
            "relays": {
              "type": "array",
              "x-url-credentials": true,
              "items": {
                "type": "string",
                "maxLength": 2048
              }
            },
            "privateKeySecret": {
              "type": "string",
              "maxLength": 128,
              "pattern": "^channels\\.buzz\\.[a-zA-Z0-9._-]+$",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupSecretName"
              }
            },
            "senderAllowlist": {
              "type": "array",
              "items": {
                "type": "string",
                "maxLength": 128
              }
            },
            "locale": {
              "type": "string",
              "enum": [
                "de",
                "en"
              ]
            }
          },
          "additionalProperties": false
        },
        "matrix": {
          "type": "object",
          "properties": {
            "e2ee": {
              "type": "object",
              "properties": {
                "mode": {
                  "type": "string",
                  "enum": [
                    "off",
                    "memory"
                  ]
                },
                "unverifiedDevices": {
                  "type": "string",
                  "enum": [
                    "reject",
                    "allow"
                  ]
                }
              },
              "additionalProperties": false
            },
            "enabled": {
              "type": "boolean"
            },
            "homeserverUrl": {
              "type": "string",
              "maxLength": 512,
              "pattern": "^(https://[^\\s/]+|http://(localhost|127\\.[0-9.]+|\\[::1\\])(:[0-9]+)?)(/[^\\s]*)?$",
              "x-url-credentials": true
            },
            "userId": {
              "type": "string",
              "maxLength": 255,
              "pattern": "^@[^:\\s]+:[^\\s]+$"
            },
            "accessTokenSecret": {
              "type": "string",
              "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupSecretName"
              }
            },
            "deviceId": {
              "type": "string",
              "maxLength": 128
            },
            "autoJoin": {
              "enum": [
                "allowlist",
                "never"
              ]
            },
            "allowlist": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              }
            },
            "dmAllowlist": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              }
            },
            "userAllowlist": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              }
            },
            "replyPolicy": {
              "enum": [
                "mention",
                "always",
                "allowlist"
              ]
            },
            "maxMediaBytes": {
              "type": "integer"
            },
            "locale": {
              "enum": [
                "en",
                "de"
              ]
            }
          },
          "additionalProperties": false,
          "allOf": [
            {}
          ]
        },
        "signal": {
          "type": "object",
          "properties": {
            "enabled": {
              "type": "boolean"
            },
            "account": {
              "type": "string",
              "pattern": "^\\+[1-9][0-9]{6,14}$"
            },
            "endpoint": {
              "type": "object",
              "properties": {
                "socketPath": {
                  "type": "string",
                  "maxLength": 1024
                },
                "host": {
                  "type": "string",
                  "maxLength": 253
                },
                "port": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "allowRemoteEndpoint": {
              "type": "boolean"
            },
            "allowlist": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              }
            },
            "dmAllowlist": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              }
            },
            "userAllowlist": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              }
            },
            "replyPolicy": {
              "enum": [
                "mention",
                "always",
                "allowlist"
              ]
            },
            "maxMediaBytes": {
              "type": "integer"
            },
            "locale": {
              "enum": [
                "en",
                "de"
              ]
            }
          },
          "additionalProperties": false,
          "allOf": [
            {}
          ]
        },
        "email": {
          "type": "object",
          "properties": {
            "enabled": {
              "type": "boolean"
            },
            "address": {
              "type": "string",
              "maxLength": 320
            },
            "displayName": {
              "type": "string",
              "maxLength": 128
            },
            "imap": {
              "type": "object",
              "properties": {
                "host": {
                  "type": "string",
                  "maxLength": 253
                },
                "port": {
                  "type": "integer"
                },
                "security": {
                  "enum": [
                    "tls",
                    "starttls"
                  ]
                },
                "user": {
                  "type": "string",
                  "maxLength": 320
                },
                "passwordSecret": {
                  "type": "string",
                  "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupSecretName"
                  }
                },
                "folder": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 255
                },
                "idle": {
                  "type": "boolean"
                },
                "pollIntervalSec": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "smtp": {
              "type": "object",
              "properties": {
                "host": {
                  "type": "string",
                  "maxLength": 253
                },
                "port": {
                  "type": "integer"
                },
                "security": {
                  "enum": [
                    "tls",
                    "starttls"
                  ]
                },
                "user": {
                  "type": "string",
                  "maxLength": 320
                },
                "passwordSecret": {
                  "type": "string",
                  "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupSecretName"
                  }
                }
              },
              "additionalProperties": false
            },
            "dmAllowlist": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              }
            },
            "maxAttachmentBytes": {
              "type": "integer"
            },
            "authServId": {
              "type": "string",
              "minLength": 1,
              "maxLength": 253
            },
            "requireAuthPass": {
              "type": "boolean"
            },
            "locale": {
              "enum": [
                "en",
                "de"
              ]
            }
          },
          "additionalProperties": false,
          "allOf": [
            {}
          ]
        },
        "telegram": {
          "type": "object",
          "properties": {
            "enabled": {
              "type": "boolean"
            },
            "tokenSecret": {
              "type": "string",
              "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
              "x-sensitive": true,
              "x-secret-reference": {
                "$ref": "#/$defs/backupSecretName"
              }
            },
            "allowlist": {
              "type": "array",
              "items": {
                "oneOf": [
                  {
                    "type": "string",
                    "pattern": "^-?[0-9]{1,20}$"
                  },
                  {
                    "type": "integer"
                  }
                ]
              }
            },
            "userAllowlist": {
              "type": "array",
              "items": {
                "oneOf": [
                  {
                    "type": "string",
                    "pattern": "^-?[0-9]{1,20}$"
                  },
                  {
                    "type": "integer"
                  }
                ]
              }
            },
            "mode": {
              "enum": [
                "polling",
                "webhook"
              ]
            },
            "webhook": {
              "type": "object",
              "required": [
                "url",
                "secret"
              ],
              "properties": {
                "url": {
                  "type": "string",
                  "maxLength": 2048,
                  "pattern": "^https://",
                  "x-url-credentials": true
                },
                "secret": {
                  "type": "string",
                  "pattern": "^[A-Za-z0-9_-]{1,256}$",
                  "x-sensitive": true
                },
                "maxBodyBytes": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "botId": {
              "type": "integer"
            },
            "botUsername": {
              "type": "string",
              "pattern": "^[A-Za-z0-9_]{5,32}$"
            },
            "groupPolicy": {
              "enum": [
                "addressed",
                "all"
              ]
            },
            "maxMediaBytes": {
              "type": "integer"
            },
            "pollTimeoutSec": {
              "type": "integer"
            },
            "maxSendRetries": {
              "type": "integer"
            }
          },
          "additionalProperties": false,
          "allOf": [
            {}
          ]
        }
      },
      "additionalProperties": false
    },
    "voice": {
      "type": "object",
      "properties": {
        "v3": {
          "type": "object",
          "properties": {
            "language": {
              "enum": [
                "de",
                "en"
              ]
            },
            "profile": {
              "enum": [
                "fast",
                "quality"
              ]
            },
            "profiles": {
              "type": "object",
              "properties": {
                "de": {
                  "type": "object",
                  "properties": {
                    "fast": {
                      "type": "string",
                      "enum": [
                        "piper-de-thorsten-low",
                        "kokoro-multi"
                      ]
                    },
                    "quality": {
                      "type": "string",
                      "enum": [
                        "piper-de-thorsten-low",
                        "kokoro-multi"
                      ]
                    }
                  },
                  "additionalProperties": false
                },
                "en": {
                  "type": "object",
                  "properties": {
                    "fast": {
                      "type": "string",
                      "enum": [
                        "piper-de-thorsten-low",
                        "kokoro-multi"
                      ]
                    },
                    "quality": {
                      "type": "string",
                      "enum": [
                        "piper-de-thorsten-low",
                        "kokoro-multi"
                      ]
                    }
                  },
                  "additionalProperties": false
                }
              },
              "additionalProperties": false
            },
            "budgetMs": {
              "type": "integer"
            },
            "realtime": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "endpointingMs": {
                  "type": "integer"
                },
                "speculative": {
                  "type": "boolean"
                },
                "ackSound": {
                  "type": "boolean"
                },
                "features": {
                  "type": "object",
                  "properties": {
                    "autoRecall": {
                      "type": "object",
                      "required": [
                        "mode"
                      ],
                      "properties": {
                        "mode": {
                          "enum": [
                            "on",
                            "deferred",
                            "off",
                            "reduced"
                          ]
                        },
                        "maxMs": {
                          "type": "integer"
                        }
                      },
                      "additionalProperties": false
                    },
                    "promptEnrichment": {
                      "type": "object",
                      "required": [
                        "mode"
                      ],
                      "properties": {
                        "mode": {
                          "enum": [
                            "on",
                            "deferred",
                            "off",
                            "reduced"
                          ]
                        },
                        "maxMs": {
                          "type": "integer"
                        }
                      },
                      "additionalProperties": false
                    },
                    "reranker": {
                      "type": "object",
                      "required": [
                        "mode"
                      ],
                      "properties": {
                        "mode": {
                          "enum": [
                            "on",
                            "deferred",
                            "off",
                            "reduced"
                          ]
                        },
                        "maxMs": {
                          "type": "integer"
                        }
                      },
                      "additionalProperties": false
                    },
                    "decisionService": {
                      "type": "object",
                      "required": [
                        "mode"
                      ],
                      "properties": {
                        "mode": {
                          "enum": [
                            "on",
                            "deferred",
                            "off",
                            "reduced"
                          ]
                        },
                        "maxMs": {
                          "type": "integer"
                        }
                      },
                      "additionalProperties": false
                    },
                    "postTurnRefine": {
                      "type": "object",
                      "required": [
                        "mode"
                      ],
                      "properties": {
                        "mode": {
                          "enum": [
                            "on",
                            "deferred",
                            "off",
                            "reduced"
                          ]
                        },
                        "maxMs": {
                          "type": "integer"
                        }
                      },
                      "additionalProperties": false
                    },
                    "memoryWrite": {
                      "type": "object",
                      "required": [
                        "mode"
                      ],
                      "properties": {
                        "mode": {
                          "enum": [
                            "on",
                            "deferred",
                            "off",
                            "reduced"
                          ]
                        },
                        "maxMs": {
                          "type": "integer"
                        }
                      },
                      "additionalProperties": false
                    },
                    "compaction": {
                      "type": "object",
                      "required": [
                        "mode"
                      ],
                      "properties": {
                        "mode": {
                          "enum": [
                            "on",
                            "deferred",
                            "off",
                            "reduced"
                          ]
                        },
                        "maxMs": {
                          "type": "integer"
                        }
                      },
                      "additionalProperties": false
                    },
                    "toolSchemas": {
                      "type": "object",
                      "required": [
                        "mode"
                      ],
                      "properties": {
                        "mode": {
                          "enum": [
                            "on",
                            "deferred",
                            "off",
                            "reduced"
                          ]
                        },
                        "maxMs": {
                          "type": "integer"
                        }
                      },
                      "additionalProperties": false
                    }
                  },
                  "additionalProperties": false
                }
              },
              "additionalProperties": false
            },
            "selectedProfiles": {
              "type": "object",
              "properties": {
                "de": {
                  "enum": [
                    "fast",
                    "quality"
                  ]
                },
                "en": {
                  "enum": [
                    "fast",
                    "quality"
                  ]
                }
              },
              "additionalProperties": false
            }
          },
          "additionalProperties": false
        },
        "providers": {
          "type": "object",
          "properties": {
            "elevenlabs": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "apiKeyRef": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 200,
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupSecretName"
                  }
                },
                "region": {
                  "enum": [
                    "default",
                    "us",
                    "eu",
                    "in"
                  ]
                },
                "baseUrl": {
                  "type": "string",
                  "maxLength": 300,
                  "x-url-credentials": true
                },
                "defaultVoice": {
                  "type": "string",
                  "maxLength": 200
                },
                "defaultModel": {
                  "type": "string",
                  "maxLength": 200
                },
                "defaultSttModel": {
                  "type": "string",
                  "maxLength": 200
                },
                "zeroRetention": {
                  "type": "boolean"
                }
              },
              "additionalProperties": false
            },
            "xai": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "apiKeyRef": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 200,
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupSecretName"
                  }
                },
                "baseUrl": {
                  "type": "string",
                  "maxLength": 300,
                  "x-url-credentials": true
                },
                "defaultVoice": {
                  "type": "string",
                  "maxLength": 200
                },
                "defaultModel": {
                  "type": "string",
                  "maxLength": 200
                }
              },
              "additionalProperties": false
            },
            "gemini": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "apiKeyRef": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 200,
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupSecretName"
                  }
                },
                "baseUrl": {
                  "type": "string",
                  "maxLength": 300,
                  "x-url-credentials": true
                },
                "defaultVoice": {
                  "type": "string",
                  "maxLength": 200
                },
                "defaultModel": {
                  "type": "string",
                  "maxLength": 200
                }
              },
              "additionalProperties": false
            },
            "polly": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "region": {
                  "type": "string",
                  "maxLength": 64
                },
                "credentials": {
                  "type": "object",
                  "properties": {
                    "profile": {
                      "type": "string",
                      "maxLength": 128
                    }
                  },
                  "additionalProperties": false
                },
                "defaultVoice": {
                  "type": "string",
                  "maxLength": 200
                },
                "defaultModel": {
                  "type": "string",
                  "maxLength": 64
                }
              },
              "additionalProperties": false
            }
          },
          "additionalProperties": false
        },
        "local": {
          "type": "object",
          "properties": {
            "language": {
              "type": "string",
              "maxLength": 32,
              "pattern": "^[a-z]{2,3}(-[A-Za-z0-9]+)?$"
            },
            "profile": {
              "enum": [
                "fast",
                "quality"
              ]
            },
            "perAgent": {
              "type": "object",
              "additionalProperties": {
                "type": "object",
                "properties": {
                  "language": {
                    "type": "string",
                    "maxLength": 32,
                    "pattern": "^[a-z]{2,3}(-[A-Za-z0-9]+)?$"
                  },
                  "profile": {
                    "enum": [
                      "fast",
                      "quality"
                    ]
                  }
                },
                "additionalProperties": false
              }
            },
            "catalogOverride": {
              "type": "object",
              "additionalProperties": true
            },
            "modelsDir": {
              "type": "string",
              "maxLength": 500
            },
            "acceptedLicences": {
              "type": "object",
              "additionalProperties": {
                "type": "string",
                "maxLength": 64
              }
            }
          },
          "additionalProperties": false
        },
        "localRealtime": {
          "type": "object",
          "properties": {
            "enabled": {
              "type": "boolean"
            },
            "endpointingMs": {
              "type": "integer"
            },
            "speculativeTurnStart": {
              "type": "boolean"
            },
            "ackSound": {
              "type": "boolean"
            },
            "sentenceChunking": {
              "type": "object",
              "properties": {
                "maxWords": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "features": {
              "type": "object",
              "properties": {
                "autoRecall": {
                  "type": "object",
                  "properties": {
                    "mode": {
                      "enum": [
                        "on",
                        "deferred",
                        "off"
                      ]
                    },
                    "maxMs": {
                      "type": "integer"
                    }
                  },
                  "additionalProperties": false
                },
                "reranker": {
                  "type": "object",
                  "properties": {
                    "mode": {
                      "enum": [
                        "on",
                        "deferred",
                        "off"
                      ]
                    },
                    "maxMs": {
                      "type": "integer"
                    }
                  },
                  "additionalProperties": false
                },
                "recallMultiIdentity": {
                  "type": "object",
                  "properties": {
                    "mode": {
                      "enum": [
                        "on",
                        "deferred",
                        "off"
                      ]
                    },
                    "maxMs": {
                      "type": "integer"
                    }
                  },
                  "additionalProperties": false
                },
                "promptEnrichment": {
                  "type": "object",
                  "properties": {
                    "mode": {
                      "enum": [
                        "on",
                        "deferred",
                        "off"
                      ]
                    },
                    "maxMs": {
                      "type": "integer"
                    }
                  },
                  "additionalProperties": false
                },
                "decisionService": {
                  "type": "object",
                  "properties": {
                    "mode": {
                      "enum": [
                        "on",
                        "deferred",
                        "off"
                      ]
                    },
                    "maxMs": {
                      "type": "integer"
                    }
                  },
                  "additionalProperties": false
                },
                "postTurnRefine": {
                  "type": "object",
                  "properties": {
                    "mode": {
                      "enum": [
                        "on",
                        "deferred",
                        "off"
                      ]
                    },
                    "maxMs": {
                      "type": "integer"
                    }
                  },
                  "additionalProperties": false
                },
                "memoryWrite": {
                  "type": "object",
                  "properties": {
                    "mode": {
                      "enum": [
                        "on",
                        "deferred",
                        "off"
                      ]
                    },
                    "maxMs": {
                      "type": "integer"
                    }
                  },
                  "additionalProperties": false
                },
                "compaction": {
                  "type": "object",
                  "properties": {
                    "mode": {
                      "enum": [
                        "on",
                        "deferred",
                        "off"
                      ]
                    },
                    "maxMs": {
                      "type": "integer"
                    }
                  },
                  "additionalProperties": false
                }
              },
              "additionalProperties": false
            },
            "toolSchemas": {
              "enum": [
                "reduced",
                "full"
              ]
            },
            "auditDetail": {
              "enum": [
                "minimal",
                "full"
              ]
            },
            "perAgent": {
              "type": "object",
              "additionalProperties": {
                "type": "object",
                "properties": {
                  "enabled": {
                    "type": "boolean"
                  },
                  "endpointingMs": {
                    "type": "integer"
                  },
                  "speculativeTurnStart": {
                    "type": "boolean"
                  },
                  "ackSound": {
                    "type": "boolean"
                  },
                  "sentenceChunking": {
                    "type": "object",
                    "properties": {
                      "maxWords": {
                        "type": "integer"
                      }
                    },
                    "additionalProperties": false
                  },
                  "features": {
                    "type": "object",
                    "properties": {
                      "autoRecall": {
                        "type": "object",
                        "properties": {
                          "mode": {
                            "enum": [
                              "on",
                              "deferred",
                              "off"
                            ]
                          },
                          "maxMs": {
                            "type": "integer"
                          }
                        },
                        "additionalProperties": false
                      },
                      "reranker": {
                        "type": "object",
                        "properties": {
                          "mode": {
                            "enum": [
                              "on",
                              "deferred",
                              "off"
                            ]
                          },
                          "maxMs": {
                            "type": "integer"
                          }
                        },
                        "additionalProperties": false
                      },
                      "recallMultiIdentity": {
                        "type": "object",
                        "properties": {
                          "mode": {
                            "enum": [
                              "on",
                              "deferred",
                              "off"
                            ]
                          },
                          "maxMs": {
                            "type": "integer"
                          }
                        },
                        "additionalProperties": false
                      },
                      "promptEnrichment": {
                        "type": "object",
                        "properties": {
                          "mode": {
                            "enum": [
                              "on",
                              "deferred",
                              "off"
                            ]
                          },
                          "maxMs": {
                            "type": "integer"
                          }
                        },
                        "additionalProperties": false
                      },
                      "decisionService": {
                        "type": "object",
                        "properties": {
                          "mode": {
                            "enum": [
                              "on",
                              "deferred",
                              "off"
                            ]
                          },
                          "maxMs": {
                            "type": "integer"
                          }
                        },
                        "additionalProperties": false
                      },
                      "postTurnRefine": {
                        "type": "object",
                        "properties": {
                          "mode": {
                            "enum": [
                              "on",
                              "deferred",
                              "off"
                            ]
                          },
                          "maxMs": {
                            "type": "integer"
                          }
                        },
                        "additionalProperties": false
                      },
                      "memoryWrite": {
                        "type": "object",
                        "properties": {
                          "mode": {
                            "enum": [
                              "on",
                              "deferred",
                              "off"
                            ]
                          },
                          "maxMs": {
                            "type": "integer"
                          }
                        },
                        "additionalProperties": false
                      },
                      "compaction": {
                        "type": "object",
                        "properties": {
                          "mode": {
                            "enum": [
                              "on",
                              "deferred",
                              "off"
                            ]
                          },
                          "maxMs": {
                            "type": "integer"
                          }
                        },
                        "additionalProperties": false
                      }
                    },
                    "additionalProperties": false
                  },
                  "toolSchemas": {
                    "enum": [
                      "reduced",
                      "full"
                    ]
                  },
                  "auditDetail": {
                    "enum": [
                      "minimal",
                      "full"
                    ]
                  }
                },
                "additionalProperties": false
              }
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "modules": {
      "type": "object",
      "additionalProperties": {
        "type": "object",
        "properties": {
          "enabled": {
            "type": "boolean"
          }
        },
        "additionalProperties": true
      }
    },
    "media": {
      "type": "object",
      "properties": {
        "video": {
          "type": "object",
          "properties": {
            "maxBytes": {
              "type": "integer"
            },
            "embedMetadata": {
              "type": "boolean"
            },
            "adapters": {
              "type": "object",
              "properties": {
                "openrouter": {
                  "type": "object",
                  "required": [
                    "model"
                  ],
                  "properties": {
                    "model": {
                      "type": "string",
                      "minLength": 1,
                      "maxLength": 200
                    },
                    "textToVideo": {
                      "type": "boolean"
                    },
                    "imageToVideo": {
                      "type": "boolean"
                    },
                    "videoToVideo": {
                      "type": "boolean"
                    },
                    "durationSeconds": {
                      "type": "array",
                      "items": {
                        "type": "number"
                      }
                    },
                    "resolutions": {
                      "type": "array",
                      "items": {
                        "type": "string",
                        "maxLength": 64
                      }
                    },
                    "aspects": {
                      "type": "array",
                      "items": {
                        "type": "string",
                        "maxLength": 32
                      }
                    },
                    "fps": {
                      "type": "array",
                      "items": {
                        "type": "integer"
                      }
                    },
                    "audio": {
                      "type": "boolean"
                    },
                    "inputSchema": {
                      "type": "object",
                      "x-unknown-members": "public",
                      "additionalProperties": true
                    }
                  },
                  "additionalProperties": false
                },
                "replicate": {
                  "type": "object",
                  "required": [
                    "model"
                  ],
                  "properties": {
                    "model": {
                      "type": "string",
                      "minLength": 1,
                      "maxLength": 200
                    },
                    "textToVideo": {
                      "type": "boolean"
                    },
                    "imageToVideo": {
                      "type": "boolean"
                    },
                    "videoToVideo": {
                      "type": "boolean"
                    },
                    "durationSeconds": {
                      "type": "array",
                      "items": {
                        "type": "number"
                      }
                    },
                    "resolutions": {
                      "type": "array",
                      "items": {
                        "type": "string",
                        "maxLength": 64
                      }
                    },
                    "aspects": {
                      "type": "array",
                      "items": {
                        "type": "string",
                        "maxLength": 32
                      }
                    },
                    "fps": {
                      "type": "array",
                      "items": {
                        "type": "integer"
                      }
                    },
                    "audio": {
                      "type": "boolean"
                    },
                    "inputSchema": {
                      "type": "object",
                      "x-unknown-members": "public",
                      "additionalProperties": true
                    }
                  },
                  "additionalProperties": false
                },
                "fal": {
                  "type": "object",
                  "required": [
                    "model"
                  ],
                  "properties": {
                    "model": {
                      "type": "string",
                      "minLength": 1,
                      "maxLength": 200
                    },
                    "textToVideo": {
                      "type": "boolean"
                    },
                    "imageToVideo": {
                      "type": "boolean"
                    },
                    "videoToVideo": {
                      "type": "boolean"
                    },
                    "durationSeconds": {
                      "type": "array",
                      "items": {
                        "type": "number"
                      }
                    },
                    "resolutions": {
                      "type": "array",
                      "items": {
                        "type": "string",
                        "maxLength": 64
                      }
                    },
                    "aspects": {
                      "type": "array",
                      "items": {
                        "type": "string",
                        "maxLength": 32
                      }
                    },
                    "fps": {
                      "type": "array",
                      "items": {
                        "type": "integer"
                      }
                    },
                    "audio": {
                      "type": "boolean"
                    },
                    "inputSchema": {
                      "type": "object",
                      "x-unknown-members": "public",
                      "additionalProperties": true
                    }
                  },
                  "additionalProperties": false
                },
                "xai": {
                  "type": "object",
                  "required": [
                    "model"
                  ],
                  "properties": {
                    "model": {
                      "type": "string",
                      "minLength": 1,
                      "maxLength": 200
                    },
                    "textToVideo": {
                      "type": "boolean"
                    },
                    "imageToVideo": {
                      "type": "boolean"
                    },
                    "videoToVideo": {
                      "type": "boolean"
                    },
                    "durationSeconds": {
                      "type": "array",
                      "items": {
                        "type": "number"
                      }
                    },
                    "resolutions": {
                      "type": "array",
                      "items": {
                        "type": "string",
                        "maxLength": 64
                      }
                    },
                    "aspects": {
                      "type": "array",
                      "items": {
                        "type": "string",
                        "maxLength": 32
                      }
                    },
                    "fps": {
                      "type": "array",
                      "items": {
                        "type": "integer"
                      }
                    },
                    "audio": {
                      "type": "boolean"
                    },
                    "inputSchema": {
                      "type": "object",
                      "x-unknown-members": "public",
                      "additionalProperties": true
                    }
                  },
                  "additionalProperties": false
                },
                "openai": {
                  "type": "object",
                  "required": [
                    "model"
                  ],
                  "properties": {
                    "model": {
                      "type": "string",
                      "minLength": 1,
                      "maxLength": 200
                    },
                    "textToVideo": {
                      "type": "boolean"
                    },
                    "imageToVideo": {
                      "type": "boolean"
                    },
                    "videoToVideo": {
                      "type": "boolean"
                    },
                    "durationSeconds": {
                      "type": "array",
                      "items": {
                        "type": "number"
                      }
                    },
                    "resolutions": {
                      "type": "array",
                      "items": {
                        "type": "string",
                        "maxLength": 64
                      }
                    },
                    "aspects": {
                      "type": "array",
                      "items": {
                        "type": "string",
                        "maxLength": 32
                      }
                    },
                    "fps": {
                      "type": "array",
                      "items": {
                        "type": "integer"
                      }
                    },
                    "audio": {
                      "type": "boolean"
                    },
                    "inputSchema": {
                      "type": "object",
                      "x-unknown-members": "public",
                      "additionalProperties": true
                    }
                  },
                  "additionalProperties": false
                },
                "google": {
                  "type": "object",
                  "required": [
                    "model"
                  ],
                  "properties": {
                    "model": {
                      "type": "string",
                      "minLength": 1,
                      "maxLength": 200
                    },
                    "textToVideo": {
                      "type": "boolean"
                    },
                    "imageToVideo": {
                      "type": "boolean"
                    },
                    "videoToVideo": {
                      "type": "boolean"
                    },
                    "durationSeconds": {
                      "type": "array",
                      "items": {
                        "type": "number"
                      }
                    },
                    "resolutions": {
                      "type": "array",
                      "items": {
                        "type": "string",
                        "maxLength": 64
                      }
                    },
                    "aspects": {
                      "type": "array",
                      "items": {
                        "type": "string",
                        "maxLength": 32
                      }
                    },
                    "fps": {
                      "type": "array",
                      "items": {
                        "type": "integer"
                      }
                    },
                    "audio": {
                      "type": "boolean"
                    },
                    "inputSchema": {
                      "type": "object",
                      "x-unknown-members": "public",
                      "additionalProperties": true
                    }
                  },
                  "additionalProperties": false
                }
              },
              "additionalProperties": false
            }
          },
          "additionalProperties": false
        },
        "adapters": {
          "type": "object",
          "properties": {
            "openai": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "apiKeyRef": {
                  "type": "string",
                  "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupSecretName"
                  }
                },
                "baseUrl": {
                  "type": "string",
                  "maxLength": 2048,
                  "x-url-credentials": true
                },
                "model": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 200
                },
                "timeoutMs": {
                  "type": "integer"
                },
                "maxConcurrent": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "google": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "apiKeyRef": {
                  "type": "string",
                  "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupSecretName"
                  }
                },
                "baseUrl": {
                  "type": "string",
                  "maxLength": 2048,
                  "x-url-credentials": true
                },
                "model": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 200
                },
                "timeoutMs": {
                  "type": "integer"
                },
                "maxConcurrent": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "xai": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "apiKeyRef": {
                  "type": "string",
                  "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupSecretName"
                  }
                },
                "baseUrl": {
                  "type": "string",
                  "maxLength": 2048,
                  "x-url-credentials": true
                },
                "model": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 200
                },
                "timeoutMs": {
                  "type": "integer"
                },
                "maxConcurrent": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "openrouter": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "apiKeyRef": {
                  "type": "string",
                  "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupSecretName"
                  }
                },
                "baseUrl": {
                  "type": "string",
                  "maxLength": 2048,
                  "x-url-credentials": true
                },
                "model": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 200
                },
                "timeoutMs": {
                  "type": "integer"
                },
                "maxConcurrent": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "replicate": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "apiKeyRef": {
                  "type": "string",
                  "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupSecretName"
                  }
                },
                "baseUrl": {
                  "type": "string",
                  "maxLength": 2048,
                  "x-url-credentials": true
                },
                "model": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 200
                },
                "timeoutMs": {
                  "type": "integer"
                },
                "maxConcurrent": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "fal": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "apiKeyRef": {
                  "type": "string",
                  "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupSecretName"
                  }
                },
                "baseUrl": {
                  "type": "string",
                  "maxLength": 2048,
                  "x-url-credentials": true
                },
                "model": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 200
                },
                "timeoutMs": {
                  "type": "integer"
                },
                "maxConcurrent": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "together": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "apiKeyRef": {
                  "type": "string",
                  "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
                  "x-sensitive": true,
                  "x-secret-reference": {
                    "$ref": "#/$defs/backupSecretName"
                  }
                },
                "baseUrl": {
                  "type": "string",
                  "maxLength": 2048,
                  "x-url-credentials": true
                },
                "model": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 200
                },
                "timeoutMs": {
                  "type": "integer"
                },
                "maxConcurrent": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "drawthings": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "host": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 253
                },
                "port": {
                  "type": "integer"
                },
                "allowLan": {
                  "type": "boolean"
                },
                "model": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 200
                },
                "timeoutMs": {
                  "type": "integer"
                },
                "maxConcurrent": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            },
            "coreml": {
              "type": "object",
              "properties": {
                "enabled": {
                  "type": "boolean"
                },
                "binary": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 1024
                },
                "modelsDir": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 1024
                },
                "model": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 200
                },
                "computeUnits": {
                  "type": "string",
                  "enum": [
                    "auto",
                    "cpuAndNeuralEngine",
                    "all",
                    "cpuAndGPU"
                  ]
                },
                "scheduler": {
                  "type": "string",
                  "pattern": "^[A-Za-z0-9_.-]{1,64}$"
                },
                "timeoutMs": {
                  "type": "integer"
                }
              },
              "additionalProperties": false
            }
          },
          "additionalProperties": false
        }
      },
      "additionalProperties": false
    },
    "appleFm": {
      "type": "object",
      "properties": {
        "enabled": {
          "type": "boolean"
        }
      },
      "additionalProperties": false
    }
  },
  "$defs": {
    "backupSecretName": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}$",
      "x-secret-reference": true,
      "x-secret-reference-kind": "store-name"
    },
    "secretEnvironmentName": {
      "type": "string",
      "pattern": "^[A-Za-z_][A-Za-z0-9_]*$",
      "x-secret-reference": true,
      "x-secret-reference-kind": "env-name"
    },
    "secretFileReference": {
      "type": "string",
      "minLength": 1,
      "x-secret-reference": true,
      "x-secret-reference-kind": "file-path"
    },
    "backupEngineSecretReference": {
      "x-secret-reference": true,
      "x-secret-reference-kind": "engine-input",
      "anyOf": [
        {
          "type": "object",
          "required": [
            "source",
            "provider",
            "id"
          ],
          "minLength": 1,
          "properties": {
            "source": {
              "type": "string",
              "enum": [
                "env",
                "store",
                "file",
                "exec"
              ]
            },
            "provider": {
              "type": "string",
              "pattern": "^[a-z][a-z0-9_-]{0,63}$"
            },
            "id": {
              "type": "string",
              "minLength": 1,
              "maxLength": 256
            }
          },
          "additionalProperties": false
        },
        {
          "enum": [
            "${COHERE_API_KEY}",
            "${OPENAI_API_KEY}",
            "${OPENAI_API_KEY_FALLBACK}",
            "${OPENAI_COMPATIBLE_API_KEY}",
            "${PLUR1BUS_COHERE_API_KEY}",
            "${PLUR1BUS_OPENAI_API_KEY}",
            "${PLUR1BUS_OPENAI_COMPATIBLE_API_KEY}"
          ]
        }
      ]
    }
  },
  "additionalProperties": false
};
