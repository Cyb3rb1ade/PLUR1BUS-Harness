# Core diagnostic logging (D111 writers)

The Core writer lives in `packages/core/src/logs/writer.ts`. It uses the existing, read-only
`@plur1bus/log-schema` record schema, catalogue, level map, byte limits and redaction data.
It creates no network connections and has no exporter. Audit remains owned by the audit module;
this writer rejects audit and payload events and cannot open either stream's file.

## Records and files

`createWriter({ dir: <home>/logs, role: "core", source: { kind: "harness", id: "core", version } })`
writes JSONL to `core.log`; wrapped output uses a writer with role `core.out`, producing
`core.out.log`. Rotated generations are `core.log.1`, `.2`, etc. These are the names already
consumed by `logs.query` and `logs.tail`, which continue to read legacy records too.

New records have the schema's fixed key order:

```json
{"ts":"2026-10-07T00:00:00.000Z","level":"info","source":{"kind":"harness","id":"core","version":"0.1.0"},"event":"core.process.started","msg":"core started","trace_id":"4bf92f3577b34da6a3ce929d0e0e4736","span_id":"00f067aa0ba902b7","attrs":{"pid":4242}}
```

`write(event, attrs, { source?, level?, stream? })` derives the constant message and default level
from the catalogue. Every new record is validated against both schema and event-specific attrs
before enqueueing. Unknown events throw with `strict: true`; otherwise they produce a redacted
`log.unregistered` record. Audit/payload events and invalid attribution, attrs or levels are refused.

New records flush every second or after 64 records; transitional legacy calls flush synchronously to preserve existing diagnostic readers. `flush()` drains it synchronously; `close()`
also emits pending dedup/drop summaries. The queue is appended in order, in batches of at most 256 records, each batch under one acquisition of the shared native
role lock (`O_APPEND`, one fsync per durable batch); other processes interleave between batches, never inside a line. Handles close before rotation and deletion, including on Windows.
Files are secured with the existing module API's private-path helper (0600 on POSIX; Windows ACL).
An I/O failure retains the unwritten queue head for retry; a producer's explicit flush can throw.
The Core bootstrap registers `uncaughtExceptionMonitor` and `exit` flushes without replacing the
process's exception behavior. SIGKILL and power loss cannot flush an in-memory queue.

The sole initialization seam is `core.ts` where the logger is created after loading configuration.
The adapter in `logs/bootstrap.ts` maps Core start/ready/stop and scheduler skips to catalogue
records. Existing callers retain `{at,level,role,...,msg}` through `writeLegacy` (a caller field named `at`, `level`, `role` or `msg` is dropped; the envelope wins); the same writer
redacts and bounds those records and owns their sink. This avoids migrating unrelated call sites
or keeping two rotation owners. Legacy records are a temporary compatibility path, not D111 records.

## Levels

The shared six levels are `trace`, `debug`, `info`, `warn`, `error`, `fatal`. The minimum resolves
exact `kind:id`, longest prefix ending at a `/` boundary, kind, then global default.
`updateLevels({ defaultLevel, levels, traceUntil })` replaces the snapshot atomically and removing
an override restores inheritance. Changed entries emit `log.level.changed`; unchanged snapshots stay quiet.

The `logs.levels` RPC (Owner/Admin, RBAC action `logs.query`) reads or merges that snapshot. Empty
params return the current view. `levels` merges overrides; `unset` removes named keys and restores
inheritance; `defaultLevel` and `traceUntil` replace those fields when present (`traceUntil: null`
clears the expiry). The change takes effect immediately and is live-only: no configuration file is
rewritten, and a restart restores `core.logLevel`. Writes are audited (`action: "logs.levels"`).
Persistent `logs.levels.*` config keys remain a follow-up.

A trace level requires an expiry expressed as epoch milliseconds, in the future and at most 24 hours
away. Resolution after expiry returns debug and emits `log.level.expired` once per observed source
per snapshot. `now` is injectable for tests. The existing `core.logLevel` live setter is wired into
the adapter. Fatal records bypass rate limiting and dedup. This module does not provide notifications.

