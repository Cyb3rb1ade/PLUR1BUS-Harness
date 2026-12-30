# Changelog

All notable user-visible changes to the PLUR1BUS Harness are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); this project does not yet follow semantic versioning
(pre-1.0, milestone-cut releases).

## [Unreleased]

### Added

- **Rust core front door, opt-in (Phase 4 P4-10, RPC 1.25.0).** `core.impl: "rust"` (advanced; `PLUR1BUS_CORE_IMPL` for
  tests) runs `plur1bus-core`, which owns `run/core.sock`, the token, the run files and `state/core.lock` and relays every
  call it does not serve yet to the TypeScript core running behind it as `core-legacy`. The default stays `ts`. `rust`
  needs a developer build until the flip: `plur1bus-core` is not shipped yet, so `config set core.impl rust` is refused
  with `core-binary-missing` while no binary is found, and `plur1bus config set core.impl ts` goes back. RPC 1.25.0 adds
  the server value `bridge` and `bridge.hello` (experimental and deprecated from the start: the bridge goes with the legacy
  core in P4-90). New error reasons: `front-door-link`, `bridge-principal`, `front-door-id`, `route-table-drift` and
  `core-binary-missing` (`docs/errors.md`). Known differences from the TypeScript core are kept in
  `docs/phase4/defects.md`.

- **Team runs (RPC 1.24.0, #900).** Experimental `team.*` core methods (create, plan approval, scope, pause/resume/cancel,
  package and budget settings) and the tools-service checks `tools.team.check|diffcheck|impact|next`.

- **Three bundled skills for planning and research.** `project-kickoff` starts a project or a larger work package with the
  Disney strategy and backcasting: bound decisions first, a target with success signs, milestones including a verification
  step, a first order card, risks and bundled owner decisions. `quick-research` answers a factual or current question
  from a few primary sources with citations and a stated confidence. `deep-research` plans sub-questions, uses up to three
  parallel readers, triangulates key claims, runs a verification pass and writes a cited report.

- **Outbound A2A peer client (RPC 1.12.0).** Owner-managed `a2a.peer.*` methods register, list, trust and remove remote
  peers; `a2aClient.*` settings control the opt-in client. Explicitly trusted `a2a:<id>` targets support consultation and
  delegation through the existing permission, egress and budget gates. Collaboration storage advances to schema v5;
  no downgrade migration is provided. See `docs/handoff/2026-10-31-v1-a2a-peer-cli.md`.

- **A store with data moves to another embedding model end to end (engine pin 9f34008c, contract 1.17.0).**
  `@cyb3rb1ade/plur1bus-memory` is pinned to plugin PR #275, which exposes `admin.reembedding.validate`; `CORE_CONTRACT` is
  1.17.0. `plur1bus memory reembed --run` and `plur1bus config set engine.embedding…` (foreground or `--background`) no longer
  stop in `validating` with `engine-validate-unavailable`: the engine checks the copied generation and recalls one memory
  from it with the target model, then the Harness switch writes the new embedding and the core restarts on the new
  generation. Until the switch every recall is answered by the old generation; a failed validation stops with the engine's
  reason and the old model stays active. `admin.embedding.check` answers `canSwitch: true`, so the CLI no longer warns
  before the copy. An agent table without memories validates on the generation check alone. See
  `docs/embedding-migration.md`.

- **API account archive opt-in (SH8).** Ordinary `backup create` excludes API password hashes, TOTP seeds and token
  hashes unless `--include-api-accounts` is selected. Omitted account data stays untouched on restore. Portable
  encrypted backups and their pre-restore rollback archives explicitly include accounts.

- **Schema-owned configuration outputs (SH2).** Public Supervisor/CLI reads, Web settings and palette values, config
  audit entries, diagnostics, support bundles and agent exports apply the schema's sensitivity and URL policies.
  Untouched replacement controls preserve the original values; URL views retain hosts and paths. Internal provisioning
  and repair use private watch snapshots. Core and Supervisor register declared values before dependent logs and live
  listeners, including installed module declarations; captured child output uses bounded streaming masking. Regular
  backups preserve explicit secret references, replace literal credentials and report the affected key names after
  restore. Safe reference names stay readable in every view and log; pasted keys in reference slots are masked,
  registered and produce a value-free warning. Portable encrypted backups keep their existing behavior. See `docs/config-disclosure.md`.

- **Schema-owned configuration sensitivity (SH1).** Secret strings and references carry boolean `x-sensitive` metadata;
  endpoint URLs use `x-url-credentials` for userinfo and query values. Coverage checks enforce explicit classifications
  and public exceptions. Shared helpers extract only credential-bearing URL parts, and TypeScript validation reports
  value-free userinfo warnings without rejecting or rewriting existing URLs. The complete key reference is generated
  with both annotations. Supported Engine credentials, headers and URLs have nonvalidating metadata that preserves
  opaque pass-through validation and the Engine contract. Complete browser policy metadata stays separate from editable
  settings; it creates no Engine controls or navigation targets. The palette respects both policy flags to protect
  secret values and endpoint credentials; the complete consumer migration follows in SH2.

- **A description per secret (`secret.set`, `secret set --description`, Settings > Secrets).** An optional one-line note (at most
  200 characters, never the value) saying what a secret is for. `secret.list`, `secret.get` and `secret.status` return it, and
  the agent's `secret_names` tool lists it next to a stored secret. A replacement without one keeps the stored text, an empty one
  removes it. Files and keyring indexes written before the field existed read unchanged (same schema ids).
