// RE-08: derive wire data and operation signatures from RE-01. Runtime values (AbortSignal,
// functions, capture.done) cross RPC through cancellation/notifications instead of JSON properties.
import { readFileSync } from "node:fs";
const contractPath = new URL("../../../crates/plur1bus-engine/schema/engine-contract.schema.json", import.meta.url);
export const engineContract = JSON.parse(readFileSync(contractPath, "utf8"));
const dataName = (name) => `EngineContract${name}Data`;
const ref = (name) => ({ $ref: `#/$defs/${dataName(name)}` });
const string = { type: "string" };
const object = (properties = {}, required = []) => ({
  type: "object",
  additionalProperties: false,
  ...(required.length ? { required } : {}),
  properties,
});
const opaque = { type: "object", additionalProperties: true };
export function contractWire(value) {
  if (Array.isArray(value)) return value.map(contractWire);
  if (!value || typeof value !== "object") return value;
  return Object.fromEntries(
    Object.entries(value)
      .filter(([key]) => !key.startsWith("x-"))
      .map(([key, v]) => {
        if (key === "$ref") return [key, v.replace("#/$defs/", "#/$defs/EngineContract") + "Data"];
        if (key === "title") return [key, dataName(v)];
        // JSON Schema does not define the Rust-only float format.
        if (key === "format" && ["float", "double"].includes(v)) return [key, undefined];
        return [key, contractWire(v)];
      })
      .filter(([, v]) => v !== undefined),
  );
}
const signature = (type, name) => engineContract.$defs[type]["x-methods"][name];
export function engineRpcSurface() {
  const definitions = {},
    methods = {},
    notifications = {};
  const add = (name, properties, required, result, description, since = "1.7.0") => {
    methods[name] = {
      "x-server": name.startsWith("host.") ? "core" : "engine",
      "x-stability": "experimental",
      "x-since": since,
      ...(name.startsWith("host.") ? { "x-feature": "engine" } : {}),
      description:
        description ??
        `The ${name.slice(name.indexOf(".") + 1)} operation on the ${name.startsWith("host.") ? "Core host-services" : "memory-engine"} RPC endpoint.`,
      params: object(properties, required),
      result,
    };
  };
  const from = (prefix, type) => {
    for (const [name, sig] of Object.entries(engineContract.$defs[type]["x-methods"] ?? {})) {
      const properties = Object.fromEntries(sig.parameters.map((p) => [p.name, contractWire(p.schema)]));
      add(
        `${prefix}.${name}`,
        properties,
        sig.parameters.filter((p) => !p.optional).map((p) => p.name),
        contractWire(sig.returns),
        sig.description,
      );
    }
  };
  add(
    "engine.auth",
    {
      token: { type: "string", minLength: 60, maxLength: 64 },
      clientId: { type: "string", minLength: 1, maxLength: 256 },
    },
    ["token", "clientId"],
    object(
      {
        contract: string,
        rpc: string,
        instanceId: string,
        pid: { type: "integer" },
        capabilities: { $ref: "#/$defs/Capabilities" },
        engineCapabilities: ref("EngineCapabilities"),
      },
      ["contract", "rpc", "instanceId", "pid", "capabilities"],
    ),
  );
  const tokenInteger = { type: "integer", minimum: 0, maximum: 9007199254740991 };
  const tokenString = { type: "string", minLength: 1, maxLength: 512 };
  const tokenMethod = { enum: ["exact", "tokenizer-text", "calibrated", "heuristic"] };
  const tokenRoute = object({ provider: tokenString, platform: tokenString, wire: tokenString, model: tokenString }, ["provider", "platform", "wire", "model"]);
  const tokenBounds = { tokens: tokenInteger, lower: tokenInteger, upper: tokenInteger };
  const tokenSegment = object({ text: string }, ["text"]);
  const tokenMessage = object({
    role: tokenString,
    segments: { type: "array", maxItems: 200, items: tokenSegment },
  }, ["role", "segments"]);
  const tokenItem = object({
    id: tokenString,
    text: string,
    messages: { type: "array", maxItems: 200, items: tokenMessage },
    tools: { type: "array", maxItems: 200, items: opaque },
  }, ["id"]);
  const tokenItems = { type: "array", minItems: 1, maxItems: 200, items: tokenItem };
  add("engine.tokens.count", { family: tokenString, route: tokenRoute, items: tokenItems, cumulative: { type: "boolean" } }, ["items"],
    object({ family: tokenString, method: tokenMethod,
      calibration: object({ version: tokenInteger, observations: tokenInteger }, ["version", "observations"]),
      items: { type: "array", maxItems: 200, items: object({ id: tokenString, ...tokenBounds }, ["id", "tokens", "lower", "upper"]) },
      cumulative: { type: "array", items: object({ id: tokenString, message: tokenInteger, counts: { type: "array", items: object(tokenBounds, ["tokens", "lower", "upper"]) } }, ["id", "message", "counts"]) },
    }, ["family", "method", "calibration", "items"]), "Counts up to 200 independent token inputs. Specify exactly one of family and route and exactly one of text, messages and tools per item.", "1.27.0");
  add("engine.tokens.observe", { observations: { type: "array", maxItems: 200,
    items: object({ route: tokenRoute, family: tokenString,
      estimated: object({ tokens: tokenInteger, method: tokenMethod, version: tokenInteger }, ["tokens", "method", "version"]),
      reported: object({ inputTotal: tokenInteger, cacheRead: tokenInteger, cacheWrite: tokenInteger }),
    }, ["route", "family", "estimated", "reported"]) } }, ["observations"],
    object({ accepted: tokenInteger, missingInput: tokenInteger }, ["accepted", "missingInput"]),
    "Persists numeric calibration observations only from the authenticated live Core. Cache subsets are not added again.", "1.27.0");
  add("engine.tokens.families", {}, [], { type: "array", items: object({
    family: tokenString, method: tokenMethod, artifactState: { enum: ["present", "missing", "license-pending", "not-configured", "invalid", "hash-mismatch"] },
    artifactId: tokenString, sha256: { type: "string", pattern: "^[0-9a-f]{64}$" },
  }, ["family", "method", "artifactState"]) }, "Lists token counting methods and verified artifact availability.", "1.27.0");

  add("engine.open", { agentId: ref("AgentId") }, ["agentId"], ref("AgentStore"));
  add("engine.agent.close", { agentId: ref("AgentId") }, ["agentId"], object());
  add("engine.status", {}, [], { $ref: "#/$defs/EngineProcessStatus" });
  add(
    "engine.adopt",
    { nonce: { type: "string", minLength: 64, maxLength: 64 } },
    ["nonce"],
    object({ status: { $ref: "#/$defs/EngineProcessStatus" } }, ["status"]),
    "Called by a supervisor on a running engine to adopt it. nonce is the current content of run/supervisor.token; the connection it succeeds on becomes the engine's lifeline.",
    "1.17.0",
  );
  add("engine.shutdown", { budgetMs: { type: "number", minimum: 0 } }, [], object());
  add("engine.recall", { query: ref("RecallQuery"), options: ref("RecallOptions") }, ["query"], ref("RecallResult"));
  const metadataLabel = { type: "string", minLength: 1, maxLength: 256 };
  add(
    "engine.capture",
    {
      turn: ref("TurnRecord"),
      options: ref("CaptureOptions"),
      messageMetadata: {
        description: "Since RPC 1.26.0. Authenticated Core only. Each entry corresponds to the message at the same index. Tool fields apply to tool messages only.",
        type: "array",
        maxItems: 256,
        items: object({
          timestamp: { type: "integer", minimum: -8640000000000000, maximum: 8640000000000000, description: "Source time in epoch milliseconds." },
          toolName: metadataLabel,
          isError: { type: "boolean" },
          toolCallId: metadataLabel,
        }),
      },
    },
    ["turn"],
    ref("CaptureHandle"),
  );
  add("engine.capture.wait", { id: string, timeoutMs: { type: "number", minimum: 0 } }, ["id"], {
    anyOf: [ref("CaptureResult"), object({ pending: { const: true } }, ["pending"])],
  });
  add("engine.capture.abort", { id: string, reason: string }, ["id"], object());
  add(
    "engine.checkpoint",
    { agentId: ref("AgentId"), reason: ref("CheckpointReason") },
    ["agentId", "reason"],
    ref("CheckpointResult"),
  );
  add(
    "engine.systemSupplement",
    {},
    [],
    contractWire(signature("Engine", "systemSupplement").returns),
    "The contract's stable synchronous prefix, hydrated by EngineClient and returned as string[].",
  );
  add(
    "engine.channels.register",
    { names: { type: "array", maxItems: 32, uniqueItems: true, items: { ...string, minLength: 1, maxLength: 128 } } },
    ["names"],
    object({ names: { type: "array", items: string } }, ["names"]),
    "Authenticated Core registers its channel vocabulary on every engine connection.",
    "1.27.0",
  );
  from("engine.jobs", "JobRegistry");
  for (const verb of ["run", "history"]) {
    const old = methods[`engine.jobs.${verb}`];
    const opts = old.params.properties.opts;
    delete old.params.properties.opts;
    Object.assign(old.params.properties, opts.properties);
  }
  methods["engine.jobs.run"].params.properties.dueId = { ...string, minLength: 1, maxLength: 128, "x-since": "1.27.0" };
  from("engine.embedding", "EmbeddingService");
  for (const verb of ["embed", "rerank"]) {
    const old = methods[`engine.embedding.${verb}`],
      opts = old.params.properties.o;
    delete old.params.properties.o;
    old.params.required = old.params.required.filter((n) => n !== "o").concat(opts.required ?? []);
    Object.assign(old.params.properties, opts.properties);
  }
  methods["engine.embedding.embed"].params.properties.texts.description =
    "At most 128 texts per request. Larger batches return E_INVALID_PARAMS with reason embedding-batch-too-large.";
  methods["engine.embedding.rerank"].params.properties.docs.description =
    "At most 128 documents per request. Larger batches return E_INVALID_PARAMS with reason embedding-batch-too-large.";
  const probe = methods["engine.embedding.probe"];
  probe.params = object(probe.params.properties.opts.properties);
  add(
    "engine.embedding.fingerprint",
    { normalized: opaque },
    ["normalized"],
    object({ fingerprintId: string }, ["fingerprintId"]),
  );
  add("engine.config.normalizeEmbedding", { raw: opaque }, ["raw"], object({ normalized: opaque }, ["normalized"]));
  from("engine.models", "ModelsService");
  methods["engine.models.warm"].params = object(methods["engine.models.warm"].params.properties.opts.properties);
  add(
    "engine.models",
    {},
    [],
    ref("ModelsStatus"),
    "Compatibility alias for engine.models.status; model readiness follows RE-01's ModelsStatus.",
  );
  from("engine.memory", "MemoryOps");
  for (const action of ["keep", "drop"]) {
    const sig = structuredClone(methods["engine.memory.curation.resolve"]);
    delete sig.params.properties.action;
    sig.params.required = sig.params.required.filter((n) => n !== "action");
    sig.description = `Equivalent to engine.memory.curation.resolve with action ${action}.`;
    methods[`engine.memory.curation.${action}`] = sig;
  }
  from("engine.admin", "AdminOps");
  from("engine.admin.obsidian", "ObsidianOps");
  // Core's migration adapter predates RE-01's parameterless Promise<unknown> declarations.
  // Preserve its actual runtime arguments as optional, closed wire adapters (engine-port.ts).
  const fingerprint = object(
    {
      provider: string,
      model: string,
      dimensions: { type: "number" },
      schemaVersion: { const: 1, "x-since": "1.27.0" },
      prefixScheme: { ...string, "x-since": "1.27.0" },
      revision: string,
      endpoint: string,
      queryPrefix: string,
      passagePrefix: string,
      pooling: string,
      normalize: { type: "boolean" },
      dtype: string,
      artifacts: { type: "array", items: object({ path: string, sha256: string }, ["path", "sha256"]) },
    },
    ["provider", "model", "dimensions"],
  );
  methods["engine.admin.reembedding.plan"].params = object({
    request: object(
      {
        id: string,
        target: object(
          {
            fingerprint,
            secretRef: object({ source: { const: "env" }, provider: { const: "default" }, id: string }, [
              "source",
              "provider",
              "id",
            ]),
          },
          ["fingerprint"],
        ),
        targetGeneration: string,
        confirmationTtlMs: { type: "number" },
      },
      ["id", "target"],
    ),
  });
  for (const verb of ["apply", "resume"])
    methods[`engine.admin.reembedding.${verb}`].params = object({
      request: object({ id: string, token: string }, ["id", "token"]),
    });
  methods["engine.admin.reembedding.validate"].params = object({ request: object({ id: string }, ["id"]) });
  methods["engine.admin.reembedding.status"].params = object({ id: string });

  for (const [verb, key, description] of [
    ["switch", "token", "Authenticated Core selects the validated target using the plan proof. The supervisor owns config activation."],
    ["rollback", "newId", "Authenticated Core obtains a reverse plan from the active generation to the source vector space."],
  ]) {
    const method = methods[`engine.admin.reembedding.${verb}`];
    method["x-since"] = "1.27.0";
    method.description = description;
    method.params = object({ request: object({ id: string, [key]: string }, ["id", key]) }, ["request"]);
  }

  const checkpointRevision = { type: "string", pattern: "^[a-f0-9]{64}$" };
  const optionalCheckpointRevision = { anyOf: [checkpointRevision, { type: "null" }] };
  const checkpoint = { ...opaque, required: ["v", "id"], properties: { v: { const: 1 }, id: string } };
  add("engine.admin.reembedding.checkpoint.get", {}, [],
    object({ revision: optionalCheckpointRevision, checkpoint: { anyOf: [checkpoint, { type: "null" }] } }, ["revision", "checkpoint"]),
    "Read the private re-embedding restart checkpoint over the authenticated Core link without an audit write. E_NOT_AVAILABLE reason=composition-pending; E_STORAGE reason=state-corrupt|state-unreadable.", "1.28.0");
  add("engine.admin.reembedding.checkpoint.put", { revision: optionalCheckpointRevision, checkpoint }, ["revision", "checkpoint"],
    object({ revision: checkpointRevision }, ["revision"]),
    "Commit the private checkpoint if the observed revision holds. Replaying the committed bytes returns their revision. E_INVALID_PARAMS for an invalid checkpoint; E_CONFLICT reason=checkpoint-changed; E_STORAGE reason=state-corrupt|state-unreadable; E_NOT_AVAILABLE reason=composition-pending.", "1.28.0");

  add(
    "engine.media.index",
    {
      mediaId: { ...string, minLength: 1, maxLength: 100, pattern: "^[A-Za-z0-9_-]+$" },
      kind: { ...string, enum: ["image", "video", "audio"] },
      mime: { ...string, minLength: 1, maxLength: 100 },
      source: { oneOf: [
        object({ path: { ...string, minLength: 1, maxLength: 4096 } }, ["path"]),
        object({ bytes: {
          type: "array", minItems: 1, maxItems: 1048576,
          items: { type: "integer", minimum: 0, maximum: 255 },
        } }, ["bytes"]),
      ] },
      scope: ref("Principal"),
      caption: { ...string, maxLength: 65536 },
      captionSource: { ...string, enum: ["prompt", "user", "auto"] },
    },
    ["mediaId", "kind", "mime", "source", "scope"],
    object({
      segments: { type: "integer", minimum: 0 },
      state: { ...string, enum: ["indexed", "pending", "unsupported-kind", "failed"] },
    }, ["segments", "state"]),
    "Index one Core-authorized media item. Captioning and codec admission remain with the Core.",
    "1.28.0",
  );

  add(
    "engine.dreams.import",
    { legacyWriterRetired: { const: true } },
    ["legacyWriterRetired"],
    object({ imported: { type: "boolean" } }, ["imported"]),
    "Import the legacy dreaming ledger once over the verified Core link after the Core has retired the writer. Read and mutation methods return E_NOT_AVAILABLE reason=dream-ledger-not-imported before this operation. An unsupported ledger version returns E_NOT_AVAILABLE reason=dream-ledger-version-unsupported.",
    "1.28.0",
  );
  add(
    "engine.dreams.diary",
    { agentId: { $ref: "#/$defs/AgentId" } },
    ["agentId"],
    object({
      agentId: { $ref: "#/$defs/AgentId" },
      path: { oneOf: [{ type: "string" }, { type: "null" }] },
      exists: { type: "boolean" },
      bytes: { type: "integer" },
      text: string,
      truncated: { type: "boolean" },
    }, ["agentId", "path", "exists", "bytes", "text", "truncated"]),
    "Read the workspace diary over the verified Core link. Untrusted paths and read failures are reported. The Core applies its public redaction before returning the text.",
    "1.28.0",
  );
  add(
    "engine.dreams.log",
    {
      agentId: { $ref: "#/$defs/AgentId" },
      phase: { $ref: "#/$defs/DreamPhase" },
      runId: string,
      limit: { type: "integer", minimum: 1, maximum: 1000 },
    },
    [],
    object({ runs: { type: "array", items: { $ref: "#/$defs/DreamRun" } }, log: string }, ["runs"]),
    "Read imported dream runs over the verified Core link, newest first. With runId, apply any supplied agent and phase filters and include the private per-run log when present. Untrusted paths and read failures are reported.",
    "1.28.0",
  );
  const schedulePlan = { $ref: "#/$defs/EngineDreamSchedulePlan" };
  add(
    "engine.dreams.schedule",
    {
      agentId: { $ref: "#/$defs/AgentId" },
      edit: object({
        phase: { $ref: "#/$defs/DreamPhase" },
        expected: schedulePlan,
        desired: schedulePlan,
      }, ["phase", "expected", "desired"]),
    },
    ["agentId"],
    object({ schedules: { type: "array", items: { $ref: "#/$defs/DreamSchedule" } } }, ["schedules"]),
    "Read an agent's schedules or atomically apply an edit over the verified Core link after engine.dreams.import. Cron and timezone have bounded lengths and reject control characters. The Core validates their syntax and computes the next run. A stale expected schedule returns E_CONFLICT.",
    "1.28.0",
  );
  add(
    "engine.dreams.status",
    { agentId: { $ref: "#/$defs/AgentId" } },
    [],
    object({
      schemaVersion: { type: "integer" },
      agents: { type: "array", items: { $ref: "#/$defs/EngineDreamsStatusAgent" } },
    }, ["schemaVersion", "agents"]),
    "Read the durable dreaming status over the verified Core link. The Core supplies live scheduler counters, thresholds and diary metadata.",
    "1.28.0",
  );

  const epoch = { type: "integer", minimum: 0 };
  const directChat = { channel: string, accountId: string, chatId: string };
  const attempt = { type: "integer", minimum: 1, maximum: 1000000 };
  const reminderId = { ...string, pattern: "^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$" };
  const reminded = { ...string, minLength: 1, maxLength: 512 };
  add(
    "engine.reminders.claim",
    {
      agentId: { $ref: "#/$defs/AgentId" },
      channels: { type: "array", maxItems: 64, items: { ...string, minLength: 1, maxLength: 64 } },
    },
    ["agentId", "channels"],
    object({
      deliveries: { type: "array", items: object({
        id: reminderId, attempt, user: reminded, ...directChat, remindAt: epoch, notAfter: epoch, text: string, message: string,
      }, ["id", "attempt", "user", "channel", "accountId", "chatId", "remindAt", "notAfter", "text", "message"]) },
      questions: { type: "array", items: object({
        ...directChat, reason: { ...string, enum: ["time", "past", "topic", "condition", "repeats", "several", "unclear"] }, text: string, suggestedAt: epoch,
      }, ["channel", "accountId", "chatId", "reason", "text"]) },
    }, ["deliveries", "questions"]),
    "Take the reminders of an agent that are due now and go to a direct chat on one of these channels, over the verified Core link. What is returned is marked as being delivered: send `message` once, to that chat and not after `notAfter`, and report it with engine.reminders.settle. It is never returned again unless the delivery is reported as refused. Questions are requests that were not clear enough to set a reminder; each is returned once. Both lists are empty unless `reminders.deliveryMode` is `host_callback`.",
    "1.28.0",
  );
  add(
    "engine.reminders.settle",
    {
      agentId: { $ref: "#/$defs/AgentId" },
      user: reminded,
      id: reminderId,
      attempt,
      outcome: { ...string, enum: ["delivered", "refused", "unknown"] },
    },
    ["agentId", "user", "id", "attempt", "outcome"],
    object({ state: { ...string, enum: ["dispatched", "failed", "unconfirmed", "stale"] }, nextAt: epoch }, ["state"]),
    "Report what became of a claimed reminder over the verified Core link. Only `refused`, a plain no or nothing sent, opens it for another attempt from `nextAt` on; without `nextAt` the next conversation mentions it. `unknown` leaves it unconfirmed: it is not sent again. `stale` means that the report changed nothing. The same report may be repeated.",
    "1.28.0",
  );

  from("engine.stores", "StoreOps");
  add(
    "engine.snapshot.create",
    { out: string, label: { type: "string", minLength: 1, maxLength: 40, "x-since": "1.27.0" } },
    ["out"],
    opaque,
    "The engine-owned snapshot report (RE-10). Paths are local to the engine process.",
  );
  add(
    "engine.snapshot.verify",
    { dir: string },
    ["dir"],
    opaque,
    "The engine-owned snapshot verification report (RE-10).",
  );
  add("engine.tombstones.reapply", {}, [], opaque, "The engine-owned restored tombstone reapplication report (RE-10).");
  add(
    "host.llm.complete",
    { agentId: ref("AgentId"), params: ref("LlmParams") },
    ["params"],
    ref("LlmResult"),
    "Engine delegation only; uses the normal provider router, budget admission, privacy and D109 gates. T2 must send the owning registered agentId outside RE-01 LlmParams. agentId stays optional in the additive wire schema, but Core denies missing, unknown or unauthorized attribution before accessing the provider.",
  );
  const denyReasons = ["invalid-url", "scheme", "port", "host-not-allowed", "loopback", "private-address", "not-found"];
  const decision = {
    oneOf: [
      object(
        {
          allowed: { const: true },
          host: string,
          port: { type: "integer", minimum: 1, maximum: 65535 },
          address: string,
          family: { type: "integer", enum: [4, 6] },
        },
        ["allowed", "host", "port", "address", "family"],
      ),
      object({ allowed: { const: false }, reason: { enum: denyReasons }, message: string }, [
        "allowed",
        "reason",
        "message",
      ]),
    ],
  };
  add(
    "host.egress.decide",
    {
      scheme: { enum: ["http", "https"] },
      host: { type: "string", minLength: 1, maxLength: 253 },
      port: { type: "integer", minimum: 1, maximum: 65535 },
    },
    ["scheme", "host", "port"],
    decision,
    "Engine delegation only; evaluates the exact target with the core egress policy before each hop.",
  );
  add(
    "host.secret.get",
    { name: { type: "string", minLength: 1, maxLength: 256 } },
    ["name"],
    object({ value: { type: ["string", "null"] } }, ["value"]),
    "Engine delegation only; reads a fresh audited lease and revokes it before returning. Never log its value.",
  );
  add(
    "host.workspaceDir",
    { agentId: ref("AgentId") },
    ["agentId"],
    object({ path: { type: ["string", "null"] } }, ["path"]),
  );
  add(
    "host.jobs.authority",
    { agentId: ref("AgentId"), job: ref("JobName"), dryRun: { type: "boolean" } },
    ["agentId", "job", "dryRun"],
    { anyOf: [ref("Principal"), { type: "null" }] },
    "Engine delegation only. Resolve the unique, currently authorized person for a standing memory job grant.",
    "1.26.0",
  );
  add(
    "host.jobs.authorities",
    { agentId: ref("AgentId"), job: ref("JobName"), dryRun: { type: "boolean" } },
    ["agentId", "job", "dryRun"],
    object({ principals: { type: "array", maxItems: 64, items: ref("Principal") } }, ["principals"]),
    "Engine delegation only. Authorized private partitions, with the stored owner first.",
    "1.27.0",
  );
  add("host.event", { name: ref("EngineEventName"), payload: {} }, ["name", "payload"], object());
  add("host.journalBacklog", {}, [], { anyOf: [ref("JournalBacklog"), { type: "null" }] });
  notifications["engine.capture.done"] = {
    "x-server": "engine",
    "x-stability": "experimental",
    "x-since": "1.7.0",
    ...object({ id: string, result: ref("CaptureResult") }, ["id", "result"]),
  };
  notifications["egress.changed"] = {
    "x-server": "core",
    "x-stability": "experimental",
    "x-since": "1.7.0",
    ...object(),
    description: "Engine policy cache invalidation; emitted when the core's egress policy changes.",
  };
  const engineEvent = {
    "x-server": "engine",
    "x-stability": "experimental",
    "x-since": "1.7.0",
    ...object({ name: ref("EngineEventName"), payload: {} }, ["name", "payload"]),
  };
  definitions.EngineTransportEvent = Object.fromEntries(
    Object.entries(engineEvent).filter(([key]) => !key.startsWith("x-")),
  );
  // Only data transitively referenced by wire operations is imported, with a prefix to avoid public Core type collisions.
  const pending = [ref("EngineStatus"), methods, notifications, engineEvent];
  const scan = (value) => {
    if (Array.isArray(value)) return value.forEach(scan);
    if (!value || typeof value !== "object") return;
    if (typeof value.$ref === "string" && value.$ref.startsWith("#/$defs/EngineContract")) {
      const key = value.$ref.slice("#/$defs/".length),
        name = key.slice("EngineContract".length, -"Data".length);
      if (!definitions[key]) {
        definitions[key] = contractWire(engineContract.$defs[name]);
        scan(definitions[key]);
      }
    }
    Object.values(value).forEach(scan);
  };
  pending.forEach(scan);
  // The process endpoint extends the frozen RE-01 status only on the wire. Keep every
  // contract field and its requiredness unchanged so older engine status results remain valid.
  const processStatus = structuredClone(definitions[dataName("EngineStatus")]);
  processStatus.title = "EngineProcessStatus";
  processStatus.description = "Engine status with optional process, lifeline and transport health metadata.";
  processStatus["x-since"] = "1.17.0";
  processStatus.properties.degraded.description =
    "Process status reports composition-pending/recall while memory and journal composition is incomplete, and closed/engine after close. While open, embedding and reranker readiness can report model-failed or models-warming as described by EngineStatus; null means no degradation.";
  const addedProperty = (schema) => ({ ...schema, "x-since": "1.17.0" });
  const counter = addedProperty({ type: "integer", minimum: 0 });
  Object.assign(processStatus.properties, {
    rpc: addedProperty(string),
    instanceId: addedProperty(string),
    pid: addedProperty({ type: "integer" }),
    process: addedProperty(
      object(
        {
          state: addedProperty({ type: "string", enum: ["ready", "orphaned", "stopping"] }),
          orphanedSince: addedProperty({ type: ["number", "null"] }),
        },
        ["state", "orphanedSince"],
      ),
    ),
    counters: addedProperty(
      object(
        {
          requests: counter,
          authFailures: counter,
          activeConnections: counter,
          capturesPending: counter,
          capturesCompleted: counter,
          acceptErrors: counter,
        },
        ["requests", "authFailures", "activeConnections", "capturesPending", "capturesCompleted"],
      ),
    ),
    schedulerLagMs: addedProperty({ type: "number", minimum: 0 }),
  });
  definitions.EngineProcessStatus = processStatus;
  return { definitions, methods, notifications, engineEvent };
}