## Redaction, limits and suppression

Writer-side redaction reuses `logs/redact.ts` and the shared data, before truncation. It covers
sensitive keys/headers, vendor tokens, JWT/PEM, environment values, URL credentials/query/fragment,
credential paths and optional PII (`redactPii`, false by default). GitHub tokens of the `ghp_`, `gho_`, `ghs_`, `ghu_`, `ghr_` and `github_pat_` families are covered, and so are the credentials in the path of a Telegram bot, Slack, Discord or Teams webhook URL. The `detail` of an audit event goes through the same redactor where it is serialised (the chain and both `audit.log` writers). `registerSecret(value)` adds known
values of at least eight characters plus base64, base64url (each with and without padding), hex (lower and upper case) and URL encodings to an in-memory registry
capped at the 256 newest values (LRU). The secret store registers every value it sets, rotates, reveals or leases (`secrets/redaction.ts`); the registry fans out to the core log, the discovery and exec writers, the policy audit, `logs.query`/`logs.tail` and the doctor report. A retired or deleted value stays masked: the writer has no unregister. Pure hexadecimal hashes remain readable.
Path matching uses the existing reader's lexical canonicalisation; filesystem/symlink-aware D109
canonicalisation remains a follow-up. A redactor failure drops the original and writes only
`log.redaction.failed` and its registered attempted event. No exception text is written.
Two limits of the free-text `key=value` rule in `logs/redact.ts` are not yet enforced (both are `KNOWN GAP` todo tests in `logger.test.ts`): a secret-keyed pair that follows a `Name:` prefix is not always redacted, and the rule is quadratic in the length of an unbroken word run (about 0.8 s at 4 KiB, 4 s at 8 KiB), so a very long unbroken line is slow to redact.

Messages are bounded by the catalogue and 2 KiB. Attrs are bounded by 8 KiB and the serialized
record by 4 KiB. Strings are cut at UTF-8 code-point boundaries with `…`; large arrays are shortened.
`attrs.truncated` and `attrs.bytes` mark the original size. Required attribute types remain intact;
a record that cannot fit while satisfying its schema is refused.

Identical redacted records share a 60-second window: the first is emitted immediately, and a
summary repeats the same event with `attrs.repeat` counting all occurrences, including the first,
and `attrs.window_ms: 60000`. Trace contexts are kept separate. Dedup state is bounded to 1,000
keys; eviction emits its pending summary. Fatal records are never deduplicated; audit is not written
here. After dedup, a source receives a token bucket of 100 records/second, burst 500. Excess records
produce `log.suppressed` with a drop count. Reader timestamps/cursors are unaffected.

## Supervisor configuration values (SH2)

The Rust Supervisor registers root and installed-module configuration values from `x-sensitive` and
`x-url-credentials` before its first startup record. It refreshes that registry from the exact running snapshot
after recovery and before applying accepted live changes or notifying consumers. Module installation and child
spawns also refresh installed-module annotations against that running snapshot. Structured Supervisor records
and captured child stdout/stderr share the registry. URL declarations contribute only userinfo passwords, token-like usernames, credential-named query/fragment values and token-like parameter values; ordinary usernames, benign parameters, public hosts and paths are not registered as whole URLs. Argument/environment collections contribute credential assignments and token-like parts rather than whole lists or source paths. Unknown config strings stay private when no typed public declaration applies.

Safe references matched by the schema's `x-secret-reference` form remain readable in configuration views, audit
changes and log text: their names, providers and source ids describe provisioning, not credential values. The
reference policy in the configuration schema rejects pasted-key shapes, including known token prefixes, excessive
name length and high entropy. Such inputs are masked and registered as literals. Source paths with an explicit path
prefix retain ordinary path syntax and length; bare token-shaped file or exec ids receive the same protection as
names. The CLI's configuration commands and the Supervisor warn with the key and value-free guidance. Reference
classification never reads a target or a secret backend. A string also configured as an inline literal remains
registered even if it equals a readable reference name; actual secret-store values remain protected independently.