- **A2A push and the OAuth token POST send through `egress.request`.** Both files open no socket any more (a static test guards
  it): pinning, request and response caps, the deadline and the no-redirect rule for a request with a body live in the egress
  service. New `discardBody` option for calls that need status and headers only. The caller can no longer set `Host`,
  `Content-Length` or `Cookie` on a push POST, and a compressed token answer is now decoded.
- **Engine pin 98dfe2f0 (contract 1.16.0): duplicate cards are linked in the engine.** `@cyb3rb1ade/plur1bus-memory` is
  pinned to the merge of plugin PR #253 (it also carries 1.13.0 to 1.15.0); `CORE_CONTRACT` is 1.16.0, the floor stays 1.8.0.
  The OpenClaw and Hermes card importers attach a card that duplicates an existing memory to it through `memory.link` when the
  engine reports `capabilities.memoryLink` (report `linkId`, ledger `details.linkId`), and `--rollback` unlinks that run's
  links through `memory.unimport` (report `memoryLinks`). OpenClaw `USER.md` cards without a user binding are now
  `unresolved-user-scope` also for an agent whose store is parked or deferred, and a second copy of a linked card is
  `matched-existing`, as for Hermes. See `docs/import.md` §10.3, §10.4.
- **`web.fetch` golden corpus and gate (M2 acceptance 12, D94).** 127 synthetic fixtures (70 extraction goldens, 57 typed
  failures) served by an offline fixture server; the gate requires at least 95 % of each golden's main-text tokens and every
  heading and table, covers every typed failure the tool can produce through an enum test, and a new SSRF suite drives
  private, loopback, link-local, metadata, redirect, DNS-rebinding and IPv4-mapped IPv6 cases through the production tool.
  Behaviour changes found by the corpus: a new typed failure `captcha`; CAPTCHA, sign-in and paywall pages are reported as
  such instead of `needs-render` or as articles; short and CJK pages with an analytics script are no longer `needs-render`;
  page furniture (sidebars, share bars, pagers, related boxes) is dropped; table spans, captions and layout tables are
  handled; broken HTML (unclosed headings, bold, unterminated attribute quotes) no longer swallows the rest of a page;
  undeclared Latin-1 is decoded correctly; HTML labelled `text/plain` or `application/octet-stream` is read and binary files
  under any label are refused; `sectionsTotal` reports a table of contents longer than the 200 listed entries; the Azure host
  endpoint `168.63.129.16` is refused. See `docs/web-fetch.md`.
- **M3 browser acceptance:** Linux CI installs the lockfile-matched Chromium and runs the complete web suite, including the served CLI/Core stack. Registry pages and loaded Security/Remote controls are checked in both themes, at compact/normal/wide widths and enlarged text. Touch targets, dark-theme extension contrast, immediate decision-focus restoration, recurring-job initialization and explicit identity-channel selection are repaired. Model-generation validation, physical authenticator acceptance and engine erasure retain their documented gaps.

- **Session store and turn loop (M1b-2c, part 1):** the core keeps chat sessions in `<home>/state/sessions.sqlite`
  (`node:sqlite` + FTS5) and runs a submit/event turn loop with one engine `recall` before and one `capture` after each
  turn. New experimental RPC: `session.create|list|get|resume|archive|submit|events` and the opt-in `session.event`
  notification; new experimental CLI: `plur1bus session list|show|archive` and `plur1bus chat`. No real model provider is
  wired in yet: without one `session.submit` answers `E_NOT_AVAILABLE reason=no-provider`.

- `@plur1bus/providers` (M2, part 1): the OpenAI-compatible `chat_completions` adapter — request builder, SSE
  streaming with incremental tool-call assembly and usage, non-stream path, a typed error taxonomy
  (`auth`, `rate_limit` with retry-after, `context_length`, `content_filter`, `bad_request`, `server`, `timeout`,
  `network`, `protocol`, `aborted`), `AbortSignal` and injectable timeouts throughout, and a tool-argument repair
  hook point (interface only). No auth logic: it takes a ready-made `Authorization` value. Tested against synthetic
  fixtures and a local stub server only.

- **D111 logging foundation, part 1: `log-schema`.** New package `@plur1bus/log-schema` and crate `plur1bus-log-schema`
  hold the JSONL log record schema, the audit record schema (the HB12 v1 fields kept, spec R1), the versioned event
  catalogue (128 events, each with an example), the OpenTelemetry/syslog level map and the redaction patterns as data,
  with one validator per language and a Rust/TypeScript parity test. `docs/log-schema.md` is generated and checked by
  `pnpm docs:check`. No logger or writer is wired in yet; nothing in the existing log files changes.

- **Secret store (M2, ADR-005).** `plur1bus secret status|set|get|rm|ls` and the core's `secret.status|list|set|get|delete`
  RPC (experimental, owner only; any other principal is refused with `E_DENIED`). Secrets go to the OS keyring
  (`@napi-rs/keyring`, loaded on first use) and, only when `secrets.fileFallback.enabled` is `true` (default `false`),
  to an encrypted file (`state/secrets/store.json`: AES-256-GCM, a fresh nonce per entry, the entry's name bound as
  authenticated data, a machine-bound key file `store.key`, both 0600 or a user-and-SYSTEM ACL, written atomically). A
  tampered, truncated or key-less file fails closed (`E_STORAGE`, reason `corrupt`) and the key is never regenerated over
  existing entries. A value is read from stdin, never from an argument, and is printed only by `get --reveal`; every
  access writes a value-free line to `logs/audit.log`, and when that line cannot be written no value is released or
  changed. The engine gets short-lived, revocable leases (in-process; there is no RPC for them). `secret.*` is never
  offered as a WebMCP tool. RPC stays at 1.5.0: the new methods carry `x-since: 1.5.0`.

