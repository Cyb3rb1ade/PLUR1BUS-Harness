# Importers for OpenClaw and Hermes

**Status:** source-format reference with implemented offline importers and M v2 supervised maintenance · **Started:** 2026-09-22 · **Depends on:** ADR-003 (agent model), ADR-007 (users/roles/identity).

> **Amendment 2026-10-31 / Profile Import & Foreign Plugins:** Scope is extended by [Profile import and plugin compatibility spec](superpowers/specs/2026-10-27-profile-import-and-plugin-compat-design.md). Profile import covers global/project instructions, personas, user facts, and memories across new external AI coding and chat tools (CLI, desktop, IDE; legacy OpenClaw/Hermes installations remain handled by `import openclaw|hermes`). In accordance with Owner Decision D121-J1 (2026-10-31), foreign plugin compatibility is realized via read-only manifest discovery and native ports rather than emulation shims or bridges, strictly upholding Decision D9.

> **Amendment 2026-10-28 / M v2:** §10–§12 retain the offline importer and source-format history. [§13](#13-supervised-import-and-remote-sources-m-v2) is the current human API/GUI maintenance contract, including SSH, preflight, private source secrets and full cold rollback. The historical M7 placeholder below no longer describes the full importer. Browser/axe acceptance is tracked separately in [the UI validation status](web-ui.md#m-v2-extensionimport-validation-status).

> **Amendment 2026-09-27 (owner, pulled forward):** two pieces of this importer ship ahead of M7 — the read-only **detect** step (`plur1bus import <openclaw|hermes> --detect`, §8) and the **skills import** (`plur1bus import <openclaw|hermes> --skills`, dry-run by default, `--apply` to write, `--rollback <report>`, §9). Everything else (stores, memory cards, soul, cron, channels, secrets, sessions, the wizard) stays in **M7** (`docs/milestones.md`). This resolves the old mismatch between the CLI stub ("M1b-3") and the milestone plan ("M7"): the stub label is gone, `plur1bus import` without `--detect`/`--skills`/`--rollback` answers `E_NOT_AVAILABLE` with `milestone: "M7"`. The reranker is now part of the detected configuration (§2.3.2).

Scope: `plur1bus-harness import <openclaw|hermes>` plus a UI wizard (auftrag §4.2, brief D2). This document is the source-format and mapping specification the importer implementation and its tests are built from. It does not specify the importer's internal code structure.

Sources opened for this document: `/home/claude/refs/openclaw` (`b9421f4`, v2026.9.5), `/home/claude/refs/hermes-agent` (`743ee72`), `/home/claude/refs/openclaw-plur1bus-memory` (`89148f9`, package `@cyb3rb1ade/plur1bus-memory` 7.15.4). Every path/schema claim below carries its own citation; claims not independently re-opened in this pass are marked "per research" and point at the underlying research file, which itself cites file:line.

---

## 1. Scope and principles

> **D28 (2026-09-25):** import is the one-time takeover of a legacy installation's data; it is not an operating mode. After a confirmed import with backup, the importer disables the PLUR1BUS plugin on that installation, because one store has exactly one engine owner (T7). A source system that keeps running and uses the harness as its memory attaches as a client instead and needs no import. No live installation is migrated before `docs/plugin-parity.md` is complete; the owner's VPS stays on the plugin until a test environment has proven the harness standalone and with attached systems.

**M v2 clarification:** source access is read-only. Disabling the old host's plugin is a human follow-up, never an SFTP write, source edit or foreign command executed by the importer. Keep the one-owner rule when choosing between takeover and attachment.

From auftrag §4.2 (binding per brief §1, "everything not touched by D1–D11 remains binding"):

- `plur1bus-harness import <openclaw|hermes>`, callable multiple times, including after the harness is already in use.
- **Dry-run is the default.** Every invocation without an explicit apply flag only plans and reports.
- **Copy-never-move.** The source installation is never modified or deleted by the importer itself (mirrors PLUR1BUS's own `/share` semantics, §3 below).
- **Idempotent and resumable.** A second run against the same source, or a resumed run after interruption, converges to the same target state without duplicating entities.
- **Snapshot before applying.** A restorable backup of the harness-side target state is taken before any write.
- **Rollback.** A failed or unwanted apply can be reverted to the pre-import snapshot.
- **Source version detection.** The importer identifies the exact source format/schema version before planning, and refuses (with a named reason) rather than guessing when it cannot.
- **Conflict strategy:** skip / rename / overwrite-with-confirmation, chosen per entity or globally, never silently overwritten.
- **Report:** machine-readable (JSON) and a human-readable rendering of the same data, both **excluding content and secrets** — the report says what was found and what happened to it, never memory text, message bodies, or credential values.
- **Report privacy (channel identities).** `report.json`, `ledger.jsonl` and terminal output never contain plain channel user or group ids. Per channel they carry `allowFromCount`, `groupsCount` and fingerprints `allowFromFingerprints` / `groupFingerprints`: the first 8 hex chars of `sha256("plur1bus-import-v1:" + channel + ":" + id)` (`import/fingerprint.ts`), sorted, so an operator can check "is this the id I expect?" or diff two runs. Numeric chat ids are low-entropy, so a fingerprint is a correlation aid and not protection against someone who can enumerate candidate ids; treat reports as sensitive anyway (they are written 0600). The channel ledger key is derived from the fingerprints, never from plain ids. Cron jobs report `{id, schedule, deliverKind, status}`: the job `name` and the delivery target are omitted, and `deliverKind` is only the platform prefix (`telegram`, `discord`, …, otherwise `other`). Allowlists that a later milestone persists into `config.json` will store the real ids; only reports, ledgers and terminal output are redacted.
- **Secrets are opt-in only, allowlist-based**, written directly into the harness secret store, never into the report or any intermediate file.
- **Tests against fixture installations** of both sources (§6).

### 1.1 Target model (harness-side)

| OpenClaw/Hermes source concept | Becomes in the harness | Notes |
|---|---|---|
| OpenClaw agent (`agentId`) / Hermes profile | A harness **agent**, identified by a PLUR1BUS `agentId` (ADR-003 defines the agent record; this importer preserves or maps the id, §2.3/§3) | One PLUR1BUS store per agent either way (auftrag §2.1: "Agent = PLUR1BUS-agentId") |
| OpenClaw workspace directory / Hermes profile home | A harness **workspace/project** binding for that agent (ADR-003's project concept, auftrag §7: "Projekt = PLUR1BUS-Workspace plus Arbeitsbereich") | Import creates the binding but not a full auftrag-§7 "project" (task board, notice board) unless one already existed source-side — there is no source-side equivalent to import |
| Source-side end user (chat user id, OS user) | A harness **principal** (ADR-007), linked to whatever channel identities the source recorded | Fail-closed: a source-side identity the importer cannot confidently bind to one principal becomes **no principal at all** rather than a guessed one (auftrag §4.2, §5.1) — see §2.4 |
| Bot token / channel account (Telegram, Discord, Slack, WhatsApp, Matrix …) | A harness **bot connection** entity (auftrag §8: "Bot-Verbindung … ist eine eigene Entität") bound to the target agent | Token itself is a secret (§5.5); the binding (channel + account id + allowlist) is not |
| Skill (`SKILL.md`) | A harness **skill**, installed per-agent from its manifest | Frontmatter fields (`name, description, version, author, license, platforms`) map directly (Hermes research Part B1, `skills/productivity/meeting-action-items/SKILL.md:1-16`) |
| Cron job (OpenClaw `cron_jobs` row, Hermes `jobs.json` record) | A harness **cron job** under the harness scheduler (brief D4/ADR-009), or archived for manual recreation when the source schedule shape has no confident mapping | See §4 (Hermes) and §2.2 (OpenClaw); feature/dreaming crons are never imported as generic jobs — the harness's own dreaming scheduler owns those (brief D4) |
| Memory card (MEMORY.md/USER.md entries, PLUR1BUS row) | A harness **memory card** with provenance `imported` (direct write, or via the review queue depending on the target agent's feature profile), landing in `memory/KNOWLEDGE.md` for curated agent knowledge (A2, 2026-10-20) and the bound `USER.md` profile mirror for person-scoped content, superseding the former D15 agent-knowledge file split — see §2.2/§3 rows below | §2.2 (OpenClaw — direct PLUR1BUS store take-over, not a card-by-card re-import) and §3 (Hermes — genuinely new cards) |
| PLUR1BUS store (LanceDB per agent, shared pools, journals, `.adaptive-learning`, tombstones, audit logs, Obsidian vault) | The harness's own PLUR1BUS store for that agent, taken over in place (no re-embedding) when the embedding identity matches, else migrated. This is the target: today only the LanceDB partitions are taken over (§2.3) | §2.1 |

---

## 2. OpenClaw source

### 2.0 Source root per OS

From the plugin-distribution spec §B.1 (`docs/superpowers/specs/2026-09-28-plugin-distribution-and-migration-design.md`); the importer's resolution is §8.3, path mapping §8.6.

| Linux / macOS | Windows native | WSL-hosted, read from Windows | Windows-hosted, read from WSL |
|---|---|---|---|
| `$OPENCLAW_STATE_DIR` → `<home>/.openclaw-<profile>` → `<home>/.openclaw` → legacy `<home>/.clawdbot`; `<home>` = `$OPENCLAW_HOME` → `$HOME` → `os.homedir()` | the same, `<home>` = `%OPENCLAW_HOME%` → `%HOME%` (Git Bash) → `%USERPROFILE%` → `os.homedir()`: normally `C:\Users\<u>\.openclaw` | `--source \\wsl.localhost\<distro>\home\<u>\.openclaw` (or `\\wsl$\…`), incl. the Hub's `OpenClawGateway` distro; overrides set inside the distro are not seen until the M7 WSL probe | `--source /mnt/c/Users/<u>/.openclaw`; automatic discovery is M7 |

### 2.1 Version detection

| Signal | Value / format | Source | Use |
|---|---|---|---|
| `openclaw.json` `agents.defaults.workspace` and general JSON5 shape presence | JSON5 file at `~/.openclaw/openclaw.json`; "If the file is missing, OpenClaw uses safe defaults." | `docs/gateway/configuration.md:10` @ `b9421f4`, confirmed by direct read this pass | Presence + parseability is the first detection gate |
| Package/release version | `package.json` `"version": "2026.9.5"` (semver-by-date, no separate config-schema-version field found) | root `package.json` @ `b9421f4`; cross-checked, no internal schema-version scheme found anywhere in docs or code paths checked (openclaw-layout-dreaming-ui.md §1 Gaps) | Record the OpenClaw release string in the report; there is **no** internal config-schema version to gate on, unlike Hermes (§3) |
| State-directory layout marker | Presence of `state/openclaw.sqlite`, `agents/<agentId>/agent/openclaw-agent.sqlite`, `workspace/` under `~/.openclaw` or `$OPENCLAW_STATE_DIR` | `docs/openclaw-agent-runtime.md:47-59` @ `b9421f4`, confirmed by direct read this pass | Confirms "this is an OpenClaw state root," distinguishes current SQLite-auth layout from legacy |
| Legacy auth marker | A flat `auth-profiles.json` (pre-SQLite-auth) instead of `agents/<agentId>/agent/openclaw-agent.sqlite`; "Legacy `auth-profiles.json` files are no longer read at runtime; `openclaw doctor --fix` imports them into the SQLite store." | `docs/openclaw-agent-runtime.md:47-59` (same doc, same location) @ `b9421f4` | Signals an old install; the importer should read `auth-profiles.json` directly if present, since the running OpenClaw itself no longer does (this is the same file Hermes's own `hermes claw migrate` reads at `openclaw_to_hermes.py:1761`, confirmed §4) |
| Cron store schema | `cron_jobs` SQLite table (Kysely-typed `OpenClawStateKyselyDatabase["cron_jobs"]`) inside the shared state database | `src/cron/store/schema.ts:1,7-8` @ `b9421f4`, confirmed by direct read this pass — **resolves the "unconfirmed cron store format" gap in openclaw-layout-dreaming-ui.md §1** | Confirms cron jobs live in `state/openclaw.sqlite`, not a separate file; importer reads this table directly |

### 2.2 Directory table

All paths relative to `~/.openclaw` (or `$OPENCLAW_STATE_DIR`) unless noted.

| Path | Format | Schema/version | Source | Harness mapping | Secrets? |
|---|---|---|---|---|---|
| `openclaw.json` | JSON5 | no internal schema-version field (release-versioned only) | `docs/gateway/configuration.md:10,24` @ `b9421f4` | Split across agent config, channel bindings, model/provider config (rows below); values requiring secrets are separated out (§2.5) | Parts of it (see `env`/provider sub-objects below) |
| `state/openclaw.sqlite` | SQLite (`node:sqlite` + Kysely) | shared runtime state DB; includes `cron_jobs`, `cron_run_logs` tables (`src/state/openclaw-state-db.test.ts:7847,7916` confirm table names; production schema under `src/state/openclaw-state-db*.ts` @ `b9421f4`) | Table names confirmed by direct read this pass | `cron_jobs` rows → harness cron jobs (§2.2.1); other shared-state tables (routing, session bookkeeping) are host runtime state, not imported | No |
| `agents/<agentId>/agent/openclaw-agent.sqlite` | SQLite, per agent | "Per-agent model auth profiles (API keys + OAuth) and runtime state" | `docs/openclaw-agent-runtime.md:47-59` @ `b9421f4` | Auth-profile rows → harness secret store, opt-in only (§2.5); other runtime-state rows not imported | **Yes** (API keys, OAuth tokens) |
| `credentials/` | directory, format unconfirmed beyond "Provider/channel credentials outside the auth profile store" | n/a | `docs/openclaw-agent-runtime.md:47-59` @ `b9421f4` | Same opt-in secret path as `openclaw-agent.sqlite` | **Yes** |
| `agents/<agentId>/sessions/` | transcript history, format not enumerated in sources read | n/a | `docs/openclaw-agent-runtime.md:47-59` @ `b9421f4` | Optional, like Hermes sessions (§3): not imported by default; may contain pasted secrets or tool output — treat as sensitive-but-not-secret if ever offered | Possibly (message content) |
| `workspace/` or `workspace-<agentId>/` | directory tree (Markdown files + subdirs) | n/a | `docs/openclaw-agent-runtime.md:47-59`; default value example `agents.defaults.workspace: "~/.openclaw/workspace"` @ `docs/gateway/configuration.md:36-38` | Container for the memory files below | No (see individual files) |
| `workspace*/USER.md` | Markdown, optional | "stable preferences, communication style, relationships, and active-project context written as directives" | docs.openclaw.ai/concepts/memory (fetched 2026-09-22) | PLUR1BUS `user`-scope memory card content, provenance `imported`, landing in the target agent's harness-side `USER.md` curated file (D14) — but see §2.3: if a PLUR1BUS store already exists for this agent, the store take-over supersedes a card-by-card USER.md re-import | Possibly (user-authored, no credentials expected but audit) |
| `workspace*/MEMORY.md` | Markdown | "long-term memory. Durable non-profile facts and decisions" | docs.openclaw.ai/concepts/memory | → the harness's **`memory/KNOWLEDGE.md`** (A2, 2026-10-20), `agent-private`/workspace scope per source binding | Possibly |
| `workspace*/memory/YYYY-MM-DD.md` (or `-<slug>.md`) | Markdown, one file per day | "working layer: detailed daily notes, observations, session summaries, and raw context" | docs.openclaw.ai/concepts/memory | → the harness's **`DailyNote_YYYY-MM-DD_HHMMSS.md`** files (D15, 2026-09-22). Superseded by direct PLUR1BUS store take-over (§2.3) when a store exists; otherwise treated like Hermes daily-memory (§4 row `daily-memory`): merged into a target daily note | Possibly |
| `workspace*/DREAMS.md` (writer canonical name; reader also accepts `dreams.md`) | Markdown with managed blocks `<!-- openclaw:dreaming:{light,rem,deep,diary}:start/end -->` | n/a | `extensions/memory-core/src/dreaming-dreams-file.ts:12` @ `b9421f4`; managed-block markers confirmed in `openclaw-layout-dreaming-ui.md` §2 | Copied verbatim to `<agent workspace>/DREAMS.md`, the engine-owned runtime diary read by `dreams.status` and `dreams.diary` (A5 amendment to D15). Existing content follows the selected conflict strategy: default skip, rename to `DREAMS.openclaw.md` for separate historical reference, or explicit replace with rollback backup. Existing legacy `dreaming.md` is preserved; no automatic legacy-file migration | No |
| `workspace*/memory/imports/{codex,claude-code,hermes}/` | Markdown, tool-namespaced | "kept separate from the bootstrap MEMORY.md rather than merged in" | docs.openclaw.ai/concepts/memory | Precedent the harness importer should follow for *its own* imports: land under a namespaced subdirectory/tag, never merged silently into the curated files (openclaw-layout-dreaming-ui.md §1 Inferences) | Possibly |
| `KNOWLEDGE.md` | Markdown | **not an OpenClaw-native file** — PLUR1BUS supplies it as a corpus supplement via `registerMemoryCorpusSupplement` | `/home/claude/refs/openclaw-plur1bus-memory/OPENCLAW_SDK_COMPAT_AUDIT.md:41`; not found in OpenClaw docs or repo grep (openclaw-layout-dreaming-ui.md §1) | → the harness's **`memory/KNOWLEDGE.md`** (A2, 2026-10-20; combined with agent MEMORY.md in one conflict decision). Treated as a PLUR1BUS store artefact (§2.3), not a separate OpenClaw source file — provenance unverified, see §7 | No |
| `skills/` — **exact default path unconfirmed** | directory of `SKILL.md`-bearing folders, or symlinked (example `~/.agents/skills/manager -> ~/path/to/skills`) | n/a | Config keys `skills.load.extraDirs`, `skills.allowBundled`, `skills.entries` confirmed at `docs/gateway/configuration-examples.md:228,283-293,434-467` @ `b9421f4` (direct read this pass); Skill Workshop's own write target confirmed as `<state-dir>/agents/<agentId>/agent/workshop-skills` (`configuration-examples.md:477`) | Enumerate `skills.load.extraDirs` from `openclaw.json` plus `<state-dir>/agents/<agentId>/agent/workshop-skills` (workshop-authored skills) as the two confirmed skill roots; a single fixed default directory (e.g. `~/.openclaw/skills`) was **not** found — see §7 | No (audit skill bodies for embedded credentials as precaution, per Hermes precedent §4) |
| `cron_jobs` table rows (in `state/openclaw.sqlite`) | SQLite rows via Kysely schema | n/a | `src/cron/store/schema.ts:1,7-8` @ `b9421f4`, confirmed this pass | Harness cron job per row, subject to the same archive-vs-live-map split as Hermes cron (§4, `cron-jobs` row) — OpenClaw's feature/dreaming crons (`memory-core` managed jobs) are excluded (see below) | No |
| Channel config and allowlists | inline in `openclaw.json`, `channels.<platform>.allowFrom` (array of ids/phone numbers), `channels.<platform>.groups` | n/a | `docs/gateway/configuration-examples.md:19,44-46,158-201,507-565` @ `b9421f4`, confirmed by direct read this pass — **resolves the "channel config file paths/allowlist format" gap** in openclaw-layout-dreaming-ui.md §1 | `allowFrom` arrays → harness bot-connection allowlists (safe, no secrets); channel account tokens live in the same `openclaw.json` `env`/provider sub-objects as chat-model keys, or in `credentials/` — gated as secrets (§2.5) | Allowlist: No. Tokens: Yes |
| Model/provider config | inline in `openclaw.json`, `agents.defaults.model`, `agents.entries.*.model.providers`, e.g. `model: { primary: "anthropic/claude-sonnet-4-6" }`, `providers: { "anthropic:default": { provider: "anthropic", mode: "api_key" } }` | n/a | `docs/gateway/configuration-examples.md:32,81-84,216,253,302-303,341-344` @ `b9421f4`, confirmed by direct read this pass | Provider **profile shape** (provider id, auth mode, base URL) → harness provider profile (ADR-006); the credential itself is a secret. **Anthropic `mode: "token"` (D12, 2026-09-22):** the owner's own production install carries a profile `anthropic:cyb3rb1ade-me.com` with `"mode": "token"` (`~/.openclaw/openclaw.json`, structure-only inspection, `research/verification-log.md` V9) — this maps onto the harness's new **"Anthropic setup-token"** provider profile (ADR-005 "Amendment D12"), `policy_status: restricted`, imported as **disabled until the operator opts in** to its risk notice, never auto-enabled by the importer; the token value itself follows the same opt-in, allowlist-gated secret path as any other credential (§5.6), never written to the report. OpenAI (`mode: "oauth"` ×2) and xAI (`mode: "oauth"`) profiles map the same way onto the harness's new `restricted` OpenAI/xAI OAuth profiles (D12); the `google-gemini-cli` `mode: "oauth"` profile maps onto the harness's Google Gemini-CLI (now Antigravity CLI `agy`, D40) OAuth profile, which stays `prohibited` and is imported **visible but disabled**, with no opt-in path, per §6.3 | Mode/shape: No. Key/OAuth token: Yes |

**Excluded from the generic cron import:** OpenClaw's own `memory-core` dreaming managed cron job (declaration key `memory-core:memory-dreaming-promotion`) and PLUR1BUS's eleven feature-cron specs (`persona-evolve`, `afterthought`, `consolidate-daily`, `auto-accept-stale`, `embedding-drain`, `emotion-refine`, `classify-recent`, `rem-dream`, `skill-miner`, `discover-semantic-links`, `gc-run`) are **not** imported as generic cron jobs — the harness's own dreaming scheduler (ADR-009) and feature-cron subsystem re-provision their own equivalents against the harness scheduler, never carrying over OpenClaw's or PLUR1BUS's job identifiers (`extensions/memory-core/src/dreaming-cron.ts:96-121` for the host job; `lib/setup/feature-cron-plan.js:25-170` for the PLUR1BUS jobs, per plur1bus-crons-embedding-portability.md §1). The importer's cron step therefore only processes user-authored `cron_jobs` rows that are not tagged as one of these managed families.

#### 2.2.1 `cron_jobs` row → harness cron job

Row fields were not individually enumerated from source in this pass (only the table's existence and location were confirmed, `src/cron/store/schema.ts:1,7-8`); mark the exact column list **unverified** pending a direct schema dump — flagged in §7. The importer's conflict/idempotency handling for this table follows the same pattern as Hermes `jobs.json` → harness cron (§4, `cron-jobs` row): import by field presence once the column list is confirmed, never assume forward-compatibility with a later OpenClaw release without re-checking.

### 2.3 PLUR1BUS stores — full artefact list and take-over rule

Auftrag §4.2: "**PLUR1BUS-Stores vollständig** übernehmen … Übernahme ohne Re-Embedding, wenn die Embedding-Identität erhalten bleibt; sonst geführte Re-Embedding-Migration."

**State today.** The table is the target, not the behaviour. The importer copies the LanceDB partitions of agents and shared pools in the flat layout (§8, §10). It copies nothing else: not the journals or the embedding cache, not `.adaptive-learning/`, not the tombstone registries (`_tombstones/`; they come with `plur1bus import deletions`, 10.8), not `_proposals/`, `_neo/`, `_media/`, `_semantic-lens/`, not `memory/episodes/`, no audit log, no Obsidian vault and no `runs.json`. Partitions in a namespaced or generation layout are skipped (`layout-unsupported`). Keep the source installation; `plur1bus import verify` (§10.7) lists what is left behind.

| Artefact | Location (relative to `~/.openclaw` unless noted) | Source | Take-over rule |
|---|---|---|---|
| LanceDB per agent | `baseDbPath` default `~/.openclaw/memory` (sibling of `agents/`/`workspace/`, inside the OpenClaw state root, not inside it) | `openclaw-layout-dreaming-ui.md` §1, cross-checked against `/home/claude/refs/openclaw-plur1bus-memory/docs/configuration.md:57,112,122,143,149,169,209` | Copy the LanceDB directory as-is (copy-never-move) when the target embedding identity matches the stored one (§2.3.1); else feed it through PLUR1BUS's own re-embedding migration (target prepared → dry-run → copy into new generation → switch → old generation kept for rollback), per plur1bus-crons-embedding-portability.md §2 |
| Shared pools (`workspace`, `user` partitions) | `.plur1bus-shared/` under the workspace, populated only by `/share` | plur1bus-crons-embedding-portability.md §1 (`rem-dream` gap note: "shared workspace/user partitions read only `.plur1bus-shared/`") | Same take-over rule; each pool carries its own embedding identity independently (auftrag §6.2: "wählbar pro Agent/Store") |
| Journals / embedding cache | SQLite-backed embedding cache, columns `key_hash, provider, model, dimensions, scope_id, cache_version, text_hash, vector, debug_text, created_at, accessed_at, expires_at` | `lib/embedding-cache.js:57-58,216,485` @ `89148f9`, per plur1bus-crons-embedding-portability.md §2 | **Not copied today.** Target: copy verbatim; cache keys already include `dimensions`, so a mismatched-identity cache entry simply misses rather than corrupts anything — no migration needed for the cache itself, only for the vector store it accelerates |
| `.adaptive-learning/` (includes `acl-audit.jsonl`) | under the agent workspace | `lib/acl-middleware.js:183-215` @ `89148f9` (audit log path) | **Not copied today.** Target: copy verbatim (audit history); not re-interpreted by the importer |
| Tombstones | `_tombstones/<agent>.jsonl` beside the store, one JSON object per line; older installations also have some inside it. Since 7.29.5 also `<agent>.removals.log`: what was removed without a ban on its words | `lib/tombstone.js` @ 7.29.7 | Not copied by the import itself. `plur1bus import deletions` takes both over afterwards (10.8) |
| Sensitivity verdicts | `_sensitivity/verdicts.jsonl` in the store | `lib/sensitivity-queue.js` @ 7.29.7 | As the tombstones (10.8). The mark `full`, which says that the whole card was judged, is not kept; a level without it holds just the same |
| Kept beside a store since 7.29.5 | the table in 10.7 | plugin 7.29.7 | **Not copied**, on purpose: each has its reason there |
| Audit logs | `.adaptive-learning/acl-audit.jsonl` (ACL denials) and the separate destructive-op log via `appendDestructiveOpLog` (`lib/sql-safety.js:192`, body not read — plur1bus-crons-embedding-portability.md §3 Gaps) | `89148f9` | **Not copied today.** Target: copy verbatim; report only counts, never entries (report format, §5.6) |
| Obsidian vault | Vault directory referenced by `lib/obsidian-bridge.js`, `lib/obsidian/*` @ `89148f9` (paths not independently opened this pass) | plur1bus-crons-embedding-portability.md §4 (symlink-refusal citations touch `lib/obsidian/archive-rotation.js:68-75`, `lib/obsidian-bridge.js:1102,1120`) | **Not copied today.** Target: copy verbatim as a directory tree; the importer does not re-render or re-index it — PLUR1BUS's own vault watcher (`registerService`, per openclaw-layout-dreaming-ui.md §4) picks it up once the agent is running under the harness |
| `runs.json` | per-agent, `completed[runKey]` entries for rem-dream/reflection/compaction plus a 20-hour bootstrap-throttle marker | `lib/neo-arch.js:1916-1925` @ `89148f9`, per plur1bus-crons-embedding-portability.md §1 | **Not copied today.** Target: copy verbatim so the harness's re-provisioned feature crons see prior completion state and don't immediately re-run everything; **do not** copy the OpenClaw-plugin-version bootstrap marker itself, since the harness's provisioning path has a different identity and must run its own first-time reconciliation |

#### 2.3.1 Embedding identity match → take over without re-embedding

Embedding identity = model + revision/artefact hash + quantization + dimension + prefix/task schema + normalization + token cap (+ pinned upstream for aggregators), per auftrag §6.2, stored per store/generation. Confirmed composition mechanics (dimension validation, prefix/task-schema divergence between Jina v3 and v5, pinned per-file SHA-256 artefacts) at `lib/providers/dimensions.js:1-29`, `embedding-local-transformers.js:135-181,400-403`, `local-model-artifacts.js:18-113` @ `89148f9`, per plur1bus-crons-embedding-portability.md §2.

- **Match:** the importer runs PLUR1BUS's own compatibility probe (embed a fixed probe set, compare against stored reference vectors, per auftrag §6.2) against the target install's configured embedding provider. On match, the store directory is copied as-is (copy-never-move) and registered under the harness's agent record; no vectors are recomputed.
- **Mismatch (or target has no compatible provider configured yet):** the importer routes the store through PLUR1BUS's guided re-embedding migration — prepare target generation → dry-run → copy into new generation → separate switch → old generation retained for rollback (plur1bus-crons-embedding-portability.md §2, auftrag §6.2) — never a silent re-embed and never a mixed-vector-space table.
- A store whose embedding identity cannot be determined at all (e.g. missing/corrupt provider metadata) is treated as a mismatch, never as an assumed match.

**As built (OpenClaw, `import/importers/openclaw-stores.ts`).** The decision is made per partition (one per agent, one per shared pool), never for the store as a whole, and always on a copy: the source is only read (when it is a source snapshot, §12, its manifest is verified first) and stays byte-identical, content and permission bits.

1. The partition is copied (the Hermes copy routine of `hermes-stores.ts`: no links, no special files) into a one-partition probe root next to `state/lancedb.adopt-<runId>` (dry run: the OS temp dir), together with the store's `_schema.json`.
2. `Engine.stores.adopt` (dry run) checks that copy: schema marker of the current version, dimension, and, for stores without a generation manifest, the sample cosine probe that re-embeds a few stored texts and compares. This is what catches a store of the same dimension written by another model, which the recorded evidence (config, cache) cannot.
3. Verdict `ok`: the copy joins the staging dir; after the snapshot and ledger exist, the staging dir is swapped into `state/lancedb` in one rename (`commitStoreAdopt`, ledger entity `store`, action `adopted`; rollback removes it). Nothing is embedded outside the probe.
4. Identity mismatch, dimension mismatch, or an identity that cannot be proven: the partition is **not copied**. The report entry has `action: "re-embedding-migration"`, the reasons, and a `nextStep`: make the harness embed with the store's model, re-run the import, then `plur1bus memory reembed --plan --model <harness model>` (the guided migration of M2: plan, throttled copy into a new generation, validation, separate switch; its checkpoint checks are untouched by the import).
5. A store without a readable current schema marker is `skipped` (`schema-mismatch`/`schema-unreadable`): the import never migrates or writes a source.
6. Namespaced and generation layouts are `skipped` (`layout-unsupported`); only the flat layout (`<root>/<agent>/memories.lance`, `<root>/.plur1bus-shared/<kind>/<key>`) is mapped onto the harness store.
7. An existing `state/lancedb` is never merged into: partitions already present byte-for-byte are `matched-existing`; otherwise `--conflict skip` reports `store-exists-skipped`, `rename` reports `store-rename-unsupported`, and `replace` swaps the store whole (the old one is kept under `imports/<runId>/replaced/lancedb`; rollback restores it). A second run on an unchanged source and target therefore writes nothing outside `imports/`.

#### 2.3.2 Reranker (added 2026-09-27)

The reranker was missing from this document. It touches **no stored vector** (ADR-006 §"Rerankers": switchable at runtime without migration), so a reranker difference is never a reason to re-embed or to block a take-over.

| Detected per source | Where | Values |
|---|---|---|
| Provider, model | PLUR1BUS plugin config `reranker.{enabled,provider,model,local.model,local.revision,local.dtype,fallbackProvider,fallbackModel}` (OpenClaw); Hermes has no reranker (`not-applicable`) | `provider` ∈ `local-transformers`, `cohere`, `disabled`; model id as configured, or the engine default (`woxpas-ai/bge-reranker-v2-m3-onnx` local, `rerank-v3.5` Cohere) marked `source: "engine-default"` |
| Local vs remote | from the provider | `local` (`local-transformers`), `remote` (`cohere`), `disabled` (`enabled: false` or provider `disabled`), `unknown` |
| Licence class | the pinned model catalog (ADR-006 table; `lib/providers/local-model-artifacts.js`) and the setup wizard's licence gate (ADR-006 "Non-interactive install … The same procedure applies to NC rerankers") | `permissive` (BGE-reranker-v2-m3, Apache-2.0), `non-commercial` (Jina reranker v2, CC BY-NC-4.0 — needs the owner's audit-logged NC confirmation before the harness may use it), `remote-service-terms` (hosted API, governed by the provider's terms, needs a provider key), `unknown` (a local model outside the catalog) |
| Scope | the plugin config is installation-wide; the source has no per-agent reranker override | one line `scope: "default"` (OpenClaw), none (Hermes) |

On import a reranker **mismatch is not fatal**: it becomes one report line with a recommendation (keep the harness default; or, for an NC model, run the licence gate first; or, for a remote reranker, note that the harness today forces a local reranker in `engine-config.ts` and remote rerankers need M2 provider profiles). Nothing is re-embedded and nothing is blocked because of it.

### 2.4 Workspace and person bindings (today's state)

The store import copies the tables unchanged (§2.3). It does not read, link, translate or report the workspace and person fields of their rows, and it creates no principal from them. It does not take over `control/`, where the store keeps the workspaces with automatic capture switched off.

**What a row holds.** A plugin person is `user:v1:` plus the SHA-256 of `[channel, accountId, userId]` (`lib/memory-request-context.js`); a harness person is `user:v2:` plus the SHA-256 of the harness user id, and neither can be computed from the other. A workspace key is `workspace:v1:<name>` where the plugin's configuration names one, else `workspace-dir:v1:<real directory>`. The harness agent works in `agents/<id>/workspace`, so its directory key differs from the one in the imported rows. Which fields a row fills depends on how it was written:

| Plugin row | Names | After the move: the store's read check allows it | Background jobs maintain it |
|---|---|---|---|
| captured automatically, private | the storing agent only | yes | no |
| saved with the memory tool, private | agent | yes | no |
| shared in the workspace | agent, old workspace key | no | no |
| shared with the person | agent, `user:v1:` | only for a request that carries that `user:v1:` (a linked identity) | no |
| reminder | storing agent, bare directory path, `user:v1:` or nothing | yes as a card; it never falls due as a reminder | no |
| dream narrative | by the dream's partition | no, for none of the three partitions | no |

"Allows" is the access rule alone. The Rust engine today refuses recall, listing and show on every table with plugin columns from 7.21.2 on (`native-recall-origin-unverified`), before that rule is asked. `recall.contextWeighting.recall: "imported"` opens recall alone, in a proved direct chat and for the cards of that chat, once the deletion records were taken over (10.8; `docs/engine-stores.md`, "Recall from tables a plugin wrote"). What the Node engine serves from an imported 7.29.3 table has not been measured. Measured in `crates/plur1bus-engine/src/rpc/engine_moved_workspace_tests.rs` on synthetic data; the job column with the decay of `consolidate-daily`. A shared pool lies in a folder named by the hash of its key, so after the move the old workspace pool is not opened at all.

**Capture switched off.** The switch is filed under the workspace key, and a missing entry means enabled. After an import it is therefore on again. A later change of the workspace directory does not turn it on: the Rust engine has written the key down by then.

**Telegram direct chats.** The plugin's host writes them under the name of the bot account, not under the bot. `plur1bus memory chat-account show` lists the names, and `set` says which bot of the Harness each stands for (`docs/engine-stores.md`, "Account names of a plugin"). Until then these cards do not come up in the chat of their person.

**Identity links.** `plur1bus identity link` joins a channel identity to a person; recall then asks for the person's `user:v2:` and the linked `user:v1:`. `import backfill` (§10.6) rewrites `user:v1:` to `user:v2:` on active `scope = user` cards in an agent's table. It does not reach the person's shared pool or reminders.

**`MEMORY.md` and `USER.md` cards.** `USER.md` content is imported only with a user binding; without one it is reported and not imported.

The Rust engine lets an agent keep an old workspace key if `control/workspace-keys.json` names one (`docs/engine-stores.md`, "Fixed workspace keys"). The import does not write that file, so the table above holds after every import until an operator sets the key (2.4.1). If imported rows name an earlier workspace, the engine does not write down the new one either and reports `earlier-key-found`. There is no step that asks who a channel identity is, and nothing that maintains rows which name no person or workspace.

#### 2.4.1 Keeping the old workspace key

With the old key, the workspace's shared cards are found and served again, as if the agent had not moved. The table above then holds for its row "shared in the workspace" only; the other rows do not depend on the key alone. The best time is after the import and **before the first start**: from then on new cards, journals and reminders are filed under the key the agent has, and what was filed under the new directory meanwhile stays there.

1. Import, and leave the Core stopped. `plur1bus import openclaw --source <dir> --apply`, then `plur1bus import verify`.
2. `plur1bus memory workspace-key show`. For each agent it names the keys found, by id and with counts. On a terminal it also shows the old directory. An agent without another key than that of its directory needs nothing.
3. `plur1bus memory workspace-key set --agent <agent> --key <id>`. It shows what becomes visible and what no longer is, and asks. Agents that shared a workspace in the old installation are named together: `--share-with <other agent>`, once for each. All of them see the shared cards of that workspace.
4. Start the Core. `show` now names the key as kept.

If the Core has run already, stop it and do the same. Unfinished captures of the agent have to be done first; the command says so. If the agent has something under both keys, choose the one that holds more: private cards stay readable under either, while shared cards, Neo journals, reminders and the upkeep of private cards follow the key. So do the files the agent keeps for each person (knowledge, style, skill proposals, mood): `set` says how many of them are no longer read. Nothing is rewritten or deleted, and the way back is printed (`clear`, or `set` with the former key).

If the key file is lost or damaged later, the engine refuses these agents. `plur1bus memory workspace-key repair` rebuilds it from the notes beside it; `plur1bus 1staid check` says when that is needed.

What it does not change: while the read lock on plugin tables stands (`native-recall-origin-unverified`), these agents are refused recall before and after, except in direct chats with `imported` (2.4). The Node engine does not know the file. Capture that was switched off in the plugin is not taken over and has to be switched off again.

### 2.5 `agentId` preservation

| Case | Handling |
|---|---|
| Target harness install has no agent with this `agentId` yet | `agentId` preserved verbatim — the harness's own agent identity IS the PLUR1BUS `agentId` (auftrag §2.1: "Agent = PLUR1BUS-agentId"), so no re-keying is needed in the common case |
| Target already has a different agent using this `agentId` (e.g. re-importing into an install that already ran `plur1bus-harness agent create`) | Importer maintains an explicit **agentId mapping table** (source id → harness id) persisted alongside the import run record, so the mapping survives a second, resumed run (idempotency, §5) rather than being recomputed and risking a different collision resolution each time |
| Legacy pre-SQLite-auth OpenClaw install (`auth-profiles.json` present, no `openclaw-agent.sqlite`) | `agentId` still read from the directory structure (`agents/<agentId>/…`); the legacy auth file is read directly rather than assuming a live OpenClaw process will migrate it first (§2.1) |

### 2.6 Dreaming state handling

- `DREAMS.md` managed blocks (`<!-- openclaw:dreaming:{light,rem,deep}:start/end -->`) are copied verbatim to the agent workspace root's `DREAMS.md`, now shared with the engine diary reader/writer (ADR-009 A5 amendment). Imports do not merge blocks or scheduler state. Default skip preserves an existing runtime diary; rename preserves imported history separately; explicit replace backs up the old file for rollback. Source files and any legacy `dreaming.md` remain unchanged.
- `runs.json` completion markers (§2.3, last row) are copied so PLUR1BUS's re-provisioned feature crons (`rem-dream`, `consolidate-daily`, etc., now running under the harness scheduler) see prior `completed[runKey]` state and skip immediate reruns of work already done pre-import, while the provisioning-bootstrap marker itself is **not** copied (the harness's provisioning path is a distinct identity and must reconcile fresh on first start).
- Legacy separately-scheduled dreaming jobs (`LEGACY_MEMORY_LIGHT_DREAMING_CRON_NAME`, `LEGACY_MEMORY_REM_DREAMING_CRON_NAME`, per openclaw-layout-dreaming-ui.md §2) are never imported as generic cron jobs, consistent with the exclusion in §2.2.

---

## 3. Hermes source

### 3.0 Source root per OS

| Linux / macOS | Windows native | WSL-hosted, read from Windows | Windows-hosted, read from WSL |
|---|---|---|---|
| `$HERMES_HOME` (expandvars + expanduser; `…/profiles/<name>` → its root, narrowed to that profile) → `~/.hermes` | `%HERMES_HOME%` → `%LOCALAPPDATA%\hermes` → `%USERPROFILE%\AppData\Local\hermes` | `--source \\wsl.localhost\<distro>\home\<u>\.hermes` | `--source /mnt/c/Users/<u>/AppData/Local/hermes` |

### 3.1 Version detection

| Signal | Value | Source | Use |
|---|---|---|---|
| Config schema version | `config.yaml` key `_config_version: 45` (current, "bump this when adding new required fields," not semver) | `hermes_cli/config_defaults.py:2607`, confirmed by direct read this pass | Read and record; the importer reads known keys by name rather than attempting a version-aware translation, since no changelog of what each of the ~45 bumps changed was reviewed (hermes-learnings-and-import.md Part B, B1) |
| Sessions DB schema version | `state.db` row `schema_version` / constant `SCHEMA_VERSION = 30` | `hermes_state_common.py:239`, confirmed by direct read this pass | Read the live `schema_version` row before importing; if it differs from 30, do not assume the field mapping in §3.2 still applies without re-checking `hermes_state_common.py`'s `SCHEMA_SQL` (Part B2) |
| FTS layout version | separate `fts_storage_version` marker, tracked independently of `schema_version` | `hermes_state_common.py` per Part B1 (line not independently re-opened this pass) | Informational only; sessions are optional to import (§3.2) |
| Root vs. named-profile markers | root markers `("config.yaml", ".env", "state.db")`; profile-identity markers `("config.yaml", ".env", "SOUL.md", "profile.yaml", "auth.json", "state.db")` | `hermes_constants.py:200,279`, per Part B1 | Distinguishes the default profile (lives at `~/.hermes/` itself) from named profiles (`~/.hermes/profiles/<name>/`) |

### 3.2 Directory table

Paths relative to `~/.hermes` (`HERMES_HOME`; resolution order: context-local override → `HERMES_HOME` env var → `~/.hermes`, `hermes_constants.py:57,108-112`) for the default profile, or `~/.hermes/profiles/<name>/` for a named profile — both share the same internal shape.

| Path | Format | Schema/version | Source | Harness mapping | Secrets? |
|---|---|---|---|---|---|
| `SOUL.md` | Markdown, freeform | n/a | Part B1; migration target confirmed `openclaw_to_hermes.py:1273,1277` | → the target agent's **persona file** `SOUL.md` (auftrag §5: "Genau eine Soul pro Agent"; **kept, not renamed, by owner decision D14, 2026-09-22** — supersedes the earlier `persona.md` mapping) | No |
| `memories/MEMORY.md`, `memories/USER.md` | Markdown, entries delimited by `ENTRY_DELIMITER = "\n§\n"`; char limits `DEFAULT_MEMORY_CHAR_LIMIT=2200`, `DEFAULT_USER_CHAR_LIMIT=1375` | n/a | `optional-skills/migration/openclaw-migration/scripts/openclaw_to_hermes.py:30-32` (constants confirmed by direct read this pass), `1020-1030`; addressing `agent/learning_mutations.py:4-16` | Parsed on the `§` delimiter into discrete entries → PLUR1BUS memory cards, provenance `imported`, `MEMORY.md` entries landing in the harness's **`memory/KNOWLEDGE.md`** (A2, 2026-10-20) and `USER.md` entries in the harness's **`USER.md`** curated file (D14). Landing is **direct** into the store for a `safe` feature profile, or via the review queue when the target agent's feature profile requires review before durable writes (auftrag §5: "kuratierte Dateien … wie heute unter OpenClaw"; feature-profile safe/recommended split, auftrag §4.1) | Possibly (user-authored; audit for pasted secrets, no credentials expected by design) |
| `skills/<category>/<name>/SKILL.md` | YAML frontmatter (`name, description, version, author, license, platforms, metadata.hermes.{tags,related_skills}`) + Markdown body | no independent schema-version field | `skills/productivity/meeting-action-items/SKILL.md:1-16`, per Part A9/B1 | → harness skill, frontmatter fields preserved verbatim (including `related_skills` cross-references) | No (audit bodies as precaution) |
| `skills/.curator_state` | JSON, per-skill lifecycle timestamps | n/a | `agent/curator.py:38-39`, per Part A9 | Not imported — curator lifecycle state is Hermes-internal bookkeeping with no harness equivalent; the harness's own skill-miner queue (auftrag §4.1) starts fresh | No |
| `cron/jobs.json` (root profile) or `profiles/<name>/cron/jobs.json` | single JSON file, all cron job definitions for the profile, guarded by advisory locking (`fcntl` POSIX / `msvcrt` Windows) | no explicit version field observed | `cron/jobs.py:1,63-74,110`, per Part B1/B2 | → harness cron job per record, subject to the archive-vs-live-map policy in §4 (`cron-jobs` row); the exact per-record field shape was **not read** in this pass (flagged §7) | Possibly (job prompt text may reference sensitive context — audit, not blanket-excluded) |
| `platforms/pairing/{platform}-pending.json` | JSON, one-time codes, 1-hour expiry, chmod 0600 | n/a | `gateway/pairing.py:1-9,321-345` (docstring + `PairingStore` confirmed by direct read this pass); actual storage subpath confirmed as `platforms/pairing` via `get_hermes_dir("platforms/pairing", "pairing", …)` at `gateway/pairing.py:328-329` | **Excluded from import.** Active one-time codes are security-sensitive and expire within an hour regardless — importing them would just create dead, never-redeemable codes; there is no benefit and a (small) leak surface | Sensitive, excluded |
| `platforms/pairing/{platform}-approved.json` | JSON, `{user_id: {user_name, approved_at}}` | n/a | `gateway/pairing.py:388-394,427-428`, confirmed by direct read this pass | **Imported.** This is exactly the "allowlists and approved pairings" the auftrag asks for — maps to the harness bot-connection allowlist for the corresponding channel. Contains only user id + display name + timestamp, no secrets | No |
| `platforms/pairing/_rate_limits.json`, `_declined.json` | JSON | n/a | `gateway/pairing.py:351,354` | Not imported — rate-limit/decline history is operational noise with no equivalent harness concept, and would not improve or worsen anything if dropped | No |
| `state.db` | SQLite, `SCHEMA_VERSION = 30` | see §3.1 | `hermes_state_common.py:239`, table names confirmed by direct read this pass (`schema_version`, `system_prompts`, `sessions`, `messages`, `session_model_usage`, `state_meta`, plus gateway/lock bookkeeping tables) | **Sessions are optional**, per auftrag §4.2 ("Sessions optional"). If offered: `sessions`/`messages`/`session_model_usage` map field-for-field into the harness's own session store, preserving the `parent_session_id` compaction-lineage chain if the harness wants equivalent "show me what this was compacted from" UX (Part A1). Read `schema_version` first (§3.1) | **Yes for message content** — `content`, `tool_calls`, and `system_prompt` text may contain pasted secrets or credential-bearing tool output; gate behind the same explicit opt-in as `.env` (auftrag: "nie im Klartext … in … Exporten"), separately from the "sessions optional" toggle itself |
| `config.yaml` | YAML | `_config_version: 45` | `hermes_cli/config_defaults.py:2607`; memory-related keys at `tools/memory_tool.py:229-232` | Read known keys by name (`memory_enabled`, `user_profile_enabled`, provider/model selection, command-allowlist patterns) into the corresponding harness config surfaces | Mixed — most keys safe, provider key *values* (if inlined rather than referencing `.env`) are secrets |
| `.env` | dotenv `KEY=value` | n/a | Referenced in `openclaw_to_hermes.py:1418-1419`, per Part B1 | **Not imported by default.** Opt-in only, allowlisted (§5.5) | **Yes — the secrets file** |

Foreign memory-provider data (any external `MemoryProvider` ABC implementation other than Hermes's built-in file-backed memory — e.g. a third-party provider like the ones referenced in Part A4) is **excluded**: it has no PLUR1BUS-shaped equivalent, and the auftrag is explicit that "Daten fremder Memory-Provider werden nicht übernommen" (§4.2).

### 3.3 Profiles → agents

Each Hermes profile (`~/.hermes/` root = the `default` profile, `~/.hermes/profiles/<name>/` = a named profile — both sharing the same internal shape, `hermes_constants.py:200,279`) is enumerated as an independent import source and becomes one harness agent, carrying its own `SOUL.md`, memory files, skills, cron jobs, and platform config exactly as if it were a standalone installation (Part B1: "treat each as an independent 'installation' for import purposes").

---

## 4. Reuse of `hermes claw migrate`

`hermes claw migrate` (CLI: `hermes_cli/claw.py`, 526 lines; mapping logic: `optional-skills/migration/openclaw-migration/scripts/openclaw_to_hermes.py`, 3,246 lines) migrates **OpenClaw → Hermes**, the opposite direction of this importer's OpenClaw path, but its policy decisions and its 31-row source→destination table (`MIGRATION_OPTION_METADATA`, confirmed as 35 individual option kinds collapsed into 31 table rows by combining `skills`/`shared-skills` and the `browser-config`/`tools-config`/`approvals-config` and `ui-identity`/`logging-config` groups — counted by direct read this pass, `openclaw_to_hermes.py:47-188`, `189-226`) are directly reusable as **OpenClaw → harness** mappings, since both are "leave OpenClaw, land somewhere PLUR1BUS-shaped" migrations reading the same OpenClaw source paths.

### 4.1 Reusable mappings

| Migration option kind(s) | OpenClaw source | file:line | Reusable as OpenClaw→harness mapping? | Reasoning |
|---|---|---|---|---|
| `soul` | `workspace/SOUL.md` or `workspace.default/SOUL.md` | `openclaw_to_hermes.py:1273,1277` | **Yes, directly** — but see note | OpenClaw persona is the harness agent's persona file `SOUL.md` (auftrag §5; **kept, not renamed — D14, 2026-09-22**). Skip Hermes's own `rebrand_text` product-name substitution — the harness has no reason to rewrite persona text |
| `workspace-agents` | workspace `AGENTS.md` | `openclaw_to_hermes.py:46,1290-1291` | Yes | Direct copy, same reasoning |
| `memory`, `user-profile`, `daily-memory` | `workspace*/MEMORY.md`, `USER.md`, `workspace/memory/*` | `openclaw_to_hermes.py:1020-1021,1029-1030,2036` | **No, superseded** by direct PLUR1BUS-store take-over (§2.3) when a store already exists for the agent. Reused only as the fallback path when no PLUR1BUS store is found (a bare OpenClaw install with no PLUR1BUS plugin ever enabled) | The OpenClaw→harness importer has a strictly better source of truth (the LanceDB store itself) than re-parsing Markdown on the `§`-delimiter convention Hermes invented for its own file format — that delimiter doesn't even apply to OpenClaw's own MEMORY.md shape |
| `command-allowlist` | `exec-approvals.json` | `openclaw_to_hermes.py:1338-1397` | Yes | Policy patterns, not secrets; merge-don't-overwrite policy reused directly |
| `messaging-settings`, `discord-settings`, `slack-settings`, `whatsapp-settings`, `signal-settings` | `openclaw.json` per-channel sections | `openclaw_to_hermes.py:1479-1503,1582-1584,1603-1605,1618-1620,1639-1646` | Yes, for the allowlist/config half; token half stays secret-gated | Matches §2.2's own channel-config row; Hermes's split (allowlist safe, token gated) is exactly the split this importer already specifies |
| `secret-settings`, `provider-keys` | `openclaw.json` allowlisted secret keys; `agents/main/agent/auth-profiles.json` | `openclaw_to_hermes.py:1540-1544,1727-1790` | Yes, **including the gating policy** | "Secrets always require a second explicit flag regardless of preset" (§5.5) is adopted verbatim, and `auth-profiles.json` is exactly the legacy OpenClaw auth file identified in §2.1/§2.5 |
| `model-config`, `tts-config`, `full-providers`, `browser-config`, `tools-config`, `approvals-config` | `openclaw.json` respective sections | `openclaw_to_hermes.py:1799-1864,1868-1964,152-155,160-171` | Yes | Simple scalar/section copies with conflict detection; no structural incompatibility with a harness config surface |
| `tts-assets` | workspace TTS asset files | option `openclaw_to_hermes.py:80-83` | Yes, if the harness ships TTS at all (out of scope for Phase 0) | No secrets expected |
| `skills`, `shared-skills` | per-workspace and shared `SKILL.md` trees | `openclaw_to_hermes.py:1969-2008,2098-2163` | Yes, **including the three-way conflict mode** (`skip`/`overwrite`/`rename`, `SKILL_CONFLICT_MODES`, confirmed at `openclaw_to_hermes.py:37` by direct read this pass) | Directly reusable as the importer's own skill-conflict policy (§5.3) |
| `mcp-servers` | `openclaw.json` MCP server definitions | option `openclaw_to_hermes.py:124-127` | Conditionally — structurally safe to map, but **audit each server's command/env fields for embedded keys before treating as non-secret** (Hermes's own importer does not confirm it redacts these; unverified per Part B3) | Same caution the research flagged; the harness importer should not assume Hermes-side precedent covers this without its own explicit check |
| `agent-config`, `gateway-config` | `openclaw.json` agent defaults / gateway port+auth | option `openclaw_to_hermes.py:140-147` | Yes, for the scalar-default half; archive the structural half (multi-agent list, full gateway config) | Matches the split Hermes itself applies — adopt the split, not just the destination |

### 4.2 Archive-for-manual-review policy

Hermes's importer **archives rather than live-imports** structurally incompatible config: `plugins-config`, `cron-jobs` (the schedule *definitions* — see below), `memory-backend`, `session-config`, `hooks-config`, `deep-channels` (partially), `skills-config`, `ui-identity`, `logging-config`, plus a catch-all `archive` option for anything else compatible-but-unmapped (`openclaw_to_hermes.py:2338-2382`, options described at `:120-187`, per Part B3).

**Adopted for the OpenClaw→harness importer, with reasoning per item:**

| Source config | Adopt archive-first? | Reasoning |
|---|---|---|
| `plugins-config` (`openclaw.json` `plugins.*` + `extensions/`) | **Adopt.** | OpenClaw plugin config has no structural equivalent in the harness's own plugin model (auftrag §8: Hermes-Plugin-API, trust model, opt-in). Auto-mapping risks silently misconfiguring a harness plugin that only superficially resembles the OpenClaw one. Archive for manual review, exactly Hermes's own precedent |
| `cron-jobs` (schedule *definitions*, not the plain user-authored `cron_jobs` rows already handled in §2.2/§2.2.1) | **Adopt for feature/dreaming-family jobs; do not adopt for plain user-authored jobs.** | Feature and dreaming crons are explicitly excluded from generic import already (§2.2) — the harness re-provisions its own. Plain user cron jobs (arbitrary schedule + prompt) are *not* archived: their column shape, once confirmed (§7), is simple enough to live-map directly, unlike Hermes's `deliver=<platform>` chat-delivery routing which does need re-mapping onto the harness's own delivery-target vocabulary (Part B1 cron row) |
| `memory-backend` (OpenClaw memory backend settings, e.g. QMD/vector search/citations config outside PLUR1BUS) | **Adopt.** | The harness has exactly one memory backend (PLUR1BUS, auftrag §2.1: "kein austauschbares Memory-Backend") — there is nothing to map an alternate backend's config *onto*. Archive for the operator's own reference, never auto-applied |
| `session-config` (advanced session timers etc.) | **Adopt.** | Timer semantics are not guaranteed to map 1:1 onto the harness's own session model; same reasoning Hermes gives for not translating them itself |
| `hooks-config` (webhooks, Gmail integration) | **Adopt.** | No confirmed harness equivalent surface in Phase 0 scope |
| `deep-channels` (Matrix/Mattermost/IRC extended settings) | **Adopt, partially** — safe scalar fields (base URL, room id) can live-map; complex per-platform structural blocks archive | Matches Hermes's own "partially imported / partially archived" treatment |
| `skills-config` (per-skill enabled/config/env) | **Adopt.** | Skill *files* are live-imported (§2.2, §4.1); their enable/config state is deliberately archived so the harness's own skill-activation flow (with its "preview before activation" step, auftrag §8) is the source of truth post-import rather than a silently-carried-over on/off state |
| `ui-identity`, `logging-config` | **Adopt.** | Cosmetic/operational, no confident mapping benefit vs. translation risk |
| Catch-all `archive` for anything else | **Adopt.** | Directly reusable as the importer's own least-surprise default: anything without a confident mapping is archived for manual review, never silently dropped or force-mapped |

No item from Hermes's archive-first list is rejected outright — the policy transfers because the underlying reasoning (structural incompatibility, timer/schedule semantics that don't guarantee 1:1 translation, "the harness already has exactly one X so there's nothing to map onto") applies equally to an OpenClaw→harness path.

---

## 5. Process

### 5.1 Phases

`detect → snapshot → plan → dry-run report → apply → verify → report`

1. **Detect:** identify source type (OpenClaw/Hermes), confirm version markers (§2.1/§3.1), enumerate profiles/agents found. Refuses with a named reason if the source cannot be confidently identified (no silent "assume OpenClaw" fallback).
2. **Snapshot:** back up the harness-side target state (PLUR1BUS stores and vault first, then config/users/sessions — auftrag §11 backup ordering) before any write. The snapshot is what rollback (§5.4) restores.
3. **Plan:** build the full entity list (agents, memory cards or stores, skills, cron jobs, channel bindings, provider config) with a proposed action per entity (create / skip / rename / overwrite-pending-confirmation / archive), using the mapping tables in §2/§3/§4.
4. **Dry-run report:** the plan rendered as the report (§5.6) — this is what a bare `import` invocation without an apply flag stops at, matching "Dry-Run als Default."
5. **Apply:** execute the plan. Copy-never-move throughout; each entity write is individually idempotent (§5.2) so a resumed apply after interruption re-applies safely.
6. **Verify:** re-read what was written (readback), confirm PLUR1BUS store compatibility probes passed (§2.3.1) where relevant, confirm secret-store writes succeeded without ever having touched the report.
7. **Report:** final JSON + human-readable rendering (§5.6), reflecting what actually happened (including any entities that failed and were skipped, with reasons), never a re-statement of the dry-run plan as if it were the outcome.

### 5.2 Idempotency keys

Reusing PLUR1BUS's own idempotency pattern (`/share`'s `idempotencyKey = hash([action, targetScope, principal, sourceAgent, source.id, hash(text)])`, `shared-memory.js:213-232` @ `89148f9`, per plur1bus-crons-embedding-portability.md §3):

| Entity | Idempotency key | Effect of re-running |
|---|---|---|
| Agent | source `agentId` (or Hermes profile name) + source type | Existing agent recognized, not recreated; the `agentId` mapping table (§2.5) is consulted |
| PLUR1BUS store take-over | store directory path + embedding-identity fingerprint | A store already taken over is not re-copied; a store already migrated to a new generation is not re-migrated |
| Skill | skill manifest `name` + `version` + source | Matches the skill-conflict policy (§4.1, §5.3) rather than creating a duplicate |
| Cron job | source job id (or a hash of its schedule+prompt when the source has no stable id) | Re-run recognizes the existing harness job and does not duplicate it |
| Channel/bot-connection allowlist entry | (channel, source user id) | Merge, never duplicate |
| Memory card (Hermes path, §3.2) | `hermes:${profile}:${sourceFile}:${cardHash}` — hash of the card's source entry text + source file + source profile (never containing `runId`) | A card already imported is recognized as `matched-existing` (zero writes). Deleted cards (`memory.forget`) produce `rejected` with `reason: "previously-imported-deleted"`; reruns never recreate deleted cards. |
| Store take-over (`--adopt-store <path>`) | `store:${sha256(resolved source path)[:16]}` | Under `core.lock` and **before any engine opens or initialises the target store**: copy the source into `state/lancedb.adopt-<runId>` (same filesystem), inspect that **copy** with `engine.stores.adopt({dryRun:true})` against the target config's embedding identity, then snapshot + ledger, then rename it to `state/lancedb`. Identity source: a generation manifest (`generations/<id>/generation.json`) when present, else the engine's sample cosine probe for legacy stores (`identitySource: "manifest" \| "probe"`). Any abort before the rename (`identity-mismatch`, `dimension-mismatch`, `schema-mismatch`, `identity-unverifiable`, `copy-failed`, `unsafe-store-entry`, `store-rename-unsupported`) deletes the staging copy and leaves the target byte-identical (beyond `state/core.lock`). Existing `state/lancedb`: `skip` → `store-exists-skipped` (untouched); `replace` → moved whole to `imports/<runId>/replaced/lancedb`, never merged; `rename` → refused. Rollback restores the moved-aside store (`storeUndoStatus: "restored"`), removes an adopted one (`"removed"`), or says `"not-reverted"`. Dry run inspects the source read-only and writes nothing to the target. |
| Hermes `USER.md` (profile root and `memories/USER.md`) | n/a | ADR-007 Q4: without an explicit user binding (API only; the CLI never sets one) neither file is copied, mirrored or imported; cards are reported as `rejected/unresolved-user-scope`, the root file as `skipped/unresolved-user-scope` (reported, not an error). |
| Hermes source reads | n/a | Every Hermes source file is read through `readSourceFileSafe`: no final symlink (`O_NOFOLLOW` + lstat), regular file on the fd, bounded read (including growth past the limit). Refusals (`unsafe-symlink`, `not-regular-file`, `file-too-large`, `source-unreadable`) and `memory-import-failed:<code>` go to `errors[]` (reason codes only) and make the CLI exit 1; the full report is still printed in human and `--json` modes, including dry runs, and an applied run stays resumable. Mirrors (`memory/KNOWLEDGE.md`, bound `USER.md`) follow `--conflict` like every other file and are skipped for a file whose import had a failed batch. Under `rename`, identical renamed mirrors are reused as `matched-existing` (including legacy `.imported.md` copies); new copies use `.imported-N.md`, starting at 1. Dry run never opens an engine on the target; its card counts are planned counts from the source. |

### 5.3 Resumability

Each apply-phase write is committed with its idempotency key recorded in the import run's own ledger (`<home>/imports/<runId>/ledger.jsonl`, a harness-side record, not written into the source) before moving to the next entity. An interrupted apply (crash, kill, network loss to the harness API) resumes by re-running with `--resume <runId>` and skipping every entity whose idempotency key is already present in the ledger.

**Resumption prerequisites & guarantees:**
- `--resume <runId>` requires that `<home>/imports/<runId>` exists, that `rolled-back/status.json` is absent (a rolled-back run cannot be resumed; refuses with `run-not-resumable`), and that the pre-apply snapshot manifest (`snapshot/manifest.json`) exists and is intact (refuses with `run-not-resumable`).
- A resumed run **never** takes a new snapshot of the partially imported target state; it strictly reuses the original pre-apply snapshot.
- **Torn ledger lines:** If a process crashes mid-append leaving a torn line without a trailing newline, the next append repairs the newline and records a repair marker (`{"entity":"system","action":"repaired"}`). Rollback tolerates and skips the repaired torn line preceding this marker, while the count of corrupt lines is recorded in the report under `counts.corruptLedgerLines` and `errors`. Manual recovery for an unmanaged corrupt ledger file consists of removing the malformed line from `ledger.jsonl`.
- If the ledger is missing, unreadable, or contains unrepaired corrupt lines, rollback aborts fail-closed with `ledger-corrupt`.

### 5.4 Conflict strategy per entity type

| Entity type | Conflict strategy |
|---|---|
| Skill | skip / rename / overwrite, reusing `SKILL_CONFLICT_MODES` from `hermes claw migrate` verbatim (§4.1) |
| Agent (`agentId` collision) | never silently overwritten — resolved via the mapping table (§2.5), operator confirms which wins if both are non-trivial |
| PLUR1BUS store | never overwritten in place — a conflicting existing store for the same agent blocks the plan until the operator chooses which store is authoritative (this is a data-loss-risk case, always confirmation-gated) |
| Memory card (Hermes path) | merge with dedup on entry-hash (§5.2); true content conflicts (same logical entry, different text) are surfaced for confirmation, never silently overwritten |
| Cron job | skip if an equivalent job already exists (same idempotency key); rename (new job id, both kept) or overwrite-with-confirmation otherwise |
| Channel allowlist entry | merge (union); never a destructive conflict — an allowlist entry disappearing is a security-relevant deletion and is never inferred from an import diff |

### 5.5 Rollback

The pre-apply snapshot (§5.1 step 2) is the rollback target. Rollback restores the harness-side PLUR1BUS stores, vault, config, users, and sessions to their pre-import state; it never touches the source installation (which was never modified — copy-never-move). Rollback is itself dry-run-previewable before being applied, consistent with the rest of the importer's default posture.

**Rollback safety boundaries & preservation:**
- **Single-writer lock:** rollback acquires `core.lock` before reading the report, validating the manifest, or planning mutations.
- **Path containment & symlinks:** every path component from `<home>` to target is inspected with `lstat` for symlinks (`unsafe-symlink`); containment within `<home>` is verified against the deepest existing ancestor realpath.
- **User modification preservation:** files created by the import that were subsequently modified by the user (or cannot be hashed) are **not** deleted; they are backed up to `rolled-back/replaced/`, left intact on disk, and reported as `kept-modified`. Passing `--force` overrides this and deletes the modified file after backing it up. This holds for the `config.json` an apply created too: the import records its hash in the ledger, and a config that differs from it (or has no recorded hash) is kept.
- **Interrupted store swap:** replacing `state/lancedb` moves the live store to `replaced/lancedb` and renames the staged copy in. A failing rename puts the live store back at once and records nothing; if even that fails, no ledger entry exists but `replaced/lancedb` does while `state/lancedb` is missing, and rollback restores the store from there.
- **Ledger integrity:** rollback requires a valid, readable ledger. Missing or unrepaired corrupt ledger entries cause rollback to fail-closed with `ledger-corrupt` rather than reporting completion with imported files left behind.
- **Memory card rollback status:** Because the memory engine has no card-level undo operation yet, rollback honestly reports memory cards as `not-reverted (engine has no undo)` without modifying or deleting LanceDB.

### 5.6 Secrets handling

Opt-in only, allowlist-based, written directly to the harness secret store, never into any report or intermediate file (auftrag §4.2, §6.3: "Secrets nur Opt-in, allowlist-basiert … nie in Klartext").

**Allowlist, following Hermes's own precedent** (`SUPPORTED_SECRET_TARGETS`, `openclaw_to_hermes.py:38-45`, confirmed by direct read this pass):

```
TELEGRAM_BOT_TOKEN, OPENROUTER_API_KEY, OPENAI_API_KEY, ANTHROPIC_API_KEY,
ELEVENLABS_API_KEY, VOICE_TOOLS_OPENAI_KEY
```

The equivalent provider names extend this to sixteen entries. The single executable allowlist is `packages/core/src/import/source-secret-names.json`, imported by Core and included by Native; it includes Google/Gemini, xAI, Cohere, Jina, Voyage, DeepSeek, OpenCode, Nous and Ollama names. A declared MCP environment/header value is not thereby an allowlisted source secret.

- `--migrate-secrets` (or the harness's own equivalently-named flag) is required **in addition to** whichever apply mode is chosen — never implied by "apply everything" alone, matching `hermes claw migrate`'s "secrets always require a second explicit flag regardless of preset" (§4.1).
- Values matched to an allowlisted name are leased into the harness secret store (OS keychain / encrypted file fallback, per auftrag §6.3) immediately; the importer holds them in memory only for the duration of that write.
- Any key/value pair encountered outside the allowlist (an unrecognized env var, an MCP server's env block, a provider config's inline header) is **never imported automatically** — it is named (key only, never its value) in the report as "found, not imported, add manually if needed."

M v2 implements this opt-in for an authenticated Owner only. Core prepares a bounded lease tied to owner, exact plan/hash and preflight. Before Core stops, Native acquires it over the private role-i channel, checks the closed sixteen-name response and ACKs release. A consumed zeroing frame crosses only the worker's private stdin. The worker writes missing allowlisted values through the existing Secret Store and journals intent/ownership for rollback; an existing value is not overwritten. No source value enters a snapshot file, ordinary RPC, report, event or log.

### 5.7 Report format

**JSON schema sketch** (excludes content and secret values everywhere; counts and identifiers only):

```json
{
  "importId": "uuid",
  "sourceType": "openclaw | hermes",
  "sourceVersion": "string (release string or config/schema version)",
  "mode": "dry-run | apply",
  "startedAt": "ISO-8601",
  "finishedAt": "ISO-8601",
  "profilesOrAgents": [
    {
      "sourceId": "string",
      "harnessAgentId": "string",
      "action": "created | matched-existing | skipped | conflict-pending",
      "plur1busStore": {
        "found": true,
        "embeddingIdentityMatch": true,
        "action": "taken-over | re-embedding-migration | none"
      },
      "counts": {
        "memoryCardsImported": 0,
        "memoryCardsSkippedDuplicate": 0,
        "memoryCardsLinked": 0,
        "memoryCardsPendingReembed": 0,
        "memoryCardsDeferred": 0,
        "skillsImported": 0,
        "skillsConflicted": 0,
        "cronJobsImported": 0,
        "cronJobsArchived": 0,
        "allowlistEntriesImported": 0,
        "sessionsImported": 0
      }
    }
  ],
  "stores": [
    {
      "storeId": "agent:alpha | shared:workspaces:<key>",
      "plannedAction": "take-over | re-embedding-migration",
      "action": "taken-over | preview-ok | matched-existing | re-embedding-migration | skipped",
      "rows": 0,
      "reasons": ["identity-mismatch"],
      "nextStep": "string | null"
    }
  ],
  "secrets": {
    "opted_in": false,
    "allowlistedKeysImported": ["TELEGRAM_BOT_TOKEN"],
    "foundNotImported": ["SOME_UNKNOWN_KEY"]
  },
  "archived": [
    { "kind": "plugins-config | cron-jobs-feature-family | memory-backend | ...", "path": "archive/relative/path" }
  ],
  "counts": {
    "agentsCreated": 0,
    "agentsMatched": 0,
    "agentsRejected": 0,
    "filesCreated": 0,
    "filesMatched": 0,
    "filesConflicted": 0,
    "filesRenamed": 0,
    "filesReplaced": 0,
    "filesSkipped": 0,
    "channelsDeferred": 0,
    "cronJobsDeferred": 0,
    "storesTakenOver": 0,
    "storesMatched": 0,
    "storesReembedMigration": 0,
    "storesSkipped": 0,
    "corruptLedgerLines": 0
  },
  "errors": [ { "sourceRef": "string", "reason": "string" } ]
}
```

**Rollback report schema (`import.rollback/1`):** includes `changes[]` with `change` status values `"remove" | "restore" | "revert" | "unchanged" | "kept-modified"`.

**Human-readable rendering:** the same document as a short narrative + tables per agent/profile (counts, not content), an "archived for manual review" section, and a "secrets: N found, M imported (opt-in), K found-not-imported (add manually)" summary line. Never lists memory-card text, session message content, or any secret value, matching the JSON schema's own exclusions.

### 5.8 Audit entries

Every apply-phase write appends one audit entry (auftrag §11: "Audit-Trail … für … Importe"), structured like PLUR1BUS's own destructive-op and ACL audit logs (`appendDestructiveOpLog`, `lib/sql-safety.js:192`; ACL audit `lib/acl-middleware.js:183-215`, both @ `89148f9`): `{timestamp, actorUserId, importId, entity, action, outcome}`. Audit logging must never itself fail the import (same "audit logging must never crash the application" principle PLUR1BUS states for its own ACL audit, `acl-middleware.js` per plur1bus-crons-embedding-portability.md §3) — a failed audit write is itself logged and reported, but does not block or roll back the underlying import step.

---

## 6. Test plan

### 6.1 Fixture installations

**OpenClaw fixture** must contain, entirely synthetic (no real user data, per auftrag "niemals … echte Nutzerdaten … in … Test-Fixtures"):

- A minimal `openclaw.json` (JSON5) with `agents.defaults.workspace`, one channel section with a fake `allowFrom` entry, one provider profile with a placeholder (non-functional) API key.
- `state/openclaw.sqlite` with the `cron_jobs`/`cron_run_logs` schema (`src/state/openclaw-state-db.test.ts:7847,7916` gives the exact `CREATE TABLE` shape to replicate) populated with 1–2 synthetic user-authored jobs and one synthetic `memory-core` managed job (to exercise the exclusion rule, §2.2).
- `agents/<agentId>/agent/openclaw-agent.sqlite` with a placeholder auth-profile row (fake key value, clearly marked as a fixture, e.g. `sk-fixture-not-real`).
- `workspace/` with synthetic `SOUL.md`, `MEMORY.md`, `USER.md`, `memory/2026-01-01.md`, `DREAMS.md` (containing one of each managed-block phase marker), and a `skills/` subtree with one fixture `SKILL.md`.
- A PLUR1BUS store fixture with **two distinct embedding identities** (§6.3) to exercise both the take-over and the re-embedding-migration paths in one test run.
- A legacy-layout variant (flat `auth-profiles.json`, no `openclaw-agent.sqlite`) to exercise §2.1/§2.5's legacy handling.

**Hermes fixture** must contain, entirely synthetic:

- `config.yaml` with `_config_version: 45` and a `memory:` section with placeholder limits.
- `state.db` built from the confirmed schema (`hermes_state_common.py:328-540` table list) with `schema_version = 30`, 1–2 synthetic sessions with a `parent_session_id` chain (to test lineage preservation) and synthetic, clearly-fake message content.
- `SOUL.md`, `memories/MEMORY.md` and `memories/USER.md` with a handful of `§`-delimited synthetic entries.
- `skills/<category>/<name>/SKILL.md` with full frontmatter fields.
- `cron/jobs.json` with 1–2 synthetic job records (one plain, one `deliver=<platform>`).
- `platforms/pairing/telegram-approved.json` with 1–2 synthetic `{user_id: {user_name, approved_at}}` entries, plus a `telegram-pending.json` with an unexpired fixture code (to test the exclusion rule, §3.2).
- A `.env` with placeholder allowlisted keys (e.g. `TELEGRAM_BOT_TOKEN=fixture-not-real`) to test the opt-in secrets gate without any real credential ever existing in the repo.
- A second profile under `profiles/<name>/` with its own minimal shape, to test the "each profile is an independent import source" rule (§3.3).

**Generating fixtures without real data:** hand-author every fixture file directly (JSON5/YAML/Markdown/SQLite `CREATE TABLE` + `INSERT` with synthetic values) rather than exporting from any real installation; SQLite fixtures are built via a small script that executes the confirmed `CREATE TABLE` statements and inserts clearly-fake rows, checked into the test suite as fixture-generation code (not as a committed binary DB file) so the schema stays traceable to its source citation.

### 6.2 PLUR1BUS store fixture with two embedding identities

Build two small LanceDB stores (few rows each) using two different pinned local models from the confirmed catalog (`lib/providers/dimensions.js:1-29` @ `89148f9`): e.g. `intfloat/multilingual-e5-small` (384-d) for one agent's store and `jinaai/jina-embeddings-v5-text-nano-retrieval` (768-d) for another. Each store's embedding-identity metadata (model + revision + dimension + prefix/task schema) is recorded exactly as PLUR1BUS itself records it, so the compatibility probe (§2.3.1) can be exercised against both a matching and a mismatched target-provider configuration in the same test run — one store take-over should succeed without re-embedding, the other should be routed into the guided re-embedding migration path.

### 6.3 Acceptance (from original M7)

Per auftrag §12 M7: *"OpenClaw-Installation mit PLUR1BUS-Stores — Dry-Run-Bericht, dann Übernahme ohne Re-Embedding, alte Erinnerungen werden erinnert, Quelle unverändert; Hermes-Profil — Soul, Skills, Cron übernommen, `MEMORY.md`-Einträge als Karten mit Herkunft; zweiter Lauf ist idempotent."*

Acceptance tests, directly against the fixtures above:

1. Dry-run against the OpenClaw fixture produces a report matching the JSON schema (§5.7) with no writes to either source or target.
2. Apply against the OpenClaw fixture (matching-identity store) takes the store over without re-embedding; a recall against the imported agent returns pre-import memories; the source fixture directory is byte-identical before and after (copy-never-move verification).
3. Apply against the Hermes fixture imports Soul, skills, and cron jobs; `MEMORY.md`/`USER.md` entries land as memory cards with provenance `imported`.
4. A second run of either apply (unmodified fixture, unmodified target) produces zero new writes and a report showing every entity as `matched-existing` — the idempotency acceptance criterion.
5. The mismatched-identity store in the two-identity fixture (§6.2) is routed into re-embedding migration, never silently mixed into the matching store's vector space.
6. Rollback after an apply restores the pre-apply harness state exactly (verified by re-running the dry-run report and diffing against the original).

---

## 7. Gaps

| Gap | What's missing | Where to verify |
|---|---|---|
| OpenClaw skills default directory | **Resolved 2026-09-27 (§8.4):** the loader (`src/skills/loading/workspace-skill-sources.ts` @ `b9421f4`) reads `skills.load.extraDirs`, plugin skill roots, the bundled dir, `<agentDir>/workshop-skills`, the managed `<state-dir>/skills`, `~/.agents/skills` (default state dir only), `<workspace>/.agents/skills` and `<workspace>/skills`. Original text: No single fixed default directory was found (only `skills.load.extraDirs` config and the Skill Workshop's own `<state-dir>/agents/<agentId>/agent/workshop-skills` write target, both confirmed §2.2). Whether OpenClaw also has an implicit `~/.openclaw/skills` default alongside these was not confirmed by a source read that opened the skills-loading code path itself. | Read `src/skills/` loader source directly (not just `docs/gateway/configuration-examples.md`) in `/home/claude/refs/openclaw` before the importer implementation assumes a fixed default path. |
| OpenClaw `cron_jobs` table column shape | Table's existence and location confirmed (`src/cron/store/schema.ts:1,7-8`), but the actual column list (job id, schedule expression, prompt/command, delivery target, enabled flag, etc.) was not read this pass. | Read `src/cron/store/schema.ts` in full plus the migration files under `src/state/openclaw-state-db-schema-*.ts` in `/home/claude/refs/openclaw` for the authoritative column list before finalizing §2.2.1 and the fixture's `CREATE TABLE` statement. |
| `KNOWLEDGE.md` provenance | Confirmed as a PLUR1BUS-supplied corpus supplement (`registerMemoryCorpusSupplement`), not an OpenClaw-native file — but the PLUR1BUS-side source (`OPENCLAW_SDK_COMPAT_AUDIT.md:41`) was not independently re-opened in this pass; its exact on-disk location and format within a PLUR1BUS store were not confirmed. | Open `/home/claude/refs/openclaw-plur1bus-memory` for `registerMemoryCorpusSupplement` call sites and the corpus-supplement's on-disk path before the importer's §2.3 store take-over enumerates it explicitly rather than treating it as "whatever is in the store directory already." |
| Hermes `cron/jobs.json` record shape | Store path and locking mechanism confirmed (`cron/jobs.py:1,63-74,110`); the actual per-job JSON record fields (schedule expression format, `deliver=<platform>` field name, prompt field name) were not read in this pass (Part B, Verification notes). | Read `cron/jobs.py` and its schema/dataclass definitions in `/home/claude/refs/hermes-agent` directly before finalizing §3.2's cron-job mapping and the fixture's `jobs.json` shape. |
| OpenClaw source-tree layout for the *Hermes-migration-derived* paths | Several OpenClaw-side paths in §4 (`exec-approvals.json`, `credentials/telegram-default-allowFrom.json`, `agents/main/agent/auth-profiles.json`, `~/.openclaw/skills/`, `~/.openclaw/cron/`, `~/.openclaw/extensions/`) were inferred from `openclaw_to_hermes.py`'s own path-construction logic (Hermes's view of OpenClaw), not independently confirmed against the OpenClaw repository directly, except where this document's own direct reads (§2.1, §2.2) already superseded them (state DB location, cron table, channel config, skills config). | Cross-check the still-unconfirmed paths (`exec-approvals.json`, `credentials/telegram-default-allowFrom.json`, `extensions/`) against `/home/claude/refs/openclaw` directly; several (e.g. `agents/main/agent/auth-profiles.json`) are already corroborated by this document's own §2.1 legacy-auth finding, but the exact filename for the command-allowlist store (`exec-approvals.json`) was not independently opened in the OpenClaw checkout this pass. |
| Tombstone on-disk shape | Referenced only via the `/forget` archive-first behavior in the auftrag; no direct file/table read this pass. | Open the tombstone read/write path in `/home/claude/refs/openclaw-plur1bus-memory` before the fixture (§6.1) asserts on tombstone content rather than just copying the directory opaquely. |
| `appendDestructiveOpLog` body | Path located (`lib/sql-safety.js:192`) but body not read; audit-entry shape assumed in §5.8 by analogy with the ACL audit log, not confirmed for this specific log. | Read `lib/sql-safety.js` around line 192 in `/home/claude/refs/openclaw-plur1bus-memory` before finalizing the importer's own audit-entry schema. |

---

## 8. Detect (read-only, pulled forward)

**Status:** built 2026-09-27 (owner pulled it forward from M7). Phase 1 of §5.1 on its own: `plur1bus import <openclaw|hermes> --detect [--source <path>] [--profile <name>] [--map <source-prefix>=<local-prefix>]… [--json]`. It plans nothing and writes nothing — not to the source, not to the harness home.

### 8.1 Where it runs

The Rust CLI spawns Node once on `import.js`, a second entry of `packages/core` shipped beside `core.js` in the core payload (`$PLUR1BUS_IMPORT_JS`, else `import.js` next to `$PLUR1BUS_CORE_JS` / `<home>/runtime/core/core.js`; Node from `$PLUR1BUS_NODE` / `<home>/runtime/node-*` / `PATH`, the same lookup as `core run`). Node is required because detect reads LanceDB (with the engine's own `@lancedb/lancedb`, resolved through the pinned engine package, so the harness reads the source store with the same library version the engine writes it with) and SQLite (`node:sqlite`). It is **not** the core: no engine is constructed, the core lock is not taken, no running core or supervisor is contacted, so detect works with the harness stopped and on a machine where the harness was never set up. The Node side prints one envelope line (`{"ok":true,"schema","value","human"}` with optional `exit`, or `{"ok":false,"error","message","reason","exit"}`); the Rust side prints `value` as the `--json` document (with `schema` inserted, ADR-016 §8) or the human rendering, then honors `exit` (default 0 for a report). A failure envelope (`ok: false`) always exits with a failure status: its `exit` when that is a whole number in 1..=255, otherwise 1, so `{"ok":false,"exit":0}` (or a missing, negative, above-255 or wrapping value) exits 1 and is never reported as success. A closed stdout (`| head`) does not change the exit code: output stops, the command still runs to its end.

### 8.2 Read-only rules

- SQLite is never opened in place for writing: a database up to 256 MiB is copied (with its `-wal`) into a private temp directory and opened there, so a live source's WAL is honoured and the source's `-shm`/`-wal` are never touched; a larger one is opened `readOnly` with `immutable=1` and the report warns that its WAL was not consulted. The copy is **checked** (HM3, plugin-distribution spec §B.5): size and mtime of the database and its WAL are recorded before and after the copy, and the copy must pass `PRAGMA quick_check`; a change or failure is retried (waits 50/200/800 ms, four attempts in all), after which the database is *busy* — detect then warns `source-busy` and reads it `immutable=1` (without its WAL); a caller that needs an exact copy gets `E_SOURCE_BUSY reason=source-busy` (exit 3). The copy stays in the OS temp directory so that detect keeps writing nothing to the harness home; the staging directory is a parameter for the M7 snapshot producer.
- LanceDB is opened only for `schema()`, `countRows()` and, when the table has an `embeddingFingerprint` column, a projection of that one column. No content column (`text`, …) is ever selected; the embedding cache's `debug_text` column is never selected.
- Secrets are never read: `auth.json`, `auth-profiles.json`, `credentials/`, `agents/*/agent/openclaw-agent.sqlite` are reported by presence only; `.env` files are parsed for **key names** only (the value part of each line is discarded unread-into-output); config values at secret-shaped keys (`apiKey`, `token`, `secret`, `password`, `authorization`, `headers`, …) are reported by JSON path and whether they are an `${ENV}` reference.
- No network, no provider call, no model load.
- OpenClaw workspace source files use nonblocking `O_NOFOLLOW` opens (Windows: `lstat`/`fstat` identity checks), fd-based regular-file checks and bounded reads enforcing 16 MiB even after growth; linked source-tree parents are refused, though Node's filesystem API cannot make ancestor-directory checks atomic.
- Tests assert the source fixture is byte-identical (paths, contents, mtimes) before and after, including while a writer keeps the fixture's SQLite database open in WAL mode.

### 8.3 Source root and version

| | OpenClaw | Hermes |
|---|---|---|
| Root order | `--source`, `$OPENCLAW_STATE_DIR`, `$OPENCLAW_PROFILE` (`<home>/.openclaw-<profile>`), `<home>/.openclaw`, else the legacy `<home>/.clawdbot` when only it exists (`resolvedFrom: default-legacy`); `<home>` = `$OPENCLAW_HOME` (a leading `~` against the OS home) → `$HOME` → `$USERPROFILE` → `os.homedir()` on **every** OS, so `HOME` set on Windows (Git Bash) wins as it does for OpenClaw (`src/config/state-dir.ts`, `src/cli/profile-utils.ts`, `packages/normalization-core/src/home-dir.ts` @ `b9421f4`) | `--source`, `$HERMES_HOME` (expanded like Hermes does: `$VAR`/`${VAR}`, on Windows also `%VAR%`, then `~` — `USERPROFILE` on Windows, `HOME` elsewhere), else `%LOCALAPPDATA%\hermes` on Windows (fallback `%USERPROFILE%\AppData\Local\hermes`) and `~/.hermes` elsewhere (`hermes_constants.py` @ `743ee72`). A `$HERMES_HOME` of `<root>/profiles/<name>` (profile mode) resolves to `<root>` narrowed to that profile; a different `--profile` is `E_INVALID_PARAMS reason=profile-conflict`. `--profile <name>` narrows to `<root>/profiles/<name>` (§3.1, §3.3) |
| Config | `$OPENCLAW_CONFIG_PATH` (ignored with `--source`), else `<root>/openclaw.json`, else the legacy `<root>/clawdbot.json` when only it exists (JSON5; a symlinked file is followed; `$include` is not followed and is reported) | `config.yaml` (read by known key; unsupported YAML constructs make those keys `unknown`, never a guess) |
| "Is an installation" | `openclaw.json` or `state/openclaw.sqlite` present — else `E_SOURCE_NOT_FOUND reason=not-an-openclaw-state-dir` | one of the root markers `config.yaml`, `.env`, `state.db` — else `E_SOURCE_NOT_FOUND reason=not-a-hermes-home` |
| Version | release `meta.lastTouchedVersion` (config) and state schema `schema_meta.schema_version` (`meta_key='primary'`, `state/openclaw.sqlite`; 17 at `b9421f4`) — neither readable → `E_SOURCE_UNSUPPORTED reason=version-undeterminable` | `_config_version` (integer; missing or non-integer → `E_SOURCE_UNSUPPORTED reason=config-version-unreadable`; above 45 → warning `newer-than-tested`), sessions `schema_version.version` (30 tested; informational) |
| Agents | `agents.entries` / `agents.list` / the implicit `main`, plus `agents/<id>/` directories; workspace per `agents.<id>.workspace`, `agents.defaults.workspace/<id>`, else `<root>/workspace-<id>` (`main`: `<root>/workspace`) | `default` (the root) plus each `profiles/<name>` |

### 8.4 What is detected

**PLUR1BUS (OpenClaw).** Plugin entry `plugins.entries["memory-lancedb-namespaced"]` (configured, `enabled`), plugin version from `<root>/extensions/*/package.json` or `<root>/npm/projects/*/node_modules/@cyb3rb1ade/plur1bus-memory/package.json` (else `plugins.installs`). Store root `baseDbPath` (config, else `<root>/memory/lancedb-namespaced`) with the engine's three layouts: `legacy-flat`, `named` (`namespaces`), `generation` (`reembedding.activeGeneration`, `generations/<g>/generation.json`). Stores: one per agent partition `<activeRoot>/<agentId>/memories.lance`, one per shared pool `.plur1bus-shared/{workspaces,users}/<key>/`. Embedding cache `<baseDbPath>/embedding-cache-v2/<scope>.db`, grouped by `(provider, model, dimensions)` with counts. Re-embedding state `control/reembedding-state.json` (full fingerprints per migration). Hermes: `memory.provider` is recorded; there is no Hermes PLUR1BUS adapter yet (M8), so stores and reranker are `not-applicable`.

**Embedding identity per store**, field by field, each `{ value, source }`:

| Field | Sources, in order | Notes |
|---|---|---|
| `provider` (incl. aggregator pin via `endpoint`) | `store-metadata` (fingerprint) · `config` (`embedding.provider`) · `cache` | |
| `model` | `store-metadata` · `config` (`embedding.model` / `embedding.local.model`) · `cache` | |
| `revision` | `store-metadata` · `config` (`embedding.local.revision`) · `model-cache` (exactly one revision directory for the model under `local.cacheDir`, default `<root>/models/plur1bus`) | remote providers: `not-applicable` |
| `artefactHash` | `store-metadata` (SHA-256 over the fingerprint's sorted `{path, sha256}` artefacts) · `derived` (the catalog digest, when model + revision + quantization are confirmed and match the pinned catalog) | |
| `quantization` | `store-metadata` (`dtype`; absent = `fp32`) · `model-cache` (`onnx/model_quantized.onnx` → `q8`, `onnx/model.onnx` → `fp32`) | |
| `dimension` | **`vector-schema`** (the Lance `FixedSizeList` size of the `vector` column) — config, cache and manifest values are corroboration; a disagreement is a `mismatch` with reason `dimension-conflict` | |
| `prefixSchema` | `store-metadata` · `config` (`local.queryPrefix/passagePrefix`) · `derived` (catalog default for the model) | remote: `not-applicable` |
| `normalization` | `store-metadata` (`pooling`, `normalize`) · `derived` (local-transformers always mean-pools and normalizes) | |
| `tokenCap` | `config` (`local.maxTokens`) · `derived` (512, the engine default) | remote: `not-applicable` |
| `endpoint` | `store-metadata` · `config` (`baseUrl`) | local: `not-applicable` |

A field without a confirming source is `unknown`. `derived` counts as confirmed only when every input it is derived from is confirmed. **Any unknown field makes the identity undetermined, and undetermined counts as a mismatch** (§2.3.1): the planned action is `re-embedding-migration`, with the note that M7's compatibility probe can confirm a match later. Each store also reports `distinctIdentities` — the number of distinct identities evidenced for it by generation manifests, per-row `embeddingFingerprint` values and embedding-cache groups — and more than one is a `mismatch` with reason `multiple-identities`.

**Comparison with the harness target.** The target is what `packages/core/src/engine-config.ts` would give the engine for `<home>/config.json` (or the defaults when there is none): local-transformers, `engine.embedding.local.model` (default `intfloat/multilingual-e5-small`), dimension (default 384), and the revision, quantization, prefixes and artefact digest the pinned engine's catalog fixes for that model (sources `harness-config`, `harness-default`, `engine-catalog`). Per field: `match` / `mismatch` / `unknown`; per store a verdict `match` / `mismatch` / `undetermined` and a planned action `take-over` or `re-embedding-migration`.

**Reranker:** §2.3.2.

**Skills.** Every skill folder (a directory holding `SKILL.md`) under the source's roots: OpenClaw `skills.load.extraDirs` (`extra`), `$OPENCLAW_BUNDLED_SKILLS_DIR` (`bundled`, only when set — the bundled set ships inside OpenClaw's package, not the state dir), `<agentDir>/workshop-skills` (`workshop`), `<root>/skills` (`managed`, i.e. installed), `<workspace>/.agents/skills` (`project`), `<workspace>/skills` (`workspace`); Hermes `<profile>/skills/<category>/<name>` (`profile`), `skills.external_dirs` (`external`), `$HERMES_OPTIONAL_SKILLS` (`optional`; an optional skill the user installed already sits under `<profile>/skills`). Per skill: `id` (folder name, lowercased, `^[a-z0-9][a-z0-9._-]{0,63}$`, else problem `invalid-id`), `name` and `description` from the frontmatter (description cut at 300 characters), path, tier, agent, bytes, files, `sha256` (§9.2), `hasScripts` (executable bit, a shebang, a script extension, or a `scripts/` directory), skipped entries (symlink escapes, directory symlinks, secret files, `.git`), problems (`too-large`, `invalid-id`, `no-skill-md`; per target volume, HM3: `unportable-name:<rel>` on Windows for a reserved device name `CON`/`PRN`/`AUX`/`NUL`/`COM0–9`/`LPT0–9` with any extension, a trailing dot or space, or `<>:"|?*\` and control characters — also for the skill id itself; `case-collision:<a>|<b>` on Windows and macOS for two paths inside the skill that differ only by case or Unicode normalisation, and for two skill folders of one root that differ only by case — each refuses the skill, nothing is renamed silently), `shadowedBy` when a higher-precedence root has the same id, and whether the id already exists in the harness (`skills/index.json` or `skills/<id>/`) with its hash — giving the planned action for the default `--on-conflict skip`: `import`, `skip-identical`, `conflict-skip`, `refuse`.

### 8.5 Output

`--json` document `import.detect/1` (top-level keys, stable): `sourceType`, `source {root, resolvedFrom, configPath, profile}`, `version {release, stateSchema, configVersion, sessionsSchema, supported, warnings}`, `target {home, configSource, embedding {fields}, reranker}`, `agents[] {agentId, workspace, workspaceSource, agentDir, foundIn[]}`, `plur1bus {installed, plugin, storeRoot, embeddingCache, reembedding, stores[]}` (each store `{storeId, kind, agentId, namespace, path, rows, identity {fields, distinctIdentities, evidence[], comparison {verdict, fields}, plannedAction, reasons[]}}`), `rerankers[]`, `skills[]`, `secrets {files[], envKeys[], configKeys[]}`, `other {soul, memoryFiles, cron, sessionsDb}` (presence only — M7 entities), `portability` (§8.6), `warnings[]`, `counts`. The human rendering is the same data as short sections. Neither ever contains memory text, skill bodies or secret values.

### 8.6 Cross-platform sources and path mapping

Added 2026-09-28 (HM3; design: `docs/superpowers/specs/2026-09-28-plugin-distribution-and-migration-design.md` §B.1–B.6).

**Where a source is read from.** The root (§8.3) is classified as an *origin* with a *flavour* (the path syntax its configs are written in): `native` (host flavour); `wsl:<distro>` when `--source` is `\\wsl$\<distro>\…`, `\\wsl.localhost\<distro>\…`, or `wsl:<distro>:<path>` (POSIX flavour; the source-side root is the POSIX path inside the distro, the source-side home is `/home/<u>` or `/root` when the root sits there); `windows-from-wsl` when the root is `/mnt/<drive>/…` read inside WSL (`WSL_DISTRO_NAME`/`WSL_INTEROP` set; Windows flavour, home `<drive>:\Users\<u>`); `network` for a UNC share on Windows.

**WSL discovery and probing (G5, C12).** Sources hosted inside WSL can be targeted via `--source wsl:<distro>:<path>` or UNC paths. On Windows, `plur1bus import <openclaw|hermes> --detect` without `--source` enumerates installed WSL distros using language-neutral `wsl.exe -l -q`, `-l --running -q`, and `-l -v` (UTF-16LE output). Listing never boots a distro. A stopped distro is probed only with explicit consent via `--probe-wsl` (decision C12); without consent, it is reported as `stopped (not probed)`.

**Snapshot producer and live copy (G6, C7, C10, D2).** Implemented in `packages/core/src/import/snapshot.ts` as the foundational producer building block for D2 (container migration and snapshot staging):
- **Native copier:** bounded copies with before/after stamps. Whole LanceDB table is copied; newest manifest is determined and checked for concurrent writes. Live concurrent modifications record `source-busy` in `snapshot.json`. Symlinks pointing outside the source root are skipped and recorded in `skippedLinks`.
- **WSL tar stream:** streams a safe file list via `find "$@" \( -type f -o -type d \) -print0 > "$tmp"` and `tar --null --verbatim-files-from --no-recursion -cf - -T "$tmp"` via `wsl.exe` without following symlinks. Subpaths are strictly validated in TypeScript and in the distro shell (no absolute paths or `..` segments, canonical path must be inside the source root; missing subpaths fail fast). Symlinks (external, internal, or dangling) are scanned via a NUL-separated pre-pass, skipped, and recorded in `skippedLinks`. The streaming extractor unpacks into staging with strict security and integrity guards: all symlinks and hardlinks in archives are strictly rejected (`symlink-forbidden`, `hardlink-forbidden`), 8-byte header checksums are verified, standard two 512-byte zero block EOF marker is required, devices/FIFOs, unsupported typeflags, and payload headers > 1 MiB are forbidden, live chunk streaming enforces byte and file count caps, and staging is cleanly removed on corrupt/truncated streams. *Known residual:* hardlinks created inside the source root pointing to files outside on the same filesystem appear to `find`/`tar` as regular files and are archived with their contents (detecting them would require an inode tracking pass or `-xdev` across mount points).
- **Running sources (decision C7):** by default, running sources with active daemon/gateway PID files or locks must be stopped (`E_SOURCE_BUSY`, `source-running`) on native and WSL hosts (native checks also detect concurrent database writes; check fails closed on empty or unexpected runner output). `--allow-live-copy` opts into live copying with SQLite retries/`quick_check` (on native and WSL) and LanceDB manifest consistency (recording `liveCopy: true`, any `tarWarnings`, and marking live-copied databases as `copy-live-unverified` since a `.db` without its `-wal` can be stale under concurrent writers). SQLite statuses are keyed by relative path to prevent collision across same-named databases in different subdirectories.
- **`snapshot.json` metadata and trust anchor:** records source, origin, flavour, timestamp, file inventory with sha256/sizes, SQLite statuses (`copy`/`copy-live-unverified`/`source-busy`), LanceDB statuses, skipped links, and `.env` key names only (no secrets). To prevent path hijack, `snapshot.json` is only trusted under `<home>/import/<run>/snapshot/` using realpath and case-insensitive matching on Windows and macOS, and mount targets outside the snapshot are stripped. `detect` and skills scan run identically against a snapshot.


**Paths inside the source's config** (`agents.*.workspace`, `agents.*.agentDir`, `agents.defaults.workspace`, the plugin's `baseDbPath` and `embedding.local.cacheDir`, `skills.load.extraDirs`, Hermes `skills.external_dirs`) go through one mapper instead of the host's `path` module:

1. Parsed with the **source's** flavour. A drive-letter or `\\server\share` path is Windows syntax, a leading `/` POSIX syntax, whatever the host: a POSIX path in a config read on Windows is never read as `C:\home\…`, a Windows path read on Linux is never resolved under the root. (Not yet enforced: a value from a POSIX WSL source that contains backslashes is joined with `\` when the host is Windows, so `..\..\x` can map outside the distro root.) `\x` and `C:x` are `drive-relative` and unmapped.
2. `~` expands against the source-side home; `${OPENCLAW_HOME}` against the source-side root; Hermes also expands `$VAR`/`${VAR}` (and `%VAR%` for a Windows source) from the environment — only for a native source, whose environment is the host's; any other variable is unmapped (`env-var`; not yet enforced for names that exist on `Object.prototype`, such as `${constructor}` or `$toString`, which are currently substituted with the inherited member). Relative paths resolve against the root (Hermes: against the profile directory; not yet enforced: a relative value that climbs above the root with `..` is re-rooted below it instead of being unmapped).
3. Mapped, in order: a `--map <source-prefix>=<local-prefix>` rule (repeatable, longest prefix first, whole segments, case-insensitive for Windows syntax); a path under the source-side root → the same relative path under the root as read; a path through a **same-named root in a home directory** (`/home/<u>/.openclaw/…`, `C:\Users\<u>\.openclaw\…`, `…\AppData\Local\hermes\…`) that is not the root being read → **rebased** onto it (the state dir was copied or moved; reported in `portability.movedFrom` with a warning); a path under the source-side home → under that home as read (unmapped `outside-source-root` when the host cannot reach it); the origin's mounts (WSL: `/mnt/<x>/…` → `<X>:\…`, anything else → `\\wsl.localhost\<distro>\…`; from WSL: `<X>:\…` → `/mnt/<x>/…`); a native source's own-syntax path as written. Anything else is **unmapped** with a reason (`foreign-path`, `drive-relative`, `env-var`, `home-unknown`, `outside-source-root`) and the config key, never guessed; a store root that cannot be mapped falls back to the default path with a warning.
4. Host environment variables that describe the host's installation (`$OPENCLAW_BUNDLED_SKILLS_DIR`, `$HERMES_OPTIONAL_SKILLS`) are read for a native source only. The personal skills root (`~/.agents/skills`) is the source-side user's home (over WSL, the distro user's).

**Tests** (`packages/core/test/import/layouts.ts`): a Linux, a macOS and a Windows layout (non-ASCII user name, the OS's own roots — `%USERPROFILE%\.openclaw`, `%LOCALAPPDATA%\hermes` — config paths in that OS's syntax, CRLF + BOM files on Windows, a directory link (a junction on Windows) and a file link where the process may create one, a skill nested past 300 characters, a PLUR1BUS store in two embedding identities) are generated per run on every CI OS: the layout of the host's own OS is found through that OS's environment, the others are read as copies; the WSL directions run through the mapper everywhere. Symlink cases probe the capability instead of skipping on Windows.

The detect document gains `portability {origin, flavour, sourceRoot, sourceHome, movedFrom[], mapped[] {key, value, path, how}, unmapped[] {key, value, reason}, problems[] {kind, subject, names[]}}` (`problems`: Hermes profile names that collide by case on a Windows/macOS target, or that Windows cannot hold — M7 turns profiles into agent ids; `how`: `root`, `home`, `rebased`, `mount`, `map`; identity mappings are not listed); the human rendering has a *Portability* section when anything was mapped or unmapped.

## 9. Skills import (pulled forward)

**Status:** built 2026-09-27. `plur1bus import <openclaw|hermes> --skills [--apply] [--enable] [--on-conflict skip|rename|replace] [--max-skill-bytes <n>] [--source <path>] [--profile <name>] [--map <source-prefix>=<local-prefix>]…` and `plur1bus import <openclaw|hermes> --rollback <report.json> [--apply]` (everything else comes from the report; `--source`/`--profile` are refused with it). Phases 2–7 of §5.1 for the one entity kind "skill"; the source is read exactly as in §8.2.

### 9.1 Harness skill store (minimal; for the extensions-ecosystem spec to adopt)

No skill store existed in the harness before this (the layout reserved `<home>/skills`, nothing used it). The minimal contract, kept small on purpose so the parallel extensions-ecosystem design (enable/disable/install/uninstall, the plur1bus.app catalogue) can adopt or extend it:

- `<home>/skills/<id>/SKILL.md` plus the rest of the skill folder, one directory per skill id.
- `<home>/skills/index.json`: `{"version": 1, "skills": [{"id", "source", "sourcePath", "sha256", "enabled", "importedAt"}]}`, sorted by `id`. `source` is `"openclaw"` or `"hermes"` for imported skills (the ecosystem spec may add `"bundled"`, `"catalog"`, `"local"`); `sourcePath` is the absolute source folder at import time; `sha256` is §9.2; `importedAt` ISO-8601 UTC. Writers keep unknown top-level and per-entry fields they do not own; the file is replaced atomically (temp + rename).
- Reserved names inside `skills/`: `index.json`, `.staging/`. Import run records live outside it, in `<home>/imports/<runId>/` (`report.json`, `report.txt`, `snapshot/`, `replaced/`, `rolled-back/`), and the importer's lock is `<home>/imports/.lock` (outside `skills/`, so a rollback that swaps the whole directory never moves its own lock).
- **Imported skills land disabled** (`enabled: false`) unless `--enable` — skills can carry scripts; **owner decision to confirm** (D-level entry proposed with this change). `--enable` applies only to skills imported in that run; an already-present skill keeps its flag.

### 9.2 Folder hash `plur1bus-skill-sha256/v1`

Over the files that would be copied (after §9.3's exclusions), sorted by POSIX relative path: `"sha256:" + hex(SHA-256(concat(relpath + "\0" + hex(SHA-256(file bytes)) + "\n")))`. The same algorithm is proposed for D57's pinned bundled skills, so a vendored skill and an imported one are compared with one number.

**Text hash `plur1bus-skill-textsha256/v1`** (added 2026-09-28, HM3): the same construction over each file's *text-normalised* SHA-256 — a file without NUL bytes that decodes as UTF-8 is text; its leading UTF-8 BOM is dropped and CRLF becomes LF (a lone CR stays); any other file uses its byte hash. It is used **only for matching** (skip vs adopt vs conflict), so a skill checked out with `core.autocrlf` on Windows matches its LF twin: against the harness copy it is `skip-identical` with reason `line-endings-differ`, an unindexed twin folder is adopted and the index records the hash of the bytes on disk. `sha256` (v1) is unchanged and stays the copy check and the index value, so every existing `index.json` stays valid; the detect document carries both (`sha256`, `textSha256`).

### 9.3 Copy rules

Copy, never move. A symlinked skill folder is followed to its real directory; inside it, a file symlink that resolves inside the folder is copied as a regular file, one that resolves outside is **skipped** and listed (`symlinkEscapes`), a directory symlink is skipped (no loops). Never copied: `.env`, `.env.*`, `auth.json`, `credentials.json`, `*.pem`, `*.key`, `id_rsa*`, `.git/`, `.DS_Store`. A folder above 8 MiB or 2000 files (`--max-skill-bytes`) is refused `too-large`. Every destination path is resolved inside the staging directory (path traversal is refused).

### 9.4 Apply, idempotency, resumability

Dry-run is the default and writes nothing. `--apply`: take `<home>/imports/.lock` (exclusive create holding `{pid, at, nonce}`; a live holder → `E_LOCKED`, exit 3; a dead holder's lock, or one unreadable for more than 10 s, is taken over: judged from one open handle, moved aside, and deleted only if it is still the judged file by identity, modification time and contents; release removes the lock only while it still holds our nonce, else puts it back; old and new versions honor each other's live holders, the race fixes need every writer on this version), clear `skills/.staging/`, snapshot `skills/` into `<home>/imports/<runId>/snapshot/`, write `report.json` with status `running` and rewrite it after every skill and at the end (`completed`). Per skill, in root precedence order: copy into `.staging/`, re-hash, rename into `skills/<id>`, then update `index.json`. Same id and same hash → `skip-identical` (zero writes); a folder already on disk with the same hash but no index entry (an interrupted run) is adopted. Re-running after any interruption converges. On Windows every rename, copy and removal on the harness side (staging, `skills/`, `index.json`, reports, snapshot, rollback) retries `EPERM`/`EBUSY`/`EACCES` — a file held for a moment by Defender, the Search indexer or an editor — with growing waits for up to 10 s before it fails (HM3); on POSIX those codes fail at once.

### 9.5 Conflicts

`--on-conflict skip` (default) keeps the harness's skill and reports `conflict-skip`; `rename` imports as `<id>-<source>` (then `-2`, `-3`, …; the frontmatter `name` is unchanged); `replace` moves the existing folder to `<home>/imports/<runId>/replaced/<id>/` first, then imports. A conflict is: the id exists (index or folder) with a different hash. Two source skills with the same id meet the same rule in precedence order.

### 9.6 Report and rollback

`import.skills/1`: `runId`, `sourceType`, `source {root}`, `version`, `mode`, `options`, `startedAt`, `finishedAt`, `status`, `harness {home, skillsDir}`, `snapshot`, `reportPath`, `indexSha256Before`, `indexSha256After`, `skills[] {id, targetId, tier, agentId, sourcePath, sha256, bytes, files, hasScripts, action, outcome, reason, enabled, backupPath}`, `counts`, `errors[]` — ids, paths, hashes and counts only, never skill bodies or secrets. `--rollback <report.json>` checks the run id and that the snapshot lies inside `<home>/imports/<runId>/` (else `E_ROLLBACK_INVALID`), refuses with `E_ROLLBACK_STALE` when `skills/index.json` changed since that run (roll the later run back first), and lists the per-id changes; with `--apply` it moves the current `skills/` to `<home>/imports/<runId>/rolled-back/` and restores the snapshot exactly. It never touches the source.

### 9.7 Hermes skills, soul and cron

Hermes skills follow §3.2 (`skills/<category>/<name>/SKILL.md`, frontmatter preserved verbatim, `.curator_state` not imported). `SOUL.md` and `cron/jobs.json` are detected (presence, §8.5 `other`) but imported only by M7 (§3.2, §4.2): soul → the agent's `SOUL.md` (D14), cron → harness scheduler or archive.

---

## 10. Import guide (M7)

How to take over an OpenClaw or Hermes installation with `plur1bus import`. Everything here is copy-never-move: the source is read, never changed.

### 10.1 Before you start

- Stop the target harness core (`plur1bus daemon stop`). Any write mode refuses with `target-running` while `<home>/state/core.lock` is held or `<home>/run/core.pid` names a live process.
- Look first: `plur1bus import openclaw --detect` (or `hermes`) is read-only and lists agents or profiles, stores and their embedding identity, skills and secret *key names* (§8).
- A source on another OS or in WSL: pass `--source` (a `\\wsl$\<distro>\…` path works) and, where the config holds absolute paths, `--map SOURCE=LOCAL` (§8.6).

### 10.2 Dry run (the default)

```bash
plur1bus --home <home> import openclaw --source ~/.openclaw          # plan only
plur1bus --home <home> import hermes   --source ~/.hermes [--profile work]
```

Without `--apply` nothing is written to the source or to `<home>`. The output lists, per agent or profile, the files that would be created, matched or conflict, the channel allowlists (counts and fingerprints only), the cron jobs reported as deferred, and the secret key names found. Add `--json` for the machine-readable report (`import.openclaw/1`, `import.hermes/1`, §5.7).

### 10.3 Apply

```bash
plur1bus --home <home> import openclaw --source ~/.openclaw --apply [--conflict skip|rename|replace]
plur1bus --home <home> import hermes   --source ~/.hermes   --apply [--adopt-store <path>]
```

What an apply does, in order: takes the single-writer lock, snapshots the target state it will touch to `<home>/imports/<runId>/snapshot/`, registers agents in `config.agents` and scaffolds their workspaces, copies `SOUL.md` and the curated files (D14/D15) into `<home>/agents/<id>/workspace`, then writes the ledger and `report.json` (mode 0600) to `<home>/imports/<runId>/`.

- **Conflicts.** `--conflict` (alias `--on-conflict`) is `skip` (default: an existing differing file stays and is reported as `conflict`), `rename`, or `replace` (the old file is kept under the run directory).
- **Hermes memory cards** go through the engine's `memory.import` with provenance `imported`, in batches of at most 500. `USER.md` content is not imported unless a user binding exists (§2.4); it is reported as `unresolvedUserScope`. Multiple profiles can map to a target agent via `--map profile=<p>:agent=<a>`, and `--merge-profiles` allows consolidating profiles into one agent while binding user preferences for that agent.
- **OpenClaw memory cards** go through `memory.import` with provenance `imported`, `sourceRef: "openclaw:<agentId>:<file>#<n>;run=<runId>"`, full deduplication and conflict tracking. **Cards are imported for every agent, also for an agent with a store of its own (owner decision 2026-10-19, replaces the skip of 2026-10-18).** What happens to an agent's `MEMORY.md` and `USER.md` cards depends on its PLUR1BUS store partition in the source (§2.3):
  - **Store taken over or already in the harness** (`taken-over`, `matched-existing`): before a card is written, the agent's store is asked whether the same memory is already there. The rule is the engine's capture duplicate rule: `memory.list({ topic })` over the agent's store, a hit counts when its text equals the card's text or its capture score `1 / (1 + d)` reaches the engine's `duplicateThreshold` default of 0.95 (the harness never overrides it). A duplicate is **not written again but linked**: `memory.cardResults` outcome `linked` with `linkedTo: <memory id>` and reason `duplicate-of-existing`, ledger action `linked` with `targetRef: "memory:<id>"`, counted in `memory.linkedCount` / `counts.memoryCardsLinked`. A later run reuses that link from the ledger (reason `already-linked`) instead of asking the store again. **Engine-side link (engine contract 1.16.0):** when the engine reports `capabilities.memoryLink`, the importer also calls `memory.link(<memory id>, { sourceRef, provenance: "imported", importRunId: <runId>, idempotencyKey })` for every duplicate it found, so the existing memory carries the card's source as an additional source (`show`/`list` → `links[]`); the memory's own row (text, vector, provenance) is never written. The report adds `linkId` to the card result, the ledger entry `details.linkId`, `details.engineLink` (the engine outcome, only when this run called `memory.link`) and `details.agentId`. A link reused from an earlier run that already has an engine link id is not linked again; a ledger-only link from an earlier run is linked in the engine by the next run. Without the capability, or when the engine refuses the link (reported in `errors[]` as `memory-link-failed:<code>`), the link stays ledger-only; the card is never written a second time either way. A second copy of a linked card in the same file is reported `matched-existing` (`duplicate-in-batch`), as the engine reports an in-batch duplicate; it is never linked a second time. Any other card is written into the agent's store, embedded with the harness model. The engine's own idempotency comes first: a card it already imported stays `matched-existing`, it is never linked to itself. A dry run has no target store to compare against and plans every new card as `created`.
  - **Store routed to the re-embedding migration** (`re-embedding-migration`): the cards are **parked**, never embedded now (they would land in a vector space the store is not in, or create a partition that blocks the later take-over). Outcome and ledger action `pending-reembed`, reason `agent-store-reembed-migration`, counted in `memory.pendingReembedCount` / `counts.memoryCardsPendingReembed`, named in the human report. They are imported (or linked) by the first later import run in which that agent's store is taken over, with the harness model, i.e. in the vector space the store is in then; the `memory reembed` migration carries them along with the store's rows. `--resume` of the same run keeps that run's store verdicts, so its parked cards stay `pending-reembed`.
  - **Store not taken over for another reason** (`skipped`: schema mismatch, store check failed, an existing harness store without `--conflict replace`, unsupported layout): the cards are deferred the same way, outcome and ledger action `deferred`, reason `agent-store-not-taken-over`, `counts.memoryCardsDeferred`.
  - **No store of its own**: unchanged, the cards go straight through `memory.import`.

  `USER.md` without a user binding stays `unresolved-user-scope` (reason `unambiguous-user-required`, ledger action `skipped`) in every case, also for an agent whose store is parked or deferred: ADR-007 Q4 comes first, such cards are never parked because no later run would import them either (the Hermes rule). Linked, parked and deferred cards wrote no card, so a rollback does not count them under `memoryCardsNotReverted`; a rollback undoes the run's engine-side links (§10.4). The engine is opened on first use, so an import whose cards are all parked never opens one and never creates `state/lancedb`.
- **Hermes store take-over** is opt-in: `--adopt-store <path>` adopts an existing PLUR1BUS store through `stores.adopt`, after an identity probe. In dry-run mode, an identity mismatch offers two routing paths (`reembed` and `import`) with instructive hints. In apply mode, `--adopt-strategy reembed` adopts the store as-is for subsequent `memory reembed` migration (its cards are parked, see below), while `--adopt-strategy import` skips store adoption and imports cards into the target store using target embeddings.
- **Hermes memory cards with `--adopt-store`** follow the same rule as the OpenClaw cards above (owner decision 2026-10-19, "the same rule for Hermes"; the building blocks are shared, `importers/card-links.ts`). A Hermes take-over swaps the whole harness store, so one verdict covers the `memories/MEMORY.md` (and, with a user binding, `memories/USER.md`) cards of every profile:
  - **Store taken over in the harness vector space** (`storeAdopt.action` `taken-over`, or `preview-ok` in a dry run, with verdict `ok`): imported with duplicate linking exactly as for OpenClaw, engine duplicate rule, outcome / ledger action `linked` with `linkedTo` / `targetRef: "memory:<id>"`, reason `duplicate-of-existing` (`already-linked` when a later run reuses the ledger link), linked in the engine too when it reports `capabilities.memoryLink` (`linkId`, as for OpenClaw), counted in `memory.linkedCount` / `counts.memoryCardsLinked`. A second copy of a linked card in the same file is reported `matched-existing` (`duplicate-in-batch`), as the engine reports an in-batch duplicate. The `memory/KNOWLEDGE.md` / `USER.md` mirror keeps the source order and includes linked cards (their memory is in the store).
  - **`--adopt-strategy reembed`** (the store is taken over as-is, in another model's vector space): the cards are **parked**, outcome and ledger action `pending-reembed`, reason `agent-store-reembed-migration`, `counts.memoryCardsPendingReembed`; no mirror is written. The engine is not opened for them, so the adopted store stays exactly the source copy.
  - **The harness store is this source's store from an earlier run** (`store-exists-skipped` while the last store take-over recorded in this home's not rolled-back ledgers names the same source path, or `already-adopted-in-run` on `--resume`): the engine's identity check (`stores.adopt` dry run, read-only) runs on `state/lancedb` itself. Identity matches (the `memory reembed` migration has switched the store to the harness model): the cards are imported with linking, so **the first run with the same `--adopt-store` after the migration imports the parked cards**. Still another model's space: they stay `pending-reembed`. The check fails for another reason: `deferred`.
  - **Store not taken over for another reason** (another harness store is left untouched, `store-exists-skipped`; dry-run `aborted`): `deferred`, reason `agent-store-not-taken-over`, `counts.memoryCardsDeferred`; nothing reaches the engine.
  - **No `--adopt-store`, or `--adopt-strategy import`** (the store is deliberately left out): unchanged, the cards go straight through `memory.import`. The one exception is a run without `--adopt-store` in a home with parked Hermes cards (see below).

  `USER.md` without a user binding stays `unresolved-user-scope` in every case (ADR-007 Q4 comes first; such cards are never parked, because no later run would import them either). The engine is opened only when a profile has cards to write, so a run whose cards are all parked or deferred never opens one. Rollback treats linked, parked and deferred Hermes cards like the OpenClaw ones (no card written, the run's engine-side links undone, §10.4). A run **without** `--adopt-store` in a home whose not rolled-back runs parked Hermes cards (`pending-reembed`) applies the same identity check on `state/lancedb` as a re-run with the same `--adopt-store`: the cards stay parked while the store is in another model's space, and are imported with duplicate linking once the migration has switched it (a home without parked cards keeps the plain import, §11.3).
- **Interrupted run.** `--resume <runId>` continues it; a re-run converges without duplicates (every entity reports `matched-existing`).
- **Secrets.** The historical standalone importer refused `--migrate-secrets` without a Secret Store port. M v2 supervised Owner-only migration uses the existing store and private lease contract in §5.6; no source value is serialized into a report or snapshot. The offline path still fails closed when that required port is absent.
- **Deferred.** Cron jobs are reported (count, names, schedule, delivery kind) and **not** written anywhere; channel allowlists are reported with counts and fingerprints. See §11.3.

### 10.4 Rollback

```bash
plur1bus --home <home> import openclaw --rollback <home>/imports/<runId>/report.json            # preview
plur1bus --home <home> import openclaw --rollback <home>/imports/<runId>/report.json --apply [--force]
```

Rollback takes the same lock, verifies the snapshot hashes and the ledger, then restores the pre-apply target state. Files the import created and the user later changed are kept (backed up to `rolled-back/replaced/`) and reported as `kept-modified`; `--force` deletes them after the backup. A corrupt ledger or a tampered snapshot fails closed. Limits: Hermes memory cards stay in the engine store (`not-reverted (engine has no undo)`, §5.5), and the source is never touched. (`docs/cli.md` still words `--rollback` as "undo one --skills run"; it also reverts a full import, see §11.1 item 11.)

**Engine-side links (contract 1.16.0).** The cards a run linked in the engine (ledger `linked` entries with `details.engineLink`, §10.3) are undone before any file is touched: per agent, `memory.unimport({ agentId, importRunId: <runId>, idempotencyKeys: <the linked cards' keys>, dryRun })`. The key filter selects only this run's links (the run never imported those keys), so no card is undone and the linked memories are never written; a link a later run reused belongs to the earlier run and is left alone. The report's `memoryLinks` gives `recorded` (from the ledger), `status` (`planned` on a preview, `unlinked` on `--apply`) and the engine's `selected`, `unlinked`, `alreadyUnlinked`; the human report prints `Memory links: …`. When the run adopted the store or replaced one with a backup, the store (and the link sidecar in it) is restored or removed as a whole: `status: "reverted-with-store"`, the engine is not opened. If the engine cannot undo the links, the rollback fails with `E_ROLLBACK_INVALID` reason `memory-unlink-failed` before anything changed, so the run stays rollback-able. A later import links the card again (a rolled-back run's link is never reused).

### 10.5 Reports

Per run: `<home>/imports/<runId>/report.json` (apply only), `ledger.jsonl` (one line per mutation with its idempotency key) and the human rendering printed to the terminal. None of them contains secret values, token strings, memory or message content, or plain channel ids (counts and 8-hex fingerprints instead). §11 names the tests that enforce this.

Under P-J4a, apply `report.json` receives an additive, versioned `plugins` field for discovered foreign plugins:
```json
"plugins": {
  "version": 1,
  "detected": [
    {
      "source": "openclaw",
      "id": "example-plugin",
      "classification": "native-equivalent",
      "reason": "native-equivalent-available",
      "equivalent": "fs.read"
    }
  ]
}
```
Local demand counting across apply reports (`plur1bus import export-demand`) aggregates these entries idempotently across `<home>/imports/*/report.json`. Runs containing `<home>/imports/<runId>/rolled-back/status.json` or marked with status `rolled-back` in the ledger are strictly excluded from demand counting.

### 10.6 Identity backfill (CLI)

```bash
plur1bus --home <home> import backfill --agent <agent-id>          # preview: dry run
plur1bus --home <home> import backfill --agent <agent-id> --apply  # apply rebind
```

Executes the identity rebind pipeline for a target agent without modifying the engine. In dry run mode, it lists all active identity links and how many memory cards would be rebound from external channel scopes to the harness human identity. With `--apply`, the cards are rebound atomically with audit logging. Outputs envelope `import.backfill/1`.

### 10.7 Checking the stores (`import verify`)

```bash
plur1bus import verify                                              # the harness store, <home>/state/lancedb
plur1bus import verify --store <plugin baseDbPath> --workspace <agent workspace>   # before: the source
plur1bus import verify --report <home>/imports/<runId>/report.json --against <plugin baseDbPath>   # after
```

The check is read-only: it changes no byte, needs no running core and no network, and its output holds counts, names and states, never card content. The engine binary does the reading (`plur1bus-engine verify-store`; `PLUR1BUS_ENGINE_BIN` overrides where it is looked for). `--json` prints `import.verify/1`.

Per agent and shared pool it reports:

- the state of the table: `ok`, `newer-schema` (unknown columns or a newer `_schema.json`), `schema-mismatch` (known columns in a layout the engine does not accept, listed column by column), `corrupt`, `untrusted-path` or `unreadable`;
- physical rows and, apart from them, active, archived, superseded, deleted and other rows;
- the embedding identity and vector dimension;
- the grown form of a table: baseline columns that an older plugin version appended to it. The engine reads and writes such a table. Where `halfLifeDays` was appended, it holds whole days only: a fraction is rounded to the nearest day, at least 1, and the engine logs that once per table and process. A fraction for any other such column fails with `store-fractional-value` and changes nothing. A table that lacks columns the current plugin appends is refused; `import verify` then says to open the store once for writing with that plugin;
- known and unknown columns. Known are those of the plugin up to 7.29.7, in every place where one of its versions puts them; a later version that adds more makes the table `newer-schema`. A table with plugin columns is marked: native recall refuses it (`native-recall-origin-unverified`), unless `imported` opens it for direct chats.

For the tree it reports the deletion records per agent, with the notes of other removals, and an inventory of the companion data that the import **does not take over**: tombstones and sensitivity verdicts (not in the readable output once `import deletions` took them over), proposals, `_neo`, `_media`, `_semantic-lens` and, for each `--workspace`, `memory/episodes/` and `.adaptive-learning/`. What newer versions of the plugin keep has a name of its own and is listed only where it is, with the reason why it stays:

| Name | Place | Why it stays |
|---|---|---|
| `neo-turn-history` | `_neo/workspaces/<workspace>/turn-history-<hash>.json` | The Harness keeps the turns of its own sessions. |
| `neo-retrieval-receipts` | `_neo/.retrieval-receipts/` | Only for a count that was cut off in the plugin; it is not made up for. |
| `conflict-evidence` | `.adaptive-learning/conflict-evidence/` in a workspace | Of use only with the log of the conflicts, which stays as well. |
| `critical-review` | `_critical-review/<agent>.json` | Since when a critical card waits for an answer, kept for seven days at most. The Harness counts that itself. |
| `vault-mirrors` | `_tombstones/<agent>.mirrors.log` | Files of the Obsidian vault the plugin still meant to put away. The Harness writes none. |
| `vault-records` | `.plur1bus-authority/` | As above. |
| `vault-originals` | `.plur1bus-authority/legacy-exports/` (7.29.7) | Whole files from the vault as plain text, from before the plugin replaced them. **They can tell of forgotten cards, and no deletion reaches them.** The import from OpenClaw leaves them there. The one for Hermes copies the directory of a store as a whole, also such files. Who does not need the old versions any more can delete them. |

For a store with plugin tables it also says whether the tombstones and the verdicts of the old store are taken over (10.8), as `deletionsTakenOver`: `yes`, `no`, or `incomplete` if they were once and not all of it is here now, with the tables nothing is said about. The readable output then lists the commands with which people find the cards of their own direct chats again.

`--report` compares the physical rows of each partition with those recorded by the import run, plus the memory cards the run imported. `report.json` records no active rows, so `--against <source store>` is needed to compare them, and **the active rows are what decides the acceptance**. A partition is a deviation when a count differs, when it is missing, was not taken over (`skipped`, `re-embedding-migration`), or is in the source but not in the report. Run the check right after the import: rows the harness writes later are counted as differences.

A link in the given path is resolved; links inside the tree are not followed. Stop the plugin while the source is checked, so that its counts hold still.

| Exit | Meaning |
|---|---|
| 0 | Every table is usable and every compared count matches. |
| 1 | A count differs (`verdict: mismatch`), a table is unusable or none was found (`verdict: failed`), or a given path does not exist (`store-root-missing`, `source-root-missing`, `workspace-missing`, `report-missing`), or the check ended without a result (`verify-crashed`). |
| 2 | Refused: `report-unreadable`, `report-not-applied` (a dry run), `report-without-stores`, `flag-not-applicable`, `engine-missing`. |

### 10.8 Forgotten and private cards (`import deletions`)

```bash
plur1bus import deletions                              # show what would be taken over
plur1bus import deletions --apply                      # do it, with the Core stopped
plur1bus import deletions --against <plugin baseDbPath> --apply
```

The import takes over the tables. What was forgotten, and which cards were judged private, the plugin keeps in files beside them. Run this command after every import that took over a store, before the first start if possible. It reads from the store the last import read from, or from the one given with `--against`, and never changes it.

- Without `--apply` nothing is written; the numbers say what would come over. `--json` prints `import.deletions/1`.
- What the Harness has on record stays. A second run adds nothing, and after an interruption the same command goes on.
- In doubt a card stays forgotten: a deletion that was cut off in the plugin counts. A verdict that would release a card is left out.
- What was removed without a ban on its words comes along too, from `_tombstones/<agent>.removals.log`: a card the model forgot or somebody deleted in the wiki, a shared copy or an import that was taken back, a picture. The card stays away; the same words may become one again. A card that came back there, or a copy a newer one replaced, is left out. The versions a card had before go with it.
- If lines of the old store cannot be read, `--apply` refuses and says how many, because each may name something forgotten. Repair them there, or leave them out with `--skip-unreadable`. The same goes for a file beside the records that this version does not know: it is named, and without `--skip-unreadable` nothing is taken over and nothing proved.
- Another import replaces the store, so run the command again after it.
- Copies of forgotten cards that the plugin wrote into `memory/KNOWLEDGE.md` of the workspace are taken out soon after the next start, as long as nobody changed them.

The whole order, with the Core stopped:

```bash
plur1bus import openclaw --source <plugin home> --apply
plur1bus import deletions --apply
plur1bus memory chat-account show                                        # Telegram: the names in the store
plur1bus memory chat-account set --name <name> --bot <bot id> --apply    # 2.4 says why
plur1bus config set engine.implementation rust
plur1bus config set engine.recall.contextWeighting.recall imported
```

The Node engine does not know the last setting and does not start with it. Each person then finds the cards of their own direct chat there again. Groups, `memory list`, `memory show` and the terminal do not show them. After an import that took over a store, the CLI names these steps, and `import verify` names them again. `config set` refuses `imported` while the Node engine is chosen, and any value the engine does not know. A backup holds all of it, but no secrets: a restore on another computer says which to set again, first of all the bot token (`docs/ops/backup-restore.md`). `tests/system/move-from-plugin.test.ts` goes this way from end to end.

`plur1bus import verify` says whether it was done. How the engine recognises it: `docs/engine-stores.md`, "Taken over deletions".

| Reason | Meaning |
|---|---|
| `source-unknown` | No import took over a store in this home: name it with `--against`. |
| `source-root-missing`, `source-has-no-such-table`, `source-is-target` | The directory does not exist, has none of the imported tables, or belongs to the Harness store. |
| `source-damaged` | Lines cannot be read; see above. |
| `source-unknown-file` | Beside the records lies a file nobody here knows; see above. |
| `source-untrusted`, `source-unreadable`, `source-too-large` | A file is a link, cannot be read, or is larger than 64 MiB. |
| `target-damaged`, `target-busy`, `target-untrusted`, `io`, `verdicts-too-large` | The records of the Harness store cannot be read or written. |
| `core-running` | Stop the Core first (`plur1bus daemon stop`). |


---

## 11. M7 exit report: test evidence

Status 2026-10-16 (branch `agy/m7-p2-provenance-backfill`, built on PR #543 `agy/m7-p1-openclaw-store`; neither is on `main` yet, so "ticked" below means ticked on this branch). The first report of 2026-10-06 ticked 9 of 12 items. Each item of the 12-point checklist in `docs/superpowers/plans/2026-10-05-m7-importers.md` ("Verification & Acceptance Checklist") is ticked only where a named test proves it. Tests live in `packages/core/test/import/` unless a path is given; titles are quoted as written so a script can grep them (the PR runs that check).

### 11.1 Checklist

| # | Item | Proven by (file → test title) | State |
|---|---|---|---|
| 1 | Dry-run default: zero writes, full preview | `openclaw-import.test.ts` → "dry-run is default: returns complete plan and writes zero files to source or target"; `hermes-batch3.test.ts` → "dry run writes zero bytes and does not initialize target engine (P4, B4)"; `hermes-batch3-takeover.test.ts` → "B4/P4: dry run writes nothing — fresh home, populated home, and with --adopt-store" | [x] |
| 2 | Single-writer safety: `target-running` | `openclaw-import.test.ts` → "single-writer safety (C1): refuses with target-running when core is running or lock is held"; `pipeline-batch4.test.ts` → "rollback safety: refuses when core.lock is held and fails closed on unconditionally tampered snapshot (B5)". The Hermes importer shares `single-writer.ts` but has no test of its own for the refusal | [x] |
| 3 | Byte-identical source | `openclaw-import.test.ts` → "apply copies files, registers agents in config.agents, and scaffolds workspace (copy-never-move)" (tree digest of the fixture before and after apply) | [x] |
| 4 | Store take-over without re-embedding, after format check (OpenClaw alpha, 384-d) | `openclaw-store-takeover.test.ts` → "P1.1: a store with the harness identity is taken over without re-embedding, recall finds the old memories, the source is byte-identical" (#543); Hermes store: `hermes-batch3-takeover.test.ts` → "B1/P10: fresh home + default --conflict skip adopts the store byte-identically (not preview-ok)" | [x] |
| 5 | Cards only through `memory.import` | `hermes-batch3.test.ts` → "batches cards exceeding 500 into multiple calls with correct counters" (all cards reach the engine call in batches 500/5/2); `hermes-acceptance3.test.ts` → "OpenClaw fixture: cards imported via memory.import with provenance, duplicate and conflict logic"; `m7-gaps-closed.test.ts`. Both Hermes and OpenClaw memory card paths go exclusively through `memory.import` with provenance `imported` | [x] |
| 6 | Mismatched store (beta, 768-d) routed to guided re-embedding | OpenClaw: `openclaw-store-takeover.test.ts` → "P1.2: 768-d and same-dimension foreign-model stores go to the re-embedding migration and never reach state/lancedb". Hermes: `m7-gaps-closed.test.ts` → "dry run with identity mismatch offers reembed and import strategies without throwing", "apply with mismatch and --adopt-strategy reembed adopts the store as-is and parks the cards as pending-reembed", and "apply with mismatch and --adopt-strategy import skips store and imports cards". Mismatch offers both routes in dry-run and executes `--adopt-strategy reembed` or `import` | [x] |
| 7 | Hermes: cards with provenance `imported`; approved pairings imported; pending excluded | Pairings: `hermes-batch3.test.ts` → "imports Hermes profiles, cards, persona, pairings, and reports deferred crons" and "excludes pending pairing codes from allowlists and ledgers". Provenance: `provenance-imported.test.ts` → "every imported Hermes card (MEMORY.md and USER.md) carries provenance, source, import run and time" (real engine; `provenance: "imported"`, `sourceRef` = `hermes:<profile>:memories/<file>#<n>;run=<runId>`, time inside the run) and "a second run keeps the origin of the first (matched-existing, no new run id on the cards)". The limits are KNOWN GAPs, see §11.3 | [x] |
| 8 | Secrets pre-M2: refusal, key names only | `openclaw-import.test.ts` → "secrets safety: --migrate-secrets fails closed before M2 and reports secret keys only" | [x] |
| 9 | Deferred cron: reported, zero files written | `openclaw-import.test.ts` → "apply copies files, registers agents in config.agents, and scaffolds workspace (copy-never-move)" (no `<home>/cron`, no `state/system-jobs/cron`) and "dry-run is default: returns complete plan and writes zero files to source or target" (`cron.status` deferred, managed job excluded); `hermes-batch3.test.ts` → "imports Hermes profiles, cards, persona, pairings, and reports deferred crons" | [x] |
| 10 | Idempotency: second run all `matched-existing`, zero writes | `openclaw-import.test.ts` → "idempotency: a second apply run produces matched-existing for all entities and zero new writes outside imports/ (I4)"; `hermes-batch3.test.ts` → "second apply run converges: all matched-existing, zero duplicates (idempotency)"; `pipeline-batch4.test.ts` → "crash then --resume converges to complete import state and rolls back cleanly (B3)" | [x] |
| 11 | Rollback restores the pre-import target | `pipeline-batch4.test.ts` → "pre-apply snapshot and rollback: restores exact pre-import state (B5 assert against digestBefore)" (OpenClaw: files, config, agents); `hermes-batch3.test.ts` → "rollback after Hermes apply restores files and reports cards as not-reverted". Exception: Hermes memory cards stay in the engine (§5.5) | [x] for files, config and agents; the card exception is explicit and reported |
| 12 | Zero leaks: no `FAKE_TOKEN`/`CONTENT_MARKER` in any report | `openclaw-import.test.ts` → "leak test: neither report JSON nor human rendering contains FAKE_TOKEN or CONTENT_MARKER"; `pipeline-batch4.test.ts` → "report schema conforming to docs/import.md §5.7 with leak assertions including ledger (B5)"; `hermes-batch3.test.ts` → "leak test: zero secrets, card texts, delivery targets, or channel IDs in reports, ledgers, or render (P1, P2, P10)"; `openclaw-import-leak.test.ts` → "report.json, ledger.jsonl, returned report and rendered output contain no plain ids"; `leak-sweep.test.ts` → "Hermes: apply with a proved user, skills, a second run and a rollback" and "OpenClaw: dry run, apply with store take-over, second run and rollback" (the whole `imports/` tree except the verbatim snapshot copies of the user's own files, every log, every returned report and rendering, and what the run printed; the fake secret is absent from the entire home) and "the sweep itself catches a planted token in a report, a ledger, a log and a rendering" | [x] |

Result: **12 of 12 ticked on this branch**. Items 2 and 11 carry the stated qualification; the gaps behind them are listed in §11.3 and none is hidden by a tick.

### 11.2 Also covered (not checklist items)

Path-traversal and symlink refusal in rollback (`pipeline-batch4.test.ts`, B1 titles), conflict strategies skip/rename/replace (`openclaw-import.test.ts` "conflict safety (C2)…", `pipeline-batch4.test.ts` "conflict strategy 'rename' is strictly idempotent…" and "…'replace': backs up…"), hostile agent ids (`openclaw-import.test.ts` "untrusted agentId safety (C3)…"), oversized, FIFO and symlinked Hermes inputs (`hermes-batch3-takeover.test.ts` P6 titles), the CLI envelope (`cli.test.ts`, `openclaw-import.test.ts` "runs openclaw import end-to-end through CLI envelope", `pipeline-batch4.test.ts` "CLI integration: supports --conflict alias and full import rollback via runImport").

Milestone acceptance 3 (Hermes soul, skills, cron, cards; OpenClaw memory card path) is covered by `hermes-acceptance3.test.ts` and `m7-gaps-closed.test.ts`. The identity back-fill (ADR-007 Q4) is covered against the real engine by `test/identity/engine-rebind.test.ts` and CLI integration by `m7-gaps-closed.test.ts`.

### 11.3 Open and deliberately deferred

| Item | State | Reason |
|---|---|---|
| Rollback of imported cards | historical offline gap; supervised cold rollback restores stores | The offline ledger-only rollback cannot remove cards without Engine undo/tombstones and keeps its existing `memoryCardsNotReverted` report/tests. M v2 supervised rollback restores the complete cold target store while Core is stopped (§13.4), without an Engine change or a second writer. |
| Provenance after an edit | KNOWN GAP (engine) | `memory.correct` supersedes a card with a new id; the origin marker is keyed by id, so the corrected card has no `provenance`. The archived original keeps it. `provenance-imported.test.ts` → "KNOWN GAP: editing a card (memory.correct) writes a new card id, so the new version loses provenance; the origin stays on the archived original" pins today's behaviour and fails the day the engine carries the marker over. Needs an engine change (not allowed in this package) |
| OpenClaw memory cards | CLOSED | Built in `openclaw-memories.ts`. Imported through `memory.import` with provenance `imported`, `sourceRef: "openclaw:<agentId>:<file>#<n>;run=<runId>"`, duplicate skip and conflict handling. Proven by `hermes-acceptance3.test.ts` and `m7-gaps-closed.test.ts`. Agents with their own store: duplicates linked (`linked`), cards of a store in the re-embedding migration parked (`pending-reembed`) and imported once the store is taken over, proven by `openclaw-cards-own-store.test.ts` and `openclaw-store-takeover.test.ts`. |
| Engine-side link of a duplicate card | CLOSED (engine contract 1.16.0) | A card that duplicates a memory already in the agent's store is linked in the engine through `memory.link` when the engine reports `capabilities.memoryLink` (the memory gains the card's `sourceRef` as an additional source, `links[]`; report `linkId`, ledger `details.linkId`/`engineLink`), and a rollback of the run unlinks it through `memory.unimport` (§10.4). Without the capability the link stays in the ledger and report. Proven by `openclaw-cards-own-store.test.ts` → "engine-side link (contract 1.16.0): the existing memory carries the card's source; rolling the run back unlinks it", `hermes-cards-own-store.test.ts` → "engine-side link (contract 1.16.0): …" and `card-links-engine.test.ts` (capability absent, refused link, reused link, second copy). |
| Cron import | KNOWN GAP, deliberately not built | Jobs are read, fingerprinted and reported as `deferred` (Hermes and OpenClaw), nothing is written (`hermes-acceptance3.test.ts`, checklist 9). See Design Note below. |
| Hermes `--adopt-store` mismatch | CLOSED | In dry-run mode, offers both `reembed` and `import` strategies with actionable hints. On apply, `--adopt-strategy reembed` takes over the store for `memory reembed` and parks the cards as `pending-reembed`; `--adopt-strategy import` skips store adoption and imports cards. Proven by `m7-gaps-closed.test.ts`. |
| Hermes memory cards with `--adopt-store` | CLOSED | Same rule as the OpenClaw cards (owner decision 2026-10-19): store taken over in the harness space → duplicates linked (`linked`); `--adopt-strategy reembed` → `pending-reembed`, imported by the first run with the same `--adopt-store` after the migration; another harness store left untouched → `deferred`. Proven by `hermes-cards-own-store.test.ts` and `m7-gaps-closed.test.ts`. |
| Hermes parked cards without `--adopt-store` | CLOSED | A run without `--adopt-store` in a home with live `pending-reembed` Hermes cards runs the engine identity check on `state/lancedb`: parked while the store is in a foreign vector space (the engine is not asked), imported with duplicate linking after the migration. Homes without parked cards are unchanged. Proven by `hermes-cards-own-store.test.ts` → "a run without --adopt-store after a reembed take-over applies the same identity check" and the counter-test "a plain run in a home without parked cards is unchanged". |
| Hermes `USER.md` for several profiles | CLOSED | `--map profile=<p>:agent=<a>` maps profiles to agents. Multiple profiles mapping to the same agent require `--merge-profiles` (collision protection). When mapped target matches `userPrincipal.agentId`, user preferences bind to that agent. Proven by `m7-gaps-closed.test.ts`. |
| Plan Task 2.5: identity back-fill (ADR-007 Q4) | CLI BUILT | Built CLI `plur1bus import backfill --agent <id> [--apply]` (schema `import.backfill/1`). Default mode is preview dry-run showing affected cards; `--apply` executes atomic rebind via engine port. Web/wizard surfaces deferred pending owner direction. |
| Secret import (`--migrate-secrets`) | M v2 supervised path implemented | Owner-only, exact owner/plan/preflight private leases; existing store values stay intact (§5.6). Standalone callers without the port fail closed. |
| Sessions, desktop wizard | sessions excluded; M v2 wizard implemented | sessions remain sensitive and are not imported by default (§3); F37 and `/import` share the human flow, with browser acceptance pending |
| Host-to-container transport (`host.importSnapshot`, D91/D2) | native snapshot producer/consumer implemented | opaque host-picked source, private bounded snapshot and owner-bound upload; actual native proof and platform limits are tracked with the desktop/UI docs |

#### Design Note: Cron Import (Owner Question from #547 Point 3)

Imported cron jobs are currently reported as `deferred` (status `deferred`, counts and schedules recorded in report and ledger, zero files written).

**Options for Ingestion:**
1. **Option A: Auto-activation into scheduler.**
   - Ingest directly as active jobs in `UserJobs`.
   - *Risk:* Untrusted imported prompt text would execute autonomously without human review, possibly under operator authority or with outdated context.
2. **Option B (Recommended): Disabled UserJobs owned by the importing operator.**
   - Ingest jobs into `UserJobs` with `enabled: false` and `runAs` set to the importing operator principal.
   - The CLI/Web report displays the job definitions, schedule, target channel, and a preview of the next 3 scheduled run times.
   - The operator must explicitly inspect and toggle jobs to `enabled` via CLI (`plur1bus jobs enable <id>`) or the web UI.
   - Delivery channels are validated against active harness pairing allowlists before activation.
3. **Option C: Archive-only export.**
   - Write definitions to `<home>/imports/<runId>/cron/` as static JSON files.
   - *Drawback:* Poor UX; requires manual recreation by the user.

**Recommendation:** Proceed with Option B as a dedicated M7.1/M8 feature once the Web UI jobs management interface is live.


## 12. Cross-platform source snapshots (D90/D91)

### 12.1 Inventory against main (J1)

Checked against `origin/main` at `ba22bdd8` on 2026-10-07, before implementation. Only identified gaps are changed. Source/test paths below are relative to `packages/core/src/import/` and `packages/core/test/import/`, unless qualified.

| Spec requirement | Present on main? | File/test evidence; gap addressed here |
|---|---|---|
| HM3 / D90: per-OS roots and Windows/POSIX/UNC mapping | Yes, PR #40 | `paths.ts`, `sources/`; `roots.test.ts`, `paths.test.ts`, `layouts.test.ts`. Preserved |
| HM3: case collisions, reserved names, text hashes, long/non-ASCII paths, rename retry | Yes, PR #40 | `skills-scan.ts`, `fs-retry.ts`; `skills-hazards.test.ts`, `layouts.test.ts`, `fs-retry.test.ts`. Preserved |
| D90: injectable WSL listing, UTF-16LE decoding, both UNC aliases | Yes, PRs #85/#90; partial for multi-home discovery and spaced distro names | `wsl.ts`, `paths.ts`; `wsl.test.ts`, `paths.test.ts`. Added NUL-separated multi-home records and complete-name metadata matching |
| C12: no boot of stopped distros without consent | Yes | `probeWslDistro`; `wsl.test.ts` covers both consent cases. Preserved |
| D90/D91: native/mounted and WSL tar producer, manifest, path mapping | Yes, PRs #85/#90; partial for integrity and limits | `snapshot.ts`, `paths.ts`; `snapshot.test.ts`. Added verified manifests, snapshot-only path boundaries, destination ownership/overlap guards, native aggregate limits and cycle checks |
| C7: running-source refusal and live-copy opt-in; SQLite/LanceDB consistency | Yes for stop rule and checked-copy retry; missing standalone SQLite backup | `snapshot.ts`, `readonly.ts`; `snapshot.test.ts`, `readonly.test.ts`. Added backup API on verified private copies, including WSL staging; no source checkpoint/live connection |
| C8: WSL infrastructure job and three OS unit jobs | Yes | Existing `.github/workflows/ci.yml`: `unit` on Linux/macOS/Windows, `wsl` on Windows. No workflow edits; injected WSL unit tests run everywhere |
| HM3: BOM/CRLF and robust formats | BOM/CRLF yes; UTF-16 and typed malformed optional-file errors missing | `json5.ts`, `yaml-lite.ts`; `parsers.test.ts`. Added strict BOM-aware decoding, JSON reason codes and per-profile YAML/encoding skips |
| M7: stable IDs, dry-run, repeat apply | Yes, PRs #92/#93/#100/#115; snapshot round-trip proof missing | `ledger.ts`, `importers/`; `openclaw-import.test.ts`, `hermes-batch3.test.ts`, `pipeline-batch4.test.ts`. Added snapshot plan/apply/repeat tests for both importers |
| M7: secret-free reports and credential deny-list | Yes for imports/reports, PRs #98/#104/#117; snapshot omission incomplete | `readonly.ts`, `sources/`, `render.ts`; leak tests. Added snapshot-specific `auth-profiles.json` exclusion and credential omission from completed snapshots |
| HM3 fixtures for both sources and OS layouts | Yes, PRs #40/#91; UTF-16, invalid-byte names and standalone-WAL cases missing | `test/import/{layouts,fixtures}.ts`; extended generated synthetic cases in `cross-platform-gaps.test.ts`. No real source data |
| D91 / D2: host-to-container transport | No; host bridge follow-up | Requires CLI/RPC/host bridge work outside the allowed paths; not implemented here |

### 12.2 Sources by OS and WSL discovery

- Linux/macOS: OpenClaw state/home/profile overrides, `.openclaw` and legacy `.clawdbot`; Hermes `HERMES_HOME` or `~/.hermes`.
- Native Windows: OpenClaw home precedence includes `HOME` and `USERPROFILE`; Hermes uses `%LOCALAPPDATA%\hermes`, falling back to `%USERPROFILE%\AppData\Local\hermes`.
- WSL from Windows: `wsl.exe -l -q` lists names; `-l --running -q` supplies running state. UTF-16LE with/without BOM and UTF-8 are supported. Verbose metadata preserves names containing spaces. Listing never boots a distro. A running distro, or a stopped one with `--probe-wsl`, is probed through the injected runner/login shell. NUL-separated records cover the default home and other directories under `/home`; overrides apply to the default user's source. Access uses `\\wsl.localhost\<distro>\…`; the mapper also accepts `\\wsl$\…`.
- Mounted/foreign trees: select the mounted directory with existing `--source`; live reads can use `--map`. Snapshot mappings cannot escape their snapshot directory.

All new WSL logic has injected unit coverage on every OS; those tests require no real WSL installation.

### 12.3 Snapshot API and format

The existing library function `createSnapshot` in `snapshot.ts` produces native/mounted trees or streamed WSL tar into `<home>/import/<run>/snapshot/`, returning `{ stagingDir, metadata }`. This **source** snapshot differs from the target rollback snapshot in `<home>/imports/<run>/snapshot/`. Consumption requires the trusted `<home>/import/<run>/snapshot/` layout (a custom producer destination outside it is not an import trust anchor). Pass the returned directory to the importer's existing `source` option or CLI `--source <snapshot-directory>`. No new CLI command or RPC method is introduced. Production is explicit; dry-run against an existing snapshot stays read-only.

The destination must be new and must not overlap the source. Defaults are 512 MiB and 10,000 files. Existing destinations are never reused/deleted on failure. In-root native directory aliases are cycle-checked; escapes are skipped. Invalid UTF-8 native filenames are skipped with `invalid-filename-encoding` and a `hex:<raw bytes>` component. Invalid UTF-8 tar headers fail closed instead of replacing filename bytes. The native fixture capability-skips on filesystems that reject such names; the tar regression runs everywhere.

SQLite retains the no-source-writes rule: DB/WAL are copied to private staging, source stamps and `quick_check` verified, instability retried. The SQLite backup API then produces a standalone database from that verified **private** connection; staged journal mode becomes DELETE and WAL/SHM are removed. WSL staging uses the same consolidation after tar extraction/verification. No source checkpoint or live native source SQLite connection is used, avoiding SHM read-mark writes. Running sources still need explicit `allowLiveCopy`; this does not promise an atomic point-in-time snapshot of every file in a multi-file live source. LanceDB retains its manifest/retry rules.

`snapshot.json` version 1 contains origin, source-side root/home/flavour, UTC `timestamp`, `files[] { path, size, sha256, mtimeMs }`, SQLite/LanceDB statuses and optional `skippedLinks`, `skippedFiles`, `omittedCredentials`, `liveCopy`, `tarWarnings`. File paths are relative POSIX paths. Traversal, absolute/drive paths, ambiguous backslashes, duplicates, symlink escapes, unlisted files, size/hash differences are rejected before detect or full import reads the snapshot. The manifest detects corruption; it is not a signature against an attacker who can replace both data and manifest. Keep completed snapshots immutable during import.

Credential deny-list files (`.env*`, `auth.json`, `auth-profiles.json`, `credentials.json`, private key files and existing exclusions) and files in `credentials/` are omitted from completed snapshots. This covers Codex-style `auth.json` within a selected source without scanning ambient user directories. `omittedCredentials` lists paths as found, not imported; `.env` metadata carries key names only. Current reader/upload producers also seal inline config credentials before writing the snapshot (§13.2). The original source files remain untouched; no value enters reports or parser diagnostics.

### 12.4 Errors and follow-ups

Malformed optional Hermes JSON adds `{ sourceRef, reason: "json-unparseable" }` without blocking healthy files. Broken Hermes profiles add typed errors/warnings and are skipped. Malformed YAML uses `yaml-unparseable`; unsupported YAML features retain existing warnings. Text accepts UTF-8, UTF-8 BOM, UTF-16LE BOM and UTF-16BE BOM; invalid sequences use `invalid-text-encoding`, without quoting input. Unusable root version metadata still refuses the source: its schema cannot safely be guessed. Snapshot integrity failures are fatal before import writes. Reports/logs never carry parser input or credential values.

Follow-ups outside this change:

- M v2 provides native `host.importSnapshot` production/transport and CLI SSH sources. Native Windows/WSL infrastructure and browser acceptance remain distinct from portable fixture evidence (§13).
- Native Windows/WSL infrastructure acceptance stays separate from mocked unit coverage. A WSL infrastructure failure does not establish a Windows unit failure.
- Existing store takeover, guided re-embedding and identity back-fill semantics remain unchanged; M v2 adds the supervised private secret/rollback path in §13 rather than changing Engine behavior.
- Parser limits recorded as `KNOWN GAP` todo tests (`packages/core/test/import/`) and not yet enforced: the JSON5 reader accepts a leading-zero number (`010` reads as 10), does not treat the Unicode space separators (U+1680, U+2000 to U+200A, U+202F, U+205F, U+3000) as whitespace, does not end a `//` comment at U+2028 or U+2029, and reads U+FEFF, U+2028 and U+2029 as identifier characters. The YAML-lite reader keeps one newline for the `|+` block scalar, swallows the siblings that follow a bare `-` item, turns `- - x` into the string `- x` without an `unsupported` note, raises a `RangeError` on a mapping nested several thousand levels deep, and takes quadratic time on a line with a very long run of spaces (about 1 s at 30,000).

## 13. Supervised import and remote sources (M v2)

### 13.1 Human workflow and authority

The setup Import step (F37) and `/import` share one flow: choose a source, detect,
review path mappings and re-embedding/licence requirements, select agents and
conflict decisions, create an immutable plan, run preflight, explicitly confirm
downtime, then follow progress/result and any rollback or host follow-ups. Detection
shows each agent's persona/files, skills, classified plugins, MCP candidates and
stores. Foreign plugins are display-only and classified into three states on main
(`bridge-possible`, `nonportable`, `unknown`), planned to expand to five states
(`native-equivalent`, `mcp-equivalent`, `port-candidate`, `nonportable`, or `unknown`)
under Spec J / P-J4a, with declared parts and reasons. Nothing loads or executes them;
compatibility is provided through the native porting pipeline (Spec J / D121-J1) rather
than an execution bridge. MCP candidates use the verified extension path, remain disabled after import and never
carry source header/env credentials. The original CLI `--json` report shapes and
business mappings remain unchanged, except for an additive, versioned `plugins` field in apply
`report.json` planned under P-J4a for discovered plugin classifications; the GUI/RPC discovery projection is additive.

Only human Owner/Admin can read or start imports. Source-secret migration is
Owner-only. Free paths are allowed for Owner/Admin over verified loopback/Desktop;
over a remote session only Owner may enter them, while Admin selects discovered
sources. A browser-supplied header or path spelling cannot assert locality. Sources,
uploads, plans, preflights and runs stay bound to the authenticated owner. Agents
and WebMCP receive no import or SSH management methods.

### 13.2 Source reads, SFTP and sealing

Detection, snapshots and the offline importer helper graph use the reusable async
`@plur1bus/remote-fs` port: `stat`, `lstat`, `readdir`, bounded `readFile`, `realpath`
and `readlink`. It exposes no write, exec, raw client or descriptor. Local and SFTP
backends enforce finite cumulative time/file/bytes/depth/entry budgets, including
repeated reads. A selected descendant is canonicalized through the original
configured authority; it cannot redefine the root through an escaping symlink.
Unsafe names, special files and linked escapes are refused. SQLite and Lance
parsers operate on verified private local copies, never on writable source handles.

Discovery visits known homes and source/store locations that the account can read,
not every directory on the disk. Windows WSL listing is metadata-only and never
starts a stopped distribution; opening it requires the explicit probe consent.
Readable running distributions use the confined UNC source port. SFTP Windows
paths use server canonical POSIX spelling (for Win32-OpenSSH, `/C:/...`), separately
from the source configuration's Windows path flavour. Portable controlled-server
tests exercise these mappings; they do not establish native Windows/WSL host
acceptance.

An Owner creates the Harness Ed25519 identity in the existing Secret Store, shows
its public key/authorized-key instructions, and configures host, port, account and
allowed roots. Setup/rotation/deletion and host-key trust are Owner-only; Owner and
Admin can use a configured connection. The first handshake only probes the actual
server's SHA256 host-key fingerprint/algorithm. The Owner compares and confirms it.
Every later connection matches that pin **before acquiring the private-key lease,
authentication or source reads**. A changed key stops the operation. Rotation,
deletion, connection changes and role loss invalidate active access. Central
egress must admit the host/port before DNS; see [egress policy](egress.md).

Node passes one vetted numeric IP to the process-isolated Rust helper; the helper
does not resolve again. The helper uses the exact reviewed `russh=0.64.1` minimal
ring / `russh-sftp=3.0.1` tree, with a narrowly scoped dependency exception recorded
in [the decision](ops/m-russh-dependency-decision.md). The private key crosses only
a bounded private stdin frame after host verification. It is never a file, argv,
environment value, log, event, report or RPC result. Without a server, use the
Desktop snapshot or the CLI; [English](user/en/import.md) and
[German](user/de/import.md) user help contain OS-specific setup instructions.

Source snapshots are sealed, bounded private files (0700 directories/0600 files,
equivalent private Windows ACLs). Credential files and sensitive defaults/config
values are omitted; only allowlisted source values may survive in a separate
owner/plan-bound private memory lease. Original source modes are metadata for
script disclosure, not looser staging permissions. Upload admission validates
the original manifest/hash inventory while streaming and seals before writing,
then emits a new whitelisted manifest. Upload claims are owner-bound, one-use and
time-limited; failed/aborted admission removes its owned stage and claim. Neither
the source nor the uploaded raw config is used as a mutable target.

Sealed source records support immutable plan/reopen/resume. After successful
private activation and runtime checks, cleanup removes the plan's sealed source
snapshots, including mapped sources, when no other unexpired unfinished plan
references them. Invalid or oversized plan metadata, linked paths and mismatched
snapshot hashes prevent deletion. Failed/resumable runs keep their sources; durable
plans, reports and the cold target baseline remain available for rollback.

### 13.3 Live preflight before downtime

`admin.import.preflight` runs with Core and its injected Engine alive. It binds the
exact plan/source hash, owner, config revision and target fingerprint. It checks
source parsing/readability, resolved conflicts, config dry-run schema validation,
target store support/probes, free space for import plus cold backup and reserve,
permissions/locks, model readiness/licence when re-embedding, and Secret Store
availability when selected. It returns a failure list or a short-lived one-use
ticket with a downtime estimate. A failed preflight keeps Core running. Apply,
resume and manual rollback require fresh authorization and explicit confirmation;
a second maintenance attempt receives `E_CONFLICT reason=busy`.

The M methods are additive RPC 1.8.0 contracts. Full maintenance refuses an
experimental unmanaged Rust Engine owner at preflight: stopping Core alone cannot
prove that external writer has closed. It does not fall back to a different
Engine or edit Engine code. The managed default Node Engine path is supported.

### 13.4 Maintenance, failure and recovery

The Supervisor claims the exact preflight, gates competing mutations, acquires any
source-secret frame while Core is alive, closes the live Engine owner, stops Core
and starts the fixed built `import.js --supervised` worker. Private bounded controls
provide Supervisor config writes and extension transactions; the worker never
starts a second config writer. Public progress carries run-bound phase/count
metadata only. The ordinary importer runs against the authenticated sealed source.

Before target mutation the worker durably records intent and makes a complete
cold baseline of the declared mutation roots and config. A failure or abort restores
that baseline and this run's missing-only secret writes before Core restarts. This
supervised rollback also restores store bytes, avoiding the historical offline
card-undo limitation in §11.3. The journal/manifest remain authoritative after a
crash; an unproven dirty state keeps the gate closed instead of opening Core onto
partially imported stores. Resume retains the original baseline and increments
the authenticated attempt. Manual rollback refuses a later changed target; a
refusal before any new attempt mutation preserves those user changes.

For store takeover with re-embedding, the plan binds the selected source store,
its vector identity and the final model. Preflight checks both pinned model
artifacts/licences and probes a private source-store copy before downtime. The
worker stages the store under the verified source model. Core then starts with
public writes and background work held while the existing migration driver
re-embeds, validates and switches to the selected target model. Any required
restart finishes before activation opens admission. Failure restores the original
cold baseline; selecting the existing source model avoids a redundant migration.

Native independently verifies the exact journal run/attempt/phase, cold manifest
digest and report raw SHA256/size before accepting completion/restoration. Reports
remain at `<home>/imports/<runId>/report.json`; the Supervisor hashes bodies without
parsing source or Engine data. Abort and total deadlines terminate the owned worker
process tree; daemon stop keeps its existing budget. Recovery/undo ignores a GUI
abort so restoration can finish, while its absolute/daemon deadlines still apply.

Live source/detect and actual SFTP/worker tests cover both source families, private
sealing, limits, source hashes, host-key-before-lease, cold rollback and bounded
metadata. HTTP/native lifecycle and browser/axe evidence are separate: see
[the UI validation status](web-ui.md#m-v2-extensionimport-validation-status).
The UV runtime producer remains outside the completed paths; no foreign-plugin
execution bridge is built (D121-J1), and foreign plugin compatibility is achieved
through native ports rather than bridge execution. Source detection does not promise
either can run.

## Canonical curated agent knowledge (A2, 2026-10-20)

The Engine, importers and Harness runtime use `<agent workspace>/memory/KNOWLEDGE.md`. Agent `MEMORY.md` and
PLUR1BUS `KNOWLEDGE.md` imports are combined into one target before applying the existing skip/rename/replace conflict
strategy. Hermes mirrors only successfully imported or matched agent cards into that same target. `USER.md` remains a
separate, bound person profile; unresolved person cards are never copied into agent knowledge.

At runtime agent-registry scaffolding (before Engine use), legacy `knowledgepool.md` and `memories.md` are copied once into the canonical file as quoted
legacy evidence. Existing canonical bytes are retained, including UTF-8 BOM and line endings. Legacy sources remain
untouched as evidence. The private `.knowledge-migration-v1/report.json` records source hashes and before/after hashes;
`before.md` and `after.md` allow recovery from an interrupted migration. The canonical file becomes authoritative;
later edits to a retained legacy file are not imported automatically.

For explicit offline repair or rollback from a source checkout:

```sh
node --experimental-strip-types --conditions=source scripts/migrate-curated-knowledge.mjs --home /path/to/home --agent AGENT
node --experimental-strip-types --conditions=source scripts/migrate-curated-knowledge.mjs --home /path/to/home --agent AGENT --rollback
```

The command holds the same OS core lock as import and refuses a running Core. Rollback refuses `knowledge-changed` if
any later Engine or human write changed the canonical file; it never overwrites that work. A completed explicit
rollback stays rolled back on later startup. Symlinked legacy inputs, target directories and migration state are
refused. Generic import rollback continues to use the existing pre-import snapshot and hash checks.

`knowledge.update` is a model-free Harness system job, running at startup and every 15 minutes through the system-job
ledger. It calls the Engine's `knowledge-update` job separately for each registered agent. Manual RPC invocation uses `jobs.run` with
`{"job":"knowledge.update","args":{"agentId":"AGENT"}}`; omit args to sweep all agents. Engine contract
1.17.0 is required; older pins report `skipped/engine-contract-unavailable`. The Engine alone consumes pending work and
writes promotion receipts. `engine.schicht15.maxPromotionsPerRun` sets the cap (0 = unlimited, core restart, advanced).
This model-free Engine job is the deliberate alternative to LLM synthesis: it integrates already classified pending
memories deterministically and performs no LLM completion or new semantic summarization. This path avoids introducing
a second knowledge writer or bypassing the D109 tool dispatcher with an agent tool.


## 14. Prompt import from other assistants

### 14.1 Format and export prompt

Many conversational chat assistants (ChatGPT, Claude, Gemini, Grok, Copilot, Le Chat) store user memory without providing a standardized database export. PLUR1BUS provides a canonical export prompt in `packages/core/src/import/prompt/export-prompt.md`.

The export format is defined as:

```markdown
PLUR1BUS-MEMORY-EXPORT v1
## Instructions
[YYYY-MM-DD] [memory] - Rule or instruction.
## Identity
[YYYY-MM-DD] [memory] - Personal facts.
## Career
[YYYY-MM-DD] [chat] - Roles and skills.
## Projects
[YYYY-MM-DD] [memory] - Meaningful project details.
## Preferences
[YYYY-MM-DD] [memory] - Broad preferences.
## Other
[unknown] [memory] - Uncategorized stored memory.
STATUS: COMPLETE
```

### 14.2 Parser rules

`parseMemoryExport` in `packages/core/src/import/prompt/parse.ts` implements a tolerant, linear parser:
* Accepts `PLUR1BUS-MEMORY-EXPORT v1` header or plain outputs (e.g. Claude's native export prompt).
* Strips code fences and leading numbering/bullets.
* Matches English and German category headers (e.g. `Anweisungen`, `Identität`, `Beruf`, `Vorlieben`, `Projekte`).
* Parses dates (`YYYY-MM-DD`, `YYYY-MM`, `YYYY`, `[unknown]`).
* Tolerates continuation lines indented by spaces or tabs.
* Runs secret redaction on every entry using `createRedactor()`. If credentials or keys are detected, the text is redacted with canonical markers (e.g. `[REDACTED:pattern]`, `[REDACTED:key]`) and flagged with `secret-redacted`.
* Enforces boundaries: max 512 KiB total input (truncates safely with warning) and max 4,000 characters per entry.

### 14.3 Target scopes and recommendations

* **Instructions and directive heuristics**: Untrusted imported text can contain prompt injection attacks styled as instructions or behavioural rules. Entries categorized as Instructions are never imported directly and are safely skipped. Directive patterns matching assistant instruction heuristics default to skip in recommendations, but can be curated by the operator.
* **User scope (`scope: user`)**: Requires an authenticated person with `trust: "proved"`. The CLI is opt-in: only `Preferences`, only with `--all-preferences-to-user` (§14.6).
* **Agent-private scope (`scope: agent-private`)**: Stores cards for specific chosen agents. A warning is surfaced for Identity and Career entries because an agent uses agent-private memories across all its conversations.
* **Target scopes in v1**: Supported targets are user (`scope: user`), agent (`scope: agent-private`), and `skip`. Workspace target is omitted in v1 as workspaces are bound 1:1 to agents in PLUR1BUS Core without independent workspace entities.

### 14.4 Execution, duplicate linking, and rollback

* **Execution (`executePromptImport`)**: Batches cards into groups of at most 500. Source reference format is `prompt-import;run=<runId>;category=<category>`. Every card is assigned a strictly increasing timestamp and undated cards are marked with `dateUnknown=1`. Server-side idempotency keys computed from `(scope, owner, category, text)` prevent duplicate cards upon re-import.
* **Duplicate linking**: Existing items matching server idempotency keys are linked using `memory.link` rather than re-inserted.
* **Audit trail**: Stores a run-scoped `report.json` and `ledger.jsonl` under `<home>/imports/<runId>/`.
* **Rollback (`rollbackPromptImport`)**: Calls `memory.unimport` with `importRunId`, rolling back inserted cards and links. Unmodified cards are removed, while cards modified after import are preserved. Rollback requires run containment, validates the `^prompt-` run ID format, ensures `source === "prompt"`, requires caller identity matching `importedBy` or owner rights (where the owner override unimports only agent-scoped cards and links, in key chunks of at most 500 per engine call, and preserves other users' user-scope cards, counted separately as `preservedUserScope`, never in `keptModified`; lifted links are counted in `unlinked`, so a rollback that only unlinks is not reported as "0 cards removed"; a ledger line without a scope counts as user scope, a report without `importedBy` counts as foreign, and a missing or unreadable ledger refuses the override with `E_STORAGE` and changes nothing). The run becomes `rolled-back`, or `partial` if unimport reports `failed`/`remaining` or an owner override left user-scope cards in place; a `partial` run can be rolled back again, by the importer for the rest. Old runs created before the ledger carried `details.scope` are handled fail-safe (as user scope) but are a follow-up for a data migration.

### 14.5 Text export in identical format

`memory.exportText` generates a portable text block adhering to the exact same format (`PLUR1BUS-MEMORY-EXPORT v1`):
* Exports the calling person's user-scope cards. The engine keeps a user-scope card in the table of the agent it was written through, so the export reads that scope where it can be: the first agent, the requested agent and the agents of the person's **own** prompt-import runs (from the run reports). Identical text found through several agents is exported once. An agent that cannot be read (its listing cannot be paged, for example more than 100 cards with one timestamp or more than 10,000 cards, or it has no workspace directory) does not fail the export: the rest is exported in full and the last line becomes `STATUS: PARTIAL (not read: <agent>: <reason>)` (re-importing it counts as a partial export). `STATUS: COMPLETE` only means that everything requested was read. Cause and follow-up: the engine pages `memory.list` by timestamp only; an id cursor as second key is RE-07 T1.
* Optionally includes the agent-private cards of the requested agent (needs `agent.read`).
* Import: a `user` target is written through its `agentIds` (default: the first agent); the web wizard and the CLI (`--agent`) send the chosen agent.
* Never includes deleted, forgotten, or pending proposal cards.
* Redacts secrets prior to emitting text.
* Output is idempotent: importing a PLUR1BUS export back into PLUR1BUS produces zero new cards (all match as duplicates).

### 14.6 CLI: `memory import-text` and `memory export-text`

* `plur1bus memory import-text --show-prompt` prints the export prompt (with `--json`: one `memory.importText.prompt/1` document). It combines with no other flag.
* `plur1bus memory import-text [--file <path>|-] [--agent <id>] [--all-preferences-to-user] [--dry-run|--yes]` calls `memory.importText.preview`, takes the core's `recommendations` as the targets and applies them with `memory.importText.apply`. `--agent` only steers which agent receives `Projects` memories; there is no workspace target in v1 (workspaces belong 1:1 to agents), so Projects go to an agent or are skipped. User scope is opt-in: `Preferences` with `--all-preferences-to-user`, never `Identity` or `Career`. Instructions are skipped by the core.
* Applying asks on a terminal (without `--json`); otherwise it fails with `E_INVALID_PARAMS` "re-run with --yes". A declined question is `E_CANCELLED` (exit 2). Input from stdin (`--file -`) is consumed, so it needs `--yes` or `--dry-run`. Input is capped at 512 KiB; the error does not echo it. `--dry-run` excerpts are cut by character and stripped of control and bidi characters. On a timeout of apply or rollback the CLI points to `<home>/imports/prompt-*/report.json`, where the run is recorded.
* A suspicion of an instruction (`suspected-instruction`) stays skipped in the CLI; it can only be overridden in the web wizard. `--agent` also names the agent through which `Preferences` are stored at user scope.
* **Deliberate difference from the web UI (owner decision for v1):** the web wizard lets a signed-in person send Identity, Career and Preferences to user scope per entry after review. The CLI applies without a per-entry review, so it is stricter: user scope only for `Preferences` and only with `--all-preferences-to-user`; Identity and Career are never imported at user scope from the CLI, and a server `skip` (including `suspected-instruction`) is final. The dry-run list shows the reason of every skip.
* `--rollback <runId>` calls `memory.importText.rollback` and is confirmed the same way. The result line shows `removed`, `links lifted`, `remaining`, `failed` and `kept (modified since import)`, plus a separate line for `preservedUserScope` (user-scope cards of another person that an owner's rollback of a foreign run left in place; exit stays 0); with `remaining` or `failed` above zero the command exits 1 (the run stays retryable: run it again). Apply and rollback use a 600 s call timeout; after a timeout the core may still have finished. An owner's rollback that keeps another person's cards ends with exit 0 and leaves the run `partial` on purpose (nothing failed; the importer can finish it). `--dry-run --json` prints `memory.importText.plan/1` (`status`, `warnings`, `entries`, `targets`). With a partial export (`STATUS: MORE`) the question and the result say so. `tests/memory_text_real_core.rs` runs preview, apply, export and rollback against the real core. `--dry-run` conflicts with `--yes`, and `--show-prompt`/`--rollback` conflict with the import flags (clap usage error, exit 2).
* `plur1bus memory export-text [--agent <id>] [--output <path>|-] [--yes]` writes to stdout or, for a file, atomically through a private temporary file in the same directory (mode 0600). Publication preserves a destination created during export unless overwriting was explicitly authorized with `--yes` or a terminal confirmation; authorized replacement uses rename. Without overwrite authorization, filesystems without hard-link support fail safely. Symbolic links, directories and other non-regular files (FIFOs, devices) are refused at the initial destination check; on a file system without hard links the error says to use `--yes`. With `--json` and `--output <file>` stdout carries only `{output, entryCount}` (schema `memory.exportText/1`), never the memory text; with `--json` to stdout the raw RPC result is printed. Exported text printed to a terminal has control characters (escape sequences, C1, bidi controls) replaced by U+FFFD; redirected output is byte-exact.

## SSH setup source references

[1] OpenSSH's [`sshd(8)` authorized-key options](https://github.com/openssh/openssh-portable/blob/master/sshd.8)
    and [`sftp-server(8)` read-only mode](https://github.com/openssh/openssh-portable/blob/master/sftp-server.8).

[2] OpenSSH's [Red Hat package recipe](https://github.com/openssh/openssh-portable/blob/master/contrib/redhat/openssh.spec)
    and the [official archived Arch recipe](https://github.com/archlinux/svntogit-packages/blob/packages/openssh/trunk/PKGBUILD).

[3] Apple's [OpenSSH build settings](https://github.com/apple-oss-distributions/OpenSSH/blob/main/xcconfigs/openssh.xcconfig)
    and [installation paths](https://github.com/apple-oss-distributions/OpenSSH/blob/main/xcconfigs/base.xcconfig).
    Current Remote Login settings navigation could not be independently verified here.

[4] Microsoft's [OpenSSH key management](https://github.com/MicrosoftDocs/windowsserverdocs/blob/main/WindowsServerDocs/administration/OpenSSH/OpenSSH_KeyManagement.md)
    and [server configuration](https://github.com/MicrosoftDocs/windowsserverdocs/blob/main/WindowsServerDocs/administration/OpenSSH/openssh-server-configuration.md).