This unstructured value matching retains the existing eight-byte minimum, including for values inside structured
Supervisor log fields. It covers raw, base64, base64url, percent, hex and JSON-escaped forms. Short bare credentials
are outside this registry's guarantee; schema-projected public configuration masks declared literals at every length.
The Rust output pump adds no generic URL, token-pattern or key-name backstop. Core's contextual redactor remains separate.

Current values remain pinned; the registry keeps the newest 256 retired values. Each spawned generation also retains
its initial matcher until its output streams close, protecting shutdown output after later rotations evict an old value.
The pump processes 8 KiB reads with at most a 64 KiB match suffix and three additional UTF-8 boundary bytes, so an
unbroken line cannot grow its buffer without limit. It preserves public bytes, including UTF-8 split across reads.

An unreadable configuration, unavailable module sensitivity metadata, poisoned registry or matcher-capacity failure
withholds the payload and writes a value-free reason. A malformed startup configuration cannot run; its first valid
running snapshot restores logging. Other failures require repair and a Supervisor restart because a later snapshot
cannot reconstruct unclassified historical values. Matcher limits are 64 KiB per encoded candidate, 2 MiB of literal
candidates and 131,072 byte-transition states. These limits fail closed. The streaming matcher retains only a suffix
that can still become a known value, so small public writes flush without waiting for another read or EOF.

Validation: `cargo test -p plur1bus --test supervisor_log_redaction` exercises real Supervisor startup, accepted
changes and both child streams; `cargo test -p plur1bus --bin plur1bus supervisor::log_redaction::tests` covers
encoding, lifetime, bounded-buffer, UTF-8 and rotation behavior.

## Rotation and retention

Rotation occurs before a line crosses `maxBytes` (default 20 MiB) or on a UTC-day transition.
`keep` defaults to five generations; `setRotation` updates it live. `retentionDays` defaults to 14,
with zero disabling age pruning. Startup and daily maintenance delete only this role's expired,
regular, numbered generations and emit `log.retention.pruned`. Active files, symlinks, audit,
payload, and other roles' files are excluded. No descriptors remain open across deletion.

## Child output and hard signals

`wrapOutput(writer, { stdout?, stderr? })` consumes existing child streams; omit stdout when it
carries MCP protocol. It neither spawns a process nor changes its environment. `OutputLines` also
accepts chunks directly, making fake-clock and split-boundary tests deterministic. `exec.run` pipes
stdout and stderr through `OutputLines` into a writer with role `core.out` (`core.out.log`). Only
secretish names or explicitly requested non-locale values of eight or more characters are redacted,
via a per-exec snapshot so one child's env cannot rewrite later children; PATH, TERM, LANG, TZ,
TEMP, TMP, HOME and lookup variables are not registered. The exec writer flushes on its 1s timer
and again after each run. A stdio MCP server's stderr takes the same road: `McpConnection` splits it into lines,
removes the server's declared secrets (ADR-014 §7), and passes the lines through `OutputLines` into a second writer
of role `core.out` whose source is `harness` / `mcp` (`composition/`), so a line is a `process.output.line` with
`stream: "stderr"` and `untrusted: true`, capped, redacted and rate-limited like exec output. The protocol stdout
is never written as output lines. Without a writer (`RegistryOptions.output` unset, as in unit tests of the registry)
the older `mcp.server.stderr` debug record is written instead, never both. The record does not name the server;
the `mcp.server.started` record carries the pid and the name.

Each stream assembles UTF-8 lines across reads, strips ANSI/OSC and C0/C1 controls (tabs survive),
redacts and truncates. A partial line is emitted after one second idle (`tick` from the exec timer,
then `flush`). Memory per line is bounded at 64 KiB; larger lines are replaced wholesale by
`[TRUNCATED:oversized-line]` with their original byte count, rather than exposing a credential
prefix from discarded bytes. Framed text is redacted first (a window of twice the cut, so a secret that starts before
the cut is masked from its start even when it runs on past it) and then cut to 4096 bytes (`LIMITS.lineBytes`); the
writer redacts again afterwards.
A private key printed by a child spans many lines and the writer sees one line at a time, so each stream tracks the
`-----BEGIN … PRIVATE KEY-----` … `-----END … PRIVATE KEY-----` block itself (the markers of the `pem-private-key` rule):
every line inside the block, the marker lines included, is written as `[REDACTED:pattern]`, text on the marker lines
outside the block is kept, and an unterminated block stays masked to the end of the stream. The state advances on lines
the rate limiter drops.
Each stream has its own 100/s, burst-500 bucket and emits `process.output.suppressed` with the count.