- **#153:** The Harness API supports sign-in with the owner token.
- **#155:** Added dependency licence/advisory audit tooling and its policy documentation.
- **#157:** Added the Telegram channel adapter with long polling, allowlisting and secret-store token handling.
- **#158:** Added local Ollama/LM Studio discovery and local model adapter support.
- **#160:** Added provider fallback routing with retry and circuit-breaker controls.
- **#161:** Added the core channel registry, manifest and lifecycle framework.
- **#162:** Added the signed extension-catalogue index client and verified offline cache.
- **#163:** Added the tool registry and policy-gated tool-call loop.
- **#165:** Added `exec.run` with deny-by-default execution tiers.
- **#166:** Added live `modelProfiles` configuration for fallback/MoA profiles.
- **#167:** Added root-scoped `file.read|write|list|stat` tools.
- **#168:** Added a fresh-home CLI → daemon → core end-to-end smoke test.
- **#172:** Added inbound A2A Agent Card and task endpoints.
- **#173:** Added deterministic fuzz/property tests for the line protocol and JSON-RPC parsers.
- **#174:** Added the ACP agent adapter and `plur1bus acp serve`.
- **#175:** Added fail-closed outbound egress policy and owner-visible status.
- **#176:** Added Prometheus metrics and a Zabbix 7 template.
- **#177:** Added X2 per-kind extension manifests and worker-side package storage for MCP-server/provider kinds.
- **#178:** Added an automated German/English translation completeness check.
- **#179:** Added a verifiable hash chain for the audit log.
- **#180:** Added `logs.query` and `logs.tail` RPC methods.
- **#181:** Added the Gemini `generateContent`/`streamGenerateContent` provider adapter.
- **#189:** Added the M3 web UI skeleton with Chat, Memories/Dreams, Models, Usage and Doctor pages.
- **#190:** Added D109 approval storage, grants, RPC/CLI and the dispatcher chokepoint.
- **#191:** Added remote embedding and rerank adapters (not yet wired into the core/engine).
- **#193:** Added cache-aware prompt layout metadata and cache-usage telemetry.

### Changed

- `agent create` answers `created` and `opened` also when the running core creates the agent; `opened` says whether that
  core has the agent open.
- With the Rust engine, `daemon start` and `daemon restart` wait up to 10 s for the engine after the core. If it is not
  ready by then they still succeed, say so and report `engineReady: false`.
- **The stock core, the import and `backup restore` also take `run/core-legacy.lock` (P4-10).** The stock core and the import take it
  after `state/core.lock`; `backup restore` takes it, where the file exists, as its only lock (it takes no
  `state/core.lock`). They take it without waiting and refuse while it is held (`E_LOCKED core-lock-held`,
  `target-running`, `E_LOCKED core-running`), so none of them starts beside a legacy core that is still stopping after
  its front door died. A home that never ran `core.impl: "rust"` behaves as before, apart from the new `run/core-legacy.lock` file. `backup restore` says to stop the
  daemon or `core run` first and to start no core until it has finished (`docs/phase4/defects.md` P4D-5).

- **Channel uploads have bounded, private storage.** Generated outputs and uploads share a 1 GiB quota and 30-day
  retention. Private direct-message uploads require their owning person in addition to agent rights. Missing ffmpeg
  produces a manual installation hint; the Harness never runs sudo or a package manager.

- **Media search backfill defaults to manual.** New installations and existing configurations without an explicit
  `memory.mediaEmbedding.backfill` value now use `manual`, rather than the previous `auto` default. With this default,
  existing media are indexed only after an explicit start. Saved `auto` and `manual` choices are preserved.

- **#156:** Reconciled milestone and repository status documentation with merged work.
- **#170:** Added German and English user quickstart and operations handbooks.
- **#186:** Unified provider errors, profile-driven routing and streaming contracts.