// Replace one object member without reformatting unrelated, hand-authored RPC definitions.
function memberRange(text, name, spaces) {
  const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = new RegExp(
    `(^${spaces === undefined ? "[ \\t]*" : " ".repeat(spaces)})"${escaped}"\\s*:\\s*`,
    "m",
  ).exec(text);
  if (!match) return null;
  const start = match.index + match[0].length;
  let i = start,
    depth = 0,
    quoted = false,
    escape = false;
  for (; i < text.length; i++) {
    const ch = text[i];
    if (quoted) {
      if (escape) escape = false;
      else if (ch === "\\") escape = true;
      else if (ch === '"') quoted = false;
      continue;
    }
    if (ch === '"') {
      quoted = true;
      continue;
    }
    if (ch === "{" || ch === "[") depth++;
    else if (ch === "}" || ch === "]") {
      if (depth === 0) break;
      depth--;
      if (depth === 0) {
        i++;
        break;
      }
    } else if ((ch === "," || ch === "\n") && depth === 0) break;
  }
  return { start, end: i, indent: match[1] };
}
function setMember(text, group, name, value) {
  const range = memberRange(text, group, group === "$defs" ? 2 : 4);
  if (!range) throw new Error(`RPC schema namespace ${group} is missing or has inconsistent indentation`);
  const inner = text.slice(range.start, range.end);
  const found = memberRange(inner, name);
  if (found && JSON.stringify(JSON.parse(inner.slice(found.start, found.end))) === JSON.stringify(value)) return text;
  const indent = found?.indent ?? `${range.indent}  `;
  const rendered = JSON.stringify(value, null, 2).replaceAll("\n", `\n${indent}`);
  const updated = found
    ? inner.slice(0, found.start) + rendered + inner.slice(found.end)
    : `{\n${indent}${JSON.stringify(name)}: ${rendered},` + inner.slice(1);
  return text.slice(0, range.start) + updated + text.slice(range.end);
}
export function syncEngineSchema(schemaPath, writeFile) {
  let text = readFileSync(schemaPath, "utf8").replaceAll("\r\n", "\n");
  const schema = JSON.parse(text),
    surface = engineRpcSurface();
  text = text.replace("/schema/rpc/1.6.0/rpc.schema.json", "/schema/rpc/1.7.0/rpc.schema.json");
  text = text.replace("PLUR1BUS harness RPC 1.6.0", "PLUR1BUS harness RPC 1.7.0");
  text = text.replace(
    "core, supervisor or (methods only, since 1.3.0) module.",
    "core, supervisor, module (methods only), or engine (since 1.7.0). host.* is served by core and requires the engine principal at dispatch.",
  );
  if (schema["x-rpc-version"] === "1.6.0") text = text.replace('"x-rpc-version": "1.6.0"', '"x-rpc-version": "1.7.0"');
  if (!["1.6.0", "1.7.0", "1.8.0", "1.9.0", "1.10.0", "1.11.0", "1.12.0", "1.13.0", "1.14.0", "1.15.0", "1.16.0", "1.17.0", "1.18.0", "1.19.0", "1.20.0", "1.21.0", "1.22.0", "1.23.0", "1.24.0", "1.25.0", "1.26.0", "1.27.0", "1.28.0"].includes(schema["x-rpc-version"]))
    throw new Error("RE-08: RPC version changed; agree the next minor before generating engine methods");
  for (const [name, value] of Object.entries(surface.definitions)) text = setMember(text, "$defs", name, value);
  const delegation = object(
    { clientId: { const: "plur1bus-engine" }, token: { type: "string", pattern: "^[a-fA-F0-9]{64}$" } },
    ["clientId", "token"],
  );
  text = setMember(text, "$defs", "EngineDelegation", delegation);
  for (const [name, value] of Object.entries(surface.methods)) text = setMember(text, "methods", name, value);
  for (const [name, value] of Object.entries(surface.notifications))
    text = setMember(text, "notifications", name, value);
  const event = { ...schema.$defs.notifications["engine.event"], "x-engine-notification": surface.engineEvent };
  text = setMember(text, "notifications", "engine.event", event);
  const auth = structuredClone(schema.$defs.methods["core.auth"]);
  auth.params.properties.engine = { $ref: "#/$defs/EngineDelegation" };
  text = setMember(text, "methods", "core.auth", auth);
  JSON.parse(text);
  if (text !== readFileSync(schemaPath, "utf8")) writeFile(schemaPath, text);
  return JSON.parse(text);
}