`process.output.line` always has level info, `stream`, `attrs.text`, `attrs.untrusted: true`.
JSON, `ERROR:` and `panic` are text and cannot forge events or levels. `signalLevel` separately maps
exit/signal, HTTP status plus retry decision, and typed protocol failure to info/warn/error.
There are no stderr text-prefix exceptions in the decided spec (§2.4.7).

## Trace context

`parseTraceparent`, `newTrace`, `withTrace` and `currentTrace` implement strict W3C version-00
carriers and AsyncLocalStorage isolation. Every new record gets a valid trace id and span id.
`fromRpcMeta(meta, trusted)` adopts only a valid carrier from a caller explicitly marked authenticated
and trusted; other callers start a new trace with `link_trace_id`. Authenticated RPC dispatch in
`packages/core/src/rpc/server.ts` runs each handler under `withTrace(fromRpcMeta(params._meta, true))`.
`params._meta` is stripped before schema validation (design §2.8). Invalid, all-zero or untrusted
carriers start a new trace instead of being adopted. No helper sends a trace carrier to an external
vendor.

## The front door's lines (Phase 4, P4D-7)

With `core.impl: "rust"` two processes write `core.log`: the TypeScript core (behind the front door, as before) and
the front door, `plur1bus-core`. The front door's diagnostics are transitional lines with `src: "front-door"`:

```json
{"at":"2026-11-15T04:19:24.512Z","level":"info","role":"core","failed":false,"src":"front-door","msg":"core stopped"}
```

They pass through the Rust port of this writer (`crates/plur1bus-core/src/logs/`), which takes the same native role
lock per batch, so lines of the two processes interleave between batches and never inside a line, and either one
rotates. The front door takes `core.logLevel`, `logs.maxBytes` and `logs.keep` from config.json at its start and
follows the configuration afterwards; it writes no catalogue event of the process and no `log.level.changed`, and a
`logs.levels` call changes the TypeScript core's writer only. The same lines still go to stderr, so under the
supervisor they are in `core.out.log` as well.

The front door never waits for its log: a line is queued (1024 lines) for a thread that writes it, so

- `at` is the time that thread wrote the line, which under contention for the role lock is later than the event and
  can sort a line after the TypeScript core's lines about the same moment;
- lines that find the queue full are counted and reported as `{"dropped":N,"msg":"front door log lines dropped"}`;
- a `warn` or `error` message that repeats is written once per second, followed at the end of that second by
  `{"line":"<message>","repeated":N,"msg":"front door log line repeated"}` with the first line's fields (stderr has
  every line); `info` lines are written each;
- the thread waits for a lock at most one second (the writer then keeps its lines for its next try), and a stop waits
  for the thread at most five; what was not written by then, or what the lock kept out at the stop, is on stderr only.

## Engine failure records

With `engine.implementation: "rust"` the engine writes catalogue records to stderr; under the
supervisor they are in `logs/engine.out.log`, which `plur1bus logs query --component engine.out`
reads and the support bundle includes. Records never carry memory text, IDs or paths.

- `engine.capture.failed` (error): a capture, or a part of it, failed. `operation` names the stage
  (`capture-worker`, `capture-pipeline`, `neo-capture`, `post-turn-queue`, `replay-state`,
  `late-capture-settlement`, `batch-embedding`, after which single embeddings are tried) and
  `reason` the class, for example `store-failure`, `embedding-failure`, `host-failure` or `cancelled`.