- Memory engine re-pinned to **`6868b7b1`** (plugin `origin/main` after PR #237, previously `9bafa047`), contract
  **1.12.0**; top-level engine keys stay **57**. `CORE_CONTRACT` in `packages/core` and `crates/plur1bus` is
  **1.12.0** (drift-guard from #89); the contract floor stays 1.8.0. What changes for Harness users:
  - **Contract 1.12.0 (plugin #219):** additive `Engine.memory.rebind` / `Engine.memory.unbind` (manual N:1
    channel-identity link, user-scope owner metadata only; `unbind` restores the bindings recorded under a rebind id)
    and `UserPrincipal` accepts `user:v2`. The Harness core does not call them yet; its engine-error map gains the
    three new codes (`identity-already-bound` → `E_CONFLICT`, `ledger-corrupt` and `lock-lost` → `E_STORAGE`).
  - **Dependency audit (plugin #237):** `onnxruntime-node`'s `global-agent` is overridden to 4.1.3, which drops
    `roarr` and `sprintf-js` from the engine's tree.
  - **Lock ownership (plugin #220, #224):** file locks, including the job locks the engine takes, are released and
    reaped only by their owner, so a stale or reused lock no longer lets one process drop another's lock.
  - **Log redaction (plugin #225, #229, #231):** memory text, prompts, reminder text and peer ids stay out of engine
    logs; provider error bodies are no longer copied into error messages; webhook and provider URLs are kept out of
    errors and logs; text sidecars are written owner-only.
  - Not included: plugin #233 (further leak-audit items) was still open at the 61025251 pin; not checked since.

### Fixed

- **Neo no longer stops for an agent when the core is killed or loses its connection (Rust engine).** An embedding step
  that was cut off left a plan open that refused every further message of the person; after five of them the open captures
  were discarded, so messages were missing from the Neo journal for good (the memory cards were stored). The journal does
  not wait for such plans any more, the engine finishes them by itself, also right after a start, and waiting for the core
  is no failed attempt. A home in which Neo stands still goes on with this version. A `memory add` that a stopping core
  cut off between Neo and the memory card is finished instead of appearing in Neo a second time after the replay.
  After a start the engine also takes up what waits in the embedding queue although its process ended before embedding it.
- **What Neo remembers of removed journal rows has an end (Rust engine).** `native-append-history.json` grew until it was
  full; from then on the Neo journals could not be shortened any more. Entries older than 30 days now go once a journal has
  more than 20,000 of them or the file more than 32 MiB. A file that is full already is shortened by the next turn.
- **The interface speaks of usage, not of costs (#932).** The web UI, the handbook and the CLI's warning before a model
  switch name tokens and usage. `1staid check` reports the states of the background work in English.
- **The desktop app names a harness state the same everywhere (#740).** Tray, notifications, the Background portal, Home and
  Settings take the words from one list.
- **A message that Neo cannot take is set aside and named instead of being dropped (Rust engine).** After five failed
  attempts, or when Neo refuses it, an open capture is kept for seven days; `plur1bus 1staid check` (`memory.neo`) names
  the agent, how many messages wait or were set aside, and why. `memory forget` reaches them. The same check now also names
  an agent whose Neo has not gone on for ten minutes.

- **An agent keeps its mood when its directory moves (Rust engine).** With a fixed workspace key the mood file no longer
  names the directory. The one from before is taken over once and stays where it is (`docs/engine-stores.md`, "Mood goes
  with the directory").

- **Forgetting a memory also takes its copy out of `KNOWLEDGE.md` (Rust engine).** Dreams copy important cards into the
  `KNOWLEDGE.md` of the workspace, or into that of their person. Recall no longer used the copy of a forgotten card, but
  every chat could still read it with the file tools. Now it goes with the card, also for what was forgotten earlier and
  after a restore. Your own notes below a copy stay, and so does a copy you changed.

- **A morning or evening review with only some settings no longer stops the memory (Rust engine).** With, for example, only
  `engine.morningReview.cron` set, the engine started and then refused every new card with `invalid-input`.

- **A backup keeps the settings of the engine.** `backup create` took every text the shared configuration schema does not
  know for a secret, also a mode, a time zone or a namespace of the engine. After a restore the Rust engine did not start,
  or it started with a placeholder as its namespace and did not find the cards. Values from fixed lists, language, time
  zones, schedules, model names, namespaces, the active generation and what identifies the vector space now stay; paths and free text are replaced as
  before. `backup create` and `backup restore` name each replaced engine setting with the command that sets it again,
  also for older archives, and the Rust engine refuses to start while a placeholder is left. `backup create` fails with
  `config-not-restorable` rather than archive another namespace.

- **A backup carries images, videos and attachments, and says what it does not have.** `backup create` archives
  `<home>/media` with the record of whose each medium is, without the generation jobs; `--no-media` leaves them out. After
  a move or `uninstall --purge` they were lost without a word. Such an archive has format `plur1bus.backup/3`, which an
  earlier version refuses with `unsupported-format`; without media it stays 2. The core still removes every medium 30 days
  after it was made, a restored one as well. `backup create`, `verify` and `restore` name what is not in the archive, such
  as `data/ext` and `mcp`. `uninstall --purge` names it before it deletes, and stops with the new reason `media-not-saved`
  if media could not be read. Too little room is refused with `insufficient-disk` before anything large is written.

- **A backup has the own data of extensions.** `backup create` takes `data/ext` along; before, a move lost it. Databases of
  extensions are copied through SQLite while they are in use. A file that keeps changing or cannot be read is left out, named
  by its extension and stops nothing. The archive is not encrypted, and an extension can keep tokens there:
  `--no-extension-data` leaves the data out, also of the backup before `uninstall --purge`, which now stops with
  `extension-data-not-saved` if some of them are missing. A restore moves the present folder to `pre-restore-<id>/` as a
  whole. Such an archive has format 4, which earlier versions refuse; without these data the format stays 2 or 3.

- **What an archive allows does not count in another home.** Modules and channels of extensions come back from `backup restore`
  switched off unless this home allowed the same code before; those that ship with the harness stay on. MCP servers are those of
  this home, and so is what servers entered by hand may start: a server that is known here by name and program keeps the
  arguments, environment and folder it has here, and one that is not known does not come back if its program could run. Other
  settings that name a program (`auth.openai.federated`, `providers.openaiVoice.federated`, `media.adapters.coreml.binary`,
  `containers.image`) count as they are here. A server at an address gets a secret only if this home knows it there. The restore names each with the command to switch it on, to set it or to
  install it from the package in the archive. In the same home nothing changes. `plugin install` of a package whose folder is gone
  now installs it again; before, it said that all was well.

- **A restored home starts, and the restore says what is still to do.** `backup create` replaced the ids of chats and people in
  `channels.telegram.allowlist`, `userAllowlist` and `engine.security` as if they were secrets, and nothing started with the
  placeholders. They now stay in the archive, those of other people too. From older archives `backup restore` takes the
  placeholders out and names the setting; `config set` repairs a home that was restored before. The restore also names the secrets
  another computer does not have, with their commands, among them the two keys without which approvals do not count.

- **The way from the plugin is told step by step.** `import openclaw|hermes --apply` and `import verify` name the commands that
  come next. `config set` refuses a value of `engine.recall.contextWeighting` that the engine does not know, and `imported` with
  the Node engine.

- **A restore says how to bring back memories of another directory.** Archives of earlier versions can hold cards, reminders
  and journals without the workspace key they are filed under; in a home of another path they were invisible, and only
  `1staid check` said so later. With the Rust engine, `backup restore` now ends with the `memory workspace-key set` command
  to run before the first start of the core. It never sets a key itself.

- **What was forgotten stays forgotten on a new computer.** `backup create` now archives the record of what was forgotten
  and the private dream diaries. `backup restore` never replaces that record, it adds what is missing. The archive format
  is `plur1bus.backup/2`; older archives can still be restored, with a warning if neither they nor the home know what was
  forgotten. An older `plur1bus` refuses new archives (`unsupported-format`): update it first. A damaged record refuses
  `create`, `verify` and `restore` with the new reason `tombstones-damaged` (`docs/ops/backup-restore.md`).
- **Neo goes on after a restore (Rust engine).** A restored, copied or moved store was refused by its own Neo files:
  messages became cards, but journals, episodes and embeddings stood still without a word, and a capture that was open
  was dropped. The store is now recognised by a random ID that is copied with it. Files from before are taken over at
  the first start, also in a store that stands still since an earlier restore. Messages that were not recorded meanwhile
  are not added later. An engine from before this version does not see the new files.
- **Forgotten stays forgotten after an import.** `plur1bus import deletions` takes over what the old plugin store knows
  of forgotten and of private cards; the import itself takes over the tables only. It shows what it would do, `--apply`
  does it, and the old store is only read. In doubt a card stays forgotten or private. `import verify` says whether it
  was done.
- **A decision that was cut off no longer stops Neo (Rust engine).** If the engine ended while a decision under
  Memory > Curation was being written, nothing was recorded in the Neo journals of that workspace any more. The decision
  is now finished at the next start or with the next message. If that is not possible any more, for instance because the
  message was forgotten, it is given up and the audit says so.
- `1staid check` has a new last row `memory.neo` (Rust engine): whether the Neo journals and the open captures know
  their store, and whether a decision was cut off or given up.
- `backup create` no longer fails now and then with `unsafe-path` while the Core is at work. The write lock of a Neo
  workspace is left out of backups, and out of the restore of older ones.
- `daemon stop` no longer answers "not running" for a supervisor that does not answer. It asks again until the stop
  budget is over, then fails with `E_LOCKED` (exit 3, `supervisor-unresponsive`). `uninstall` removes nothing,
  `service uninstall` and `update` change nothing in that case; an update rollback waits until the daemon has stopped.
- **Downloads give up on a silent server.** `setup`, `update` and `1staid repair` waited up to the whole-request
  deadline (15 minutes in `setup`) when a connection stood still. They now stop after 30 s without a connection or 60 s
  without any data, and the message names the address and says that a firewall may be blocking `plur1bus`. A slow download
  that keeps sending is not affected.
- Refresh the gap inventory against current source markers, distinguish prior fixes from SH closures, and record
  remaining redaction, release-audit and remote-state coverage boundaries.

- **Retired remote trust anchors (SH6).** Retain certificate and SPKI history in a strict private v2 file, clean rejected
  staging material, and validate activation size/state before changing TLS. Normal restart and activation recovery
  preserve history; device-side and lost-history limits remain documented.

- **Release-audit exceptions (SH5).** Match advisory, crate and bounded stable-version range together; reject incomplete
  approvals and unknown installed versions, preserving existing expiry dates.

- **Collaboration replay regression (SH4).** Verify authorized W3C trace/span identity with deterministic replay cases;
  secret content, PII and access checks remain protected.

- **Secret redaction across encodings and output boundaries (SH3).** Cache compiled matchers with each secret-set
  generation, cover overlapping and JSON-escaped forms, and mask before native exec, file-window, web-page and
  diagnostic limits. Output framing carries partial matches across chunks and idle flushes without broken UTF-16.
  Large escaped results have a deterministic regression budget, including 512 secrets and 170,000 short escaped tokens.
- **Bounded Secret-Store startup (SH3).** Readable persisted values are protected before startup logs reach a sink.
  Native backend work runs outside Core's event loop; an unavailable Store leaves Core responsive while secret use
  fails closed. Startup snapshots remain protected until Core exits.

- Outbound A2A approvals use their own wait limit instead of consuming the network timeout. Redirects retain one
  shared network allowance, and approved traffic obtains a fresh credential lease after the human decision.

- **Outbound A2A review boundaries and trust confirmation (V1).** Foreign peers cannot satisfy independent local
  reviews or receive board-card ownership; local collaboration keeps its discovery and trust behavior. Requests send
  `A2A-Version: 1.0`, require exact host admission, use peer-scoped credentials and opaque operation-local identifiers,
  and show a redacted approval preview. Assignment and execution require an Owner person. Trust requires a fresh
  confirmation of the complete endpoint and key pin; management writes fail closed when audit cannot record them.
  Per-call budget rows are compacted after 30 days without resetting replayed turn quotas. Local abort closes the
  connection but does not promise remote task cancellation. See the [V1 CLI handoff](docs/handoff/2026-10-31-v1-a2a-peer-cli.md).

- **A successful tool result is redacted against the registered secret values before the model, the transcript or a result file
  sees it.** Only a failed call was redacted, so a tool that printed a secret (a shell command echoing a variable, a file read
  of a config, a fetch that reflects a token) put the value into the model context, the session transcript, the offloaded
  `state/tool-results/` file and the capture. The dispatcher now masks the exact value and its base64, hex and URL-encoded
  forms with `[REDACTED:secret]`, once, as the result leaves it; a failed call is masked against the same registry, and a
  failure message is masked before it is cut to 500 characters (a value the cut split used to escape the later redaction).
  "Registered" includes configured literals and readable Store values loaded at startup, plus values read, written or
  leased later in this process (the secret store, provider and media credentials). Values under 8 UTF-16 units are still not masked (`secret.set`
  warns about them), and a stored low-entropy value of 8 or more characters (a short word, a path) masks every matching piece of
  text in a result too. A result that holds no registered value comes back exactly as the tool returned it; one over
  `maxResultBytes` is refused on its raw size before it is checked; a registered value that comes back as a JSON number cannot
  be masked, so that result is withheld (`tool-result-invalid`); keys that mask to the same text are numbered
  (`[REDACTED:secret]`, `[REDACTED:secret]#2`). See `docs/composition.md`.
- **Data written before the fix above may hold raw secret values.** Session transcripts, `state/tool-results/*.json` files and
  compaction summaries made before it can contain a value a tool printed. Rotate any secret a tool may have echoed, or purge
  those files.
- **An agent's first chat turn no longer holds the core for seconds on a slow disk.** The turn writes every tool of the
  agent's capability view into `state/capabilities.sqlite`, one transaction per tool. With the rollback journal each one
  waited for about four fsyncs, which kept the core's event loop busy for 5 to 8 s on the Windows CI runner's system drive
  (a `core.status` health poll timed out meanwhile) and now and then for longer than the CLI's 30 s. The registry now
  writes ahead (WAL, `synchronous = NORMAL`), like the session and collaboration stores: 150 tools cost 11 fsyncs instead
  of 720.
- **A re-embedding switch is recorded as switched although the core restarts before the reply.** The supervisor writes
  `config.json` and restarts the core before it answers the switch's `config.set`, so the reply was lost with the
  connection and the checkpoint stayed `ready-to-switch` with `switch-failed` while the new embedding was active. The driver
  now reads the file after a lost reply and when its status is asked after a restart: a file that selects the planned
  generation in the planned vector space is a switch. A refusal is never read as one.
- **`config set engine.embedding…` after its `--dry-run` (or after a declined confirmation) no longer fails for an hour.**
  Every attempt planned anew, and the engine refuses a second plan while an unconfirmed one lives (`plan-refused` "another
  reembedding migration is active"). Planning the same target again now answers the pending plan (same id and figures); the
  checkpoint keeps the plan answer and the engine's confirmation expiry for it (internal, never in the public checkpoint).
  A plan for another target is `E_CONFLICT` `migration-active`, naming the model and the time it expires, instead of
  `plan-refused`; an unstarted plan is never replaced before that time.
- **A `config set` that moves the store and sets other keys at once is refused instead of dropping them.** The move writes only
  the embedding through the migration's switch; `config set engine '{…}'` with other keys beside `embedding` now fails with
  `E_INVALID_PARAMS` `move-with-other-changes` and names them.
- **Tests that read "contract 1.17.0" as the curated-memory engine (A1) feature-test it now**, as the Core does
  (`memory.curation`, the engine's `knowledge-update` job): 1.17.0 is the re-embedding validate contract here.

- **The setup wizard's memory models reach the memory engine.** The Memory step wrote the reranker to `modelRoles.rerank`, which
  nothing reads, and never wrote the embedding model, so the engine kept running multilingual-e5-small and the BGE reranker
  whatever was picked (the default EmbeddingGemma 2 even failed the step). The step now writes `engine.embedding` and
  `engine.reranker`, the blocks the engine is built from, under the engine's own model ids, and only when the pick differs from
  what runs (`model.memory.status`, new, replaces `model.embedding.select`). It offers only the local models the pinned engine
  can load (Qwen3-Embedding and Qwen3-Reranker are gone), and it moved before the persona step, because creating the first agent
  creates its memory table: another embedding model is written only while the store holds no table. After that the API's
  `config.set` pre-check refuses it (`E_CONFLICT` reason `embedding-migration-required`; move the store with
  `plur1bus memory reembed`) and the step changes only the reranker. A confirmed non-commercial embedding now reaches the engine
  with the licence acceptance it needs to load (`modelPreparation`), and `1staid check`'s `models.cache` checks the configured
  local models instead of the defaults. A chosen local model without `dimensions` keeps its own width instead of E5's 384. See
  `docs/user/en/memories.md` and `docs/embedding-migration.md`.
- **`plur1bus config set` no longer strands a memory store on a model the engine cannot use.** A change to the memory engine's
  models (`engine.embedding`, `engine.reranker`, `engine.modelPreparation`, `embedding.*`) is checked by the running core first
  (`admin.embedding.check`, new): a model the engine could not load, or a non-commercial one without its licence confirmation, is
  refused before anything is written. A change that moves a store with data to another embedding model is not written as a
  value: the command runs the re-embedding migration in the foreground and its switch writes the new embedding, `--background`
  (new) leaves the run to the core and returns, `--dry-run` shows the plan. Without a running core the change is written as
  before, with a warning. A store embedded with a non-commercial model also keeps the licence acceptance it needs: the Memory
  step no longer offers commercial use for it, and the config pre-check refuses that and a withdrawn acceptance. See
  `docs/user/en/reembed.md` and `docs/embedding-migration.md`.
- **Secret store: a keyring outage no longer undoes rotations and deletes (file fallback on).** While the OS keyring is away,
  `secret set` and `secret rm` can only reach the encrypted file; when the keyring came back, its older copy won and a rotated value
  reverted or a deleted secret reappeared (ADR-005: "an older copy cannot come back"). Reads now take the newer `updatedAt` of the two
  copies, a delete during the outage leaves a tombstone in the file (additive `tombstones` field, same schema id, at most 512), and the
  next owner read (`secret ls`, `secret status`) moves a newer file value into the keyring, purges the deleted name and drops stale
  copies, each step audited with the reason `keyring-sync`. A `secret rm` of a name only the unreachable keyring holds is still not-found.
- **Secret store: surface floor for `secret.set`, `secret.get --reveal` and `secret.delete`.** The core now passes the connection's
  trust level (D109) to the store; a connection below T1 (an agent, a non-person, a malformed level) is refused and the refusal is audited.
  The token-authenticated local connection is T1 and is where `plur1bus secret get --reveal` and the web UI arrive, so they work as before.
  This is a floor, not a fix for an agent that runs as the same OS user and reads `run/core.token`: that peer is T1 too, and the core cannot
  tell it from the CLI until the CLI can be attested (docs/rbac.md, threat model; open owner question).
- **Secret store: a description may not contain any value the store holds.** `secret set --description` compares the text with every stored
  value (both backends, other names and older values of the name) and with every value the process has seen, not only with the value being
  written. `secret.status`, which agents read, masks a registered value in an older description.
- **Redaction: stored values are never displaced.** The registry dropped its oldest value after 256 (a chain or signing key could fall out of the
  masking after about 256 OAuth refreshes). The value a stored name holds now is pinned in the registry and in the log writers that subscribe to it;
  only retired values (rotated away, or registered without a name) are bounded.
- **Secret store: a failed keyring index write rolls the value back** (the old value stays active and the stale-copy cleanup is not skipped),
  and `secret.set` accepts a value of fewer than 8 characters but answers with a `warning` (`short-value-unmasked`): the redactor ignores shorter
  values, so such a secret can appear in a log line. `plur1bus secret set` prints a note and Settings > Secrets shows a notice; there is no hard minimum.

- **A backup restore no longer silently brings forgotten memories back (partly; KNOWN GAP until the engine pin moves).** `state/_tombstones`
  is not part of a backup and stays as it was, but the restored store rows are the backup's, so a memory forgotten after the backup was
  active again. `backup restore` now leaves `state/.restore-reapply-tombstones` (written before the first swap, removed by a clean
  roll-back), and the core re-applies the committed tombstones through the engine's `reapplyCommittedTombstones` at the next start,
  before the engine is built and the socket listens, removing the marker only after a complete, verified re-apply. The pinned engine has
  no `lib/tombstone-reapply.js` yet (engine PR #259): until then the marker stays and the core warns on every start. A manifest whose
  store target or unit is, or lies in, a `_tombstones` directory is refused (`manifest-invalid`), so a crafted archive cannot replace the
  registry. See `docs/ops/backup-restore.md`.

- **#151:** Fixed non-reproducible container core-layer builds.
- **#152:** Removed a duplicate RPC schema definition and added duplicate-key detection.
- **#154:** Fixed security findings from the local HTTP API red-team review.
- **#159:** Avoided the macOS backup snapshot timeout caused by syncing the staged copy.
- **#171:** Fixed Windows supervisor log ACL setup and restart failures.
- **#182:** Made supervisor start-delay seam tests resilient to loaded runners.
- **#183:** Hardened the Hermes installer-lock transcription test.
- **#184:** Fixed desktop Windows audit and cold-start flakes.
- **#185:** Made backup snapshots WAL-safe and fixed a macOS hang.
- **#187:** Stabilized unit-test jobs across Windows, macOS and Ubuntu.

- The skills lock `<home>/imports/.lock` (importer and `plur1bus ext`) now carries a nonce and is released only while
  it is still ours (rename aside, re-check, delete or put back). Before, release checked the pid and then deleted, and
  a takeover checked and then deleted, so a lock taken over in between was deleted too. The stale verdict is taken from
  one open handle (contents and metadata together), and a takeover is re-verified on a moved-aside name by file
  identity (dev/ino or volume serial + file index), modification time (and creation time on Windows) and contents. An
  unreadable lock is a holder mid-create for 10 s before it counts as a leftover. A live foreign holder is still never
  taken over. Old and new versions honor each other's live holders; the race fixes hold only when every writer runs
  this version (CLI and core ship together, so a mix exists only during an upgrade) (lock audit N1).

## [0.1.0] — M1b-2a

The first end-to-end harness: a Rust CLI + supervisor, a TypeScript core process binding the memory engine over
JSON-RPC, and the module system. This entry covers the full M1b-2a arc, with **2a-H3b-b** (installer, updater,
repair, release, operations skill, cross-platform migration) as the most recent batch of user-visible work
(PRs #17–#40, since the 2a-H3b-a merge, PR #16).

### Added

- **`plur1bus setup`** — installs the harness end to end: verified Node runtime and core download (SHA-256
  pinned), config with the NC-licence gate, bundled skills, OS service registration, first start, and a
  `1staid check`. Nine fixed steps (`state-root`, `runtime.node`, `runtime.core`, `modules.bundled`, `config`,
  `skills`, `service`, `start`, `check`), each idempotent and atomic; a killed run leaves no half-installed
  directory and a re-run completes without asking again.
- **`plur1bus update --check`** — checks a signed release feed and reports what a real update would change and
  which units would restart, without changing anything yet (`update` without `--check` stays a stub for M8).
  Fails cleanly and within 30 s against an offline, malformed, or oversized manifest.
- **`plur1bus 1staid repair`** — reads the plan `1staid check` finds and applies only the confirmed, safe steps
  (permission fixes, stale-file removal, config restore from backup, runtime re-download, service renewal).
  Prints the whole plan first; `--dry-run` changes nothing; `--yes` confirms every step for non-interactive use;
  with no TTY and no `--yes`, it refuses (exit 2) rather than guess. Never touches `state/`.
- **`1staid check`** grows three new checks: `runtime.node`, `runtime.core`, `models.cache` (18 check ids total,
  up from 15).
- **`plur1bus import`** gains **read-only `--detect`** (finds OpenClaw/Hermes installs without touching them) and
  **`--skills`** import, now working across Linux, macOS and Windows: per-OS default roots, foreign-OS path
  handling, Windows file-lock and long-path hazards, and a checked SQLite copy for the source's memory store. A
  companion migration assistant covers moving an existing installation across platforms.
- **`skills/plur1bus-ops`** — the first bundled operations skill (`SKILL.md` plus `diagnose`/`configure`/`repair`
  playbooks), installed by `setup` and covered by a freshness test.
- **Windows `run/` directory hardening** — the supervisor sets one inheritable, protected ACL on `run/` at start
  instead of shelling out to `icacls` per module; every child of that supervisor is provably confined to the
  current user and `SYSTEM`.
- **`harness-release.yml`** — builds native binaries and core payloads for all five required targets
  (linux-x64, linux-arm64, darwin-arm64, win-x64, win-arm64), signs and notarises the macOS binary, and produces
  the `release-native.json` object consumed by the desktop app's own signed release feed. One-line installers
  (`install.sh`, `install.ps1`) verify the binary's SHA-256 before running it.
- **Module system groundwork** (installer foundations): `module install|uninstall|start|stop|restart|graph`, a
  manifest schema with an API-version policy, and the bundled `fixture` test module used by the demo guide and
  the system tests.

### Changed

- Memory engine re-pinned to **`b0e149b8` (E4.3)**, contract **1.9.0** (E5's host-neutral
  `engine-config.schema.json`, construction-time `recall.*` keys). `core.recall.softBudgetMs` and
  `core.recall.capChars` reclassified from `live` to `x-restart: "core"` (HB3) — they take effect at the next
  core start, matching how the engine actually reads them; `core.recall.hardBudgetMs` stays `live` and is
  enforced by the core's own `AbortSignal.timeout`.
- `MODULE_READY_FLOOR` raised to **10 s** (from 3 s, which flaked under load on CI); `CORE_READY_FLOOR` added at
  the same floor for supervisor startup timing at test time scales.

### Fixed

- Several Windows CI races (supervisor exit-log race, `daemon start`'s "started" detection, loaded-runner test
  flakes, a systemic core-ready-timeout flake) that were keeping `windows-2025` intermittently red.
- Shared-memory tests now gate on engine platform support instead of failing outright on macOS/Windows.
- CRLF line endings no longer break the repository's hygiene lint.

### Documentation

- Desktop app design: containers as a shipping model, release/update policy, the design canvas reconciled with
  the desktop spec, and the extensions-ecosystem spec (skill/plugin install, enable/disable, signed catalogue —
  out of scope for this milestone, frozen as a compatible surface via ⟂EXT).
- Plugin distribution and cross-platform migration design for OpenClaw and Hermes installs (tracks D and HM).

### Known gaps at this baseline

- `update` without `--check` (the actual download-and-swap), `uninstall`, and a Windows code-signing certificate
  remain milestone-M8 work.
- The HB4 real-model recall-timing acceptance and the Windows module-ready wall-clock figure need the owner's
  reference hardware (decision O6, open) — see `docs/reports/2026-m1b-2a-baseline.md`.
- Task 8 (riskier `1staid repair` steps) is in flight in a parallel worktree as of this entry and is not yet
  reflected above.
