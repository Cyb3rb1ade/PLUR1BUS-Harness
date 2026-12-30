# Diagnose

Read-only. Nothing in this playbook writes, starts, stops or signals anything (S12); it is always safe to run, whether or not a supervisor is running in this home.

## 1. Run the check

```sh
plur1bus 1staid check --json
```

The result is `{"schema":"1staid.check/1","ok":<bool>,"checks":[{"id","status","summary","hint"?,"detail"?}, ...]}`, one entry per id below, in this fixed order. `status` is `ok`, `warn`, `fail` or `skip` (skipped because an earlier check, usually a reachable core, is a precondition). `ok` is `true` only when every check is `ok` or `skip`.

| id | What it checks | A `warn`/`fail` means | Next step |
|---|---|---|---|
| `config.valid` | `config.json` parses and validates against the schema (or does not exist yet, which is `ok`: the defaults run) | The file is present but invalid JSON or fails the schema | `1staid repair` step `config.restore`, or restore from a known-good backup yourself first |
| `config.store-path` | The configured `engine.baseDbPathOverride` is outside a detected foreign host's state directory | The store path overlaps that host's state; `E_CONFIG_INVALID reason=foreign-host-store-path` refuses the write | Choose a store path under the Harness home, then set it with `plur1bus config set engine.baseDbPathOverride <path> --dry-run --json` and apply after reviewing the plan. This does not migrate existing memories |
| `host_mode_coexistence` | Whether the other host's PLUR1BUS plugin is configured | `info`: host mode was found; its memory remains separate | No repair is needed for this info check. To combine memories, use `plur1bus import`; alternatively switch the plugin to thin-client mode |
| `run.permissions` | `run/`'s permissions (unix mode, Windows ACL) match what the supervisor expects | Another process or a hand edit loosened them | `1staid repair` step `run.permissions.fix` |
| `run.stale-files` | Every file under `run/` (pid, socket, token) names a live peer | A crashed process left a file behind with no one to answer for it | `1staid repair` step `run.stale-files.remove` (never removes a file with a live peer behind it, even one a check found stale-looking) |
| `supervisor.state` | Whether the supervisor answers `supervisor.auth` | It is not running | `plur1bus daemon start` (the check's own `hint`), or `daemon status` first if you expected it to be up |
| `core.state` | Whether the supervised core is `ready` | Not running, or `degraded`/`crashed` — see `daemon status` for the reason and `CrashReason` in `SKILL.md` | `daemon restart`, or `module restart`-equivalent for the core is `daemon restart` (the core has no separate restart command) |
| `models.warm` | The embedding/reranker models are loaded and ready | They are still loading, or failed to load (network, disk) | Wait and re-check; if it never clears, check `models.cache` and network access |
| `media.ffmpeg` | Optional ffmpeg discovery for audio and video decoding | `warn`: ffmpeg is missing; photos still work, audio and video decoding need it | Review the check's manual package-manager hint and install ffmpeg yourself if needed. The Harness neither runs the package manager nor ships ffmpeg |
| `media.uploads` | Bounded, content-free upload-storage accounting | `warn`: storage is unavailable or its diagnostic index is unreadable or incomplete; saved quota and retention metadata remain active | Check media-storage permissions and availability. Retention retries cleanup before removing its accounting records |
| `memory.shared` | The core's shared-memory support (fast recall path) is usable | It fell back to the RPC-only path | Rarely actionable directly; note it and move on unless recall latency is the actual complaint |
| `core.lock` | The engine's on-disk lock is held by this installation's own core, not a stray process | Held by an unexpected process, or a stale lock with no live holder | `1staid repair` step `unit.terminate-hung` if a hung process holds it (Review Focus 3: never removed while a live endpoint answers) |
| `modules.state` | Every installed module either runs or is cleanly disabled | A module that should run is not, or is stuck starting | `module restart <name>`; `module list --json` for detail |
| `service.registration` | The OS service (systemd/launchd/Task Scheduler unit) for this home is registered as expected | Missing or misconfigured | `1staid repair` step `service.renew`, or the check's own `hint` (`service install`) |
| `agents.activity` | Registered agents have recent activity where expected | An agent has gone quiet | Usually informational; correlate with `jobs.last-runs` |
| `journal.backlog` | The core's write-ahead journal is not piling up unreplayed entries | Replay is stuck or falling behind | `daemon restart`; if it recurs, treat as a `core.state` problem |
| `jobs.last-runs` | Scheduled jobs (dreams, etc.) ran recently and succeeded | A job is failing or has not run | `plur1bus dreams status`/`dreams log` for detail |
| `api.deprecations` | Whether this installation calls a deprecated RPC method | A caller (a module, a script) still uses something on its way out | Not urgent; plan the caller's update before the `removeAfter` date in the detail |
| `windows.pipe-acl` | (Windows only; `skip` elsewhere) the named-pipe ACL matches the harness's contract | It does not | `1staid repair` step `run.permissions.fix` covers the Windows ACL path too |
| `runtime.node` | The installed Node runtime's hash matches what `setup`/`update` expects | Corrupted or hand-modified | `1staid repair` step `runtime.node.reinstall` |
| `runtime.core` | The installed core payload's hash matches what `setup`/`update` expects | Corrupted or hand-modified | `1staid repair` step `runtime.core.reinstall` |
| `models.cache` | The embedding/reranker model files are present in the local cache | Missing (first run downloads them at warm-up) | Usually informational; only actionable if you expect them already cached and network is unavailable |
| `extensions.integrity` | Every file of an installed extension (from a package) still matches the digest recorded at install | A payload file was edited, deleted or replaced (detail lists `<name>: <path>`) | Reinstall the package (`plur1bus skill install <file>` for a skill, `plur1bus plugin install <file>` for a module or channel); report only, `1staid repair` changes nothing here |
| `extensions.consistency` | Extension records, their code directories and the skills index agree | `fail`: a record whose skill/module directory is missing; `warn`: an index entry that names a package but has no record | Reinstall the package, or drop the stray index entry |
| `extensions.revoked` | No installed extension is on the revocation list | An installed extension was revoked (detail gives the reason); it is held back and cannot be enabled | `plur1bus skill uninstall <name>` or `plur1bus plugin uninstall <name>`; look for a fixed version |
| `models.roles` | Model roles in config point to available models in the catalog | A role points at an unavailable model | Switch the role to an available model with `plur1bus config set` or inspect with `plur1bus model list` |
| `remote.exposure` | Reports configured network exposure and failed remote listener startup | `warn`: `remote.publish` is `network`, or the saved listener status is `failed` | Review the allowed subnets and TLS provisioning; use `local` or `tailnet` when network exposure is unnecessary. For failed tailnet startup, check Tailscale installation/login. This check does not change configuration or publish a fallback listener. |
| `approvals.integrity` | The approval store HMAC chain and Ed25519 decision signatures (`approval.verify`) | The chain is broken or a signed decision was tampered with; unsigned legacy entries stay valid | `plur1bus approval verify --json`; skip when the core is not reachable |
| `dreams.last-runs` | Each enabled dreaming phase is on schedule; last run did not fail or abort | A window was missed (`nextRunAt` ≤ now) or the last run failed/aborted | `plur1bus dreams status` / `dreams log` for detail |
| `remote.exposure` | Remote API publishing is not on the network and the requested remote listener started | `remote.publish` is `network` (reachable from the configured subnets), or the requested listener failed and there is no network fallback | Use `remote.publish` local or tailnet when network access is unnecessary; check Tailscale installation, login and remote TLS provisioning |
| `models.decision` | A decision model role (`modelRoles.decision`) is set | `info` (never `warn` or `fail`): no role is set, so message triage runs on the built-in rules and model-based message triage, tool pre-selection and the model class and effort per task are limited | Optional: `plur1bus config set modelRoles.decision <provider/model> --dry-run --json`, then apply after reviewing the plan (or Settings > Models & providers); no repair step exists or is needed |
| `privacy.local-only` | Local-only is off or configured model endpoints are local / explicitly listed home servers | `fail` for cloud models under an active switch; `info` lists agent overrides that pin the shared engine | Review Settings > Privacy, migrate engine models explicitly, then restart Core before enabling local-only on a previously remote engine; web tools keep their own egress rules |
| `api.supervised` | Supervised API is ready on loopback | `fail`: API role is starting/crashed/unresponsive; `info`: supervisor is stopped or predates API supervision | Inspect `logs/api.out.log` and the installed `runtime/api/api.js`; never read `run/api-owner.token` for attach |
| `tools.service` | Core’s `tools.health` probe reports ready | `fail`: native tools is unavailable; `skip`: Core is unavailable | Inspect `logs/tools.out.log`, the tools slot in `daemon status` and the installed `plur1bus-tools` binary; Core turns continue while tools restarts |
| `engine.process` | (`skip` with the default Node engine) the native Rust engine answers `engine.status` and `run/engine.pid` names the process serving its endpoint | `fail`: selected but not answering, or the pid file names another process; `warn`: orphaned or stopping | `plur1bus daemon status` shows the `engine` slot (`kind: "engine"`); `plur1bus daemon start` starts it again; inspect `logs/engine.out.log` |
| `engine.store` | (`skip` with the Node engine, or when `engine.process` failed) the engine's store schema, jobs ledger and journal | `fail`: the store schema differs from the expected one; `warn`: no store yet, ledger unavailable, or a journal backlog | Note the detail; recall keeps running degraded while the engine answers |
| `engine.runtime` | (`skip` with the Node engine, or when `engine.process` failed) the engine's embedding and reranker models | `fail`: the embedder failed; `warn`: models still loading, or the reranker failed | Wait and re-check while models load; check `models.cache` for a failed embedder |
| `jobs.background-work` | Rust background grants for the local person, with the latest turn renewal | Paused after expiry, revocation or missing consent | Check the Recurring Tasks page or list the person’s `memory.jobs.run` grants. |
| `engine.reminders` | (`skip` with the Node engine) every open reminder names its person or the direct chat it was made in | `warn`: the number of reminders that name neither, from the Node engine or an earlier version; nobody is reminded of them | They stay stored: find them with a search in the memory, set those still wanted anew in a direct chat, and forget the old ones |
| `engine.workspace-keys` | the workspace key each agent keeps, its note, and what the engine found about earlier keys | `fail`: the key file is lost, damaged or contradicts the notes, or two agents claim one workspace, so the engine refuses the agents named; `warn`: something of an agent lies under another key, or its key is not written down yet; with the Node engine: agents it files differently | Lost, damaged or contradicted: stop the daemon and run `plur1bus memory workspace-key repair`. Otherwise `plur1bus memory workspace-key show`, then `set` |
| `memory.neo` | (`skip` with the Node engine) the Neo journals and the open captures know their store; no decision about a memory is stuck | `fail`: `root-id.json` is gone or cannot be read, so journals, episodes and embeddings, or new messages, are refused; `warn`: a decision was cut off and waits, or was given up in the last seven days | `fail`: stop the daemon and put `root-id.json` back from the backup. Waiting: it is finished at the next start or with the next message. Given up: decide again under Memory > Curation |
| `memory.persons` | (`skip` with the Node engine) the persons a plugin or the Node engine named by a hash are assigned to persons of this installation, as far as shared cards or reminders wait for them | `warn`: how many are not assigned, with the cards and reminders that wait, or `control/linked-persons.json` in the store cannot be used | `plur1bus memory person show` says who can be proved. Stop the daemon and run `plur1bus memory person set --apply`; name anybody else with `--former` and `--person` only if you know it |

## 2. Cross-check with process status and logs

```sh
plur1bus daemon status --json
plur1bus module list --json
plur1bus module graph --json
plur1bus service status --json
```

`daemon status --json`'s `supervisor` and `children` carry each process's `state` (`starting`, `ready`, `degraded`, `orphaned`, `stopping`, `stopped`, `crashed`) and, for `degraded`/`crashed`, a `reason` — see `SKILL.md`'s degraded-reason and `CrashReason` sections. `module graph --json` shows the dependency order and any unresolved edge or cycle, which explains a module stuck in `modules.state`.

For anything a `--json` field does not explain, read the logs directly: `logs/<role>.log` (the process's own structured log) and `logs/<role>.out.log` (its captured stdout/stderr) under this home's `logs/` directory. Never quote a secret value found in a log back into a report; redact it.

## 3. Check for a pending release (read-only)

```sh
plur1bus update --check --manifest <path> --json
```

Compares the installed manifest with a release manifest (a local path, an `https://` URL, or the
channel's signed feed by default) and prints what would change and which units would restart.
Nothing is downloaded or applied; applying an update is a separate, later step outside this skill's
scope.

## 3b. Hand the evidence to a person

```sh
plur1bus 1staid bundle --json
```

Writes one redacted zip (versions, platform, the `1staid check` result, service status, the config with
secrets removed and the last log lines) with `0600` permissions and prints its path. It never contains the
audit log, payload capture, stores or tokens, and nothing is uploaded: the owner decides who gets the file.

## 4. Decide

- Every check `ok`/`skip` and every process `ready`/`stopped`-as-expected: nothing to do.
- One or more `warn`/`fail`: move to `playbooks/repair.md`, starting with `1staid repair --dry-run --json`.
- A configuration value looks wrong but every check passes: move to `playbooks/configure.md`.