- `engine.status.degraded` (warn): something the engine does beside answering cannot be done.
  `component` and `reason` say what:
  - `capture`: `reminder-refused` (that reminder is not stored), `composition-incomplete`,
    `close-budget-exceeded`, `close-budget-exceeded-composing`, `recovery-first-pass-panicked`,
    `recovery-sweep-panicked`, `contradiction-check-unavailable`.
  - `neo`: `drain-panicked` (entries stay pending), `forgotten-messages-not-all-named` (a journal, a
    table or a registry could not be read; it is tried again every hour), `dreams-hidden-by-their-time`
    (nothing says when a forgotten message was said, so earlier light dreams that do not name their messages are hidden),
    `episode-state-behind` (an earlier late turn had stopped the episodes of a session; it goes on with a new one),
    `episode-plan-given-up` (an open episode plan with a message forgotten since does not fit the files any more; what
    it would have told is in the journal and in no episode). `neo-plans`: any reason means that prepared
    plans were discarded for good.
  - `root-id`: `root-id-missing`, `root-id-damaged` (the ID of the Neo root or of the open captures is gone or cannot
    be read; its work waits until the file is put back, see `docs/engine-stores.md`). `neo-root`: `earlier-file-left` (a
    file from before the root had an ID could not be read or does not belong where it lies, and stays),
    `earlier-plan-superseded` (an open plan from then does not fit the files any more and was given up).
    `mood`: `earlier-file-left`, `earlier-file-unreadable` (files with a mood from before the workspace key was fixed: the
    newest of the person was taken over, and the others, or one that cannot be read, stay where they are).
    `neo-revision`: `given-up` (a decision about a memory was cut off and cannot be finished any more; the entry is as
    it was).
  - `dream-diary`: `changed-entries-kept` (somebody changed the entry of a dream that is hidden now, so it stays in
    the diary), `entries-not-taken-out` (a diary could not be read or written; it is tried again every hour).
  - `knowledge`: `changed-copies-kept` (somebody changed the copy of a forgotten card in a `KNOWLEDGE.md`, so it stays
    there and can be read with the file tools), `copies-not-taken-out` (a file or the key file could not be read or
    written, or a promotion was writing; the other files are done, and it is tried again every hour).
    `entries-waiting` (three cards or more wait to be promoted), `file-full` (the file of a person would grow beyond
    what recall reads, so nothing was added). When a model is asked for shorter texts: `over-capacity` (there is nothing
    left to shorten), `condense-needs-one-model` (the configuration names no single model), `condense-no-answer`,
    `condense-refused` (the model declined), `condense-discarded` (the answer was not good enough) and
    `condensed-unreadable` (the file with the shorter texts is damaged). The copies stay readable each time.
  - `configuration`: `manifest-defaults-not-applied` (the engine runs on the configuration as
    written, so unnamed settings are not at their defaults).
  - `store`: `base-not-initialized`; `chat-not-stored-old-format` and
    `chat-not-stored-columns-not-added` (new cards of a table do not record their chat).
  - `store-compaction`: a table is not being compacted.
  - `jobs`: `root-not-bound`, `session-start-incomplete`, `classify-completion-failed`.
  - `recall`: `imported-verdicts-unreadable` (imported cards stay in their chat),
    `chat-accounts-unusable` (imported cards under an account name stay back),
    `mood-unavailable`, `mood-not-persisted`, `statistics-unavailable`,
    `patterns-not-checked` (the cards of a pattern could not be judged; that recall shows no pattern).
  - `memory`: `export-incomplete` (an agent export would miss cards that the origin check withholds, and
    the Core refuses it); `break-glass-incomplete` (the same for a list read by break-glass, which says
    that it is truncated).
  - `knowledge`: `card-without-proved-person` (a dream chose a card for promotion that is not certainly the
    card of the agent's owner, or the host named no owner; it was left out).
  - `reminders`: `status-write-failed`; `no-person` (the request proves no person, so no reminder was
    made; what was said is kept as a card); `not-noted-as-shown` (a reminder that was shown can come up
    again).
  - `deferred-dynamics`: deferred work after a turn did not run. `correction-neo`: a correction's Neo
    edges or event are missing.
  - `engine` or `dependency` with `panic`: a part of the process panicked, in the engine's own code or
    in a library. The panic's text and location are not written.

A kind is written at once and then at most once in 60 seconds. `log.suppressed` carries the number
of the others, with `reason` `<operation or component>:<reason>`; `queue-full` counts records that
stderr did not take in time.

## Acceptance boundaries and follow-ups

`packages/core/test/logs/writer.test.ts` and `bootstrap.test.ts` cover schema/catalogue, live internal
levels/expiry, writer redaction, UTF-8/byte limits, dedup, source/stream rate limiting, retention,
independent concurrent processes, wrapper hard signals, ALS, reader integration and idle behavior.
The existing #180 query/tail/redaction/RPC tests remain unchanged. Remainder tests: "level change
takes effect immediately and only for that component"; "without a writer, live level writes fail closed";
"foreign output is bounded and redacted"; "a partial line is emitted after one idle second and flushed without close";
"trace-id from RPC to log record"; "invalid trace-id is replaced, not adopted"; "traceId matches the record's trace_id exactly";
CLI filter mapping (`--trace` → `traceId`), `E_INVALID_PARAMS` exit 2 and signal exit 130.

| Spec §8 | Coverage here | Follow-up outside this remainder's allowed scope |
|---|---|---|
| 1 | New TS diagnostic/output records, key order, existing level maps | Rust writer parity; legacy caller migration |
| 2 | Writer rejects unregistered events in strict mode, release fallback | Whole-repo event-literal migration/static scan |
| 3 | Internal live snapshots, precedence, fake-clock expiry; `logs.levels` RPC (live-only) | Persistent `logs.levels.*` config keys, supervisor/modules |
| 4 | Chunk/UTF-8 boundaries, forged JSON/ERROR, ANSI/OSC, 1 MiB line, flood, secret; `exec.run` stdout/stderr as `process.output.line` | Rust raw-pump integration; per-server attribution of MCP stderr lines |
| 5 | Exit, signal, HTTP and typed protocol classifier | Provider/MCP/ACP call-site wiring |
| 6 | Writer secret-pattern/encoding canaries and reader defense | Audit/payload/CLI/error/bundle/export/desktop outputs; secret-store registration; physical path canonicalisation |
| 7 | 340 occurrences, exact summary, fatal bypass | Audit remains independently owned |
| 8 | Diagnostic startup/daily age pruning, rotation, audit exclusion | Other streams and shared config schema |
| 9 | Existing audit readers retained | Audit v2, mirrors, config audit; audit files forbidden here |
| 10 | ALS isolation, trusted RPC-meta helper, malformed/untrusted carriers; authenticated RPC `fromRpcMeta` + `withTrace` | CLI/supervisor/module/child/channel hops |
| 12 | Existing offline reader filters and query/tail; `plur1bus logs query` / `tail` (RPC, not offline merge) | Offline file merge, `logs level` CLI; spec §8 test 12 on five targets |
| 13 | Logging paths contain no network calls/imports or vendor endpoints | OTLP exporter/endpoint admission; no exporter added |
| 14 | Actual scheduler skip example maps its reason at info | All scheduler outcomes and job-specific diagnostics |
| 15 | Fake-clock idle writer adds no periodic diagnostics | Whole-harness supervisor/module idle acceptance |

The D111 remainder on this branch adds the `logs.levels` live snapshot RPC, wraps `exec.run` child
output, adopts `_meta.traceparent` on authenticated RPC, and adds `plur1bus logs query|tail`.
`logs.query` / `logs.tail` accept optional `traceId` (exact `record.trace_id`); `text` stays a
redacted-record substring. `plur1bus logs query|tail --trace` maps onto `traceId`. Live level
writes are omitted when the core uses an injected logger (`E_NOT_AVAILABLE`).
MCP-stdio wrapping, persist-to-config `logs.levels.*` keys, supervisor/module writers, OTLP and
the five-target §8 suite remain follow-ups. Remaining sources: engine operations, RPC failures,
configuration watch/fallback, models/discovery, providers/auth, tool/MCP/ACP lifecycles, channels,
host, desktop, supervisor/modules and CLI. Full schema-only diagnostic migration, global secret
registration, config schema live appliers and Rust writer parity require separate work.
