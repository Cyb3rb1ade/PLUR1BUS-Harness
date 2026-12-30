# RPC reference (rpc 1.28.0)

Generated from `packages/rpc-schema/schema/rpc.schema.json` by `scripts/gen-docs.mjs` — do not edit by hand; run `pnpm docs:gen`.
JSON-RPC 2.0, one JSON value per line (NDJSON, max 4 MiB per line), on `run/core.sock` (POSIX) or the per-home named pipe
(Windows). The first call on a connection is `core.auth`; its result carries `contract` (engine contract version) and `rpc`
(this schema's version). Methods served by the supervisor (**Served by:** supervisor) are called on the supervisor's own
endpoint, whose first call is `supervisor.auth`. Methods served by a module (**Served by:** module) are called on that
module's own endpoint (`run/module-<name>.sock`, or the per-home `-module-<name>` pipe), whose first call is
`module.auth`. Engine methods use the engine endpoint (`run/engine.sock` or the per-home `-engine` pipe),
whose first call is `engine.auth`. The Core serves `host.*` only to an engine-delegated connection; omission from ordinary
capabilities is a convenience, while every handler enforces the principal at dispatch. Engine delegation is revalidated on every call. `host.llm.complete` additionally requires an outer `agentId` belonging to a registered, active agent opened by this Core or carrying its in-flight engine work; the optional schema field preserves compatibility, while production rejects absent or unrelated attribution before provider access. The engine transport also emits
`engine.event` with its `x-engine-notification` schema; the deprecated Core emitter keeps its existing payload and opt-in rule.
Design and rationale: `docs/adr/ADR-012-process-model-and-languages.md`.

JSON-RPC 2.0 over NDJSON. Methods are $defs/methods/<name>; notifications are $defs/notifications/<name>. x-server names the process that serves each one: core, supervisor, module (methods only), or engine (since 1.7.0). host.* is served by core and requires the engine principal at dispatch. D120: tools methods are served by plur1bus-tools and require the Core principal. Phase 4 (P4-10, since 1.25.0): bridge methods are served by the Rust front door to the legacy core behind it only, and are removed at the 0.1 cut.

## Local endpoint trust

The trust boundary is the current OS user. On POSIX that rests on `run/` (a `0700` directory of the user) holding the sockets, tokens and pid files. Before a client reads a token or connects, it checks `run/`: it must be a real directory (not a symlink), owned by the current uid, and not writable by group or others; the socket must be a socket of the current uid. The Rust and Python clients additionally refuse a server whose peer uid (`SO_PEERCRED` on Linux; `getpeereid` in Rust and the equivalent `LOCAL_PEERCRED` in Python on macOS) is not the current uid, after connecting and before the token is sent; where the OS gives no answer the directory and socket checks are all there is. All three clients (Rust, TypeScript, Python) answer a refusal with `E_UNAUTHORIZED`, send nothing and read no token: reason `run-dir-untrusted` or `socket-untrusted` in all three, and `peer-uid-mismatch` in Rust and Python. **Limitation:** Node cannot ask the kernel for the peer uid of a unix socket, so the TypeScript client has the directory and socket checks only. The Python refusal also carries `data.legacy_code = "E_SERVER_IDENTITY"`, the code releases before this one raised for a bad `run/` (with the reasons `run-dir-owner`, `run-dir-writable-by-others`, `run-dir-not-a-directory`), so a host that classified the old code can still recognise it; `E_SERVER_IDENTITY` itself remains the code of the Python pid checks.

Setups that are refused for this reason:

- `sudo plur1bus …` against another user's home: the directory belongs to a different uid.
- A Docker bind mount of the home whose files belong to a different uid than the process in the container (for example a container running as root over a home owned by the host user).
- A home on WSL under `/mnt/c` (DrvFs), where every entry shows as world-writable.
- A group- or world-writable home or `run/` (for example a sloppy umask or a shared `PLUR1BUS_HOME`), and a `run/` that is a symlink.

On Windows, `run/` is protected by a DACL and the client compares the pipe server's process id with `run/core.pid` (or `run/supervisor.pid`) before it sends the token; a missing pid file is a refusal (`server-pid-unknown`), not a skipped check. The Rust and Python clients ask the OS (`GetNamedPipeServerProcessId`; the Python pid refusals stay `E_SERVER_IDENTITY`). **Limitation:** the TypeScript client (`@plur1bus/module-api`) has no native lookup, so it can only compare `hello.pid` with the recorded pid after `core.auth` was sent: a process that squats the pipe name receives the token and can claim any pid. A host that supplies a native lookup (`serverPidOf`) gets the refusal before the token is sent. Closing this for good needs the server to prove it holds the token (an HMAC over a client nonce) before the client sends it; that is not implemented.

## Error codes

A closed enum; the core puts the code into every error response as `error.data.error`, with optional `reason`, `detail` and `ids` (a map of non-secret ids a caller needs to recover, e.g. after a half-finished shared-copy refresh).

- `E_UNAUTHORIZED`
- `E_RPC_VERSION`
- `E_NOT_AVAILABLE`
- `E_CORE_UNAVAILABLE`
- `E_INVALID_PARAMS`
- `E_AGENT_UNKNOWN`
- `E_AGENT_EXISTS`
- `E_AGENT_RIGHTS`
- `E_AGENT_SECRETS_MISSING`
- `E_CONFIG_INVALID`
- `E_MODULE_UNKNOWN`
- `E_INTERNAL`
- `E_LOCKED`
- `E_NOT_FOUND`
- `E_DENIED`
- `E_APPROVAL_REQUIRED`
- `E_CONFLICT`
- `E_STORAGE`
- `E_MEDIA_CAPABILITY`
- `E_MEDIA_LICENSE`
- `E_MEDIA_PRIVACY`
- `E_MEDIA_UNAVAILABLE`
- `E_MEDIA_DIMENSION`
- `E_MEDIA_UNSUPPORTED_KIND`
- `E_PROJECT_WIP_LIMIT`
- `E_INBOX_CURSOR`
- `E_INVITE_INVALID`
- `E_VOICE_BUDGET`
- `E_VOICE_LICENSE`
- `E_VOICE_UNAVAILABLE`
- `E_VOICE_LICENCE`

## Stability

- `core.auth`
- `core.status`
- `core.shutdown`
- `memory.recall`
- `memory.capture`
- `events.subscribe`
- `events.unsubscribe`
- `core.state` (notification)

Everything else is experimental and may change in any minor release (ADR-016 §4).

### core server

- `host.jobs.authorities`: experimental, since 1.27.0 (feature engine)
- `host.jobs.authority`: experimental, since 1.26.0 (feature engine)
- `host.llm.complete`: experimental, since 1.7.0 (feature engine)
- `host.egress.decide`: experimental, since 1.7.0 (feature engine)
- `host.secret.get`: experimental, since 1.7.0 (feature engine)
- `host.workspaceDir`: experimental, since 1.7.0 (feature engine)
- `host.event`: experimental, since 1.7.0 (feature engine)
- `host.journalBacklog`: experimental, since 1.7.0 (feature engine)
- `admin.import.runtime.release`: experimental, since 1.8.0
- `admin.import.runtime.status`: experimental, since 1.8.0
- `admin.import.runtime.complete`: experimental, since 1.8.0
- `admin.import.ssh.key.status`: experimental, since 1.8.0
- `admin.import.ssh.key.generate`: experimental, since 1.8.0
- `admin.import.ssh.key.rotate`: experimental, since 1.8.0
- `admin.import.ssh.key.delete`: experimental, since 1.8.0
- `admin.import.ssh.connections.list`: experimental, since 1.8.0
- `admin.import.ssh.connections.set`: experimental, since 1.8.0
- `admin.import.ssh.connections.delete`: experimental, since 1.8.0
- `admin.import.ssh.hostKey.probe`: experimental, since 1.8.0
- `admin.import.ssh.hostKey.trust`: experimental, since 1.8.0
- `admin.import.detect`: experimental, since 1.8.0
- `admin.import.wsl.list`: experimental, since 1.8.0
- `admin.import.plan`: experimental, since 1.8.0
- `admin.import.preflight`: experimental, since 1.8.0
- `admin.import.skills`: experimental, since 1.8.0
- `channel.history.list`: experimental, since 1.6.0
- `channel.history.get`: experimental, since 1.6.0
- `channel.handoff.create`: experimental, since 1.6.0
- `channel.handoff.redeem`: experimental, since 1.6.0
- `delivery.target.list`: experimental, since 1.6.0
- `delivery.target.add`: experimental, since 1.6.0
- `delivery.target.confirm`: experimental, since 1.6.0
- `delivery.target.remove`: experimental, since 1.6.0
- `delivery.target.subscribe`: experimental, since 1.6.0
- `chat.promote.links`: experimental, since 1.6.0
- `chat.promote.preview`: experimental, since 1.6.0
- `chat.promote.commit`: experimental, since 1.6.0
- `chat.create`: experimental, since 1.6.0
- `chat.list`: experimental, since 1.6.0
- `chat.get`: experimental, since 1.6.0
- `chat.events`: experimental, since 1.6.0
- `chat.submit`: experimental, since 1.6.0
- `chat.update`: experimental, since 1.6.0
- `chat.archive`: experimental, since 1.6.0
- `chat.restore`: experimental, since 1.6.0
- `chat.cancel`: experimental, since 1.6.0
- `chat.fork`: experimental, since 1.6.0
- `chat.delete`: experimental, since 1.6.0
- `chat.export`: experimental, since 1.6.0
- `chat.model.get`: experimental, since 1.7.0
- `chat.model.set`: experimental, since 1.7.0
- `jobs.create`: experimental, since 1.6.0
- `jobs.update`: experimental, since 1.6.0
- `jobs.delete`: experimental, since 1.6.0
- `voice.status`: experimental, since 1.6.0
- `voice.agent.override.get`: experimental, since 1.6.0
- `voice.agent.override.set`: experimental, since 1.6.0
- `voice.agent.override.clear`: experimental, since 1.6.0
- `voice.session.create`: experimental, since 1.6.0
- `voice.realtime.start`: experimental, since 1.6.0
- `voice.realtime.stop`: experimental, since 1.6.0
- `voice.models.list`: experimental, since 1.6.0
- `voice.models.install`: experimental, since 1.6.0
- `voice.language.list`: experimental, since 1.6.0
- `voice.language.get`: experimental, since 1.6.0
- `voice.language.set`: experimental, since 1.6.0
- `voice.realtime.profile.get`: experimental, since 1.6.0
- `voice.realtime.profile.set`: experimental, since 1.6.0
- `voice.metrics.get`: experimental, since 1.6.0
- `project.column.list`: experimental, since 1.6.0
- `project.column.create`: experimental, since 1.6.0
- `project.column.update`: experimental, since 1.6.0
- `project.column.move`: experimental, since 1.6.0
- `project.column.delete`: experimental, since 1.6.0
- `project.card.list`: experimental, since 1.6.0
- `project.card.get`: experimental, since 1.6.0
- `project.card.create`: experimental, since 1.6.0
- `project.card.update`: experimental, since 1.6.0
- `project.card.move`: experimental, since 1.6.0
- `project.card.assign`: experimental, since 1.6.0
- `project.card.unassign`: experimental, since 1.6.0
- `project.card.archive`: experimental, since 1.6.0
- `project.card.unarchive`: experimental, since 1.6.0
- `project.card.comment.add`: experimental, since 1.6.0
- `project.card.comment.list`: experimental, since 1.6.0
- `project.card.activity.list`: experimental, since 1.6.0
- `admin.api.device.pair`: experimental, since 1.6.0
- `admin.api.device.challenge`: experimental, since 1.6.0
- `admin.api.device.prove`: experimental, since 1.6.0
- `admin.api.device.announce`: experimental, since 1.6.0
- `device.pair`: experimental, since 1.6.0
- `admin.api.desktop.redeem`: experimental, since 1.6.0
- `admin.api.desktop.token`: experimental, since 1.6.0
- `admin.api.desktop.resolve`: experimental, since 1.6.0
- `device.list`: experimental, since 1.6.0
- `device.revoke`: experimental, since 1.6.0
- `device.rename`: experimental, since 1.6.0
- `media.preferences.set`: experimental, since 1.5.0
- `media.preferences.get`: experimental, since 1.5.0
- `media.generate`: experimental, since 1.5.0
- `media.edit`: experimental, since 1.5.0
- `media.job.get`: experimental, since 1.5.0
- `media.job.cancel`: experimental, since 1.5.0
- `media.job.list`: experimental, since 1.5.0
- `media.output.get`: experimental, since 1.5.0
- `media.output.list`: experimental, since 1.5.0
- `media.output.delete`: experimental, since 1.5.0
- `media.adapters.list`: experimental, since 1.5.0
- `project.create`: experimental, since 1.5.0
- `project.get`: experimental, since 1.5.0
- `project.list`: experimental, since 1.5.0
- `project.update`: experimental, since 1.5.0
- `project.archive`: experimental, since 1.5.0
- `project.member.add`: experimental, since 1.5.0
- `project.member.remove`: experimental, since 1.5.0
- `project.member.role`: experimental, since 1.5.0
- `project.agent.add`: experimental, since 1.5.0
- `project.agent.remove`: experimental, since 1.5.0
- `task.complete`: experimental, since 1.5.0
- `collab.session.replay`: experimental, since 1.5.0
- `collab.trace.get`: experimental, since 1.5.0
- `collab.trace.list`: experimental, since 1.5.0
- `collab.chain.cancel`: experimental, since 1.5.0
- `identity.link.request`: experimental, since 1.5.0
- `identity.link.list`: experimental, since 1.5.0
- `identity.link.approve`: experimental, since 1.5.0
- `identity.link.decline`: experimental, since 1.5.0
- `identity.link.remove`: experimental, since 1.5.0
- `identity.principals`: experimental, since 1.5.0
- `core.auth`: stable, since 1.0.0
- `core.status`: stable, since 1.0.0
- `core.shutdown`: stable, since 1.0.0
- `core.adopt`: experimental, since 1.2.0
- `memory.recall`: stable, since 1.0.0
- `memory.capture`: stable, since 1.0.0
- `memory.checkpoint`: experimental, since 1.0.0
- `memory.list`: experimental, since 1.0.0
- `memory.show`: experimental, since 1.0.0
- `memory.forget`: experimental, since 1.0.0
- `memory.correct`: experimental, since 1.0.0
- `memory.sensitivity.clear`: experimental, since 1.9.0
- `memory.sensitivity.get`: experimental, since 1.9.0
- `memory.sensitivity.set`: experimental, since 1.9.0
- `memory.share`: experimental, since 1.0.0
- `memory.state`: experimental, since 1.0.0
- `memory.propose`: experimental, since 1.1.0
- `memory.curation.list`: experimental, since 1.6.0
- `memory.curation.resolve`: experimental, since 1.6.0
- `memory.proposals.list`: experimental, since 1.1.0
- `memory.proposals.accept`: experimental, since 1.1.0
- `memory.proposals.reject`: experimental, since 1.1.0
- `model.memory.status`: experimental, since 1.7.0
- `model.licence.confirm`: experimental, since 1.6.0
- `model.licence.list`: experimental, since 1.6.0
- `model.licence.check`: experimental, since 1.6.0
- `agent.create`: experimental, since 1.6.0
- `agent.validate`: experimental, since 1.6.0
- `agent.import`: experimental, since 1.6.0
- `telemetry.cache.summary`: experimental, since 1.10.0
- `doctor.report`: experimental, since 1.6.0
- `agent.activity.list`: experimental, since 1.6.0
- `agent.list`: experimental, since 1.0.0
- `agent.open`: experimental, since 1.0.0
- `agent.close`: experimental, since 1.0.0
- `agent.status`: experimental, since 1.0.0
- `jobs.list`: experimental, since 1.0.0
- `jobs.run`: experimental, since 1.0.0
- `jobs.history`: experimental, since 1.0.0
- `dreams.status`: experimental, since 1.5.0
- `dreams.log`: experimental, since 1.5.0
- `dreams.run`: experimental, since 1.5.0
- `dreams.schedule.get`: experimental, since 1.5.0
- `dreams.schedule.set`: experimental, since 1.5.0
- `dreams.enable`: experimental, since 1.5.0
- `dreams.disable`: experimental, since 1.5.0
- `dreams.learn.run`: experimental, since 1.23.0
- `dreams.learn.status`: experimental, since 1.23.0
- `dreams.learn.list`: experimental, since 1.23.0
- `dreams.learn.get`: experimental, since 1.23.0
- `dreams.learn.decide`: experimental, since 1.23.0
- `dreams.learn.rollback`: experimental, since 1.23.0
- `dreams.learn.calibration`: experimental, since 1.23.0
- `dreams.diary`: experimental, since 1.6.0
- `admin.obsidian.detect`: experimental, since 1.3.0
- `admin.obsidian.prepare`: experimental, since 1.3.0
- `admin.obsidian.confirm`: experimental, since 1.3.0
- `admin.migrate`: experimental, since 1.3.0
- `admin.backup.snapshot`: experimental, since 1.5.0
- `logs.levels`: experimental, since 1.6.0
- `logs.query`: experimental, since 1.5.0
- `logs.tail`: experimental, since 1.5.0
- `audit.verify`: experimental, since 1.5.0
- `admin.embedding.probe`: experimental, since 1.3.0
- `admin.embedding.serve`: experimental, since 1.3.0
- `admin.embedding.check`: experimental, since 1.7.0
- `admin.reembed.plan`: experimental, since 1.5.0
- `admin.reembed.run`: experimental, since 1.5.0
- `admin.reembed.status`: experimental, since 1.5.0
- `admin.reembed.abort`: experimental, since 1.5.0
- `events.subscribe`: stable, since 1.0.0
- `events.unsubscribe`: stable, since 1.0.0
- `external.turn.start`: experimental, since 1.9.0
- `external.turn.events`: experimental, since 1.9.0
- `external.turn.get`: experimental, since 1.9.0
- `external.turn.cancel`: experimental, since 1.9.0
- `decision.status`: experimental, since 1.6.0
- `decision.test`: experimental, since 1.6.0
- `admin.engine.test`: experimental, since 1.6.0
- `models.test`: experimental, since 1.6.0
- `models.list`: experimental, since 1.5.0
- `models.scan`: experimental, since 1.5.0
- `models.setOverride`: experimental, since 1.5.0
- `models.removeManual`: experimental, since 1.5.0
- `models.acknowledge`: experimental, since 1.5.0
- `budget.status`: experimental, since 1.5.0
- `egress.status`: experimental, since 1.5.0
- `budget.set`: experimental, since 1.5.0
- `admin.extensions.setup.get`: experimental, since 1.8.0
- `admin.extensions.setup.set`: experimental, since 1.8.0
- `admin.extensions.runtime.hold`: experimental, since 1.8.0
- `admin.extensions.runtime.release`: experimental, since 1.8.0
- `admin.extensions.runtime.status`: experimental, since 1.8.0
- `admin.extensions.auth.start`: experimental, since 1.8.0
- `admin.extensions.auth.status`: experimental, since 1.8.0
- `admin.extensions.auth.submit`: experimental, since 1.8.0
- `admin.extensions.auth.cancel`: experimental, since 1.8.0
- `secret.status`: experimental, since 1.5.0
- `secret.list`: experimental, since 1.5.0
- `auth.login.start`: experimental, since 1.5.0
- `auth.login.await`: experimental, since 1.5.0
- `auth.login.cancel`: experimental, since 1.5.0
- `auth.credentials.list`: experimental, since 1.5.0
- `auth.logout`: experimental, since 1.5.0
- `agent.pause`: experimental, since 1.5.0
- `agent.resume`: experimental, since 1.5.0
- `agent.archive`: experimental, since 1.5.0
- `agent.unarchive`: experimental, since 1.5.0
- `agent.export`: experimental, since 1.5.0
- `agent.delete`: experimental, since 1.5.0
- `user.list`: experimental, since 1.5.0
- `user.disable`: experimental, since 1.6.0
- `user.enable`: experimental, since 1.6.0
- `admin.api.person.resolve`: experimental, since 1.6.0
- `admin.api.invite.validate`: experimental, since 1.6.0
- `user.role.set`: experimental, since 1.5.0
- `user.invite.create`: experimental, since 1.5.0
- `user.invite.list`: experimental, since 1.5.0
- `user.invite.revoke`: experimental, since 1.5.0
- `user.invite.redeem`: experimental, since 1.6.0
- `agent.owner.assign`: experimental, since 1.27.0
- `agent.rights.get`: experimental, since 1.5.0
- `agent.rights.set`: experimental, since 1.5.0
- `breakglass.request`: experimental, since 1.5.0
- `inbox.list`: experimental, since 1.6.0
- `inbox.count`: experimental, since 1.6.0
- `inbox.markRead`: experimental, since 1.6.0
- `inbox.dismiss`: experimental, since 1.6.0
- `breakglass.notices`: experimental, since 1.5.0
- `breakglass.list`: experimental, since 1.5.0
- `breakglass.revoke`: experimental, since 1.5.0
- `pairing.qr`: experimental, since 1.5.0
- `auth.status`: experimental, since 1.5.0
- `channel.list`: experimental, since 1.5.0
- `channel.crypto`: experimental, since 1.6.0
- `channel.get`: experimental, since 1.5.0
- `channel.enable`: experimental, since 1.5.0
- `channel.disable`: experimental, since 1.5.0
- `channel.set`: experimental, since 1.5.0
- `channel.test`: experimental, since 1.5.0
- `channel.status`: experimental, since 1.5.0
- `media.search`: experimental, since 1.5.0
- `media.index.status`: experimental, since 1.5.0
- `media.index.pause`: experimental, since 1.5.0
- `media.index.resume`: experimental, since 1.5.0
- `media.index.reindex`: experimental, since 1.5.0
- `media.caption.set`: experimental, since 1.5.0
- `secret.describe`: experimental, since 1.6.0
- `secret.grants.list`: experimental, since 1.6.0
- `secret.set`: experimental, since 1.5.0
- `secret.get`: experimental, since 1.5.0
- `secret.delete`: experimental, since 1.5.0
- `identity.list`: experimental, since 1.5.0
- `identity.human.create`: experimental, since 1.5.0
- `identity.link`: experimental, since 1.5.0
- `identity.pair.start`: experimental, since 1.5.0
- `identity.pair.claim`: experimental, since 1.5.0
- `identity.pair.confirm`: experimental, since 1.5.0
- `identity.unlink`: experimental, since 1.5.0
- `session.model.get`: experimental, since 1.7.0
- `session.model.set`: experimental, since 1.7.0
- `session.create`: experimental, since 1.5.0
- `session.list`: experimental, since 1.5.0
- `session.get`: experimental, since 1.5.0
- `session.resume`: experimental, since 1.5.0
- `session.archive`: experimental, since 1.5.0
- `session.submit`: experimental, since 1.5.0
- `session.events`: experimental, since 1.5.0
- `session.cancel`: experimental, since 1.5.0
- `grant.list`: experimental, since 1.5.0
- `grant.get`: experimental, since 1.5.0
- `grant.create`: experimental, since 1.5.0
- `grant.revoke`: experimental, since 1.5.0
- `approval.list`: experimental, since 1.5.0
- `approval.get`: experimental, since 1.5.0
- `approval.decide`: experimental, since 1.5.0
- `approval.cancel`: experimental, since 1.5.0
- `approval.verify`: experimental, since 1.5.0
- `approval.audit`: experimental, since 1.5.0
- `code.session.open`: experimental, since 1.19.0
- `code.session.diff`: experimental, since 1.19.0
- `code.session.check`: experimental, since 1.19.0
- `code.session.mode`: experimental, since 1.21.0
- `chat.rewind`: experimental, since 1.18.0
- `session.rewind`: experimental, since 1.18.0
- `a2a.peer.add`: experimental, since 1.12.0
- `a2a.peer.list`: experimental, since 1.12.0
- `a2a.peer.remove`: experimental, since 1.12.0
- `a2a.peer.trust`: experimental, since 1.12.0
- `project.repo.bind`: experimental, since 1.14.0
- `project.repo.unbind`: experimental, since 1.14.0
- `memory.importText.preview`: experimental, since 1.22.0
- `memory.importText.apply`: experimental, since 1.22.0
- `memory.importText.rollback`: experimental, since 1.22.0
- `memory.exportText`: experimental, since 1.22.0
- `team.get`: experimental, since 1.24.0
- `team.list`: experimental, since 1.24.0
- `team.create`: experimental, since 1.24.0
- `team.composition.confirm`: experimental, since 1.24.0
- `team.plan.approve`: experimental, since 1.24.0
- `team.scope.extend`: experimental, since 1.24.0
- `team.pause`: experimental, since 1.24.0
- `team.resume`: experimental, since 1.24.0
- `team.cancel`: experimental, since 1.24.0
- `team.package.reassign`: experimental, since 1.24.0
- `team.package.budget.set`: experimental, since 1.24.0
- `team.budget.set`: experimental, since 1.24.0
- `team.package.sync.set`: experimental, since 1.24.0

### supervisor server

- `admin.import.runtime.config.set`: experimental, since 1.8.0
- `admin.extensions.runtime.reconcile`: experimental, since 1.8.0
- `admin.import.apply`: experimental, since 1.8.0
- `admin.import.status`: experimental, since 1.8.0
- `admin.import.abort`: experimental, since 1.8.0
- `admin.import.runs`: experimental, since 1.8.0
- `admin.import.rollback`: experimental, since 1.8.0
- `supervisor.auth`: experimental, since 1.2.0
- `daemon.status`: experimental, since 1.2.0
- `daemon.start`: experimental, since 1.2.0
- `daemon.stop`: experimental, since 1.2.0
- `config.get`: experimental, since 1.3.0
- `config.set`: experimental, since 1.3.0
- `config.watch`: experimental, since 1.3.0
- `module.watch`: experimental, since 1.3.0
- `module.list`: experimental, since 1.3.0
- `module.start`: experimental, since 1.3.0
- `module.stop`: experimental, since 1.3.0
- `module.restart`: experimental, since 1.3.0
- `module.graph`: experimental, since 1.3.0
- `module.install`: experimental, since 1.3.0
- `module.uninstall`: experimental, since 1.3.0
- `ext.list`: experimental, since 1.4.0
- `ext.show`: experimental, since 1.4.0
- `ext.inspect`: experimental, since 1.4.0
- `ext.inspection.get`: experimental, since 1.8.0
- `ext.install`: experimental, since 1.4.0
- `ext.uninstall`: experimental, since 1.4.0
- `ext.restore`: experimental, since 1.4.0
- `ext.enable`: experimental, since 1.4.0
- `ext.disable`: experimental, since 1.4.0
- `ext.watch`: experimental, since 1.4.0

### module server

- `module.auth`: experimental, since 1.3.0
- `module.status`: experimental, since 1.3.0
- `module.adopt`: experimental, since 1.3.0
- `module.shutdown`: experimental, since 1.3.0

### engine server

- `engine.reminders.settle`: experimental, since 1.28.0
- `engine.reminders.claim`: experimental, since 1.28.0
- `engine.dreams.import`: experimental, since 1.28.0
- `engine.dreams.diary`: experimental, since 1.28.0
- `engine.dreams.log`: experimental, since 1.28.0
- `engine.dreams.run`: experimental, since 1.28.0
- `engine.dreams.schedule`: experimental, since 1.28.0
- `engine.dreams.status`: experimental, since 1.28.0
- `engine.media.index`: experimental, since 1.28.0
- `engine.admin.reembedding.checkpoint.put`: experimental, since 1.28.0
- `engine.admin.reembedding.checkpoint.get`: experimental, since 1.28.0
- `engine.tokens.families`: experimental, since 1.27.0
- `engine.tokens.observe`: experimental, since 1.27.0
- `engine.tokens.count`: experimental, since 1.27.0
- `engine.channels.register`: experimental, since 1.27.0
- `engine.auth`: experimental, since 1.7.0
- `engine.open`: experimental, since 1.7.0
- `engine.status`: experimental, since 1.7.0
- `engine.shutdown`: experimental, since 1.7.0
- `engine.recall`: experimental, since 1.7.0
- `engine.recall.compare`: experimental, since 1.28.0
- `engine.capture`: experimental, since 1.7.0
- `engine.capture.wait`: experimental, since 1.7.0
- `engine.capture.abort`: experimental, since 1.7.0
- `engine.checkpoint`: experimental, since 1.7.0
- `engine.systemSupplement`: experimental, since 1.7.0
- `engine.jobs.list`: experimental, since 1.7.0
- `engine.jobs.run`: experimental, since 1.7.0
- `engine.jobs.history`: experimental, since 1.7.0
- `engine.embedding.embed`: experimental, since 1.7.0
- `engine.embedding.rerank`: experimental, since 1.7.0
- `engine.embedding.probe`: experimental, since 1.7.0
- `engine.embedding.identities`: experimental, since 1.7.0
- `engine.embedding.serve`: experimental, since 1.7.0
- `engine.embedding.fingerprint`: experimental, since 1.7.0
- `engine.config.normalizeEmbedding`: experimental, since 1.7.0
- `engine.models.status`: experimental, since 1.7.0
- `engine.models.warm`: experimental, since 1.7.0
- `engine.models`: experimental, since 1.7.0
- `engine.memory.stats`: experimental, since 1.7.0
- `engine.memory.promote`: experimental, since 1.7.0
- `engine.memory.curation.list`: experimental, since 1.7.0
- `engine.memory.curation.resolve`: experimental, since 1.7.0
- `engine.memory.list`: experimental, since 1.7.0
- `engine.memory.show`: experimental, since 1.7.0
- `engine.memory.forget`: experimental, since 1.7.0
- `engine.memory.correct`: experimental, since 1.7.0
- `engine.memory.share`: experimental, since 1.7.0
- `engine.memory.state`: experimental, since 1.7.0
- `engine.memory.propose`: experimental, since 1.7.0
- `engine.memory.proposals.list`: experimental, since 1.7.0
- `engine.memory.proposals.accept`: experimental, since 1.7.0
- `engine.memory.proposals.reject`: experimental, since 1.7.0
- `engine.memory.import`: experimental, since 1.7.0
- `engine.memory.rebind`: experimental, since 1.7.0
- `engine.memory.unbind`: experimental, since 1.7.0
- `engine.memory.unimport`: experimental, since 1.7.0
- `engine.memory.link`: experimental, since 1.7.0
- `engine.memory.curation.keep`: experimental, since 1.7.0
- `engine.memory.curation.drop`: experimental, since 1.7.0
- `engine.admin.share`: experimental, since 1.7.0
- `engine.admin.forget`: experimental, since 1.7.0
- `engine.admin.reembedding.plan`: experimental, since 1.7.0
- `engine.admin.reembedding.apply`: experimental, since 1.7.0
- `engine.admin.reembedding.resume`: experimental, since 1.7.0
- `engine.admin.reembedding.validate`: experimental, since 1.7.0
- `engine.admin.reembedding.rollback`: experimental, since 1.27.0
- `engine.admin.reembedding.status`: experimental, since 1.7.0
- `engine.admin.reembedding.switch`: experimental, since 1.27.0
- `engine.admin.workspacePolicy.get`: experimental, since 1.7.0
- `engine.admin.workspacePolicy.list`: experimental, since 1.7.0
- `engine.admin.workspacePolicy.set`: experimental, since 1.7.0
- `engine.admin.migrate`: experimental, since 1.7.0
- `engine.admin.obsidian.detect`: experimental, since 1.7.0
- `engine.admin.obsidian.prepare`: experimental, since 1.7.0
- `engine.admin.obsidian.confirm`: experimental, since 1.7.0
- `engine.stores.adopt`: experimental, since 1.7.0
- `engine.snapshot.create`: experimental, since 1.7.0
- `engine.snapshot.verify`: experimental, since 1.7.0
- `engine.tombstones.reapply`: experimental, since 1.7.0
- `engine.agent.close`: experimental, since 1.7.0
- `engine.adopt`: experimental, since 1.17.0

### tools server

- `tools.hello`: experimental, since 1.15.0
- `tools.health`: experimental, since 1.15.0
- `tools.team.check`: experimental, since 1.24.0
- `tools.team.diffcheck`: experimental, since 1.24.0
- `tools.team.impact`: experimental, since 1.24.0
- `tools.team.next`: experimental, since 1.24.0

### bridge server

- `bridge.hello`: experimental, since 1.25.0
- `bridge.shadow.compare`: experimental, since 1.28.0
- `bridge.secret.preload`: experimental, since 1.27.0
- `bridge.secret.status`: experimental, since 1.27.0
- `bridge.secret.list`: experimental, since 1.27.0
- `bridge.secret.set`: experimental, since 1.27.0
- `bridge.secret.describe`: experimental, since 1.27.0
- `bridge.secret.meta`: experimental, since 1.27.0
- `bridge.secret.reveal`: experimental, since 1.27.0
- `bridge.secret.delete`: experimental, since 1.27.0
- `bridge.secret.lease`: experimental, since 1.27.0
- `legacy.account.changed`: experimental, since 1.27.0
- `legacy.redaction.changes`: experimental, since 1.27.0
- `legacy.secret.changed`: experimental, since 1.27.0

## Methods

### `engine.reminders.settle`

**Stability:** experimental · since 1.28.0

**Served by:** engine

Report what became of a claimed reminder over the verified Core link. Only `refused`, a plain no or nothing sent, opens it for another attempt from `nextAt` on; without `nextAt` the next conversation mentions it. `unknown` leaves it unconfirmed: it is not sent again. `stale` means that the report changed nothing. The same report may be repeated.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "user",
    "id",
    "attempt",
    "outcome"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "user": {
      "type": "string",
      "minLength": 1,
      "maxLength": 512
    },
    "id": {
      "type": "string",
      "pattern": "^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$"
    },
    "attempt": {
      "type": "integer",
      "minimum": 1,
      "maximum": 1000000
    },
    "outcome": {
      "type": "string",
      "enum": [
        "delivered",
        "refused",
        "unknown"
      ]
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "state"
  ],
  "properties": {
    "state": {
      "type": "string",
      "enum": [
        "dispatched",
        "failed",
        "unconfirmed",
        "stale"
      ]
    },
    "nextAt": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

### `engine.reminders.claim`

**Stability:** experimental · since 1.28.0

**Served by:** engine

Take the reminders of an agent that are due now and go to a direct chat on one of these channels, over the verified Core link. What is returned is marked as being delivered: send `message` once, to that chat and not after `notAfter`, and report it with engine.reminders.settle. It is never returned again unless the delivery is reported as refused. Questions are requests that were not clear enough to set a reminder; each is returned once. Both lists are empty unless `reminders.deliveryMode` is `host_callback`.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "channels"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "channels": {
      "type": "array",
      "maxItems": 64,
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 64
      }
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "deliveries",
    "questions"
  ],
  "properties": {
    "deliveries": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "attempt",
          "user",
          "channel",
          "accountId",
          "chatId",
          "remindAt",
          "notAfter",
          "text",
          "message"
        ],
        "properties": {
          "id": {
            "type": "string",
            "pattern": "^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$"
          },
          "attempt": {
            "type": "integer",
            "minimum": 1,
            "maximum": 1000000
          },
          "user": {
            "type": "string",
            "minLength": 1,
            "maxLength": 512
          },
          "channel": {
            "type": "string"
          },
          "accountId": {
            "type": "string"
          },
          "chatId": {
            "type": "string"
          },
          "remindAt": {
            "type": "integer",
            "minimum": 0
          },
          "notAfter": {
            "type": "integer",
            "minimum": 0
          },
          "text": {
            "type": "string"
          },
          "message": {
            "type": "string"
          }
        }
      }
    },
    "questions": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "channel",
          "accountId",
          "chatId",
          "reason",
          "text"
        ],
        "properties": {
          "channel": {
            "type": "string"
          },
          "accountId": {
            "type": "string"
          },
          "chatId": {
            "type": "string"
          },
          "reason": {
            "type": "string",
            "enum": [
              "time",
              "past",
              "topic",
              "condition",
              "repeats",
              "several",
              "unclear"
            ]
          },
          "text": {
            "type": "string"
          },
          "suggestedAt": {
            "type": "integer",
            "minimum": 0
          }
        }
      }
    }
  }
}
```

### `engine.dreams.import`

**Stability:** experimental · since 1.28.0

**Served by:** engine

Import the legacy dreaming ledger once over the verified Core link after the Core has retired the writer. Read and mutation methods return E_NOT_AVAILABLE reason=dream-ledger-not-imported before this operation. An unsupported ledger version returns E_NOT_AVAILABLE reason=dream-ledger-version-unsupported.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "legacyWriterRetired"
  ],
  "properties": {
    "legacyWriterRetired": {
      "const": true
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "imported"
  ],
  "properties": {
    "imported": {
      "type": "boolean"
    }
  }
}
```

### `engine.dreams.diary`

**Stability:** experimental · since 1.28.0

**Served by:** engine

Read the workspace diary over the verified Core link. Untrusted paths and read failures are reported. The Core applies its public redaction before returning the text.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "path",
    "exists",
    "bytes",
    "text",
    "truncated"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "path": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "type": "null"
        }
      ]
    },
    "exists": {
      "type": "boolean"
    },
    "bytes": {
      "type": "integer"
    },
    "text": {
      "type": "string"
    },
    "truncated": {
      "type": "boolean"
    }
  }
}
```

### `engine.dreams.log`

**Stability:** experimental · since 1.28.0

**Served by:** engine

Read imported dream runs over the verified Core link, newest first. With runId, apply any supplied agent and phase filters and include the private per-run log when present. Untrusted paths and read failures are reported.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "phase": {
      "$ref": "#/$defs/DreamPhase"
    },
    "runId": {
      "type": "string"
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 1000
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runs"
  ],
  "properties": {
    "runs": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/DreamRun"
      }
    },
    "log": {
      "type": "string"
    }
  }
}
```

### `engine.dreams.run`

**Stability:** experimental · since 1.28.0

**Served by:** engine

Apply a phase ledger transition over the verified Core link after the legacy writer retires. The Core admits triggers and dispatches the jobs. Candidate preparation records gate decisions for a claimed light or deep run and returns eligible current sources for deep runs. Observation content is limited to 64 KiB of UTF-8 bytes. Current observations are assessed before older candidates, with up to 1000 total evaluations. A counts.truncated value of 1 signals that older candidates were left unevaluated.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "transition"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "transition": {
      "oneOf": [
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "kind",
            "runId",
            "phase",
            "trigger",
            "idempotencyKey",
            "claim"
          ],
          "properties": {
            "kind": {
              "const": "begin"
            },
            "runId": {
              "type": "string",
              "minLength": 1,
              "maxLength": 128,
              "pattern": "^[A-Za-z0-9-]+$"
            },
            "phase": {
              "$ref": "#/$defs/DreamPhase"
            },
            "trigger": {
              "$ref": "#/$defs/DreamTrigger"
            },
            "scheduledFor": {
              "oneOf": [
                {
                  "type": "integer",
                  "minimum": 0,
                  "maximum": 9007199254740991
                },
                {
                  "type": "null"
                }
              ]
            },
            "idempotencyKey": {
              "type": "string",
              "minLength": 1,
              "maxLength": 512,
              "pattern": "^[^#]+$"
            },
            "claim": {
              "type": "boolean"
            }
          }
        },
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "kind",
            "runId",
            "observations"
          ],
          "properties": {
            "kind": {
              "const": "prepare-candidates"
            },
            "runId": {
              "type": "string",
              "minLength": 1,
              "maxLength": 128,
              "pattern": "^[A-Za-z0-9-]+$"
            },
            "observations": {
              "type": "array",
              "maxItems": 1000,
              "items": {
                "type": "object",
                "additionalProperties": false,
                "required": [
                  "content"
                ],
                "properties": {
                  "content": {
                    "type": "string",
                    "maxLength": 65536
                  },
                  "memoryId": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 256
                  },
                  "recalls": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": 9007199254740991
                  },
                  "uniqueQueries": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": 9007199254740991
                  },
                  "score": {
                    "type": [
                      "number",
                      "null"
                    ]
                  },
                  "createdAt": {
                    "type": "number"
                  },
                  "importance": {
                    "type": "number"
                  },
                  "repetitions": {
                    "type": "number"
                  }
                }
              }
            }
          }
        },
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "kind",
            "runId",
            "outcome"
          ],
          "properties": {
            "kind": {
              "const": "finish"
            },
            "runId": {
              "type": "string",
              "minLength": 1,
              "maxLength": 128,
              "pattern": "^[A-Za-z0-9-]+$"
            },
            "outcome": {
              "$ref": "#/$defs/DreamOutcome"
            },
            "reason": {
              "oneOf": [
                {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 256
                },
                {
                  "type": "null"
                }
              ]
            },
            "counts": {
              "type": "object",
              "maxProperties": 64,
              "propertyNames": {
                "type": "string",
                "minLength": 1,
                "maxLength": 64
              },
              "additionalProperties": {
                "type": "integer",
                "minimum": 0,
                "maximum": 9007199254740991
              }
            },
            "tokensIn": {
              "oneOf": [
                {
                  "type": "integer",
                  "minimum": 0,
                  "maximum": 9007199254740991
                },
                {
                  "type": "null"
                }
              ]
            },
            "tokensOut": {
              "oneOf": [
                {
                  "type": "integer",
                  "minimum": 0,
                  "maximum": 9007199254740991
                },
                {
                  "type": "null"
                }
              ]
            }
          }
        }
      ]
    }
  }
}
```

**result**

```json
{
  "oneOf": [
    {
      "$ref": "#/$defs/DreamRun"
    },
    {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "counts",
        "eligible"
      ],
      "properties": {
        "counts": {
          "type": "object",
          "maxProperties": 64,
          "propertyNames": {
            "type": "string",
            "minLength": 1,
            "maxLength": 64
          },
          "additionalProperties": {
            "type": "integer",
            "minimum": 0,
            "maximum": 9007199254740991
          }
        },
        "eligible": {
          "type": "array",
          "maxItems": 1000,
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "candidateId",
              "memoryId"
            ],
            "properties": {
              "candidateId": {
                "type": "string"
              },
              "memoryId": {
                "type": "string"
              }
            }
          }
        }
      }
    }
  ]
}
```

### `engine.dreams.schedule`

**Stability:** experimental · since 1.28.0

**Served by:** engine

Read an agent's schedules or atomically apply an edit over the verified Core link after engine.dreams.import. Cron and timezone have bounded lengths and reject control characters. The Core validates their syntax and computes the next run. A stale expected schedule returns E_CONFLICT.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "edit": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "phase",
        "expected",
        "desired"
      ],
      "properties": {
        "phase": {
          "$ref": "#/$defs/DreamPhase"
        },
        "expected": {
          "$ref": "#/$defs/EngineDreamSchedulePlan"
        },
        "desired": {
          "$ref": "#/$defs/EngineDreamSchedulePlan"
        }
      }
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "schedules"
  ],
  "properties": {
    "schedules": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/DreamSchedule"
      }
    }
  }
}
```

### `engine.dreams.status`

**Stability:** experimental · since 1.28.0

**Served by:** engine

Read the durable dreaming status over the verified Core link. The Core supplies live scheduler counters, thresholds and diary metadata.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "schemaVersion",
    "agents"
  ],
  "properties": {
    "schemaVersion": {
      "type": "integer"
    },
    "agents": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineDreamsStatusAgent"
      }
    }
  }
}
```

### `engine.media.index`

**Stability:** experimental · since 1.28.0

**Served by:** engine

Index one Core-authorized media item. Captioning and codec admission remain with the Core.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "mediaId",
    "kind",
    "mime",
    "source",
    "scope"
  ],
  "properties": {
    "mediaId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 100,
      "pattern": "^[A-Za-z0-9_-]+$"
    },
    "kind": {
      "type": "string",
      "enum": [
        "image",
        "video",
        "audio"
      ]
    },
    "mime": {
      "type": "string",
      "minLength": 1,
      "maxLength": 100
    },
    "source": {
      "oneOf": [
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "path"
          ],
          "properties": {
            "path": {
              "type": "string",
              "minLength": 1,
              "maxLength": 4096
            }
          }
        },
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "bytes"
          ],
          "properties": {
            "bytes": {
              "type": "array",
              "minItems": 1,
              "maxItems": 1048576,
              "items": {
                "type": "integer",
                "minimum": 0,
                "maximum": 255
              }
            }
          }
        }
      ]
    },
    "scope": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "caption": {
      "type": "string",
      "maxLength": 65536
    },
    "captionSource": {
      "type": "string",
      "enum": [
        "prompt",
        "user",
        "auto"
      ]
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "segments",
    "state"
  ],
  "properties": {
    "segments": {
      "type": "integer",
      "minimum": 0
    },
    "state": {
      "type": "string",
      "enum": [
        "indexed",
        "pending",
        "unsupported-kind",
        "failed"
      ]
    }
  }
}
```

### `engine.admin.reembedding.checkpoint.put`

**Stability:** experimental · since 1.28.0

**Served by:** engine

Commit the private checkpoint if the observed revision holds. Replaying the committed bytes returns their revision. E_INVALID_PARAMS for an invalid checkpoint; E_CONFLICT reason=checkpoint-changed; E_STORAGE reason=state-corrupt|state-unreadable; E_NOT_AVAILABLE reason=composition-pending.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "revision",
    "checkpoint"
  ],
  "properties": {
    "revision": {
      "anyOf": [
        {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        {
          "type": "null"
        }
      ]
    },
    "checkpoint": {
      "type": "object",
      "additionalProperties": true,
      "required": [
        "v",
        "id"
      ],
      "properties": {
        "v": {
          "const": 1
        },
        "id": {
          "type": "string"
        }
      }
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "revision"
  ],
  "properties": {
    "revision": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    }
  }
}
```

### `engine.admin.reembedding.checkpoint.get`

**Stability:** experimental · since 1.28.0

**Served by:** engine

Read the private re-embedding restart checkpoint over the authenticated Core link without an audit write. E_NOT_AVAILABLE reason=composition-pending; E_STORAGE reason=state-corrupt|state-unreadable.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "revision",
    "checkpoint"
  ],
  "properties": {
    "revision": {
      "anyOf": [
        {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        {
          "type": "null"
        }
      ]
    },
    "checkpoint": {
      "anyOf": [
        {
          "type": "object",
          "additionalProperties": true,
          "required": [
            "v",
            "id"
          ],
          "properties": {
            "v": {
              "const": 1
            },
            "id": {
              "type": "string"
            }
          }
        },
        {
          "type": "null"
        }
      ]
    }
  }
}
```

### `engine.tokens.families`

**Stability:** experimental · since 1.27.0

**Served by:** engine

Lists token counting methods and verified artifact availability.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "array",
  "items": {
    "type": "object",
    "additionalProperties": false,
    "required": [
      "family",
      "method",
      "artifactState"
    ],
    "properties": {
      "family": {
        "type": "string",
        "minLength": 1,
        "maxLength": 512
      },
      "method": {
        "enum": [
          "exact",
          "tokenizer-text",
          "calibrated",
          "heuristic"
        ]
      },
      "artifactState": {
        "enum": [
          "present",
          "missing",
          "license-pending",
          "not-configured",
          "invalid",
          "hash-mismatch"
        ]
      },
      "artifactId": {
        "type": "string",
        "minLength": 1,
        "maxLength": 512
      },
      "sha256": {
        "type": "string",
        "pattern": "^[0-9a-f]{64}$"
      }
    }
  }
}
```

### `engine.tokens.observe`

**Stability:** experimental · since 1.27.0

**Served by:** engine

Persists numeric calibration observations only from the authenticated live Core. Cache subsets are not added again.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "observations"
  ],
  "properties": {
    "observations": {
      "type": "array",
      "maxItems": 200,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "route",
          "family",
          "estimated",
          "reported"
        ],
        "properties": {
          "route": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "provider",
              "platform",
              "wire",
              "model"
            ],
            "properties": {
              "provider": {
                "type": "string",
                "minLength": 1,
                "maxLength": 512
              },
              "platform": {
                "type": "string",
                "minLength": 1,
                "maxLength": 512
              },
              "wire": {
                "type": "string",
                "minLength": 1,
                "maxLength": 512
              },
              "model": {
                "type": "string",
                "minLength": 1,
                "maxLength": 512
              }
            }
          },
          "family": {
            "type": "string",
            "minLength": 1,
            "maxLength": 512
          },
          "estimated": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "tokens",
              "method",
              "version"
            ],
            "properties": {
              "tokens": {
                "type": "integer",
                "minimum": 0,
                "maximum": 9007199254740991
              },
              "method": {
                "enum": [
                  "exact",
                  "tokenizer-text",
                  "calibrated",
                  "heuristic"
                ]
              },
              "version": {
                "type": "integer",
                "minimum": 0,
                "maximum": 9007199254740991
              }
            }
          },
          "reported": {
            "type": "object",
            "additionalProperties": false,
            "properties": {
              "inputTotal": {
                "type": "integer",
                "minimum": 0,
                "maximum": 9007199254740991
              },
              "cacheRead": {
                "type": "integer",
                "minimum": 0,
                "maximum": 9007199254740991
              },
              "cacheWrite": {
                "type": "integer",
                "minimum": 0,
                "maximum": 9007199254740991
              }
            }
          }
        }
      }
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "accepted",
    "missingInput"
  ],
  "properties": {
    "accepted": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "missingInput": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    }
  }
}
```

### `engine.tokens.count`

**Stability:** experimental · since 1.27.0

**Served by:** engine

Counts up to 200 independent token inputs. Specify exactly one of family and route and exactly one of text, messages and tools per item.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "items"
  ],
  "properties": {
    "family": {
      "type": "string",
      "minLength": 1,
      "maxLength": 512
    },
    "route": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "provider",
        "platform",
        "wire",
        "model"
      ],
      "properties": {
        "provider": {
          "type": "string",
          "minLength": 1,
          "maxLength": 512
        },
        "platform": {
          "type": "string",
          "minLength": 1,
          "maxLength": 512
        },
        "wire": {
          "type": "string",
          "minLength": 1,
          "maxLength": 512
        },
        "model": {
          "type": "string",
          "minLength": 1,
          "maxLength": 512
        }
      }
    },
    "items": {
      "type": "array",
      "minItems": 1,
      "maxItems": 200,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id"
        ],
        "properties": {
          "id": {
            "type": "string",
            "minLength": 1,
            "maxLength": 512
          },
          "text": {
            "type": "string"
          },
          "messages": {
            "type": "array",
            "maxItems": 200,
            "items": {
              "type": "object",
              "additionalProperties": false,
              "required": [
                "role",
                "segments"
              ],
              "properties": {
                "role": {
                  "type": "string",
                  "minLength": 1,
                  "maxLength": 512
                },
                "segments": {
                  "type": "array",
                  "maxItems": 200,
                  "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": [
                      "text"
                    ],
                    "properties": {
                      "text": {
                        "type": "string"
                      }
                    }
                  }
                }
              }
            }
          },
          "tools": {
            "type": "array",
            "maxItems": 200,
            "items": {
              "type": "object",
              "additionalProperties": true
            }
          }
        }
      }
    },
    "cumulative": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "family",
    "method",
    "calibration",
    "items"
  ],
  "properties": {
    "family": {
      "type": "string",
      "minLength": 1,
      "maxLength": 512
    },
    "method": {
      "enum": [
        "exact",
        "tokenizer-text",
        "calibrated",
        "heuristic"
      ]
    },
    "calibration": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "version",
        "observations"
      ],
      "properties": {
        "version": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "observations": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      }
    },
    "items": {
      "type": "array",
      "maxItems": 200,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "tokens",
          "lower",
          "upper"
        ],
        "properties": {
          "id": {
            "type": "string",
            "minLength": 1,
            "maxLength": 512
          },
          "tokens": {
            "type": "integer",
            "minimum": 0,
            "maximum": 9007199254740991
          },
          "lower": {
            "type": "integer",
            "minimum": 0,
            "maximum": 9007199254740991
          },
          "upper": {
            "type": "integer",
            "minimum": 0,
            "maximum": 9007199254740991
          }
        }
      }
    },
    "cumulative": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "message",
          "counts"
        ],
        "properties": {
          "id": {
            "type": "string",
            "minLength": 1,
            "maxLength": 512
          },
          "message": {
            "type": "integer",
            "minimum": 0,
            "maximum": 9007199254740991
          },
          "counts": {
            "type": "array",
            "items": {
              "type": "object",
              "additionalProperties": false,
              "required": [
                "tokens",
                "lower",
                "upper"
              ],
              "properties": {
                "tokens": {
                  "type": "integer",
                  "minimum": 0,
                  "maximum": 9007199254740991
                },
                "lower": {
                  "type": "integer",
                  "minimum": 0,
                  "maximum": 9007199254740991
                },
                "upper": {
                  "type": "integer",
                  "minimum": 0,
                  "maximum": 9007199254740991
                }
              }
            }
          }
        }
      }
    }
  }
}
```

### `host.jobs.authorities`

**Stability:** experimental · since 1.27.0

**Served by:** core

Engine delegation only. Authorized private partitions, with the stored owner first.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "job",
    "dryRun"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "job": {
      "$ref": "#/$defs/EngineContractJobNameData"
    },
    "dryRun": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "principals"
  ],
  "properties": {
    "principals": {
      "type": "array",
      "maxItems": 64,
      "items": {
        "$ref": "#/$defs/EngineContractPrincipalData"
      }
    }
  }
}
```

### `engine.channels.register`

**Stability:** experimental · since 1.27.0

**Served by:** engine

Authenticated Core registers its channel vocabulary on every engine connection.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "names"
  ],
  "properties": {
    "names": {
      "type": "array",
      "maxItems": 32,
      "uniqueItems": true,
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 128
      }
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "names"
  ],
  "properties": {
    "names": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  }
}
```

### `host.jobs.authority`

**Stability:** experimental · since 1.26.0

**Served by:** core

Engine delegation only. Resolve the unique, currently authorized person for a standing memory job grant.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "job",
    "dryRun"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "job": {
      "$ref": "#/$defs/EngineContractJobNameData"
    },
    "dryRun": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "anyOf": [
    {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    {
      "type": "null"
    }
  ]
}
```

### `engine.auth`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The auth operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "token",
    "clientId"
  ],
  "properties": {
    "token": {
      "type": "string",
      "minLength": 60,
      "maxLength": 64
    },
    "clientId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "contract",
    "rpc",
    "instanceId",
    "pid",
    "capabilities"
  ],
  "properties": {
    "contract": {
      "type": "string"
    },
    "rpc": {
      "type": "string"
    },
    "instanceId": {
      "type": "string"
    },
    "pid": {
      "type": "integer"
    },
    "capabilities": {
      "$ref": "#/$defs/Capabilities"
    },
    "engineCapabilities": {
      "$ref": "#/$defs/EngineContractEngineCapabilitiesData"
    }
  }
}
```

### `engine.open`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The open operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractAgentStoreData"
}
```

### `engine.status`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The status operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineProcessStatus"
}
```

### `engine.shutdown`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The shutdown operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "budgetMs": {
      "type": "number",
      "minimum": 0
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

### `engine.recall`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The recall operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "query"
  ],
  "properties": {
    "query": {
      "$ref": "#/$defs/EngineContractRecallQueryData"
    },
    "options": {
      "$ref": "#/$defs/EngineContractRecallOptionsData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractRecallResultData"
}
```

### `engine.recall.compare`

**Stability:** experimental · since 1.28.0

**Served by:** engine

Compare three candidate pool sizes in the native Recall pipeline. Requires the verified Core link and the caller’s bound agent and workspace. Returns IDs and counts without recall or learning writes.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "query"
  ],
  "properties": {
    "query": {
      "$ref": "#/$defs/EngineContractRecallQueryData"
    },
    "options": {
      "$ref": "#/$defs/EngineContractRecallOptionsData"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "cases"
  ],
  "properties": {
    "cases": {
      "type": "array",
      "minItems": 3,
      "maxItems": 3,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "candidatePool",
          "candidateCount",
          "canonicalCount",
          "elapsedMs",
          "orderedIds",
          "difference",
          "degradation"
        ],
        "properties": {
          "candidatePool": {
            "type": "integer",
            "enum": [
              40,
              50,
              100
            ]
          },
          "candidateCount": {
            "type": "integer",
            "minimum": 0,
            "description": "Initial authorized candidates summed across the scanned tables."
          },
          "canonicalCount": {
            "type": "integer",
            "minimum": 0
          },
          "elapsedMs": {
            "type": "number",
            "minimum": 0,
            "description": "Monotonic time for this pool in milliseconds. Zero when no pool is searched."
          },
          "orderedIds": {
            "type": "array",
            "items": {
              "type": "string"
            },
            "maxItems": 100
          },
          "difference": {
            "enum": [
              "baseline",
              "same-order",
              "rank-order-changed",
              "selected-ids-changed",
              "incomplete-comparison",
              "no-store",
              "memory-disabled"
            ]
          },
          "degradation": {
            "type": [
              "string",
              "null"
            ]
          }
        }
      }
    }
  }
}
```

### `engine.capture`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The capture operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "turn"
  ],
  "properties": {
    "turn": {
      "$ref": "#/$defs/EngineContractTurnRecordData"
    },
    "options": {
      "$ref": "#/$defs/EngineContractCaptureOptionsData"
    },
    "messageMetadata": {
      "description": "Since RPC 1.26.0. Authenticated Core only. Each entry corresponds to the message at the same index. Tool fields apply to tool messages only.",
      "type": "array",
      "maxItems": 256,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "properties": {
          "timestamp": {
            "type": "integer",
            "minimum": -8640000000000000,
            "maximum": 8640000000000000,
            "description": "Source time in epoch milliseconds."
          },
          "toolName": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          },
          "isError": {
            "type": "boolean"
          },
          "toolCallId": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          }
        }
      }
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractCaptureHandleData"
}
```

### `engine.capture.wait`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The capture.wait operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "timeoutMs": {
      "type": "number",
      "minimum": 0
    }
  }
}
```

**result**

```json
{
  "anyOf": [
    {
      "$ref": "#/$defs/EngineContractCaptureResultData"
    },
    {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "pending"
      ],
      "properties": {
        "pending": {
          "const": true
        }
      }
    }
  ]
}
```

### `engine.capture.abort`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The capture.abort operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "reason": {
      "type": "string"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

### `engine.checkpoint`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The checkpoint operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "reason"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "reason": {
      "$ref": "#/$defs/EngineContractCheckpointReasonData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractCheckpointResultData"
}
```

### `engine.systemSupplement`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The contract's stable synchronous prefix, hydrated by EngineClient and returned as string[].

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "array",
  "items": {
    "type": "string"
  }
}
```

### `engine.jobs.list`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The jobs.list operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "array",
  "items": {
    "$ref": "#/$defs/EngineContractJobSpecData"
  }
}
```

### `engine.jobs.run`

**Stability:** experimental · since 1.7.0

**Served by:** engine

`signal` is observed before start only (an already-aborted call is a recorded skip, reason "aborted"). `dryRun` is not supported in M1b-1: it resolves skipped/"dry_run_unsupported" without running or writing a ledger row.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "job",
    "agentId"
  ],
  "properties": {
    "job": {
      "$ref": "#/$defs/EngineContractJobNameData"
    },
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "trigger": {
      "$ref": "#/$defs/EngineContractJobTriggerData"
    },
    "dryRun": {
      "type": "boolean"
    },
    "dueId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128,
      "x-since": "1.27.0"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractJobRunData"
}
```

### `engine.jobs.history`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The jobs.history operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "job": {
      "$ref": "#/$defs/EngineContractJobNameData"
    },
    "since": {
      "type": "number"
    },
    "limit": {
      "type": "number"
    }
  }
}
```

**result**

```json
{
  "type": "array",
  "items": {
    "$ref": "#/$defs/EngineContractJobRunData"
  }
}
```

### `engine.embedding.embed`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The embedding.embed operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "texts",
    "kind",
    "identity"
  ],
  "properties": {
    "texts": {
      "type": "array",
      "items": {
        "type": "string"
      },
      "description": "At most 128 texts per request. Larger batches return E_INVALID_PARAMS with reason embedding-batch-too-large."
    },
    "kind": {
      "type": "string",
      "enum": [
        "query",
        "passage"
      ]
    },
    "identity": {
      "$ref": "#/$defs/EngineContractEmbeddingIdentityData"
    }
  }
}
```

**result**

```json
{
  "type": "array",
  "items": {
    "type": "array",
    "items": {
      "type": "number"
    }
  }
}
```

### `engine.embedding.rerank`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The embedding.rerank operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "query",
    "docs",
    "topN"
  ],
  "properties": {
    "query": {
      "type": "string"
    },
    "docs": {
      "type": "array",
      "items": {
        "type": "string"
      },
      "description": "At most 128 documents per request. Larger batches return E_INVALID_PARAMS with reason embedding-batch-too-large."
    },
    "topN": {
      "type": "number"
    }
  }
}
```

**result**

```json
{
  "type": "array",
  "items": {
    "$ref": "#/$defs/EngineContractRerankHitData"
  }
}
```

### `engine.embedding.probe`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The embedding.probe operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "refresh": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractEmbeddingProbeResultData"
}
```

### `engine.embedding.identities`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The embedding.identities operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "array",
  "items": {
    "$ref": "#/$defs/EngineContractEmbeddingIdentityData"
  }
}
```

### `engine.embedding.serve`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The embedding.serve operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "address": {
      "anyOf": [
        {
          "$ref": "#/$defs/EngineContractIpcAddressData"
        },
        {
          "type": "null"
        }
      ]
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractEmbeddingServeResultData"
}
```

### `engine.embedding.fingerprint`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The embedding.fingerprint operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "normalized"
  ],
  "properties": {
    "normalized": {
      "type": "object",
      "additionalProperties": true
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "fingerprintId"
  ],
  "properties": {
    "fingerprintId": {
      "type": "string"
    }
  }
}
```

### `engine.config.normalizeEmbedding`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The config.normalizeEmbedding operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "raw"
  ],
  "properties": {
    "raw": {
      "type": "object",
      "additionalProperties": true
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "normalized"
  ],
  "properties": {
    "normalized": {
      "type": "object",
      "additionalProperties": true
    }
  }
}
```

### `engine.models.status`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The models.status operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractModelsStatusData"
}
```

### `engine.models.warm`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The models.warm operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "refresh": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractModelsStatusData"
}
```

### `engine.models`

**Stability:** experimental · since 1.7.0

**Served by:** engine

Compatibility alias for engine.models.status; model readiness follows RE-01's ModelsStatus.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractModelsStatusData"
}
```

### `engine.memory.stats`

**Stability:** experimental · since 1.7.0

**Served by:** engine

1.17.0: per-agent counters for visible cards only, at most 500 ids. Undefined ids reads persisted counters; unseen requested visible ids return zero.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "ids",
    "p",
    "a"
  ],
  "properties": {
    "ids": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryStatsResultData"
}
```

### `engine.memory.promote`

**Stability:** experimental · since 1.7.0

**Served by:** engine

1.17.0: foreground system/user host only. Uses schicht15 cap per invocation (0 unlimited), never invokes providers; only agent-private source rows.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "req",
    "p",
    "a"
  ],
  "properties": {
    "req": {
      "type": "object",
      "properties": {
        "ids": {
          "type": "array",
          "items": {
            "type": "string"
          }
        }
      },
      "required": [
        "ids"
      ],
      "additionalProperties": false
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryPromotionResultData"
}
```

### `engine.memory.curation.list`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The memory.curation.list operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "q",
    "p",
    "a"
  ],
  "properties": {
    "q": {
      "type": "object",
      "properties": {
        "limit": {
          "type": "number"
        }
      },
      "additionalProperties": false
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryCurationListResultData"
}
```

### `engine.memory.curation.resolve`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The memory.curation.resolve operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "action",
    "p",
    "a"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "action": {
      "type": "string",
      "enum": [
        "keep",
        "drop"
      ]
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "properties": {
    "id": {
      "type": "string"
    },
    "ok": {
      "type": "boolean"
    },
    "status": {
      "type": "string"
    },
    "reason": {
      "type": "string"
    }
  },
  "required": [
    "id",
    "ok"
  ],
  "additionalProperties": false
}
```

### `engine.memory.list`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The memory.list operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "q",
    "p",
    "a"
  ],
  "properties": {
    "q": {
      "$ref": "#/$defs/EngineContractMemoryListQueryData"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryListResultData"
}
```

### `engine.memory.show`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The memory.show operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "p",
    "a"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryCardData"
}
```

### `engine.memory.forget`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The memory.forget operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "p",
    "a"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryForgetResultData"
}
```

### `engine.memory.correct`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The memory.correct operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "newText",
    "p",
    "a"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "newText": {
      "type": "string"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryCorrectResultData"
}
```

### `engine.memory.share`

**Stability:** experimental · since 1.7.0

**Served by:** engine

`allowSensitive` is the caller's explicit confirmation after an `approval-required` refusal.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "target",
    "p",
    "a"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "target": {
      "type": "string",
      "enum": [
        "workspace",
        "user"
      ]
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    },
    "opts": {
      "type": "object",
      "properties": {
        "allowSensitive": {
          "type": "boolean"
        }
      },
      "additionalProperties": false
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryShareResultData"
}
```

### `engine.memory.state`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The memory.state operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "p",
    "a"
  ],
  "properties": {
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryStateData"
}
```

### `engine.memory.propose`

**Stability:** experimental · since 1.7.0

**Served by:** engine

File a change proposal against a shared copy the caller can read but does not own (`a.origin === "user"`).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sharedId",
    "newText",
    "p",
    "a"
  ],
  "properties": {
    "sharedId": {
      "type": "string"
    },
    "newText": {
      "type": "string"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    },
    "opts": {
      "type": "object",
      "properties": {
        "note": {
          "type": "string"
        }
      },
      "additionalProperties": false
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryProposeResultData"
}
```

### `engine.memory.proposals.list`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The memory.proposals.list operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "q",
    "p",
    "a"
  ],
  "properties": {
    "q": {
      "$ref": "#/$defs/EngineContractMemoryProposalListQueryData"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryProposalListResultData"
}
```

### `engine.memory.proposals.accept`

**Stability:** experimental · since 1.7.0

**Served by:** engine

Sharer only (anyone else: `not-found`). Refreshes the copy with the proposal's text.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "proposalId",
    "p",
    "a"
  ],
  "properties": {
    "proposalId": {
      "type": "string"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryProposalAcceptResultData"
}
```

### `engine.memory.proposals.reject`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The memory.proposals.reject operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "proposalId",
    "p",
    "a"
  ],
  "properties": {
    "proposalId": {
      "type": "string"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    },
    "opts": {
      "type": "object",
      "properties": {
        "note": {
          "type": "string"
        }
      },
      "additionalProperties": false
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryProposalRejectResultData"
}
```

### `engine.memory.import`

**Stability:** experimental · since 1.7.0

**Served by:** engine

1.11.0: ingest finished cards (text + provenance + source timestamp) without the live-store LLM merge. `p` is the operator; `req.principal` is the card ACL binding. Requires `a.origin === "system"` and `a.background === false`. At most 500 cards per call.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "req",
    "p",
    "a"
  ],
  "properties": {
    "req": {
      "$ref": "#/$defs/EngineContractMemoryImportRequestData"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryImportResultData"
}
```

### `engine.memory.rebind`

**Stability:** experimental · since 1.7.0

**Served by:** engine

1.12.0: attach user-scope cards of one channel identity to a harness user. `dryRun` defaults to true. Requires `a.origin === "system"` and `a.background === false`. Counters only; no card text or raw identity keys.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "req",
    "p",
    "a"
  ],
  "properties": {
    "req": {
      "$ref": "#/$defs/EngineContractMemoryRebindRequestData"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryRebindResultData"
}
```

### `engine.memory.unbind`

**Stability:** experimental · since 1.7.0

**Served by:** engine

1.12.0: restore the owner bindings recorded under `req.rebindId`. Cards written after that rebind are left alone. `dryRun` defaults to false.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "req",
    "p",
    "a"
  ],
  "properties": {
    "req": {
      "$ref": "#/$defs/EngineContractMemoryUnbindRequestData"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryUnbindResultData"
}
```

### `engine.memory.unimport`

**Stability:** experimental · since 1.7.0

**Served by:** engine

1.13.0: roll back the cards `import` created under `req.importRunId` for `req.agentId`. `dryRun` defaults to true. Requires `a.origin === "system"` and `a.background === false`. Ids, keys, counters and reason codes only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "req",
    "p",
    "a"
  ],
  "properties": {
    "req": {
      "$ref": "#/$defs/EngineContractMemoryUnimportRequestData"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryUnimportResultData"
}
```

### `engine.memory.link`

**Stability:** experimental · since 1.7.0

**Served by:** engine

1.16.0: attach an additional source to the existing card `id` (an imported card that duplicates it) without changing its text, vector or row. Requires `a.origin === "system"` and `a.background === false` (`denied`). The card must be one the caller can `show`; otherwise `not-found` (also for an unknown id). Idempotent per sourceRef. Apply takes the per-agent import lock (`lock-busy` / `lock-lost`); more than 100 links on one card is `conflict`. Audit line `memory.linked`.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "req",
    "p",
    "a"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "req": {
      "$ref": "#/$defs/EngineContractMemoryLinkRequestData"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryLinkResultData"
}
```

### `engine.memory.curation.keep`

**Stability:** experimental · since 1.7.0

**Served by:** engine

Equivalent to engine.memory.curation.resolve with action keep.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "p",
    "a"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "properties": {
    "id": {
      "type": "string"
    },
    "ok": {
      "type": "boolean"
    },
    "status": {
      "type": "string"
    },
    "reason": {
      "type": "string"
    }
  },
  "required": [
    "id",
    "ok"
  ],
  "additionalProperties": false
}
```

### `engine.memory.curation.drop`

**Stability:** experimental · since 1.7.0

**Served by:** engine

Equivalent to engine.memory.curation.resolve with action drop.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "p",
    "a"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "properties": {
    "id": {
      "type": "string"
    },
    "ok": {
      "type": "boolean"
    },
    "status": {
      "type": "string"
    },
    "reason": {
      "type": "string"
    }
  },
  "required": [
    "id",
    "ok"
  ],
  "additionalProperties": false
}
```

### `engine.admin.share`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The admin.share operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "target",
    "p",
    "a"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "target": {
      "type": "string",
      "enum": [
        "workspace",
        "user"
      ]
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    },
    "opts": {
      "type": "object",
      "properties": {
        "allowSensitive": {
          "type": "boolean"
        }
      },
      "additionalProperties": false
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryShareResultData"
}
```

### `engine.admin.forget`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The admin.forget operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "p",
    "a"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMemoryForgetResultData"
}
```

### `engine.admin.reembedding.plan`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The admin.reembedding.plan operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "request": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "id",
        "target"
      ],
      "properties": {
        "id": {
          "type": "string"
        },
        "target": {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "fingerprint"
          ],
          "properties": {
            "fingerprint": {
              "type": "object",
              "additionalProperties": false,
              "required": [
                "provider",
                "model",
                "dimensions"
              ],
              "properties": {
                "provider": {
                  "type": "string"
                },
                "model": {
                  "type": "string"
                },
                "dimensions": {
                  "type": "number"
                },
                "schemaVersion": {
                  "const": 1,
                  "x-since": "1.27.0"
                },
                "prefixScheme": {
                  "type": "string",
                  "x-since": "1.27.0"
                },
                "revision": {
                  "type": "string"
                },
                "endpoint": {
                  "type": "string"
                },
                "queryPrefix": {
                  "type": "string"
                },
                "passagePrefix": {
                  "type": "string"
                },
                "pooling": {
                  "type": "string"
                },
                "normalize": {
                  "type": "boolean"
                },
                "dtype": {
                  "type": "string"
                },
                "artifacts": {
                  "type": "array",
                  "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": [
                      "path",
                      "sha256"
                    ],
                    "properties": {
                      "path": {
                        "type": "string"
                      },
                      "sha256": {
                        "type": "string"
                      }
                    }
                  }
                }
              }
            },
            "secretRef": {
              "type": "object",
              "additionalProperties": false,
              "required": [
                "source",
                "provider",
                "id"
              ],
              "properties": {
                "source": {
                  "const": "env"
                },
                "provider": {
                  "const": "default"
                },
                "id": {
                  "type": "string"
                }
              }
            }
          }
        },
        "targetGeneration": {
          "type": "string"
        },
        "confirmationTtlMs": {
          "type": "number"
        }
      }
    }
  }
}
```

**result**

```json
{}
```

### `engine.admin.reembedding.apply`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The admin.reembedding.apply operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "request": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "id",
        "token"
      ],
      "properties": {
        "id": {
          "type": "string"
        },
        "token": {
          "type": "string"
        }
      }
    }
  }
}
```

**result**

```json
{}
```

### `engine.admin.reembedding.resume`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The admin.reembedding.resume operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "request": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "id",
        "token"
      ],
      "properties": {
        "id": {
          "type": "string"
        },
        "token": {
          "type": "string"
        }
      }
    }
  }
}
```

**result**

```json
{}
```

### `engine.admin.reembedding.validate`

**Stability:** experimental · since 1.7.0

**Served by:** engine

1.17.0: `validate({ id })` moves a fully copied migration from `validating` to `ready_to_switch` after the target generation check and the semantic recall probe; on failure it rejects and the record stays `validating`.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "request": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "id"
      ],
      "properties": {
        "id": {
          "type": "string"
        }
      }
    }
  }
}
```

**result**

```json
{}
```

### `engine.admin.reembedding.rollback`

**Stability:** experimental · since 1.27.0

**Served by:** engine

Authenticated Core obtains a reverse plan from the active generation to the source vector space.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "request"
  ],
  "properties": {
    "request": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "id",
        "newId"
      ],
      "properties": {
        "id": {
          "type": "string"
        },
        "newId": {
          "type": "string"
        }
      }
    }
  }
}
```

**result**

```json
{}
```

### `engine.admin.reembedding.status`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The admin.reembedding.status operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string"
    }
  }
}
```

**result**

```json
{}
```

### `engine.admin.reembedding.switch`

**Stability:** experimental · since 1.27.0

**Served by:** engine

Authenticated Core selects the validated target using the plan proof. The supervisor owns config activation.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "request"
  ],
  "properties": {
    "request": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "id",
        "token"
      ],
      "properties": {
        "id": {
          "type": "string"
        },
        "token": {
          "type": "string"
        }
      }
    }
  }
}
```

**result**

```json
{}
```

### `engine.admin.workspacePolicy.get`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The admin.workspacePolicy.get operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{}
```

### `engine.admin.workspacePolicy.list`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The admin.workspacePolicy.list operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{}
```

### `engine.admin.workspacePolicy.set`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The admin.workspacePolicy.set operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "patch"
  ],
  "properties": {
    "patch": {}
  }
}
```

**result**

```json
{}
```

### `engine.admin.migrate`

**Stability:** experimental · since 1.7.0

**Served by:** engine

Store schema migration (E2, variant a). Rejects with MemoryOpError: `conflict` when `from` is not the store's current version, `invalid-input` for an unknown or downgrading `to`, `storage` when the marker is unreadable.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "from",
    "to"
  ],
  "properties": {
    "from": {
      "$ref": "#/$defs/EngineContractSchemaVersionData"
    },
    "to": {
      "$ref": "#/$defs/EngineContractSchemaVersionData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractMigrationResultData"
}
```

### `engine.admin.obsidian.detect`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The admin.obsidian.detect operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "p",
    "a"
  ],
  "properties": {
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    },
    "opts": {
      "type": "object",
      "properties": {
        "candidates": {
          "type": "array",
          "items": {
            "type": "string"
          }
        }
      },
      "additionalProperties": false
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractObsidianDetectResultData"
}
```

### `engine.admin.obsidian.prepare`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The admin.obsidian.prepare operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "vaultPath",
    "p",
    "a"
  ],
  "properties": {
    "vaultPath": {
      "type": "string"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractObsidianPrepareResultData"
}
```

### `engine.admin.obsidian.confirm`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The admin.obsidian.confirm operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "nonce",
    "p",
    "a"
  ],
  "properties": {
    "nonce": {
      "type": "string"
    },
    "p": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "a": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractObsidianConfirmResultData"
}
```

### `engine.stores.adopt`

**Stability:** experimental · since 1.7.0

**Served by:** engine

1.11.0: inspect a copied store (copy-never-move). Does not migrate, does not re-embed, and does not take `state/core.lock` — the host holds that lock before `createEngine`. `incompatible` is a result, not a throw.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "req"
  ],
  "properties": {
    "req": {
      "$ref": "#/$defs/EngineContractStoreAdoptRequestData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractStoreAdoptResultData"
}
```

### `engine.snapshot.create`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The engine-owned snapshot report (RE-10). Paths are local to the engine process.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "out"
  ],
  "properties": {
    "out": {
      "type": "string"
    },
    "label": {
      "type": "string",
      "minLength": 1,
      "maxLength": 40,
      "x-since": "1.27.0"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `engine.snapshot.verify`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The engine-owned snapshot verification report (RE-10).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "dir"
  ],
  "properties": {
    "dir": {
      "type": "string"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `engine.tombstones.reapply`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The engine-owned restored tombstone reapplication report (RE-10).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `host.llm.complete`

**Stability:** experimental · since 1.7.0

**Served by:** core

Engine delegation only; uses the normal provider router, budget admission, privacy and D109 gates. T2 must send the owning registered agentId outside RE-01 LlmParams. agentId stays optional in the additive wire schema, but Core denies missing, unknown or unauthorized attribution before accessing the provider.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "params"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "params": {
      "$ref": "#/$defs/EngineContractLlmParamsData"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/EngineContractLlmResultData"
}
```

### `host.egress.decide`

**Stability:** experimental · since 1.7.0

**Served by:** core

Engine delegation only; evaluates the exact target with the core egress policy before each hop.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "scheme",
    "host",
    "port"
  ],
  "properties": {
    "scheme": {
      "enum": [
        "http",
        "https"
      ]
    },
    "host": {
      "type": "string",
      "minLength": 1,
      "maxLength": 253
    },
    "port": {
      "type": "integer",
      "minimum": 1,
      "maximum": 65535
    }
  }
}
```

**result**

```json
{
  "oneOf": [
    {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "allowed",
        "host",
        "port",
        "address",
        "family"
      ],
      "properties": {
        "allowed": {
          "const": true
        },
        "host": {
          "type": "string"
        },
        "port": {
          "type": "integer",
          "minimum": 1,
          "maximum": 65535
        },
        "address": {
          "type": "string"
        },
        "family": {
          "type": "integer",
          "enum": [
            4,
            6
          ]
        }
      }
    },
    {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "allowed",
        "reason",
        "message"
      ],
      "properties": {
        "allowed": {
          "const": false
        },
        "reason": {
          "enum": [
            "invalid-url",
            "scheme",
            "port",
            "host-not-allowed",
            "loopback",
            "private-address",
            "not-found"
          ]
        },
        "message": {
          "type": "string"
        }
      }
    }
  ]
}
```

### `host.secret.get`

**Stability:** experimental · since 1.7.0

**Served by:** core

Engine delegation only; reads a fresh audited lease and revokes it before returning. Never log its value.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "value"
  ],
  "properties": {
    "value": {
      "type": [
        "string",
        "null"
      ]
    }
  }
}
```

### `host.workspaceDir`

**Stability:** experimental · since 1.7.0

**Served by:** core

The workspaceDir operation on the Core host-services RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "path"
  ],
  "properties": {
    "path": {
      "type": [
        "string",
        "null"
      ]
    }
  }
}
```

### `host.event`

**Stability:** experimental · since 1.7.0

**Served by:** core

The event operation on the Core host-services RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "payload"
  ],
  "properties": {
    "name": {
      "$ref": "#/$defs/EngineContractEngineEventNameData"
    },
    "payload": {}
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

### `host.journalBacklog`

**Stability:** experimental · since 1.7.0

**Served by:** core

The journalBacklog operation on the Core host-services RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "anyOf": [
    {
      "$ref": "#/$defs/EngineContractJournalBacklogData"
    },
    {
      "type": "null"
    }
  ]
}
```

### `engine.agent.close`

**Stability:** experimental · since 1.7.0

**Served by:** engine

The agent.close operation on the memory-engine RPC endpoint.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

### `admin.import.runtime.config.set`

**Stability:** experimental · since 1.8.0

**Served by:** supervisor

Private current-Core-PID-only configuration control for the active immutable import run. Restarts are deferred to its supervisor maintenance owner.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "planId",
    "planSha256",
    "changes"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "format": "uuid",
      "pattern": "^[0-9a-f-]{36}$"
    },
    "planId": {
      "type": "string",
      "format": "uuid",
      "pattern": "^[0-9a-f-]{36}$"
    },
    "planSha256": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "changes": {
      "type": "array",
      "minItems": 1,
      "maxItems": 64,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "key",
          "value"
        ],
        "properties": {
          "key": {
            "type": "string",
            "minLength": 1
          },
          "value": {}
        }
      }
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "applied",
    "dryRun",
    "changed",
    "restart",
    "revision",
    "restarted",
    "durationMs"
  ],
  "properties": {
    "applied": {
      "type": "boolean"
    },
    "dryRun": {
      "type": "boolean"
    },
    "changed": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "restart": {
      "$ref": "#/$defs/RestartPlan"
    },
    "revision": {
      "type": "string",
      "description": "After an apply the new revision; on a dry run the current one."
    },
    "restarted": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "durationMs": {
      "type": "integer",
      "minimum": 0
    },
    "estimates": {
      "type": "object",
      "additionalProperties": {
        "type": [
          "integer",
          "null"
        ]
      },
      "description": "Estimated restart time (ms) per unit, null when unknown."
    },
    "warnings": {
      "type": "array",
      "items": {
        "enum": [
          "audit-chain-unavailable"
        ]
      },
      "description": "Present only when the set was applied with a caveat. `audit-chain-unavailable`: the configuration is saved, but the audit hash chain refused the audit rows (anchor missing or invalid, integrity mismatch, lock timeout); they are in audit.log with chain=refused and wait in the pending journal until the chain accepts appends again."
    }
  }
}
```

### `admin.import.runtime.release`

**Stability:** experimental · since 1.8.0

**Served by:** core

Private native import lifecycle control; no API, client-agent or WebMCP authority. Actor and selected model derive only from the authenticated immutable plan.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "planId",
    "planSha256"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "format": "uuid",
      "pattern": "^[0-9a-f-]{36}$"
    },
    "planId": {
      "type": "string",
      "format": "uuid",
      "pattern": "^[0-9a-f-]{36}$"
    },
    "planSha256": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "released"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "format": "uuid",
      "pattern": "^[0-9a-f-]{36}$"
    },
    "released": {
      "const": true
    }
  }
}
```

### `admin.import.runtime.status`

**Stability:** experimental · since 1.8.0

**Served by:** core

Private native import lifecycle control; no API, client-agent or WebMCP authority. Actor and selected model derive only from the authenticated immutable plan.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "planId",
    "planSha256"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "format": "uuid",
      "pattern": "^[0-9a-f-]{36}$"
    },
    "planId": {
      "type": "string",
      "format": "uuid",
      "pattern": "^[0-9a-f-]{36}$"
    },
    "planSha256": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "state",
    "completed"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "format": "uuid",
      "pattern": "^[0-9a-f-]{36}$"
    },
    "state": {
      "type": "string",
      "enum": [
        "pending",
        "completed",
        "failed"
      ]
    },
    "completed": {
      "type": "integer",
      "minimum": 0
    },
    "total": {
      "type": "integer",
      "minimum": 0
    },
    "restartRequired": {
      "type": "boolean"
    },
    "error": {
      "$ref": "#/$defs/ImportIssue"
    }
  }
}
```

### `admin.import.runtime.complete`

**Stability:** experimental · since 1.8.0

**Served by:** core

Private native import lifecycle control; no API, client-agent or WebMCP authority. Actor and selected model derive only from the authenticated immutable plan.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "planId",
    "planSha256"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "format": "uuid",
      "pattern": "^[0-9a-f-]{36}$"
    },
    "planId": {
      "type": "string",
      "format": "uuid",
      "pattern": "^[0-9a-f-]{36}$"
    },
    "planSha256": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "state",
    "completed"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "format": "uuid",
      "pattern": "^[0-9a-f-]{36}$"
    },
    "state": {
      "type": "string",
      "enum": [
        "pending",
        "completed",
        "failed"
      ]
    },
    "completed": {
      "type": "integer",
      "minimum": 0
    },
    "total": {
      "type": "integer",
      "minimum": 0
    },
    "restartRequired": {
      "type": "boolean"
    },
    "error": {
      "$ref": "#/$defs/ImportIssue"
    }
  }
}
```

### `admin.extensions.runtime.reconcile`

**Stability:** experimental · since 1.8.0

**Served by:** supervisor

Private native control: reconcile current extension setup state after a Secret Store change. API delegation is denied.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "reconciled"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "reconciled": {
      "const": true
    }
  }
}
```

### `admin.import.ssh.key.status`

**Stability:** experimental · since 1.8.0

**Served by:** core

Owner-only SSH identity operation; private key remains in Secret Store.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "$ref": "#/$defs/SshKeyStatus"
}
```

### `admin.import.ssh.key.generate`

**Stability:** experimental · since 1.8.0

**Served by:** core

Owner-only SSH identity operation; private key remains in Secret Store.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "$ref": "#/$defs/SshKeyStatus"
}
```

### `admin.import.ssh.key.rotate`

**Stability:** experimental · since 1.8.0

**Served by:** core

Owner-only SSH identity operation; private key remains in Secret Store.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "$ref": "#/$defs/SshKeyStatus"
}
```

### `admin.import.ssh.key.delete`

**Stability:** experimental · since 1.8.0

**Served by:** core

Owner-only identity removal, revoking active source handles.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "deleted"
  ],
  "properties": {
    "deleted": {
      "type": "boolean"
    }
  }
}
```

### `admin.import.ssh.connections.list`

**Stability:** experimental · since 1.8.0

**Served by:** core

List configured source connections for current Owner/Admin.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "connections"
  ],
  "properties": {
    "connections": {
      "type": "array",
      "maxItems": 128,
      "items": {
        "$ref": "#/$defs/SshConnection"
      }
    }
  }
}
```

### `admin.import.ssh.connections.set`

**Stability:** experimental · since 1.8.0

**Served by:** core

Owner-only connection setup; endpoint changes clear host-key trust.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "connection"
  ],
  "properties": {
    "connection": {
      "$ref": "#/$defs/SshConnectionInput"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "connection"
  ],
  "properties": {
    "connection": {
      "$ref": "#/$defs/SshConnection"
    }
  }
}
```

### `admin.import.ssh.connections.delete`

**Stability:** experimental · since 1.8.0

**Served by:** core

Owner-only connection removal, invalidating probes and source handles.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "deleted"
  ],
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "deleted": {
      "type": "boolean"
    }
  }
}
```

### `admin.import.ssh.hostKey.probe`

**Stability:** experimental · since 1.8.0

**Served by:** core

Owner-only host-key probe before authentication; binds the observed key to an expiring probe.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "connectionId",
    "probeId",
    "hostKeySha256",
    "changed"
  ],
  "properties": {
    "connectionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "probeId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 43,
      "pattern": "^[A-Za-z0-9_-]{43}$"
    },
    "hostKeySha256": {
      "type": "string",
      "minLength": 1,
      "maxLength": 50,
      "pattern": "^SHA256:[A-Za-z0-9+/]{43}$"
    },
    "hostKeyAlgorithm": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "changed": {
      "type": "boolean"
    }
  }
}
```

### `admin.import.ssh.hostKey.trust`

**Stability:** experimental · since 1.8.0

**Served by:** core

Owner explicitly trusts the exact current host-key probe; changes are never auto-accepted.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "connectionId",
    "probeId",
    "hostKeySha256"
  ],
  "properties": {
    "connectionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "probeId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 43,
      "pattern": "^[A-Za-z0-9_-]{43}$"
    },
    "hostKeySha256": {
      "type": "string",
      "minLength": 1,
      "maxLength": 50,
      "pattern": "^SHA256:[A-Za-z0-9+/]{43}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "connection"
  ],
  "properties": {
    "connection": {
      "$ref": "#/$defs/SshConnection"
    }
  }
}
```

### `admin.import.detect`

**Stability:** experimental · since 1.8.0

**Served by:** core

Detect and seal a supported source, projecting bounded metadata for the current human.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "source"
  ],
  "properties": {
    "source": {
      "$ref": "#/$defs/ImportSource"
    },
    "discover": {
      "type": "boolean",
      "description": "Discover usual source locations under the admitted authority without importing or starting stopped WSL distributions."
    }
  }
}
```

**result**

```json
{
  "oneOf": [
    {
      "$ref": "#/$defs/ImportDetection"
    },
    {
      "$ref": "#/$defs/ImportDiscovery"
    }
  ]
}
```

### `admin.import.wsl.list`

**Stability:** experimental · since 1.8.0

**Served by:** core

List WSL distributions without starting stopped distributions.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "available",
    "distros"
  ],
  "properties": {
    "available": {
      "type": "boolean"
    },
    "distros": {
      "type": "array",
      "maxItems": 256,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "name",
          "state",
          "version",
          "isDefault"
        ],
        "properties": {
          "name": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          },
          "state": {
            "type": "string",
            "enum": [
              "Running",
              "Stopped"
            ]
          },
          "version": {
            "type": "integer",
            "minimum": 0,
            "maximum": 2
          },
          "isDefault": {
            "type": "boolean"
          }
        }
      }
    }
  }
}
```

### `admin.import.plan`

**Stability:** experimental · since 1.8.0

**Served by:** core

Persist an immutable human-owned import plan; secret migration requires Owner.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sourceId"
  ],
  "properties": {
    "sourceId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "options": {
      "type": "object",
      "additionalProperties": false,
      "required": [],
      "properties": {
        "agentIds": {
          "type": "array",
          "maxItems": 10000,
          "items": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          }
        },
        "onConflict": {
          "type": "string",
          "enum": [
            "skip",
            "rename",
            "replace"
          ]
        },
        "conflicts": {
          "type": "array",
          "maxItems": 10000,
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "id",
              "choice"
            ],
            "properties": {
              "id": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              },
              "choice": {
                "type": "string",
                "enum": [
                  "skip",
                  "rename",
                  "replace"
                ]
              }
            }
          }
        },
        "maps": {
          "type": "array",
          "maxItems": 10000,
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "from",
              "to"
            ],
            "properties": {
              "from": {
                "type": "string",
                "minLength": 1,
                "maxLength": 4096
              },
              "to": {
                "type": "string",
                "minLength": 1,
                "maxLength": 4096
              }
            }
          }
        },
        "adoptStoreId": {
          "type": "string",
          "minLength": 1,
          "maxLength": 256
        },
        "adoptStrategy": {
          "type": "string",
          "enum": [
            "take-over",
            "re-embed"
          ]
        },
        "mapProfiles": {
          "type": "array",
          "maxItems": 10000,
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "profile",
              "agentId"
            ],
            "properties": {
              "profile": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              },
              "agentId": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              }
            }
          }
        },
        "mergeProfiles": {
          "type": "boolean"
        },
        "migrateSecrets": {
          "type": "boolean"
        },
        "reembed": {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "model"
          ],
          "properties": {
            "model": {
              "type": "string",
              "minLength": 1,
              "maxLength": 256
            },
            "licenceId": {
              "type": "string",
              "minLength": 1,
              "maxLength": 256
            }
          }
        }
      }
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "planId",
    "runId",
    "sourceType",
    "sourceSha256",
    "planSha256",
    "expiresAt",
    "counts",
    "conflicts",
    "warnings",
    "requiresSecretOwner"
  ],
  "properties": {
    "planId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "runId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "sourceType": {
      "$ref": "#/$defs/ImportFamily"
    },
    "sourceSha256": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "pattern": "^[0-9a-f]{64}$"
    },
    "planSha256": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "pattern": "^[0-9a-f]{64}$"
    },
    "expiresAt": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "format": "date-time"
    },
    "counts": {
      "$ref": "#/$defs/ImportCounts"
    },
    "conflicts": {
      "type": "array",
      "maxItems": 10000,
      "items": {
        "$ref": "#/$defs/ImportConflict"
      }
    },
    "warnings": {
      "type": "array",
      "maxItems": 10000,
      "items": {
        "$ref": "#/$defs/ImportIssue"
      }
    },
    "requiresSecretOwner": {
      "type": "boolean"
    }
  }
}
```

### `admin.import.preflight`

**Stability:** experimental · since 1.8.0

**Served by:** core

Validate live target state, cold rollback coverage and a one-use operation-bound ticket before stopping Core.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "planId"
  ],
  "properties": {
    "planId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "operation": {
      "type": "string",
      "enum": [
        "apply",
        "rollback"
      ]
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "planId",
    "runId",
    "ok",
    "issues",
    "estimatedDowntimeMs",
    "requiredBytes",
    "availableBytes",
    "automaticRollback"
  ],
  "properties": {
    "planId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "runId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "ok": {
      "type": "boolean"
    },
    "preflightId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "expiresAt": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "format": "date-time"
    },
    "issues": {
      "type": "array",
      "maxItems": 10000,
      "items": {
        "$ref": "#/$defs/ImportIssue"
      }
    },
    "estimatedDowntimeMs": {
      "type": "integer",
      "minimum": 0
    },
    "requiredBytes": {
      "type": "integer",
      "minimum": 0
    },
    "availableBytes": {
      "type": "integer",
      "minimum": 0
    },
    "automaticRollback": {
      "type": "boolean"
    }
  }
}
```

### `admin.import.apply`

**Stability:** experimental · since 1.8.0

**Served by:** supervisor

Consume a preflight ticket and queue supervised import maintenance.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "planId",
    "preflightId"
  ],
  "properties": {
    "planId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "preflightId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "resume": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "state"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "state": {
      "const": "queued"
    }
  }
}
```

### `admin.import.status`

**Stability:** experimental · since 1.8.0

**Served by:** supervisor

Read owner-bound maintenance metadata while Core is stopped.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "run"
  ],
  "properties": {
    "run": {
      "$ref": "#/$defs/ImportRun"
    }
  }
}
```

### `admin.import.abort`

**Stability:** experimental · since 1.8.0

**Served by:** supervisor

Abort a maintenance run and automatically restore the cold baseline before restarting Core.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "accepted",
    "state"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "accepted": {
      "type": "boolean"
    },
    "state": {
      "$ref": "#/$defs/ImportRunState"
    }
  }
}
```

### `admin.import.runs`

**Stability:** experimental · since 1.8.0

**Served by:** supervisor

List bounded human-owned maintenance history.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 100,
      "description": "Maximum number of runs. The server uses 25 when this field is omitted."
    },
    "before": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "format": "date-time"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runs"
  ],
  "properties": {
    "runs": {
      "type": "array",
      "maxItems": 100,
      "items": {
        "$ref": "#/$defs/ImportRun"
      }
    },
    "nextBefore": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "format": "date-time"
    }
  }
}
```

### `admin.import.rollback`

**Stability:** experimental · since 1.8.0

**Served by:** supervisor

Queue rollback after a fresh live preflight; later target changes refuse rollback.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "preflightId"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "preflightId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "state"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "state": {
      "const": "queued"
    }
  }
}
```

### `admin.import.skills`

**Stability:** experimental · since 1.8.0

**Served by:** core

Plan or apply skills-only import in live Core under the import lock.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sourceId"
  ],
  "properties": {
    "sourceId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "apply": {
      "type": "boolean"
    },
    "onConflict": {
      "type": "string",
      "enum": [
        "skip",
        "rename",
        "replace"
      ]
    },
    "enable": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "sourceType",
    "mode",
    "status",
    "counts",
    "skills",
    "warnings",
    "errors"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "sourceType": {
      "$ref": "#/$defs/ImportFamily"
    },
    "mode": {
      "type": "string",
      "enum": [
        "dry-run",
        "apply"
      ]
    },
    "status": {
      "type": "string",
      "enum": [
        "planned",
        "completed"
      ]
    },
    "counts": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "total",
        "imported",
        "adopted",
        "renamed",
        "replaced",
        "skipped",
        "refused",
        "failed"
      ],
      "properties": {
        "total": {
          "type": "integer",
          "minimum": 0
        },
        "imported": {
          "type": "integer",
          "minimum": 0
        },
        "adopted": {
          "type": "integer",
          "minimum": 0
        },
        "renamed": {
          "type": "integer",
          "minimum": 0
        },
        "replaced": {
          "type": "integer",
          "minimum": 0
        },
        "skipped": {
          "type": "integer",
          "minimum": 0
        },
        "refused": {
          "type": "integer",
          "minimum": 0
        },
        "failed": {
          "type": "integer",
          "minimum": 0
        }
      }
    },
    "skills": {
      "type": "array",
      "maxItems": 10000,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "targetId",
          "action",
          "outcome",
          "enabled",
          "reason"
        ],
        "properties": {
          "id": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          },
          "targetId": {
            "anyOf": [
              {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              },
              {
                "type": "null"
              }
            ]
          },
          "action": {
            "type": "string",
            "enum": [
              "import",
              "adopt",
              "skip-identical",
              "conflict-skip",
              "rename",
              "replace",
              "refuse"
            ]
          },
          "outcome": {
            "type": "string",
            "enum": [
              "planned",
              "imported",
              "renamed",
              "replaced",
              "adopted",
              "skipped",
              "refused",
              "failed"
            ]
          },
          "enabled": {
            "anyOf": [
              {
                "type": "boolean"
              },
              {
                "type": "null"
              }
            ]
          },
          "reason": {
            "anyOf": [
              {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              },
              {
                "type": "null"
              }
            ]
          }
        }
      }
    },
    "warnings": {
      "type": "array",
      "maxItems": 10000,
      "items": {
        "$ref": "#/$defs/ImportIssue"
      }
    },
    "errors": {
      "type": "array",
      "maxItems": 10000,
      "items": {
        "$ref": "#/$defs/ImportIssue"
      }
    }
  }
}
```

### `channel.history.list`

**Stability:** experimental · since 1.6.0

**Served by:** core

Read only own channel DMs observed through trusted ingress. Groups and legacy unknown-kind sessions are excluded. Current identity and agent rights are required.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {},
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessions": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "properties": {
          "id": {
            "type": "string",
            "minLength": 1,
            "maxLength": 128
          },
          "agentId": {
            "$ref": "#/$defs/AgentId"
          },
          "title": {
            "type": "string"
          },
          "channel": {
            "type": "string",
            "minLength": 1,
            "maxLength": 128
          },
          "updatedAt": {
            "type": "integer"
          },
          "readOnly": {
            "const": true
          }
        },
        "required": [
          "id",
          "agentId",
          "title",
          "channel",
          "updatedAt",
          "readOnly"
        ]
      }
    },
    "truncated": {
      "type": "boolean"
    }
  },
  "required": [
    "sessions",
    "truncated"
  ]
}
```

### `channel.history.get`

**Stability:** experimental · since 1.6.0

**Served by:** core

Read only own channel DM transcript. No mutation or submit operation exists on this surface.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "sessionId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "session": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "agentId": {
          "$ref": "#/$defs/AgentId"
        },
        "title": {
          "type": "string"
        },
        "channel": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "updatedAt": {
          "type": "integer"
        },
        "readOnly": {
          "const": true
        }
      },
      "required": [
        "id",
        "agentId",
        "title",
        "channel",
        "updatedAt",
        "readOnly"
      ]
    },
    "messages": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "properties": {
          "role": {
            "enum": [
              "system",
              "user",
              "assistant",
              "tool"
            ]
          },
          "text": {
            "type": "string"
          },
          "createdAt": {
            "type": "integer"
          }
        },
        "required": [
          "role",
          "text",
          "createdAt"
        ]
      }
    }
  },
  "required": [
    "session",
    "messages"
  ]
}
```

### `channel.handoff.create`

**Stability:** experimental · since 1.6.0

**Served by:** core

Issue a person-bound ten-minute one-use Web continuation path for an own channel DM. Never log the path.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "sessionId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "path": {
      "type": "string"
    },
    "expiresAt": {
      "type": "integer"
    }
  },
  "required": [
    "path",
    "expiresAt"
  ]
}
```

### `channel.handoff.redeem`

**Stability:** experimental · since 1.6.0

**Served by:** core

Redeem once as the same authenticated person; create a separate direct chat with quoted untrusted context. Expiry, current link and rights are checked before consumption. Never log the token.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "token": {
      "type": "string",
      "pattern": "^[A-Za-z0-9_-]{43}$"
    }
  },
  "required": [
    "token"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "handoffFrom": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "sessionId": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "channel": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "sessionId",
        "channel"
      ]
    }
  },
  "required": [
    "sessionId",
    "handoffFrom"
  ]
}
```

### `delivery.target.list`

**Stability:** experimental · since 1.6.0

**Served by:** core

Own principal-bound delivery targets. Confirm sends a new challenge into the target DM; only a reply in that DM validates it. Current links, allowlists and runAs rights are checked per send.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {},
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `delivery.target.add`

**Stability:** experimental · since 1.6.0

**Served by:** core

Own principal-bound delivery targets. Confirm sends a new challenge into the target DM; only a reply in that DM validates it. Current links, allowlists and runAs rights are checked per send.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "identity": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "channel",
        "accountId",
        "userId"
      ],
      "properties": {
        "channel": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "accountId": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "userId": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      }
    }
  },
  "required": [
    "identity"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `delivery.target.confirm`

**Stability:** experimental · since 1.6.0

**Served by:** core

Own principal-bound delivery targets. Confirm sends a new challenge into the target DM; only a reply in that DM validates it. Current links, allowlists and runAs rights are checked per send.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "maxLength": 64
    }
  },
  "required": [
    "id"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `delivery.target.remove`

**Stability:** experimental · since 1.6.0

**Served by:** core

Own principal-bound delivery targets. Confirm sends a new challenge into the target DM; only a reply in that DM validates it. Current links, allowlists and runAs rights are checked per send.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "maxLength": 64
    }
  },
  "required": [
    "id"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `delivery.target.subscribe`

**Stability:** experimental · since 1.6.0

**Served by:** core

Own principal-bound delivery targets. Confirm sends a new challenge into the target DM; only a reply in that DM validates it. Current links, allowlists and runAs rights are checked per send.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "maxLength": 64
    },
    "source": {
      "type": "string",
      "enum": [
        "system",
        "dreams"
      ]
    },
    "job": {
      "type": "string",
      "maxLength": 64
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  },
  "required": [
    "id",
    "source",
    "job",
    "agentId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `chat.promote.links`

**Stability:** experimental · since 1.6.0

**Served by:** core

List this owned direct chat's private project links, filtered by current project visibility.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  },
  "required": [
    "sessionId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `chat.promote.preview`

**Stability:** experimental · since 1.6.0

**Served by:** core

Private direct-chat promotion preview; content moves only by explicit selection and an owned unexpired preview.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "target": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "kind": {
          "enum": [
            "card",
            "project",
            "new_project"
          ]
        },
        "projectId": {
          "type": "string",
          "minLength": 1,
          "maxLength": 256
        },
        "name": {
          "type": "string",
          "minLength": 1,
          "maxLength": 160
        },
        "title": {
          "type": "string",
          "minLength": 1,
          "maxLength": 256
        },
        "columnId": {
          "type": "string",
          "minLength": 1,
          "maxLength": 256
        }
      },
      "required": [
        "kind"
      ]
    },
    "selection": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "kind": {
          "enum": [
            "none",
            "summary",
            "selected",
            "transcript"
          ]
        },
        "summary": {
          "type": "string",
          "minLength": 1,
          "maxLength": 65536
        },
        "messageIds": {
          "type": "array",
          "minItems": 1,
          "maxItems": 500,
          "uniqueItems": true,
          "items": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          }
        }
      },
      "required": [
        "kind"
      ]
    }
  },
  "required": [
    "sessionId",
    "target"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `chat.promote.commit`

**Stability:** experimental · since 1.6.0

**Served by:** core

Private direct-chat promotion commit; content moves only by explicit selection and an owned unexpired preview.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "previewId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  },
  "required": [
    "previewId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `chat.create`

**Stability:** experimental · since 1.6.0

**Served by:** core

Authenticated own direct-chat create. Identity is derived from the current principal. chat:read, chat:write or chat:delete scopes narrow roles and current agent object rights. Incognito transcripts stay in memory only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "memoryMode": {
      "enum": [
        "remember",
        "incognito"
      ]
    },
    "title": {
      "type": "string",
      "maxLength": 200
    },
    "idempotencyKey": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "agentId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "session": {
      "$ref": "#/$defs/SessionRecord"
    }
  },
  "required": [
    "session"
  ]
}
```

### `chat.list`

**Stability:** experimental · since 1.6.0

**Served by:** core

Authenticated own direct-chat list. Identity is derived from the current principal. chat:read, chat:write or chat:delete scopes narrow roles and current agent object rights. Incognito transcripts stay in memory only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "archived": {
      "enum": [
        "exclude",
        "only",
        "any"
      ]
    },
    "search": {
      "type": "string",
      "maxLength": 512
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 200
    },
    "cursor": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2048
    }
  },
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessions": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SessionRecord"
      }
    },
    "truncated": {
      "type": "boolean"
    },
    "nextCursor": {
      "type": [
        "string",
        "null"
      ],
      "maxLength": 2048
    }
  },
  "required": [
    "sessions",
    "truncated",
    "nextCursor"
  ]
}
```

### `chat.get`

**Stability:** experimental · since 1.6.0

**Served by:** core

Authenticated own direct-chat get. Identity is derived from the current principal. chat:read, chat:write or chat:delete scopes narrow roles and current agent object rights. Incognito transcripts stay in memory only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 500
    },
    "beforeSeq": {
      "type": "integer",
      "minimum": 1,
      "maximum": 9007199254740991
    }
  },
  "required": [
    "sessionId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "session",
    "runningTurnId",
    "messages",
    "lastEventSeq"
  ],
  "properties": {
    "session": {
      "$ref": "#/$defs/SessionRecord"
    },
    "runningTurnId": {
      "type": [
        "string",
        "null"
      ]
    },
    "messages": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SessionMessage"
      }
    },
    "lastEventSeq": {
      "type": "integer",
      "minimum": 0
    },
    "modelChanges": {
      "type": "array",
      "maxItems": 2000,
      "items": {
        "$ref": "#/$defs/SessionEvent"
      }
    },
    "rewinds": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/RewindRecord"
      },
      "description": "Reversible path overlays, including undone overlays."
    },
    "discarded": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SessionMessage"
      },
      "description": "Retained discarded messages for export and transcript display."
    },
    "rewindProposal": {
      "$ref": "#/$defs/RewindProposal"
    }
  }
}
```

### `chat.events`

**Stability:** experimental · since 1.6.0

**Served by:** core

Authenticated own direct-chat events. Identity is derived from the current principal. chat:read, chat:write or chat:delete scopes narrow roles and current agent object rights. Incognito transcripts stay in memory only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "afterSeq": {
      "type": "integer",
      "minimum": 0
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 500
    }
  },
  "required": [
    "sessionId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "events",
    "lastSeq",
    "running"
  ],
  "properties": {
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "events": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SessionEvent"
      }
    },
    "lastSeq": {
      "type": "integer",
      "minimum": 0
    },
    "running": {
      "type": "boolean"
    }
  }
}
```

### `chat.submit`

**Stability:** experimental · since 1.6.0

**Served by:** core

Authenticated own direct-chat submit. Identity is derived from the current principal. chat:read, chat:write or chat:delete scopes narrow roles and current agent object rights. Incognito transcripts stay in memory only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "text": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64000
    },
    "wait": {
      "type": "boolean"
    },
    "idempotencyKey": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "resumeAfterSeq": {
      "type": "integer",
      "minimum": 1,
      "maximum": 9007199254740991,
      "description": "Resume an existing turn only with its retained original idempotency key; never starts a new turn."
    }
  },
  "required": [
    "sessionId",
    "text"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "turnId",
    "messageId",
    "state"
  ],
  "properties": {
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "turnId": {
      "type": "string"
    },
    "messageId": {
      "type": "string"
    },
    "state": {
      "enum": [
        "running",
        "completed",
        "failed"
      ]
    },
    "reply": {
      "type": "string"
    },
    "error": {
      "type": "string"
    }
  }
}
```

### `chat.update`

**Stability:** experimental · since 1.6.0

**Served by:** core

Authenticated own direct-chat update. Identity is derived from the current principal. chat:read, chat:write or chat:delete scopes narrow roles and current agent object rights. Incognito transcripts stay in memory only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "title": {
      "type": "string",
      "maxLength": 200
    },
    "pinned": {
      "type": "boolean"
    }
  },
  "required": [
    "sessionId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "session": {
      "$ref": "#/$defs/SessionRecord"
    }
  },
  "required": [
    "session"
  ]
}
```

### `chat.archive`

**Stability:** experimental · since 1.6.0

**Served by:** core

Authenticated own direct-chat archive. Identity is derived from the current principal. chat:read, chat:write or chat:delete scopes narrow roles and current agent object rights. Incognito transcripts stay in memory only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "sessionId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "session": {
      "$ref": "#/$defs/SessionRecord"
    }
  },
  "required": [
    "session"
  ]
}
```

### `chat.restore`

**Stability:** experimental · since 1.6.0

**Served by:** core

Authenticated own direct-chat restore. Identity is derived from the current principal. chat:read, chat:write or chat:delete scopes narrow roles and current agent object rights. Incognito transcripts stay in memory only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "sessionId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "session": {
      "$ref": "#/$defs/SessionRecord"
    }
  },
  "required": [
    "session"
  ]
}
```

### `chat.cancel`

**Stability:** experimental · since 1.6.0

**Served by:** core

Authenticated own direct-chat cancel. Identity is derived from the current principal. chat:read, chat:write or chat:delete scopes narrow roles and current agent object rights. Incognito transcripts stay in memory only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "sessionId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "turnId",
    "cancelled"
  ],
  "properties": {
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "turnId": {
      "type": [
        "string",
        "null"
      ]
    },
    "cancelled": {
      "type": "boolean"
    }
  }
}
```

### `chat.fork`

**Stability:** experimental · since 1.6.0

**Served by:** core

Authenticated own direct-chat fork. Identity is derived from the current principal. chat:read, chat:write or chat:delete scopes narrow roles and current agent object rights. Incognito transcripts stay in memory only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "title": {
      "type": "string",
      "maxLength": 200
    },
    "beforeSeq": {
      "type": "integer",
      "minimum": 0
    },
    "idempotencyKey": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "sessionId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "session": {
      "$ref": "#/$defs/SessionRecord"
    }
  },
  "required": [
    "session"
  ]
}
```

### `chat.delete`

**Stability:** experimental · since 1.6.0

**Served by:** core

Authenticated own direct-chat delete. Identity is derived from the current principal. chat:read, chat:write or chat:delete scopes narrow roles and current agent object rights. Incognito transcripts stay in memory only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "nonce": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "sessionId"
  ]
}
```

**result**

```json
{
  "oneOf": [
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "confirmation": {
          "type": "object",
          "additionalProperties": false,
          "properties": {
            "nonce": {
              "type": "string"
            },
            "expiresAt": {
              "type": "integer"
            }
          },
          "required": [
            "nonce",
            "expiresAt"
          ]
        }
      },
      "required": [
        "confirmation"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "purged": {
          "const": true
        },
        "tombstoneId": {
          "type": "string"
        },
        "messages": {
          "type": "integer",
          "minimum": 0
        }
      },
      "required": [
        "purged",
        "tombstoneId",
        "messages"
      ]
    }
  ]
}
```

### `chat.export`

**Stability:** experimental · since 1.6.0

**Served by:** core

Authenticated own direct-chat export. Identity is derived from the current principal. chat:read, chat:write or chat:delete scopes narrow roles and current agent object rights. Incognito transcripts stay in memory only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "sessionId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "session": {
      "$ref": "#/$defs/SessionRecord"
    },
    "messages": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SessionMessage"
      }
    },
    "rewinds": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/RewindRecord"
      },
      "description": "Reversible path overlays, including undone overlays."
    },
    "discarded": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SessionMessage"
      },
      "description": "Retained discarded messages for export and transcript display."
    }
  },
  "required": [
    "session",
    "messages"
  ]
}
```

### `chat.model.get`

**Stability:** experimental · since 1.7.0

**Served by:** core

The authenticated person's own direct chat: its model profile and reasoning choice, and the profiles it may pick with the reasoning levels each offers. Identity is derived from the current principal, never sent. chat:read scope and current agent read right. Incognito chats are answered from memory.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "sessionId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "profile",
    "defaultProfile",
    "reasoning",
    "revision",
    "profiles"
  ],
  "properties": {
    "sessionId": {
      "type": "string"
    },
    "profile": {
      "description": "The chat's own choice; null: it routes like any chat without one (defaultProfile or task class).",
      "type": [
        "string",
        "null"
      ]
    },
    "defaultProfile": {
      "type": [
        "string",
        "null"
      ]
    },
    "reasoning": {
      "$ref": "#/$defs/ChatReasoningChoice"
    },
    "revision": {
      "type": "integer",
      "minimum": 0
    },
    "profiles": {
      "type": "array",
      "maxItems": 256,
      "items": {
        "$ref": "#/$defs/ChatModelOption"
      }
    }
  }
}
```

### `chat.model.set`

**Stability:** experimental · since 1.7.0

**Served by:** core

Sets the model profile and reasoning choice of the authenticated person's own idle direct chat (durable or incognito; incognito keeps it in memory only). Applies from the next turn. expectedRevision is the revision chat.model.get returned (compare-and-swap; stale is E_CONFLICT stale-model-preview, a running turn E_CONFLICT session-busy). A profile locked by “Only local models” is E_DENIED local-only, an unknown one E_NOT_AVAILABLE model-profile-unavailable. reasoning absent keeps the stored choice; default clears it (the provider decides). effectiveReasoning is the level the primary model will use; adjusted marks a substitution by the nearest supported level. People only (chat:write scope, agent use right).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "profile",
    "expectedRevision"
  ],
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "profile": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "reasoning": {
      "$ref": "#/$defs/ChatReasoningChoice"
    },
    "expectedRevision": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "profile",
    "previousProfile",
    "reasoning",
    "effectiveReasoning",
    "adjusted",
    "revision"
  ],
  "properties": {
    "sessionId": {
      "type": "string"
    },
    "profile": {
      "type": "string"
    },
    "previousProfile": {
      "type": [
        "string",
        "null"
      ]
    },
    "reasoning": {
      "$ref": "#/$defs/ChatReasoningChoice"
    },
    "effectiveReasoning": {
      "$ref": "#/$defs/ChatReasoningChoice"
    },
    "adjusted": {
      "type": "boolean"
    },
    "revision": {
      "type": "integer",
      "minimum": 0
    },
    "warning": {
      "const": "cache-rebuild-cost-prefixes-preserved"
    },
    "costHint": {
      "description": "The chosen level is high or above and higher than before: more output tokens are billed per answer.",
      "const": "reasoning-cost-higher"
    }
  }
}
```

### `jobs.create`

**Stability:** experimental · since 1.6.0

**Served by:** core

Human-only user-job create. Current agent.manage rights are required; system and engine jobs are immutable. Editing changes runAs to the editor, never to a requested third person.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "name": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "prompt": {
      "type": "string",
      "minLength": 1,
      "maxLength": 4000
    },
    "schedule": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "cron",
        "timezone"
      ],
      "properties": {
        "cron": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "timezone": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      }
    },
    "enabled": {
      "type": "boolean"
    },
    "deliveryTarget": {
      "type": "string",
      "maxLength": 64,
      "description": "Own validated delivery target; empty disables delivery."
    }
  },
  "required": [
    "name",
    "agentId",
    "prompt",
    "schedule",
    "enabled"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "job"
  ],
  "properties": {
    "job": {
      "$ref": "#/$defs/UserJob"
    }
  }
}
```

### `jobs.update`

**Stability:** experimental · since 1.6.0

**Served by:** core

Human-only user-job update. Current agent.manage rights are required; system and engine jobs are immutable. Editing changes runAs to the editor, never to a requested third person.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "name": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "prompt": {
      "type": "string",
      "minLength": 1,
      "maxLength": 4000
    },
    "schedule": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "cron",
        "timezone"
      ],
      "properties": {
        "cron": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "timezone": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      }
    },
    "enabled": {
      "type": "boolean"
    },
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "deliveryTarget": {
      "type": "string",
      "maxLength": 64,
      "description": "Own validated delivery target; empty disables delivery."
    }
  },
  "required": [
    "id"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "job"
  ],
  "properties": {
    "job": {
      "$ref": "#/$defs/UserJob"
    }
  }
}
```

### `jobs.delete`

**Stability:** experimental · since 1.6.0

**Served by:** core

Human-only user-job delete. Current agent.manage rights are required; system and engine jobs are immutable. Editing changes runAs to the editor, never to a requested third person.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "confirm": {
      "const": true
    }
  },
  "required": [
    "id",
    "confirm"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "deleted"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "deleted": {
      "const": true
    }
  }
}
```

### `voice.status`

**Stability:** experimental · since 1.6.0

**Served by:** core

Voice V3: voice.status. Reads are available to all five human roles; writes require Owner/Admin. Agents may read only their own override. Realtime and download events are connection-bound. E_VOICE_BUDGET identifies the overflowing feature; E_VOICE_LICENSE requires explicit licence acceptance; E_VOICE_UNAVAILABLE reports runtime/model unavailability.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {},
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "available": {
      "type": "boolean"
    },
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
    "activeSessions": {
      "type": "integer",
      "minimum": 0
    },
    "budgetMs": {
      "type": "integer",
      "minimum": 0
    }
  },
  "required": [
    "available",
    "language",
    "profile",
    "activeSessions",
    "budgetMs"
  ]
}
```

### `voice.agent.override.get`

**Stability:** experimental · since 1.6.0

**Served by:** core

Voice V3: voice.agent.override.get. Reads are available to all five human roles; writes require Owner/Admin. Agents may read only their own override. Realtime and download events are connection-bound. E_VOICE_BUDGET identifies the overflowing feature; E_VOICE_LICENSE requires explicit licence acceptance; E_VOICE_UNAVAILABLE reports runtime/model unavailability.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    }
  },
  "required": [
    "agentId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    },
    "override": {
      "oneOf": [
        {
          "$ref": "#/$defs/VoiceOverride"
        },
        {
          "type": "null"
        }
      ]
    },
    "effective": {
      "$ref": "#/$defs/VoiceRealtimeProfile"
    }
  },
  "required": [
    "agentId",
    "override",
    "effective"
  ]
}
```

### `voice.agent.override.set`

**Stability:** experimental · since 1.6.0

**Served by:** core

Voice V3: voice.agent.override.set. Reads are available to all five human roles; writes require Owner/Admin. Agents may read only their own override. Realtime and download events are connection-bound. E_VOICE_BUDGET identifies the overflowing feature; E_VOICE_LICENSE requires explicit licence acceptance; E_VOICE_UNAVAILABLE reports runtime/model unavailability.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    },
    "override": {
      "$ref": "#/$defs/VoiceOverride"
    }
  },
  "required": [
    "agentId",
    "override"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    },
    "override": {
      "oneOf": [
        {
          "$ref": "#/$defs/VoiceOverride"
        },
        {
          "type": "null"
        }
      ]
    },
    "effective": {
      "$ref": "#/$defs/VoiceRealtimeProfile"
    }
  },
  "required": [
    "agentId",
    "override",
    "effective"
  ]
}
```

### `voice.agent.override.clear`

**Stability:** experimental · since 1.6.0

**Served by:** core

Voice V3: voice.agent.override.clear. Reads are available to all five human roles; writes require Owner/Admin. Agents may read only their own override. Realtime and download events are connection-bound. E_VOICE_BUDGET identifies the overflowing feature; E_VOICE_LICENSE requires explicit licence acceptance; E_VOICE_UNAVAILABLE reports runtime/model unavailability.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    }
  },
  "required": [
    "agentId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    },
    "override": {
      "oneOf": [
        {
          "$ref": "#/$defs/VoiceOverride"
        },
        {
          "type": "null"
        }
      ]
    },
    "effective": {
      "$ref": "#/$defs/VoiceRealtimeProfile"
    }
  },
  "required": [
    "agentId",
    "override",
    "effective"
  ]
}
```

### `voice.session.create`

**Stability:** experimental · since 1.6.0

**Served by:** core

D110 server-side voice session broker. Requires a person with agent use rights and an authenticated T2+ surface. Parent kind, billing path, region and provider terms acceptance come from providers.openaiVoice. Returns no credential. Delegation defaults to client.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    },
    "provider": {
      "enum": [
        "openai:realtime",
        "openai:gpt-live"
      ]
    },
    "model": {
      "type": "string",
      "minLength": 1,
      "maxLength": 200
    },
    "transport": {
      "enum": [
        "webrtc",
        "websocket",
        "sip"
      ]
    },
    "sdp": {
      "type": "string",
      "minLength": 1,
      "maxLength": 131072
    }
  },
  "required": [
    "agentId",
    "provider",
    "model",
    "transport"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1
    },
    "sdpAnswer": {
      "type": "string"
    }
  },
  "required": [
    "sessionId"
  ]
}
```

### `voice.realtime.start`

**Stability:** experimental · since 1.6.0

**Served by:** core

Voice V3: voice.realtime.start. Reads are available to all five human roles; writes require Owner/Admin. Agents may read only their own override. Realtime and download events are connection-bound. E_VOICE_BUDGET identifies the overflowing feature; E_VOICE_LICENSE requires explicit licence acceptance; E_VOICE_UNAVAILABLE reports runtime/model unavailability.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    },
    "chatSessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "agentId",
    "chatSessionId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "state": {
      "enum": [
        "running"
      ]
    }
  },
  "required": [
    "sessionId",
    "state"
  ]
}
```

### `voice.realtime.stop`

**Stability:** experimental · since 1.6.0

**Served by:** core

Voice V3: voice.realtime.stop. Reads are available to all five human roles; writes require Owner/Admin. Agents may read only their own override. Realtime and download events are connection-bound. E_VOICE_BUDGET identifies the overflowing feature; E_VOICE_LICENSE requires explicit licence acceptance; E_VOICE_UNAVAILABLE reports runtime/model unavailability.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "sessionId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "state": {
      "enum": [
        "stopped"
      ]
    }
  },
  "required": [
    "sessionId",
    "state"
  ]
}
```

### `voice.models.list`

**Stability:** experimental · since 1.6.0

**Served by:** core

Voice V3: voice.models.list. Reads are available to all five human roles; writes require Owner/Admin. Agents may read only their own override. Realtime and download events are connection-bound. E_VOICE_BUDGET identifies the overflowing feature; E_VOICE_LICENSE requires explicit licence acceptance; E_VOICE_UNAVAILABLE reports runtime/model unavailability.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {},
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "models": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/VoiceModel"
      }
    }
  },
  "required": [
    "models"
  ]
}
```

### `voice.models.install`

**Stability:** experimental · since 1.6.0

**Served by:** core

Voice V3: voice.models.install. Reads are available to all five human roles; writes require Owner/Admin. Agents may read only their own override. Realtime and download events are connection-bound. E_VOICE_BUDGET identifies the overflowing feature; E_VOICE_LICENSE requires explicit licence acceptance; E_VOICE_UNAVAILABLE reports runtime/model unavailability.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "modelId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "licenseAccepted": {
      "type": "boolean"
    }
  },
  "required": [
    "modelId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "model": {
      "$ref": "#/$defs/VoiceModel"
    }
  },
  "required": [
    "model"
  ]
}
```

### `voice.language.list`

**Stability:** experimental · since 1.6.0

**Served by:** core

Voice V3: voice.language.list. Reads are available to all five human roles; writes require Owner/Admin. Agents may read only their own override. Realtime and download events are connection-bound. E_VOICE_BUDGET identifies the overflowing feature; E_VOICE_LICENSE requires explicit licence acceptance; E_VOICE_UNAVAILABLE reports runtime/model unavailability.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    }
  },
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "languages": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/VoiceLanguage"
      }
    }
  },
  "required": [
    "languages"
  ]
}
```

### `voice.language.get`

**Stability:** experimental · since 1.6.0

**Served by:** core

Voice V3: voice.language.get. Reads are available to all five human roles; writes require Owner/Admin. Agents may read only their own override. Realtime and download events are connection-bound. E_VOICE_BUDGET identifies the overflowing feature; E_VOICE_LICENSE requires explicit licence acceptance; E_VOICE_UNAVAILABLE reports runtime/model unavailability.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    }
  },
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "language": {
      "type": "string",
      "minLength": 1,
      "maxLength": 16
    },
    "profile": {
      "$ref": "#/$defs/VoiceProfileName"
    }
  },
  "required": [
    "language",
    "profile"
  ]
}
```

### `voice.language.set`

**Stability:** experimental · since 1.6.0

**Served by:** core

Voice V3: voice.language.set. Reads are available to all five human roles; writes require Owner/Admin. Agents may read only their own override. Realtime and download events are connection-bound. E_VOICE_BUDGET identifies the overflowing feature; E_VOICE_LICENSE requires explicit licence acceptance; E_VOICE_UNAVAILABLE reports runtime/model unavailability.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "language": {
      "type": "string",
      "minLength": 1,
      "maxLength": 16
    },
    "profile": {
      "$ref": "#/$defs/VoiceProfileName"
    },
    "acceptLicences": {
      "type": "array",
      "uniqueItems": true,
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 128
      }
    },
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    }
  },
  "required": [
    "language",
    "profile"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "ok": {
      "const": true
    },
    "downloading": {
      "type": "boolean"
    }
  },
  "required": [
    "ok",
    "downloading"
  ]
}
```

### `voice.realtime.profile.get`

**Stability:** experimental · since 1.6.0

**Served by:** core

Voice V3: voice.realtime.profile.get. Reads are available to all five human roles; writes require Owner/Admin. Agents may read only their own override. Realtime and download events are connection-bound. E_VOICE_BUDGET identifies the overflowing feature; E_VOICE_LICENSE requires explicit licence acceptance; E_VOICE_UNAVAILABLE reports runtime/model unavailability.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    }
  },
  "required": []
}
```

**result**

```json
{
  "$ref": "#/$defs/VoiceRealtimeProfile"
}
```

### `voice.realtime.profile.set`

**Stability:** experimental · since 1.6.0

**Served by:** core

Voice V3: voice.realtime.profile.set. Reads are available to all five human roles; writes require Owner/Admin. Agents may read only their own override. Realtime and download events are connection-bound. E_VOICE_BUDGET identifies the overflowing feature; E_VOICE_LICENSE requires explicit licence acceptance; E_VOICE_UNAVAILABLE reports runtime/model unavailability.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "enabled": {
      "type": "boolean"
    },
    "endpointingMs": {
      "type": "integer",
      "minimum": 200,
      "maximum": 2000
    },
    "speculative": {
      "type": "boolean"
    },
    "ackSound": {
      "type": "boolean"
    },
    "features": {
      "$ref": "#/$defs/VoiceFeatures"
    },
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    }
  },
  "required": [
    "enabled",
    "endpointingMs",
    "speculative",
    "ackSound",
    "features"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/VoiceRealtimeProfile"
}
```

### `voice.metrics.get`

**Stability:** experimental · since 1.6.0

**Served by:** core

Voice V3: voice.metrics.get. Reads are available to all five human roles; writes require Owner/Admin. Agents may read only their own override. Realtime and download events are connection-bound. E_VOICE_BUDGET identifies the overflowing feature; E_VOICE_LICENSE requires explicit licence acceptance; E_VOICE_UNAVAILABLE reports runtime/model unavailability.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    }
  },
  "required": []
}
```

**result**

```json
{
  "$ref": "#/$defs/VoiceMetrics"
}
```

### `project.column.list`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board column.list. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  },
  "required": [
    "projectId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "columns": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/BoardColumn"
      }
    }
  },
  "required": [
    "columns"
  ]
}
```

### `project.column.create`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board column.create. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "title": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "titleKey": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "wipLimit": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 1
    },
    "position": {
      "type": "integer",
      "minimum": 0,
      "maximum": 1000000000
    }
  },
  "required": [
    "projectId"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/BoardColumn"
}
```

### `project.column.update`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board column.update. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "columnId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "title": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "titleKey": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "wipLimit": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 1
    }
  },
  "required": [
    "projectId",
    "columnId"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/BoardColumn"
}
```

### `project.column.move`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board column.move. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "columnId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "position": {
      "type": "integer",
      "minimum": 0,
      "maximum": 1000000000
    }
  },
  "required": [
    "projectId",
    "columnId",
    "position"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/BoardColumn"
}
```

### `project.column.delete`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board column.delete. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "columnId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "targetColumnId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "overrideWip": {
      "type": "boolean"
    }
  },
  "required": [
    "projectId",
    "columnId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "deleted": {
      "type": "boolean"
    }
  },
  "required": [
    "deleted"
  ]
}
```

### `project.card.list`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board card.list. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "columnId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "assignee": {
      "$ref": "#/$defs/BoardActor"
    },
    "label": {
      "type": "string",
      "maxLength": 64
    },
    "text": {
      "type": "string",
      "maxLength": 4096
    },
    "archived": {
      "type": "boolean"
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 100
    },
    "cursor": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2048
    }
  },
  "required": [
    "projectId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "cards": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/BoardCard"
      }
    },
    "nextCursor": {
      "type": [
        "string",
        "null"
      ]
    }
  },
  "required": [
    "cards",
    "nextCursor"
  ]
}
```

### `project.card.get`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board card.get. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "cardId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  },
  "required": [
    "projectId",
    "cardId"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/BoardCard"
}
```

### `project.card.create`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board card.create. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "title": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "description": {
      "type": "string",
      "maxLength": 65536
    },
    "labels": {
      "type": "array",
      "maxItems": 32,
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 64
      }
    },
    "priority": {
      "type": "string",
      "enum": [
        "none",
        "low",
        "normal",
        "high",
        "urgent"
      ]
    },
    "dueAt": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    },
    "links": {
      "type": "array",
      "maxItems": 64,
      "items": {
        "$ref": "#/$defs/BoardLink"
      }
    },
    "columnId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "position": {
      "type": "integer",
      "minimum": 0,
      "maximum": 1000000000
    },
    "overrideWip": {
      "type": "boolean"
    }
  },
  "required": [
    "projectId",
    "title",
    "columnId"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/BoardCard"
}
```

### `project.card.update`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board card.update. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "cardId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "title": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "description": {
      "type": "string",
      "maxLength": 65536
    },
    "labels": {
      "type": "array",
      "maxItems": 32,
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 64
      }
    },
    "priority": {
      "type": "string",
      "enum": [
        "none",
        "low",
        "normal",
        "high",
        "urgent"
      ]
    },
    "dueAt": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    },
    "links": {
      "type": "array",
      "maxItems": 64,
      "items": {
        "$ref": "#/$defs/BoardLink"
      }
    }
  },
  "required": [
    "projectId",
    "cardId"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/BoardCard"
}
```

### `project.card.move`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board card.move. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "cardId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "columnId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "position": {
      "type": "integer",
      "minimum": 0,
      "maximum": 1000000000
    },
    "overrideWip": {
      "type": "boolean"
    }
  },
  "required": [
    "projectId",
    "cardId",
    "columnId"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/BoardCard"
}
```

### `project.card.assign`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board card.assign. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "cardId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "assignee": {
      "$ref": "#/$defs/BoardActor"
    }
  },
  "required": [
    "projectId",
    "cardId",
    "assignee"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/BoardCard"
}
```

### `project.card.unassign`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board card.unassign. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "cardId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "assignee": {
      "$ref": "#/$defs/BoardActor"
    }
  },
  "required": [
    "projectId",
    "cardId",
    "assignee"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/BoardCard"
}
```

### `project.card.archive`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board card.archive. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "cardId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  },
  "required": [
    "projectId",
    "cardId"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/BoardCard"
}
```

### `project.card.unarchive`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board card.unarchive. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "cardId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "overrideWip": {
      "type": "boolean"
    }
  },
  "required": [
    "projectId",
    "cardId"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/BoardCard"
}
```

### `project.card.comment.add`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board card.comment.add. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "cardId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "text": {
      "type": "string",
      "minLength": 1,
      "maxLength": 65536
    }
  },
  "required": [
    "projectId",
    "cardId",
    "text"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/BoardComment"
}
```

### `project.card.comment.list`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board card.comment.list. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "cardId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 100
    },
    "cursor": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2048
    }
  },
  "required": [
    "projectId",
    "cardId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "items": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/BoardComment"
      }
    },
    "nextCursor": {
      "type": [
        "string",
        "null"
      ]
    }
  },
  "required": [
    "items",
    "nextCursor"
  ]
}
```

### `project.card.activity.list`

**Stability:** experimental · since 1.6.0

**Served by:** core

Project board card.activity.list. Live stored membership and token scopes are enforced; WIP override requires project manage.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "cardId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 100
    },
    "cursor": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2048
    }
  },
  "required": [
    "projectId",
    "cardId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "items": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/BoardActivity"
      }
    },
    "nextCursor": {
      "type": [
        "string",
        "null"
      ]
    }
  },
  "required": [
    "items",
    "nextCursor"
  ]
}
```

### `admin.api.device.pair`

**Stability:** experimental · since 1.6.0

**Served by:** core

Private API-service pair operation over the core device store; never exposed through web RPC or WebMCP.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "name": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "platform": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64
    },
    "publicKey": {
      "type": "string",
      "maxLength": 4096
    },
    "pairedBy": {
      "type": "string",
      "maxLength": 128
    },
    "scope": {
      "type": "array",
      "maxItems": 128,
      "items": {
        "type": "string",
        "maxLength": 128
      }
    }
  },
  "required": [
    "name",
    "platform",
    "publicKey",
    "pairedBy",
    "scope"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "device": {
      "type": "object"
    }
  },
  "required": [
    "device"
  ]
}
```

### `admin.api.device.challenge`

**Stability:** experimental · since 1.6.0

**Served by:** core

Private API-service challenge operation over the core device store; never exposed through web RPC or WebMCP.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {},
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "challenge": {
      "type": "string"
    }
  },
  "required": [
    "challenge"
  ]
}
```

### `admin.api.device.prove`

**Stability:** experimental · since 1.6.0

**Served by:** core

Private API-service prove operation over the core device store; never exposed through web RPC or WebMCP.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^dev_[a-f0-9-]{36}$"
    },
    "publicKey": {
      "type": "string",
      "maxLength": 4096
    },
    "challenge": {
      "type": "string",
      "minLength": 43,
      "maxLength": 43,
      "pattern": "^[A-Za-z0-9_-]+$"
    },
    "signature": {
      "type": "string",
      "minLength": 86,
      "maxLength": 86,
      "pattern": "^[A-Za-z0-9_-]+$"
    }
  },
  "required": [
    "id",
    "publicKey",
    "challenge",
    "signature"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "device": {
      "type": "object"
    }
  },
  "required": [
    "device"
  ]
}
```

### `admin.api.device.announce`

**Stability:** experimental · since 1.6.0

**Served by:** core

Private API-service announce operation over the core device store; never exposed through web RPC or WebMCP.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "next": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "kind": {
          "enum": [
            "cert",
            "ca"
          ]
        },
        "pin": {
          "type": "string",
          "pattern": "^sha256:[A-Za-z0-9_-]{43}$"
        }
      },
      "required": [
        "kind",
        "pin"
      ]
    },
    "stagedAt": {
      "type": "integer",
      "minimum": 0
    }
  },
  "required": [
    "next",
    "stagedAt"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "announced": {
      "type": "boolean"
    }
  },
  "required": [
    "announced"
  ]
}
```

### `device.pair`

**Stability:** experimental · since 1.6.0

**Served by:** core

Person-bound desktop attach operation. Private admin.api operations require the API service credential; credentials never confer ambient owner authority.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "kind": {
      "const": "desktop"
    },
    "extensions": {
      "type": "boolean",
      "description": "Since 1.8.0: an explicit Owner/Admin request to enrol extensions.read and extensions.manage in this person-bound desktop grant; omission or false preserves the initial fixed scopes. Never inferred from role."
    },
    "imports": {
      "type": "boolean",
      "description": "Since 1.8.0: an explicit Owner/Admin request to enrol imports.read and imports.manage in this person-bound desktop grant. The server uses false when omitted. Never inferred from role or a native upload request."
    }
  },
  "required": [
    "kind"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "code": {
      "type": "string",
      "minLength": 1,
      "maxLength": 43
    },
    "kind": {
      "const": "desktop"
    },
    "expiresAt": {
      "type": "integer",
      "minimum": 0
    },
    "scopes": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 128
      }
    }
  },
  "required": [
    "code",
    "kind",
    "expiresAt",
    "scopes"
  ]
}
```

### `admin.api.desktop.redeem`

**Stability:** experimental · since 1.6.0

**Served by:** core

Person-bound desktop attach operation. Private admin.api operations require the API service credential; credentials never confer ambient owner authority.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "code": {
      "type": "string",
      "minLength": 1,
      "maxLength": 43
    },
    "kind": {
      "const": "desktop"
    },
    "name": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "publicKey": {
      "type": "string",
      "minLength": 1,
      "maxLength": 4096
    }
  },
  "required": [
    "code",
    "kind",
    "name",
    "publicKey"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "device": {
      "type": "object"
    },
    "token": {
      "type": "string",
      "minLength": 1,
      "maxLength": 43
    },
    "expiresAt": {
      "type": "integer",
      "minimum": 0
    }
  },
  "required": [
    "device",
    "token",
    "expiresAt"
  ]
}
```

### `admin.api.desktop.token`

**Stability:** experimental · since 1.6.0

**Served by:** core

Person-bound desktop attach operation. Private admin.api operations require the API service credential; credentials never confer ambient owner authority.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "token": {
      "type": "string",
      "minLength": 1,
      "maxLength": 43
    }
  },
  "required": [
    "token"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "deviceId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "scopes": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 128
      }
    },
    "expiresAt": {
      "type": "integer",
      "minimum": 0
    }
  },
  "required": [
    "deviceId",
    "userId",
    "scopes",
    "expiresAt"
  ]
}
```

### `admin.api.desktop.resolve`

**Stability:** experimental · since 1.6.0

**Served by:** core

Person-bound desktop attach operation. Private admin.api operations require the API service credential; credentials never confer ambient owner authority.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "deviceId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "deviceId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "deviceId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "scopes": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 128
      }
    },
    "expiresAt": {
      "type": "integer",
      "minimum": 0
    }
  },
  "required": [
    "deviceId",
    "userId",
    "scopes",
    "expiresAt"
  ]
}
```

### `device.list`

**Stability:** experimental · since 1.6.0

**Served by:** core

List paired devices, including revoked entries. Owner/Admin see all; other people see their own. Agents are always denied.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "devices"
  ],
  "properties": {
    "devices": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/Device"
      }
    }
  }
}
```

### `device.revoke`

**Stability:** experimental · since 1.6.0

**Served by:** core

Persist revocation and immediately close all live connections for this device. Owner/Admin or the stored pairedBy person; future handshakes with the key are denied.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^dev_[a-f0-9-]{36}$"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/Device"
}
```

### `device.rename`

**Stability:** experimental · since 1.6.0

**Served by:** core

Rename a device owned by the authenticated person (stored pairedBy); no administrator override. Agents are always denied.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "name"
  ],
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^dev_[a-f0-9-]{36}$"
    },
    "name": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/Device"
}
```

### `media.preferences.set`

**Stability:** experimental · since 1.5.0

**Served by:** core

Persistent metadata embedding preference. Call overrides agent overrides global; default off. Writes need settings or agent manage rights.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "embedMetadata": {
      "type": "boolean"
    }
  },
  "required": [
    "embedMetadata"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "global": {
      "type": "boolean"
    },
    "agents": {
      "type": "object",
      "additionalProperties": {
        "type": "boolean"
      }
    }
  },
  "required": [
    "global",
    "agents"
  ]
}
```

### `media.preferences.get`

**Stability:** experimental · since 1.5.0

**Served by:** core

Persistent metadata embedding preference. Call overrides agent overrides global; default off. Writes need settings or agent manage rights.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {},
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "global": {
      "type": "boolean"
    },
    "agents": {
      "type": "object",
      "additionalProperties": {
        "type": "boolean"
      }
    }
  },
  "required": [
    "global",
    "agents"
  ]
}
```

### `media.generate`

**Stability:** experimental · since 1.5.0

**Served by:** core

Queue image/video generate after RBAC, D109 and budget admission. Returns a durable job id.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "adapter": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "request": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "prompt": {
          "type": "string",
          "minLength": 1,
          "maxLength": 32000
        },
        "negativePrompt": {
          "type": "string",
          "maxLength": 32000
        },
        "n": {
          "type": "integer",
          "minimum": 1,
          "maximum": 10
        },
        "size": {
          "type": "object",
          "additionalProperties": false,
          "properties": {
            "width": {
              "type": "integer",
              "minimum": 1,
              "maximum": 8192
            },
            "height": {
              "type": "integer",
              "minimum": 1,
              "maximum": 8192
            }
          },
          "required": [
            "width",
            "height"
          ]
        },
        "format": {
          "enum": [
            "png",
            "jpeg",
            "webp"
          ]
        },
        "seed": {
          "type": "integer",
          "minimum": 0
        },
        "steps": {
          "type": "integer",
          "minimum": 1,
          "maximum": 1000
        },
        "guidance": {
          "type": "number"
        },
        "aspect": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "embedMetadata": {
          "type": "boolean"
        },
        "referenceIds": {
          "type": "array",
          "maxItems": 10,
          "items": {
            "type": "string",
            "pattern": "^[a-f0-9-]{36}$"
          }
        },
        "maskId": {
          "type": "string",
          "pattern": "^[a-f0-9-]{36}$"
        },
        "kind": {
          "enum": [
            "image",
            "video"
          ]
        },
        "durationSeconds": {
          "type": "number",
          "exclusiveMinimum": 0,
          "maximum": 600
        },
        "resolution": {
          "type": "string",
          "minLength": 1,
          "maxLength": 64
        },
        "fps": {
          "type": "integer",
          "minimum": 1,
          "maximum": 120
        },
        "audio": {
          "type": "boolean"
        },
        "videoFormat": {
          "enum": [
            "mp4",
            "webm",
            "mov"
          ]
        },
        "referenceVideoId": {
          "type": "string",
          "pattern": "^[a-f0-9-]{36}$"
        }
      },
      "required": [
        "prompt"
      ]
    },
    "kind": {
      "enum": [
        "image",
        "video"
      ]
    }
  },
  "required": [
    "agentId",
    "request"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "jobId": {
      "type": "string",
      "pattern": "^[a-f0-9-]{36}$"
    }
  },
  "required": [
    "jobId"
  ]
}
```

### `media.edit`

**Stability:** experimental · since 1.5.0

**Served by:** core

Queue image/video edit after RBAC, D109 and budget admission. Returns a durable job id.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "adapter": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "request": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "prompt": {
          "type": "string",
          "minLength": 1,
          "maxLength": 32000
        },
        "negativePrompt": {
          "type": "string",
          "maxLength": 32000
        },
        "n": {
          "type": "integer",
          "minimum": 1,
          "maximum": 10
        },
        "size": {
          "type": "object",
          "additionalProperties": false,
          "properties": {
            "width": {
              "type": "integer",
              "minimum": 1,
              "maximum": 8192
            },
            "height": {
              "type": "integer",
              "minimum": 1,
              "maximum": 8192
            }
          },
          "required": [
            "width",
            "height"
          ]
        },
        "format": {
          "enum": [
            "png",
            "jpeg",
            "webp"
          ]
        },
        "seed": {
          "type": "integer",
          "minimum": 0
        },
        "steps": {
          "type": "integer",
          "minimum": 1,
          "maximum": 1000
        },
        "guidance": {
          "type": "number"
        },
        "aspect": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "embedMetadata": {
          "type": "boolean"
        },
        "referenceIds": {
          "type": "array",
          "maxItems": 10,
          "items": {
            "type": "string",
            "pattern": "^[a-f0-9-]{36}$"
          }
        },
        "maskId": {
          "type": "string",
          "pattern": "^[a-f0-9-]{36}$"
        },
        "kind": {
          "enum": [
            "image",
            "video"
          ]
        },
        "durationSeconds": {
          "type": "number",
          "exclusiveMinimum": 0,
          "maximum": 600
        },
        "resolution": {
          "type": "string",
          "minLength": 1,
          "maxLength": 64
        },
        "fps": {
          "type": "integer",
          "minimum": 1,
          "maximum": 120
        },
        "audio": {
          "type": "boolean"
        },
        "videoFormat": {
          "enum": [
            "mp4",
            "webm",
            "mov"
          ]
        },
        "referenceVideoId": {
          "type": "string",
          "pattern": "^[a-f0-9-]{36}$"
        }
      },
      "required": [
        "prompt"
      ]
    },
    "kind": {
      "enum": [
        "image",
        "video"
      ]
    }
  },
  "required": [
    "agentId",
    "request"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "jobId": {
      "type": "string",
      "pattern": "^[a-f0-9-]{36}$"
    }
  },
  "required": [
    "jobId"
  ]
}
```

### `media.job.get`

**Stability:** experimental · since 1.5.0

**Served by:** core

Read or cancel an authorized agent media job; never expose reference bytes or credentials.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^[a-f0-9-]{36}$"
    }
  },
  "required": [
    "id"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `media.job.cancel`

**Stability:** experimental · since 1.5.0

**Served by:** core

Read or cancel an authorized agent media job; never expose reference bytes or credentials.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^[a-f0-9-]{36}$"
    }
  },
  "required": [
    "id"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "cancelled": {
      "type": "boolean"
    }
  },
  "required": [
    "cancelled"
  ]
}
```

### `media.job.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

List only jobs readable by this principal.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  },
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "jobs": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": true
      }
    }
  },
  "required": [
    "jobs"
  ]
}
```

### `media.output.get`

**Stability:** experimental · since 1.5.0

**Served by:** core

Get a private manifest and optionally a bounded base64 file or 4 MiB range; video fields include measured duration, dimensions, FPS, audio and poster.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^[a-f0-9-]{36}$"
    },
    "file": {
      "type": "integer",
      "minimum": 0
    },
    "offset": {
      "type": "integer",
      "minimum": 0
    },
    "length": {
      "type": "integer",
      "minimum": 1,
      "maximum": 4194304
    }
  },
  "required": [
    "id"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "manifest": {
      "type": "object",
      "additionalProperties": true
    },
    "data": {
      "type": "string"
    },
    "mimeType": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "canShare": {
      "type": "boolean"
    },
    "nextOffset": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    },
    "totalBytes": {
      "type": "integer",
      "minimum": 0
    }
  },
  "required": [
    "manifest",
    "canShare"
  ]
}
```

### `media.output.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

List visible output manifests, filtered by agent, adapter and creation date.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "adapter": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "after": {
      "type": "integer",
      "minimum": 0
    },
    "before": {
      "type": "integer",
      "minimum": 0
    }
  },
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "outputs": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": true
      }
    }
  },
  "required": [
    "outputs"
  ]
}
```

### `media.output.delete`

**Stability:** experimental · since 1.5.0

**Served by:** core

Delete an output after object authorization.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^[a-f0-9-]{36}$"
    }
  },
  "required": [
    "id"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "deleted": {
      "type": "boolean"
    }
  },
  "required": [
    "deleted"
  ]
}
```

### `media.adapters.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

Discover configured adapter capabilities; secrets are never returned.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {},
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "adapters": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": true
      }
    }
  },
  "required": [
    "adapters"
  ]
}
```

### `project.create`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authenticated project create using ADR-007 object rights.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "name": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  },
  "required": [
    "name"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `project.get`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authenticated project get using ADR-007 object rights.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "projectId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `project.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authenticated project list using ADR-007 object rights.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {},
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projects": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": true
      }
    }
  },
  "required": [
    "projects"
  ]
}
```

### `project.update`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authenticated project update using ADR-007 object rights.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "name": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  },
  "required": [
    "projectId",
    "name"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `project.archive`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authenticated project archive using ADR-007 object rights.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "projectId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `project.member.add`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authenticated project member.add using ADR-007 object rights.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "role": {
      "enum": [
        "member",
        "lead",
        "worker",
        "reviewer"
      ]
    }
  },
  "required": [
    "projectId",
    "userId",
    "role"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `project.member.remove`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authenticated project member.remove using ADR-007 object rights.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "projectId",
    "userId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `project.member.role`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authenticated project member.role using ADR-007 object rights.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "role": {
      "enum": [
        "member",
        "lead",
        "worker",
        "reviewer"
      ]
    }
  },
  "required": [
    "projectId",
    "userId",
    "role"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `project.agent.add`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authenticated project agent.add using ADR-007 object rights.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "agentId": {
      "$ref": "#/$defs/DelegationTargetId"
    }
  },
  "required": [
    "projectId",
    "agentId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `project.agent.remove`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authenticated project agent.remove using ADR-007 object rights.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "agentId": {
      "$ref": "#/$defs/DelegationTargetId"
    }
  },
  "required": [
    "projectId",
    "agentId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `task.complete`

**Stability:** experimental · since 1.5.0

**Served by:** core

Complete an assigned coding card after sandboxed verifiers and exact-tree review. Human project leads may override with an audited note.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1
    },
    "cardId": {
      "type": "string",
      "minLength": 1
    },
    "overrideNote": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2000
    }
  },
  "required": [
    "projectId",
    "cardId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `collab.session.replay`

**Stability:** experimental · since 1.5.0

**Served by:** core

Replay a redacted delegation session; current project membership is required.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "traceId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "spanId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "traceId",
    "spanId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `collab.trace.get`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authorized collaboration trace.get; previews are redacted by the existing port.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "traceId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "traceId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `collab.trace.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authorized collaboration trace.list; previews are redacted by the existing port.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "projectId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "traces": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": true
      }
    }
  },
  "required": [
    "traces"
  ]
}
```

### `collab.chain.cancel`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authorized collaboration chain.cancel; previews are redacted by the existing port.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "traceId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "traceId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "cancelled": {
      "type": "boolean"
    }
  },
  "required": [
    "cancelled"
  ]
}
```

### `identity.link.request`

**Stability:** experimental · since 1.5.0

**Served by:** core

Human-only link.request; self or authenticated administrator, codes revealed only once.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "humanId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "channel": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "channel"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "code": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "expiresAt": {
      "type": "integer",
      "minimum": 0
    }
  },
  "required": [
    "id",
    "code",
    "expiresAt"
  ]
}
```

### `identity.link.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

Human-only link.list; self or authenticated administrator, codes revealed only once.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "humanId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "links": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": true
      }
    },
    "pairings": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": true
      }
    },
    "humanId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "links",
    "pairings",
    "humanId"
  ]
}
```

### `identity.link.approve`

**Stability:** experimental · since 1.5.0

**Served by:** core

Human-only link.approve; self or authenticated administrator, codes revealed only once.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "pairingId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "pairingId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `identity.link.decline`

**Stability:** experimental · since 1.5.0

**Served by:** core

Human-only link.decline; self or authenticated administrator, codes revealed only once.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "pairingId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "pairingId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `identity.link.remove`

**Stability:** experimental · since 1.5.0

**Served by:** core

Human-only link.remove; self or authenticated administrator, codes revealed only once.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "linkId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "linkId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `identity.principals`

**Stability:** experimental · since 1.5.0

**Served by:** core

Human-only principals; self or authenticated administrator, codes revealed only once.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "humanId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "humanId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "principals": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 128
      }
    }
  },
  "required": [
    "humanId",
    "principals"
  ]
}
```

### `bridge.hello`

**Stability:** experimental · since 1.25.0 · **deprecated** since 1.25.0, removal not before the 0.1 cut (P4-90); use none: the bridge exists only while the legacy TypeScript core runs behind the Rust front door (Phase 4, plan §2.4); docs/phase4/bridge.md lists every bridge method and the package that removes it

**Served by:** bridge

Phase 4 (P4-10): the bridge's handshake and probe. Served by the Rust front door to the legacy-core principal only, that is a connection that authenticated with `core.auth { token: <run/core-legacy.token> }`; any other caller gets E_DENIED reason=bridge-principal, and the legacy-core principal may call nothing but bridge.* methods. Returns the front door's identity, which the legacy core reports as its own.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "rpc",
    "instanceId",
    "pid"
  ],
  "properties": {
    "rpc": {
      "type": "string"
    },
    "instanceId": {
      "type": "string"
    },
    "pid": {
      "type": "integer"
    }
  }
}
```

### `bridge.shadow.compare`

**Stability:** experimental · since 1.28.0 · **deprecated** since 1.28.0, removal not before the 0.1 cut (P4-90); use none: the legacy core is the only sender during the shadow comparison

**Served by:** bridge

Effect-free comparison of captured egress or policy facts. Served only on the authenticated legacy-core link when the internal shadow switch is enabled.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "kind",
    "revision",
    "facts"
  ],
  "properties": {
    "kind": {
      "type": "string",
      "enum": [
        "egress",
        "policy"
      ]
    },
    "revision": {
      "type": "string",
      "pattern": "^[a-f0-9]{16}$"
    },
    "facts": {
      "type": "object"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "revision",
    "decision"
  ],
  "properties": {
    "revision": {
      "type": "string",
      "pattern": "^[a-f0-9]{16}$"
    },
    "decision": {
      "type": "object"
    }
  }
}
```

### `bridge.secret.preload`

**Stability:** experimental · since 1.27.0 · **deprecated** since 1.27.0, removal not before the 0.1 cut (P4-90); use none: the bridge exists only while the legacy TypeScript core runs behind the Rust front door (Phase 4, plan §2.4); docs/phase4/bridge.md lists every bridge method and the package that removes it

**Served by:** bridge

Phase 4 (P4-20 flip B1): the secret store behind the bridge. Served by the Rust front door to the legacy-core principal only, on the bridge endpoint (`run/core-bridge.sock`), while the front door owns the secret store. The start-up preload (`preloadRedaction`): the front door reads every value once, and the answer always carries the whole snapshot (`effects.preloaded`) for the legacy core's own redaction registry. It is also how the legacy core asks for the effects after an error. No audit record and no lease, as in the store. `service` is the keyring service the legacy core derives from its home; when it is not the front door's, the two would look at different entries, and the call is refused (`E_STORAGE`, reason `storage`).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "service"
  ],
  "properties": {
    "service": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "effects"
  ],
  "properties": {
    "effects": {
      "$ref": "#/$defs/BridgeSecretEffects"
    }
  }
}
```

### `bridge.secret.status`

**Stability:** experimental · since 1.27.0 · **deprecated** since 1.27.0, removal not before the 0.1 cut (P4-90); use none: the bridge exists only while the legacy TypeScript core runs behind the Rust front door (Phase 4, plan §2.4); docs/phase4/bridge.md lists every bridge method and the package that removes it

**Served by:** bridge

Phase 4 (P4-20 flip B1): the secret store behind the bridge. Served by the Rust front door to the legacy-core principal only, on the bridge endpoint (`run/core-bridge.sock`), while the front door owns the secret store. `status(principal)` of the store. `activeLeases` counts the leases the front door holds itself; the legacy core adds the ones it holds.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "principal"
  ],
  "properties": {
    "principal": {
      "$ref": "#/$defs/BridgeSecretPrincipal"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "status",
    "effects"
  ],
  "properties": {
    "status": {
      "$ref": "#/$defs/SecretStatus"
    },
    "effects": {
      "$ref": "#/$defs/BridgeSecretEffects"
    }
  }
}
```

### `bridge.secret.list`

**Stability:** experimental · since 1.27.0 · **deprecated** since 1.27.0, removal not before the 0.1 cut (P4-90); use none: the bridge exists only while the legacy TypeScript core runs behind the Rust front door (Phase 4, plan §2.4); docs/phase4/bridge.md lists every bridge method and the package that removes it

**Served by:** bridge

Phase 4 (P4-20 flip B1): the secret store behind the bridge. Served by the Rust front door to the legacy-core principal only, on the bridge endpoint (`run/core-bridge.sock`), while the front door owns the secret store. `list(principal)` of the store.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "principal"
  ],
  "properties": {
    "principal": {
      "$ref": "#/$defs/BridgeSecretPrincipal"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "secrets",
    "effects"
  ],
  "properties": {
    "secrets": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SecretMeta"
      }
    },
    "effects": {
      "$ref": "#/$defs/BridgeSecretEffects"
    }
  }
}
```

### `bridge.secret.set`

**Stability:** experimental · since 1.27.0 · **deprecated** since 1.27.0, removal not before the 0.1 cut (P4-90); use none: the bridge exists only while the legacy TypeScript core runs behind the Rust front door (Phase 4, plan §2.4); docs/phase4/bridge.md lists every bridge method and the package that removes it

**Served by:** bridge

Phase 4 (P4-20 flip B1): the secret store behind the bridge. Served by the Rust front door to the legacy-core principal only, on the bridge endpoint (`run/core-bridge.sock`), while the front door owns the secret store. `set(principal, name, value, description)` of the store. The value travels to the front door here; nothing of the call is logged.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "principal",
    "name",
    "value"
  ],
  "properties": {
    "principal": {
      "$ref": "#/$defs/BridgeSecretPrincipal"
    },
    "name": {
      "type": "string",
      "description": "The secret's name as the caller gave it. The store checks it and answers `invalid-name`; the bridge does not."
    },
    "value": {
      "type": "string"
    },
    "description": {
      "type": "string"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "secret",
    "effects"
  ],
  "properties": {
    "secret": {
      "$ref": "#/$defs/SecretMeta"
    },
    "effects": {
      "$ref": "#/$defs/BridgeSecretEffects"
    }
  }
}
```

### `bridge.secret.describe`

**Stability:** experimental · since 1.27.0 · **deprecated** since 1.27.0, removal not before the 0.1 cut (P4-90); use none: the bridge exists only while the legacy TypeScript core runs behind the Rust front door (Phase 4, plan §2.4); docs/phase4/bridge.md lists every bridge method and the package that removes it

**Served by:** bridge

Phase 4 (P4-20 flip B1): the secret store behind the bridge. Served by the Rust front door to the legacy-core principal only, on the bridge endpoint (`run/core-bridge.sock`), while the front door owns the secret store. `describe(principal, name, description)` of the store.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "principal",
    "name",
    "description"
  ],
  "properties": {
    "principal": {
      "$ref": "#/$defs/BridgeSecretPrincipal"
    },
    "name": {
      "type": "string",
      "description": "The secret's name as the caller gave it. The store checks it and answers `invalid-name`; the bridge does not."
    },
    "description": {
      "type": "string"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "secret",
    "effects"
  ],
  "properties": {
    "secret": {
      "$ref": "#/$defs/SecretMeta"
    },
    "effects": {
      "$ref": "#/$defs/BridgeSecretEffects"
    }
  }
}
```

### `bridge.secret.meta`

**Stability:** experimental · since 1.27.0 · **deprecated** since 1.27.0, removal not before the 0.1 cut (P4-90); use none: the bridge exists only while the legacy TypeScript core runs behind the Rust front door (Phase 4, plan §2.4); docs/phase4/bridge.md lists every bridge method and the package that removes it

**Served by:** bridge

Phase 4 (P4-20 flip B1): the secret store behind the bridge. Served by the Rust front door to the legacy-core principal only, on the bridge endpoint (`run/core-bridge.sock`), while the front door owns the secret store. `meta(principal, name)` of the store: the metadata, audited as `secret.get`.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "principal",
    "name"
  ],
  "properties": {
    "principal": {
      "$ref": "#/$defs/BridgeSecretPrincipal"
    },
    "name": {
      "type": "string",
      "description": "The secret's name as the caller gave it. The store checks it and answers `invalid-name`; the bridge does not."
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "secret",
    "effects"
  ],
  "properties": {
    "secret": {
      "$ref": "#/$defs/SecretMeta"
    },
    "effects": {
      "$ref": "#/$defs/BridgeSecretEffects"
    }
  }
}
```

### `bridge.secret.reveal`

**Stability:** experimental · since 1.27.0 · **deprecated** since 1.27.0, removal not before the 0.1 cut (P4-90); use none: the bridge exists only while the legacy TypeScript core runs behind the Rust front door (Phase 4, plan §2.4); docs/phase4/bridge.md lists every bridge method and the package that removes it

**Served by:** bridge

Phase 4 (P4-20 flip B1): the secret store behind the bridge. Served by the Rust front door to the legacy-core principal only, on the bridge endpoint (`run/core-bridge.sock`), while the front door owns the secret store. `reveal(principal, name)` of the store: the metadata and the value, audited as `secret.reveal` before the value is read.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "principal",
    "name"
  ],
  "properties": {
    "principal": {
      "$ref": "#/$defs/BridgeSecretPrincipal"
    },
    "name": {
      "type": "string",
      "description": "The secret's name as the caller gave it. The store checks it and answers `invalid-name`; the bridge does not."
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "secret",
    "value",
    "effects"
  ],
  "properties": {
    "secret": {
      "$ref": "#/$defs/SecretMeta"
    },
    "value": {
      "type": "string"
    },
    "effects": {
      "$ref": "#/$defs/BridgeSecretEffects"
    }
  }
}
```

### `bridge.secret.delete`

**Stability:** experimental · since 1.27.0 · **deprecated** since 1.27.0, removal not before the 0.1 cut (P4-90); use none: the bridge exists only while the legacy TypeScript core runs behind the Rust front door (Phase 4, plan §2.4); docs/phase4/bridge.md lists every bridge method and the package that removes it

**Served by:** bridge

Phase 4 (P4-20 flip B1): the secret store behind the bridge. Served by the Rust front door to the legacy-core principal only, on the bridge endpoint (`run/core-bridge.sock`), while the front door owns the secret store. `delete(principal, name)` of the store.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "principal",
    "name"
  ],
  "properties": {
    "principal": {
      "$ref": "#/$defs/BridgeSecretPrincipal"
    },
    "name": {
      "type": "string",
      "description": "The secret's name as the caller gave it. The store checks it and answers `invalid-name`; the bridge does not."
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "removed",
    "effects"
  ],
  "properties": {
    "removed": {
      "type": "boolean",
      "const": true
    },
    "effects": {
      "$ref": "#/$defs/BridgeSecretEffects"
    }
  }
}
```

### `bridge.secret.lease`

**Stability:** experimental · since 1.27.0 · **deprecated** since 1.27.0, removal not before the 0.1 cut (P4-90); use none: the bridge exists only while the legacy TypeScript core runs behind the Rust front door (Phase 4, plan §2.4); docs/phase4/bridge.md lists every bridge method and the package that removes it

**Served by:** bridge

Phase 4 (P4-20 flip B1): the secret store behind the bridge. Served by the Rust front door to the legacy-core principal only, on the bridge endpoint (`run/core-bridge.sock`), while the front door owns the secret store. `lease(principal, name, { purpose, profileId, ttlMs })` of the store, handed out: the front door gates, records (`secret.lease`) and reads as for any lease, gives the lease its id and its expiry, and does not keep it. The legacy core holds it, answers `readLease` and `revokeLease` itself, and is told in `effects` what makes it void.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "principal",
    "name",
    "purpose",
    "profileId"
  ],
  "properties": {
    "principal": {
      "$ref": "#/$defs/BridgeSecretPrincipal"
    },
    "name": {
      "type": "string",
      "description": "The secret's name as the caller gave it. The store checks it and answers `invalid-name`; the bridge does not."
    },
    "purpose": {
      "type": "string"
    },
    "profileId": {
      "type": "string"
    },
    "ttlMs": {
      "type": "number",
      "description": "As the caller gave it; the store checks it and answers `invalid-ttl`."
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "lease",
    "effects"
  ],
  "properties": {
    "lease": {
      "$ref": "#/$defs/BridgeSecretLease"
    },
    "effects": {
      "$ref": "#/$defs/BridgeSecretEffects"
    }
  }
}
```

### `legacy.account.changed`

**Stability:** experimental · since 1.27.0 · **deprecated** since 1.27.0, removal not before the 0.1 cut (P4-90); use none: the bridge exists only while the legacy TypeScript core runs behind the Rust front door (Phase 4, plan §2.4); docs/phase4/bridge.md lists every bridge method and the package that removes it

**Served by:** bridge

Phase 4 (P4-12 flip A2): the first `legacy.*` method, served by the legacy core (core-legacy) to the Rust front door only, on the front door's own control link, that is the one connection that authenticated with `core.auth.frontDoor.caller = "front-door"`; on every other connection, and on a TypeScript core that does not run behind a front door, the method does not exist (method-not-found), and the front door never relays a `legacy.*` request of a client. The front door calls it after it has committed a change of a person's role or status itself (`user.role.set`, `user.disable`, `user.enable`): `rights` asks for the `api.account.changed` notification the TypeScript handler sends to the API service connections, `learning` for the learner's reconcile that follows the TypeScript handler. Nothing is authorized or stored by this call.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "userId",
    "rights",
    "learning"
  ],
  "properties": {
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "rights": {
      "type": "boolean"
    },
    "learning": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

### `legacy.redaction.changes`

**Stability:** experimental · since 1.27.0 · **deprecated** since 1.27.0, removal not before the 0.1 cut (P4-90); use none: the bridge exists only while the legacy TypeScript core runs behind the Rust front door (Phase 4, plan §2.4); docs/phase4/bridge.md lists every bridge method and the package that removes it

**Served by:** bridge

Phase 4 (P4-20 flip A): the redaction feed. Served by the legacy core (core-legacy) to the Rust front door only, on the front door's own control link, as every `legacy.*` method; on every other connection, and on a TypeScript core that does not run behind a front door, the method does not exist (method-not-found). The front door calls it to learn every value the legacy core's redaction registry masks, so that it masks its own log lines and the records of a native `logs.query` with the same set. A long poll: the answer holds the changes of the registry after `after` in their order, each a value under `secret` (the key name keeps it out of every recording that hides by key name) and whether a name or a group holds it now (`pinned`); with nothing new the legacy core waits up to `waitMs`. `after` also acknowledges: the legacy core forgets the changes up to it. `epoch` names the journal the numbers belong to: the empty string asks for a new one, and an `epoch` the legacy core does not know (or a journal it had to drop) is answered with a new epoch that starts at 1 with the whole registry, which the front door takes as a replacement of what it held. `next` is the number of the last change in the answer (or `after` when there is none); `more` says that further changes are waiting and the next call should follow at once. An answer stays under `maxBytes` of values, and always carries at least one change when there is one. No answer of this method is ever written to a log by either side.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "epoch",
    "after",
    "waitMs",
    "maxBytes"
  ],
  "properties": {
    "epoch": {
      "type": "string",
      "maxLength": 64
    },
    "after": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "waitMs": {
      "type": "integer",
      "minimum": 0,
      "maximum": 25000
    },
    "maxBytes": {
      "type": "integer",
      "minimum": 1024,
      "maximum": 2097152
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "epoch",
    "next",
    "secrets",
    "more"
  ],
  "properties": {
    "epoch": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64
    },
    "next": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "secrets": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "secret",
          "pinned"
        ],
        "properties": {
          "secret": {
            "type": "string",
            "minLength": 1
          },
          "pinned": {
            "type": "boolean"
          }
        }
      }
    },
    "more": {
      "type": "boolean"
    }
  }
}
```

### `legacy.secret.changed`

**Stability:** experimental · since 1.27.0 · **deprecated** since 1.27.0, removal not before the 0.1 cut (P4-90); use none: the bridge exists only while the legacy TypeScript core runs behind the Rust front door (Phase 4, plan §2.4); docs/phase4/bridge.md lists every bridge method and the package that removes it

**Served by:** bridge

Phase 4 (P4-20 flip B2): the front door changed the secret store it owns without the legacy core asking (a native `secret.set` or `secret.delete`, or a native call that left other effects). Served by the legacy core (core-legacy) to the Rust front door only, on the front door's own control link, as every `legacy.*` method; on every other connection, and on a TypeScript core that does not run behind a front door or holds the store itself, the method does not exist (method-not-found). With `name`: the leases of that name the legacy core holds are void, `secret` (the value of a set; absent for a delete) is registered in its redaction registry, and its listeners for changes are told. With or without `name`: the legacy core fetches what the store has left for it over the bridge (`bridge.secret.preload`), after it answered. The front door waits for the answer before it answers its own caller. The value travels under `secret`, the one key of this link that holds values; neither side logs it. Authorizes and stores nothing.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^(?:[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}|ext:[a-z0-9][a-z0-9._-]{0,63}:[A-Za-z][A-Za-z0-9_]{0,63})$"
    },
    "secret": {
      "type": "string",
      "minLength": 1,
      "maxLength": 65536,
      "description": "The value `name` has now. Only with `name` (without one it is ignored); absent when the name was deleted."
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

### `core.auth`

**Stability:** stable · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "token"
  ],
  "properties": {
    "token": {
      "type": "string",
      "minLength": 60,
      "maxLength": 64
    },
    "api": {
      "$ref": "#/$defs/ApiDelegation"
    },
    "engine": {
      "$ref": "#/$defs/EngineDelegation"
    },
    "frontDoor": {
      "$ref": "#/$defs/FrontDoorLink"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "contract",
    "rpc",
    "instanceId",
    "pid"
  ],
  "properties": {
    "contract": {
      "type": "string"
    },
    "rpc": {
      "type": "string"
    },
    "instanceId": {
      "type": "string"
    },
    "pid": {
      "type": "integer"
    },
    "capabilities": {
      "$ref": "#/$defs/Capabilities"
    },
    "apiPrincipal": {
      "oneOf": [
        {
          "$ref": "#/$defs/ApiPrincipal"
        },
        {
          "type": "null"
        }
      ]
    }
  }
}
```

### `core.status`

**Stability:** stable · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "$ref": "#/$defs/CoreStatus"
}
```

### `core.shutdown`

**Stability:** stable · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "budgetMs": {
      "type": "integer",
      "minimum": 0,
      "maximum": 120000
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "accepted"
  ],
  "properties": {
    "accepted": {
      "const": true
    }
  }
}
```

### `core.adopt`

**Stability:** experimental · since 1.2.0

**Served by:** core

Called by a supervisor on a running core to adopt it. nonce is the current content of run/supervisor.token; the connection it succeeds on becomes the core's lifeline.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "nonce"
  ],
  "properties": {
    "nonce": {
      "type": "string",
      "minLength": 64,
      "maxLength": 64
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "status"
  ],
  "properties": {
    "status": {
      "$ref": "#/$defs/CoreStatus"
    }
  }
}
```

### `memory.recall`

**Stability:** stable · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId",
    "query"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "sessionKey": {
      "$ref": "#/$defs/SessionKey"
    },
    "query": {
      "type": "string",
      "minLength": 1,
      "maxLength": 32768
    },
    "budget": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "softMs": {
          "type": "integer",
          "minimum": 1,
          "description": "advisory: the engine applies its construction-time recall.* values; hardMs is enforced by the core"
        },
        "hardMs": {
          "type": "integer",
          "minimum": 1
        },
        "capChars": {
          "type": "integer",
          "minimum": 1,
          "description": "advisory: the engine applies its construction-time recall.* values; hardMs is enforced by the core"
        }
      }
    },
    "joined": {
      "type": "boolean",
      "default": false
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "blocks",
    "capChars",
    "degraded",
    "timing",
    "deferrals"
  ],
  "properties": {
    "blocks": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ContextBlock"
      }
    },
    "capChars": {
      "type": [
        "number",
        "null"
      ],
      "description": "null encodes the engine's Infinity (uncapped join)"
    },
    "degraded": {
      "oneOf": [
        {
          "$ref": "#/$defs/Degraded"
        },
        {
          "type": "null"
        }
      ]
    },
    "trace": {
      "type": "object"
    },
    "timing": {
      "$ref": "#/$defs/RecallTiming"
    },
    "deferrals": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/Deferral"
      }
    },
    "joined": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "text",
        "deferrals"
      ],
      "properties": {
        "text": {
          "type": "string"
        },
        "deferrals": {
          "type": "array",
          "items": {
            "$ref": "#/$defs/Deferral"
          }
        }
      }
    }
  }
}
```

### `memory.capture`

**Stability:** stable · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId",
    "messages"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "sessionKey": {
      "$ref": "#/$defs/SessionKey"
    },
    "runId": {
      "type": "string"
    },
    "messages": {
      "type": "array",
      "minItems": 1,
      "maxItems": 64,
      "items": {
        "$ref": "#/$defs/Message"
      }
    },
    "wait": {
      "type": "boolean",
      "default": true,
      "description": "true: await done (bounded by waitMs); false: return the handle id only"
    },
    "waitMs": {
      "type": "integer",
      "minimum": 1,
      "maximum": 120000,
      "default": 60000
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "acceptedAt"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "acceptedAt": {
      "type": "integer"
    },
    "stored": {
      "type": "integer"
    },
    "skipped": {
      "type": "integer"
    },
    "reason": {
      "type": "string"
    },
    "pending": {
      "type": "boolean"
    }
  }
}
```

### `memory.checkpoint`

**Stability:** experimental · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId",
    "reason"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "reason": {
      "enum": [
        "compaction",
        "session-end",
        "shutdown",
        "manual"
      ]
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "reason",
    "digest",
    "written"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "reason": {
      "type": "string"
    },
    "digest": {
      "type": "string"
    },
    "written": {
      "type": "boolean"
    }
  }
}
```

### `memory.list`

**Stability:** experimental · since 1.0.0

**Served by:** core

 targetUserId reads user-scope data only through a live audited Break-Glass grant; not available on write methods.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "topic": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2000
    },
    "since": {
      "type": "integer",
      "minimum": 0
    },
    "until": {
      "type": "integer",
      "minimum": 0
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 100
    },
    "targetUserId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "items",
    "truncated"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "items": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/MemoryCard"
      }
    },
    "truncated": {
      "type": "boolean"
    },
    "degraded": {
      "$ref": "#/$defs/Degraded"
    }
  }
}
```

### `memory.show`

**Stability:** experimental · since 1.0.0

**Served by:** core

 targetUserId reads user-scope data only through a live audited Break-Glass grant; not available on write methods.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId",
    "id"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "id": {
      "$ref": "#/$defs/MemoryId"
    },
    "targetUserId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "card"
  ],
  "properties": {
    "card": {
      "$ref": "#/$defs/MemoryCard"
    },
    "degraded": {
      "$ref": "#/$defs/Degraded"
    }
  }
}
```

### `memory.forget`

**Stability:** experimental · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId",
    "id"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "id": {
      "$ref": "#/$defs/MemoryId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "archived",
    "tombstoneId",
    "alreadyForgotten"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "archived": {
      "type": "boolean"
    },
    "tombstoneId": {
      "type": [
        "string",
        "null"
      ]
    },
    "alreadyForgotten": {
      "type": "boolean"
    }
  }
}
```

### `memory.correct`

**Stability:** experimental · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId",
    "id",
    "text"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "id": {
      "$ref": "#/$defs/MemoryId"
    },
    "text": {
      "type": "string",
      "minLength": 1,
      "maxLength": 8000
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "archived"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "archived": {
      "const": true
    }
  }
}
```

### `memory.sensitivity.clear`

**Stability:** experimental · since 1.9.0

**Served by:** core

Clear a specific sensitivity category or all sensitivity categories from a memory card.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/MemoryId"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "category": {
      "type": "string",
      "enum": [
        "health",
        "financial",
        "credential",
        "identity",
        "personal"
      ]
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "cleared",
    "remaining"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "cleared": {
      "type": "boolean"
    },
    "remaining": {
      "type": "array",
      "items": {
        "type": "string",
        "enum": [
          "health",
          "financial",
          "credential",
          "identity",
          "personal"
        ]
      }
    }
  }
}
```

### `memory.sensitivity.get`

**Stability:** experimental · since 1.9.0

**Served by:** core

Get the sensitivity categories and source for a memory card.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/MemoryId"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "categories"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "categories": {
      "type": "array",
      "items": {
        "type": "string",
        "enum": [
          "health",
          "financial",
          "credential",
          "identity",
          "personal"
        ]
      }
    },
    "source": {
      "type": "string",
      "enum": [
        "rule",
        "manual",
        "model"
      ]
    },
    "updatedAt": {
      "type": "number"
    }
  }
}
```

### `memory.sensitivity.set`

**Stability:** experimental · since 1.9.0

**Served by:** core

Mark sensitivity categories (health, financial, credential, identity, personal) on a memory card.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "categories"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/MemoryId"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "categories": {
      "type": "array",
      "items": {
        "type": "string",
        "enum": [
          "health",
          "financial",
          "credential",
          "identity",
          "personal"
        ]
      }
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "categories",
    "updated"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "categories": {
      "type": "array",
      "items": {
        "type": "string",
        "enum": [
          "health",
          "financial",
          "credential",
          "identity",
          "personal"
        ]
      }
    },
    "source": {
      "type": "string",
      "enum": [
        "rule",
        "manual",
        "model"
      ]
    },
    "updated": {
      "type": "boolean"
    }
  }
}
```

### `memory.share`

**Stability:** experimental · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId",
    "id",
    "target"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "id": {
      "$ref": "#/$defs/MemoryId"
    },
    "target": {
      "enum": [
        "workspace",
        "user"
      ]
    },
    "allowSensitive": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sourceId",
    "sharedId",
    "target"
  ],
  "properties": {
    "sourceId": {
      "type": "string"
    },
    "sharedId": {
      "type": "string"
    },
    "target": {
      "enum": [
        "workspace",
        "user"
      ]
    }
  }
}
```

### `memory.state`

**Stability:** experimental · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "cards",
    "tombstones",
    "archiveDir"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "cards": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "agentPrivate",
        "workspace",
        "user"
      ],
      "properties": {
        "agentPrivate": {
          "type": [
            "integer",
            "null"
          ],
          "minimum": 0
        },
        "workspace": {
          "type": [
            "integer",
            "null"
          ],
          "minimum": 0
        },
        "user": {
          "type": [
            "integer",
            "null"
          ],
          "minimum": 0
        }
      }
    },
    "tombstones": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    },
    "archiveDir": {
      "type": "string"
    },
    "degraded": {
      "$ref": "#/$defs/Degraded"
    }
  }
}
```

### `memory.propose`

**Stability:** experimental · since 1.1.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId",
    "sharedId",
    "text"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "sharedId": {
      "$ref": "#/$defs/MemoryId"
    },
    "text": {
      "type": "string",
      "minLength": 1,
      "maxLength": 8000
    },
    "note": {
      "type": "string",
      "maxLength": 500
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "proposalId",
    "sharedId",
    "sharerAgentId"
  ],
  "properties": {
    "proposalId": {
      "type": "string"
    },
    "sharedId": {
      "type": "string"
    },
    "sharerAgentId": {
      "type": "string"
    }
  }
}
```

### `memory.curation.list`

**Stability:** experimental · since 1.6.0

**Served by:** core

Human curation queue (Engine contract 1.17.0). Separate from D31 memory.proposals.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 100
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "items",
    "truncated"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "items": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/MemoryCurationRecord"
      }
    },
    "truncated": {
      "type": "boolean"
    }
  }
}
```

### `memory.curation.resolve`

**Stability:** experimental · since 1.6.0

**Served by:** core

Human keep/drop of a visible Neo curation record. Never accepts caller identity in params.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "id",
    "action"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 200
    },
    "action": {
      "enum": [
        "keep",
        "drop"
      ]
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "id",
    "status"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "id": {
      "type": "string"
    },
    "status": {
      "enum": [
        "promoted",
        "demoted"
      ]
    }
  }
}
```

### `memory.proposals.list`

**Stability:** experimental · since 1.1.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "status": {
      "$ref": "#/$defs/MemoryProposalStatus"
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 100
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "items",
    "truncated",
    "unreadable"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "items": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/MemoryProposal"
      }
    },
    "truncated": {
      "type": "boolean"
    },
    "unreadable": {
      "type": "integer",
      "minimum": 0
    },
    "degraded": {
      "$ref": "#/$defs/Degraded"
    }
  }
}
```

### `memory.proposals.accept`

**Stability:** experimental · since 1.1.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId",
    "proposalId"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "proposalId": {
      "$ref": "#/$defs/MemoryId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "proposalId",
    "id",
    "sourceId"
  ],
  "properties": {
    "proposalId": {
      "type": "string"
    },
    "id": {
      "type": "string"
    },
    "sourceId": {
      "type": "string"
    }
  }
}
```

### `memory.proposals.reject`

**Stability:** experimental · since 1.1.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId",
    "proposalId"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "proposalId": {
      "$ref": "#/$defs/MemoryId"
    },
    "note": {
      "type": "string",
      "maxLength": 500
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "proposalId",
    "status"
  ],
  "properties": {
    "proposalId": {
      "type": "string"
    },
    "status": {
      "const": "rejected"
    }
  }
}
```

### `model.memory.status`

**Stability:** experimental · since 1.7.0

**Served by:** core

The embedding and reranker models the running memory engine was built with (engine.embedding and engine.reranker, or the harness defaults multilingual-e5-small and the BGE reranker), and whether another embedding model can still be written: embeddingSwitch is allowed while the memory store holds no table and migration-required afterwards (plur1bus memory reembed). A reranker holds no stored data and can change at any time. Authenticated Owner/Admin only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {},
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "embedding",
    "reranker",
    "embeddingSwitch"
  ],
  "properties": {
    "capabilities": {
      "description": "Selected-model support, independent of installed encoders or ffmpeg.",
      "x-since": "1.20.0",
      "$ref": "#/$defs/MediaCapabilities"
    },
    "encoders": {
      "description": "Verified encoder metadata only. An empty array reports no verified encoder installation; it does not imply the selected model lacks media support. No private paths.",
      "x-since": "1.20.0",
      "type": "array",
      "maxItems": 3,
      "items": {
        "$ref": "#/$defs/MediaEncoderStatus"
      }
    },
    "embedding": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "provider",
        "model",
        "dimensions",
        "configured"
      ],
      "properties": {
        "provider": {
          "type": "string"
        },
        "model": {
          "type": "string"
        },
        "dimensions": {
          "type": "integer",
          "minimum": 1
        },
        "configured": {
          "type": "boolean",
          "description": "engine.embedding names a provider or a local model; false while the harness default runs."
        }
      }
    },
    "reranker": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "provider"
      ],
      "properties": {
        "provider": {
          "type": "string"
        },
        "model": {
          "type": "string"
        }
      }
    },
    "embeddingSwitch": {
      "enum": [
        "allowed",
        "migration-required"
      ]
    }
  }
}
```

### `model.licence.confirm`

**Stability:** experimental · since 1.6.0

**Served by:** core

Persisted audited model licence confirm; authenticated Owner/Admin only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "model": {
      "type": "string",
      "enum": [
        "jinaai/jina-embeddings-v3",
        "jinaai/jina-embeddings-v5-text-nano",
        "jinaai/jina-embeddings-v5-text-nano-retrieval",
        "jinaai/jina-reranker-v2-base-multilingual"
      ]
    },
    "accepted": {
      "const": true
    }
  },
  "required": [
    "model",
    "accepted"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "acceptance": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "who": {
          "type": "string"
        },
        "at": {
          "type": "string"
        },
        "licence": {
          "type": "string"
        },
        "model": {
          "type": "string"
        },
        "revision": {
          "type": "string"
        },
        "source": {
          "type": "string"
        }
      },
      "required": [
        "who",
        "at",
        "licence",
        "model",
        "revision",
        "source"
      ]
    }
  },
  "required": [
    "acceptance"
  ]
}
```

### `model.licence.list`

**Stability:** experimental · since 1.6.0

**Served by:** core

Persisted audited model licence list; authenticated Owner/Admin only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {},
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "acceptances": {
      "type": "array",
      "items": {
        "type": "object"
      }
    }
  },
  "required": [
    "acceptances"
  ]
}
```

### `model.licence.check`

**Stability:** experimental · since 1.6.0

**Served by:** core

Checks a set of config changes before config.set (the Harness API runs it for every config.set from the web): a non-commercial memory model needs the persisted licence confirmation (E_DENIED reason=model-licence-required), and a change of the engine embedding identity is refused while the memory store holds a table (E_CONFLICT reason=embedding-migration-required; use plur1bus memory reembed) or when the engine cannot load the model (E_INVALID_PARAMS reason=embedding-model-unavailable). Authenticated Owner/Admin only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "changes": {
      "type": "array",
      "maxItems": 200,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "properties": {
          "key": {
            "type": "string"
          },
          "value": {}
        },
        "required": [
          "key",
          "value"
        ]
      }
    }
  },
  "required": [
    "changes"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "ok": {
      "type": "boolean"
    }
  },
  "required": [
    "ok"
  ]
}
```

### `agent.create`

**Stability:** experimental · since 1.6.0

**Served by:** core

Create an agent using Config Schema validation; Owner/Admin people only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "idempotencyKey": {
      "type": "string",
      "minLength": 16,
      "maxLength": 128,
      "pattern": "^[A-Za-z0-9_-]+$"
    },
    "displayName": {},
    "skills": {},
    "name": {},
    "persona": {},
    "model": {},
    "memory": {},
    "rights": {},
    "channels": {}
  },
  "required": [
    "name"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "replayed": {
      "type": "boolean"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  },
  "required": [
    "agentId"
  ]
}
```

### `agent.validate`

**Stability:** experimental · since 1.6.0

**Served by:** core

Dry-run the create payload; field errors grouped by wizard step without mutation.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "idempotencyKey": {
      "type": "string",
      "minLength": 16,
      "maxLength": 128,
      "pattern": "^[A-Za-z0-9_-]+$"
    },
    "displayName": {},
    "skills": {},
    "name": {},
    "persona": {},
    "model": {},
    "memory": {},
    "rights": {},
    "channels": {}
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "valid": {
      "type": "boolean"
    },
    "errors": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "properties": {
          "step": {
            "enum": [
              "identity",
              "model",
              "rights"
            ]
          },
          "field": {
            "type": "string"
          },
          "message": {
            "type": "string"
          },
          "code": {
            "$ref": "#/$defs/ErrorCode"
          }
        },
        "required": [
          "step",
          "field",
          "message",
          "code"
        ]
      }
    }
  },
  "required": [
    "valid",
    "errors"
  ]
}
```

### `agent.import`

**Stability:** experimental · since 1.6.0

**Served by:** core

Verify and import an agent.export bundle, stripping secrets and bounding rights.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "bundle": {
      "type": "object"
    },
    "onConflict": {
      "enum": [
        "rename",
        "fail"
      ]
    }
  },
  "required": [
    "bundle"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "discardedRights": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  },
  "required": [
    "agentId",
    "discardedRights"
  ]
}
```

### `telemetry.cache.summary`

**Stability:** experimental · since 1.10.0

**Served by:** core

Prompt-cache telemetry (D120 H2-1): hit ratio per provider, agent and model from the budget ledger over a window ending now, and, for one session, the process-local per-model counters with cache-miss causes. Counts and ids only; never prompt content. Human-only; requires doctor.read.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "window": {
      "enum": [
        "24h",
        "7d"
      ],
      "description": "Ledger window ending now; default 24h"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "window",
    "since",
    "until",
    "providers",
    "session"
  ],
  "properties": {
    "window": {
      "enum": [
        "24h",
        "7d"
      ]
    },
    "since": {
      "type": "string",
      "format": "date-time"
    },
    "until": {
      "type": "string",
      "format": "date-time"
    },
    "providers": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/CacheLedgerRow"
      }
    },
    "session": {
      "anyOf": [
        {
          "$ref": "#/$defs/CacheSessionSummary"
        },
        {
          "type": "null"
        }
      ]
    }
  }
}
```

### `doctor.report`

**Stability:** experimental · since 1.6.0

**Served by:** core

Cached authoritative 1staid report, with provisioning categories lacking checks explicitly skipped. Human-only reads for all roles; refresh for Owner/Admin/Operator, at most once per 30 seconds (E_CONFLICT reason refresh-rate-limit). Free-form detail is never forwarded.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "refresh": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "generatedAt",
    "groups"
  ],
  "properties": {
    "generatedAt": {
      "type": "string",
      "format": "date-time"
    },
    "groups": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "title",
          "checks"
        ],
        "properties": {
          "id": {
            "type": "string"
          },
          "title": {
            "type": "string"
          },
          "checks": {
            "type": "array",
            "items": {
              "type": "object",
              "additionalProperties": false,
              "required": [
                "id",
                "status",
                "summary"
              ],
              "properties": {
                "id": {
                  "type": "string"
                },
                "status": {
                  "type": "string",
                  "enum": [
                    "ok",
                    "warn",
                    "fail",
                    "skipped"
                  ]
                },
                "summary": {
                  "type": "string"
                },
                "detail": {
                  "type": "string"
                },
                "repair": {
                  "type": "object",
                  "additionalProperties": false,
                  "required": [
                    "kind",
                    "label"
                  ],
                  "properties": {
                    "kind": {
                      "type": "string"
                    },
                    "label": {
                      "type": "string"
                    },
                    "command": {
                      "type": "string"
                    }
                  }
                }
              }
            }
          }
        }
      }
    }
  }
}
```

### `agent.activity.list`

**Stability:** experimental · since 1.6.0

**Served by:** core

Bounded in-process agent activity transitions, newest first. Human-only. Owner/Admin see all agents; other roles need use or manage rights. Restart, retention expiry or changed visibility invalidates cursors (E_INVALID_PARAMS reason bad-cursor).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "type": "string"
    },
    "since": {
      "type": "string",
      "format": "date-time"
    },
    "until": {
      "type": "string",
      "format": "date-time"
    },
    "kinds": {
      "type": "array",
      "items": {
        "type": "string",
        "enum": [
          "idle",
          "recalling",
          "capturing",
          "checkpointing",
          "dreaming",
          "consolidating",
          "maintenance"
        ]
      }
    },
    "cursor": {
      "type": "string",
      "maxLength": 8192
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 200,
      "default": 50
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "items"
  ],
  "properties": {
    "items": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "agentId",
          "activity"
        ],
        "properties": {
          "id": {
            "type": "string"
          },
          "agentId": {
            "type": "string"
          },
          "activity": {
            "$ref": "#/$defs/Activity"
          }
        }
      }
    },
    "nextCursor": {
      "type": "string"
    }
  }
}
```

### `agent.list`

**Stability:** experimental · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agents"
  ],
  "properties": {
    "agents": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "agentId",
          "open",
          "activity"
        ],
        "properties": {
          "agentId": {
            "$ref": "#/$defs/AgentId"
          },
          "open": {
            "type": "boolean"
          },
          "activity": {
            "$ref": "#/$defs/Activity"
          },
          "lifecycle": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "paused",
              "archived",
              "deleted"
            ],
            "properties": {
              "paused": {
                "type": "boolean"
              },
              "archived": {
                "type": "boolean"
              },
              "deleted": {
                "type": "boolean"
              }
            }
          }
        }
      }
    }
  }
}
```

### `agent.open`

**Stability:** experimental · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "open"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "open": {
      "const": true
    }
  }
}
```

### `agent.close`

**Stability:** experimental · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "open"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "open": {
      "const": false
    }
  }
}
```

### `agent.status`

**Stability:** experimental · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "open",
    "activity",
    "workspace"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "open": {
      "type": "boolean"
    },
    "activity": {
      "$ref": "#/$defs/Activity"
    },
    "workspace": {
      "type": "string"
    },
    "lastJobs": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/JobRun"
      }
    },
    "lifecycle": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "paused",
        "archived",
        "deleted"
      ],
      "properties": {
        "paused": {
          "type": "boolean"
        },
        "archived": {
          "type": "boolean"
        },
        "deleted": {
          "type": "boolean"
        }
      }
    }
  }
}
```

### `jobs.list`

**Stability:** experimental · since 1.0.0

**Served by:** core

Lists scheduled jobs, optionally filtered by kind.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "kind": {
      "enum": [
        "agent",
        "system",
        "user",
        "all"
      ],
      "description": "Filter jobs by kind. Defaults to 'agent'."
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "jobs"
  ],
  "properties": {
    "jobs": {
      "type": "array",
      "items": {
        "oneOf": [
          {
            "type": "object",
            "additionalProperties": true,
            "required": [
              "name",
              "needsLlm",
              "singleton"
            ],
            "properties": {
              "name": {
                "type": "string",
                "description": "The job name."
              },
              "needsLlm": {
                "type": "boolean"
              },
              "singleton": {
                "type": "boolean"
              },
              "phase": {
                "enum": [
                  "light",
                  "rem",
                  "deep"
                ]
              },
              "kind": {
                "enum": [
                  "agent",
                  "system"
                ],
                "description": "Whether the job is an agent job or a system job."
              },
              "schedule": {
                "type": "object",
                "additionalProperties": false,
                "required": [
                  "every",
                  "jitter"
                ],
                "description": "Cadence information for scheduled runs.",
                "properties": {
                  "every": {
                    "type": "integer",
                    "description": "Nominal interval between runs in milliseconds."
                  },
                  "jitter": {
                    "type": "number",
                    "description": "Fractional jitter applied to the interval."
                  }
                }
              },
              "nextRunAt": {
                "type": [
                  "integer",
                  "null"
                ],
                "description": "Epoch timestamp in milliseconds of next scheduled run, or null if unscheduled."
              }
            }
          },
          {
            "$ref": "#/$defs/UserJob"
          }
        ]
      }
    },
    "backgroundWork": {
      "$ref": "#/$defs/BackgroundWork"
    },
    "manageableAgents": {
      "type": "array",
      "description": "For kind user: live agent.manage targets for the authenticated person; the create/edit selector uses only these ids.",
      "items": {
        "$ref": "#/$defs/AgentId"
      }
    }
  }
}
```

### `jobs.run`

**Stability:** experimental · since 1.0.0

**Served by:** core

Runs a job immediately. agentId is required for agent jobs and refused for system jobs.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "job"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId",
      "description": "Target agent for agent jobs; required for agent jobs and refused for system jobs."
    },
    "job": {
      "type": "string",
      "description": "The job name to run (e.g. consolidate or models.scan)."
    },
    "dryRun": {
      "type": "boolean",
      "description": "If true, simulates the job without side effects."
    },
    "args": {
      "type": "object",
      "description": "Optional job-specific arguments."
    }
  }
}
```

**result**

```json
{
  "oneOf": [
    {
      "$ref": "#/$defs/JobRun"
    },
    {
      "$ref": "#/$defs/SystemJobRun"
    },
    {
      "$ref": "#/$defs/UserJobRun"
    }
  ]
}
```

### `jobs.history`

**Stability:** experimental · since 1.0.0

**Served by:** core

Returns past job execution records. When agentId is omitted, returns system job history; when provided, returns that agent's job history.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId",
      "description": "Target agent ID. Omit to query system jobs."
    },
    "job": {
      "type": "string",
      "description": "Filter by job name."
    },
    "since": {
      "type": "integer",
      "description": "Return runs finished at or after this millisecond epoch timestamp."
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 1000,
      "description": "Maximum number of recent runs to return (newest first)."
    },
    "kind": {
      "enum": [
        "agent",
        "system",
        "user",
        "all"
      ]
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runs"
  ],
  "properties": {
    "runs": {
      "type": "array",
      "items": {
        "oneOf": [
          {
            "$ref": "#/$defs/JobRun"
          },
          {
            "$ref": "#/$defs/SystemJobRun"
          },
          {
            "$ref": "#/$defs/UserJobRun"
          }
        ]
      }
    }
  }
}
```

### `dreams.status`

**Stability:** experimental · since 1.5.0

**Served by:** core

Dreaming status per agent and phase (ADR-009 Observability): schedule, next and last run from the ledger, breaker, importance accumulator, the diary file, and the scheduler counters. agentId omitted = every registered agent.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agents",
    "counters",
    "schemaVersion"
  ],
  "properties": {
    "agents": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "agentId",
          "phases",
          "diary"
        ],
        "properties": {
          "agentId": {
            "$ref": "#/$defs/AgentId"
          },
          "phases": {
            "type": "array",
            "items": {
              "$ref": "#/$defs/DreamPhaseStatus"
            }
          },
          "diary": {
            "oneOf": [
              {
                "type": "null"
              },
              {
                "type": "object",
                "additionalProperties": false,
                "required": [
                  "path",
                  "exists",
                  "bytes"
                ],
                "properties": {
                  "path": {
                    "type": "string"
                  },
                  "exists": {
                    "type": "boolean"
                  },
                  "bytes": {
                    "type": "integer"
                  }
                }
              }
            ]
          }
        }
      }
    },
    "counters": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "runs",
        "skips",
        "triggers",
        "breakerTrips",
        "reconciled"
      ],
      "properties": {
        "runs": {
          "type": "object",
          "additionalProperties": {
            "type": "integer"
          }
        },
        "skips": {
          "type": "object",
          "additionalProperties": {
            "type": "integer"
          }
        },
        "triggers": {
          "type": "object",
          "additionalProperties": {
            "type": "integer"
          }
        },
        "breakerTrips": {
          "type": "integer"
        },
        "reconciled": {
          "type": "integer"
        }
      }
    },
    "schemaVersion": {
      "type": "integer"
    }
  }
}
```

### `dreams.log`

**Stability:** experimental · since 1.5.0

**Served by:** core

Dream run ledger rows, newest first. With runId: that one row plus the text of its per-run log.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "phase": {
      "$ref": "#/$defs/DreamPhase"
    },
    "runId": {
      "type": "string"
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 1000
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runs"
  ],
  "properties": {
    "runs": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/DreamRun"
      }
    },
    "log": {
      "type": "string"
    }
  }
}
```

### `dreams.run`

**Stability:** experimental · since 1.5.0

**Served by:** core

Runs a dreaming phase now, under every guard except the cron gate (a disabled phase still runs on demand). The result is the ledger row, skips included. dryRun evaluates the guards and answers a plan without a ledger row.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "phase"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "phase": {
      "$ref": "#/$defs/DreamPhase"
    },
    "dryRun": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "oneOf": [
    {
      "$ref": "#/$defs/DreamRun"
    },
    {
      "$ref": "#/$defs/DreamPlan"
    }
  ]
}
```

### `dreams.schedule.get`

**Stability:** experimental · since 1.5.0

**Served by:** core

The three phase schedules of an agent.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "schedules"
  ],
  "properties": {
    "schedules": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/DreamSchedule"
      }
    }
  }
}
```

### `dreams.schedule.set`

**Stability:** experimental · since 1.5.0

**Served by:** core

Edits one phase schedule: cron (5 fields), IANA timezone, enabled. An invalid cron or timezone is E_INVALID_PARAMS and nothing is written.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "phase"
  ],
  "minProperties": 3,
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "phase": {
      "$ref": "#/$defs/DreamPhase"
    },
    "cron": {
      "type": "string",
      "minLength": 1,
      "maxLength": 200
    },
    "timezone": {
      "type": "string",
      "minLength": 1,
      "maxLength": 100
    },
    "enabled": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "schedule"
  ],
  "properties": {
    "schedule": {
      "$ref": "#/$defs/DreamSchedule"
    }
  }
}
```

### `dreams.enable`

**Stability:** experimental · since 1.5.0

**Served by:** core

Enables one phase schedule (its enable switch is never coupled to another setting).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "phase"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "phase": {
      "$ref": "#/$defs/DreamPhase"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "schedule"
  ],
  "properties": {
    "schedule": {
      "$ref": "#/$defs/DreamSchedule"
    }
  }
}
```

### `dreams.disable`

**Stability:** experimental · since 1.5.0

**Served by:** core

Disables one phase schedule; cron and importance triggers stop, run-now still works.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "phase"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "phase": {
      "$ref": "#/$defs/DreamPhase"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "schedule"
  ],
  "properties": {
    "schedule": {
      "$ref": "#/$defs/DreamSchedule"
    }
  }
}
```

### `dreams.learn.run`

**Stability:** experimental · since 1.23.0

**Served by:** core

Human-only shadow learning run. Owner-scoped evidence and existing public MemoryOps authorization; no automatic adoption.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "scope": {
      "enum": [
        "agent",
        "project",
        "installation"
      ]
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "scope",
    "agentId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "run": {
      "type": "object",
      "additionalProperties": true
    }
  },
  "required": [
    "run"
  ]
}
```

### `dreams.learn.status`

**Stability:** experimental · since 1.23.0

**Served by:** core

Human-only shadow learning status. Owner-scoped evidence and existing public MemoryOps authorization; no automatic adoption.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "scope": {
      "enum": [
        "agent",
        "project",
        "installation"
      ]
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "scope",
    "agentId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "status": {
      "type": "object",
      "additionalProperties": true
    }
  },
  "required": [
    "status"
  ]
}
```

### `dreams.learn.list`

**Stability:** experimental · since 1.23.0

**Served by:** core

Human-only shadow learning list. Owner-scoped evidence and existing public MemoryOps authorization; no automatic adoption.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "offset": {
      "type": "integer",
      "minimum": 0,
      "maximum": 1000000
    },
    "scope": {
      "enum": [
        "agent",
        "project",
        "installation"
      ]
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "scope",
    "agentId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "nextOffset": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    },
    "items": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": true
      }
    }
  },
  "required": [
    "nextOffset",
    "items"
  ]
}
```

### `dreams.learn.get`

**Stability:** experimental · since 1.23.0

**Served by:** core

Human-only shadow learning get. Owner-scoped evidence and existing public MemoryOps authorization; no automatic adoption.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "id"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "finding": {
      "type": "object",
      "additionalProperties": true
    },
    "evidence": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": true
      }
    },
    "prediction": {
      "type": [
        "object",
        "null"
      ],
      "additionalProperties": true
    },
    "contentHash": {
      "type": "string"
    },
    "action": {
      "anyOf": [
        {
          "type": "object",
          "additionalProperties": true
        },
        {
          "type": "null"
        }
      ]
    }
  },
  "required": [
    "prediction",
    "finding",
    "evidence",
    "contentHash",
    "action"
  ]
}
```

### `dreams.learn.decide`

**Stability:** experimental · since 1.23.0

**Served by:** core

Human-only shadow learning decide. Owner-scoped evidence and existing public MemoryOps authorization; no automatic adoption.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "contentHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "outcome": {
      "enum": [
        "accepted",
        "rejected"
      ]
    },
    "staleAction": {
      "enum": [
        "correct",
        "forget"
      ]
    }
  },
  "required": [
    "id",
    "contentHash",
    "outcome"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "status": {
      "enum": [
        "accepted",
        "rejected"
      ]
    },
    "receipt": {
      "type": "object",
      "additionalProperties": true
    }
  },
  "required": [
    "status"
  ]
}
```

### `dreams.learn.rollback`

**Stability:** experimental · since 1.23.0

**Served by:** core

Human-only shadow learning rollback. Owner-scoped evidence and existing public MemoryOps authorization; no automatic adoption.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "id"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "result": {
      "type": "object",
      "additionalProperties": true
    }
  },
  "required": [
    "result"
  ]
}
```

### `dreams.learn.calibration`

**Stability:** experimental · since 1.23.0

**Served by:** core

Human-only shadow learning calibration. Owner-scoped evidence and existing public MemoryOps authorization; no automatic adoption.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "scope": {
      "enum": [
        "agent",
        "project",
        "installation"
      ]
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "scope",
    "agentId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "record": {
      "type": "object",
      "additionalProperties": true
    }
  },
  "required": [
    "record"
  ]
}
```

### `dreams.diary`

**Stability:** experimental · since 1.6.0

**Served by:** core

The private engine-owned dreaming diary (DREAMS.md at the agent workspace root; A5 amendment to D15) of one agent. Owner or agent.manage; a viewer is denied. Text is redacted. Unlimited diary retention (ADR-009 Q7) is unchanged; this is a read.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "path",
    "exists",
    "bytes",
    "text",
    "truncated"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "path": {
      "oneOf": [
        {
          "type": "string"
        },
        {
          "type": "null"
        }
      ]
    },
    "exists": {
      "type": "boolean"
    },
    "bytes": {
      "type": "integer"
    },
    "text": {
      "type": "string"
    },
    "truncated": {
      "type": "boolean"
    }
  }
}
```

### `admin.obsidian.detect`

**Stability:** experimental · since 1.3.0

**Served by:** core

Obsidian vaults the agent may use (engine AdminOps.obsidian.detect, read-only): the configured vaults, the agent workspace and the caller's candidates (a proved principal only). isVault: .obsidian/workspace.json or .obsidian/app.json exists; confirmed: a confirmation receipt for this agent, workspace and vault exists.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "candidates": {
      "type": "array",
      "maxItems": 20,
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 4096
      }
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "vaults"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "vaults": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "path",
          "isVault",
          "confirmed",
          "source"
        ],
        "properties": {
          "path": {
            "type": "string"
          },
          "isVault": {
            "type": "boolean"
          },
          "confirmed": {
            "type": "boolean"
          },
          "source": {
            "enum": [
              "config",
              "workspace",
              "candidate"
            ]
          }
        }
      }
    }
  }
}
```

### `admin.obsidian.prepare`

**Stability:** experimental · since 1.3.0

**Served by:** core

First half of the one-time vault confirmation (engine AdminOps.obsidian.prepare): a nonce bound to the caller, the agent and the vault's digest, valid for 10 minutes. Writes nothing to the vault; admin.obsidian.confirm consumes the nonce. Needs a valid caller identity (E_DENIED reason=principal-invalid).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId",
    "vaultPath"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "vaultPath": {
      "type": "string",
      "minLength": 1,
      "maxLength": 4096
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "nonce",
    "expiresAt",
    "vaultPath",
    "vaultDigest"
  ],
  "properties": {
    "nonce": {
      "type": "string"
    },
    "expiresAt": {
      "type": "number"
    },
    "vaultPath": {
      "type": "string"
    },
    "vaultDigest": {
      "type": "string"
    }
  }
}
```

### `admin.obsidian.confirm`

**Stability:** experimental · since 1.3.0

**Served by:** core

Second half of the vault confirmation (engine AdminOps.obsidian.confirm): consumes the nonce and records the receipt. alreadyConfirmed: a receipt existed before this call. An unknown or expired nonce is E_NOT_FOUND, a malformed one E_INVALID_PARAMS, another identity or a changed vault E_DENIED.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId",
    "nonce"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "nonce": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "confirmed",
    "vaultPath",
    "vaultDigest",
    "alreadyConfirmed"
  ],
  "properties": {
    "confirmed": {
      "const": true
    },
    "vaultPath": {
      "type": "string"
    },
    "vaultDigest": {
      "type": "string"
    },
    "alreadyConfirmed": {
      "type": "boolean"
    }
  }
}
```

### `admin.migrate`

**Stability:** experimental · since 1.3.0

**Served by:** core

Store schema migration (engine AdminOps.migrate). from and to are decimal strings ("0" = a store written before any marker existed). E_CONFLICT when from is not the store's current version, E_INVALID_PARAMS for an unknown or downgrading to, E_STORAGE when the marker is unreadable. applied is false when from equals to. core.status engine.storeSchema follows a migration.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "from",
    "to"
  ],
  "properties": {
    "from": {
      "type": "string",
      "pattern": "^[0-9]{1,9}$"
    },
    "to": {
      "type": "string",
      "pattern": "^[0-9]{1,9}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "from",
    "to",
    "applied"
  ],
  "properties": {
    "from": {
      "type": "string"
    },
    "to": {
      "type": "string"
    },
    "applied": {
      "type": "boolean"
    }
  }
}
```

### `admin.backup.snapshot`

**Stability:** experimental · since 1.5.0

**Served by:** core

Stages the consistent, engine-owned part of a backup (plur1bus backup create): the engine's store snapshot (lib/snapshot/store-snapshot.js: store, memory/_archive, run-state, merge proposals) and every SQLite database under state/ copied with the SQLite backup API, into a new private directory <home>/state/backup-staging/<id> (staging, always inside the home). The caller packs the files and removes the directory; the core never deletes it. files carries a SHA-256 per file, recomputed after the copy. E_STORAGE reason=source-busy when the store kept changing for three tries, reason=insufficient-disk when the copy would not fit, reason=store-outside-home when the configured store lives outside the home.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "label": {
      "type": "string",
      "minLength": 1,
      "maxLength": 40,
      "description": "Free text folded into the snapshot id (ASCII, sanitised by the engine)."
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "dir",
    "storeTarget",
    "engine",
    "files"
  ],
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^plur1bus-[A-Za-z0-9._-]+$"
    },
    "dir": {
      "type": "string",
      "description": "Absolute staging directory; entries are relative to it: store/**, memory/**, sqlite/**."
    },
    "storeTarget": {
      "type": "string",
      "description": "The store's path relative to the home, e.g. state/lancedb."
    },
    "engine": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "contract",
        "storeSchema"
      ],
      "properties": {
        "contract": {
          "type": "string"
        },
        "storeSchema": {
          "type": [
            "string",
            "null"
          ]
        }
      }
    },
    "files": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "path",
          "bytes",
          "sha256"
        ],
        "properties": {
          "path": {
            "type": "string"
          },
          "bytes": {
            "type": "integer",
            "minimum": 0
          },
          "sha256": {
            "type": "string",
            "pattern": "^[0-9a-f]{64}$"
          }
        }
      }
    }
  }
}
```

### `logs.levels`

**Stability:** experimental · since 1.6.0

**Served by:** core

Reads or updates the live per-source log-level snapshot (D111). Takes effect immediately; does not persist to config.json (a restart restores core.logLevel). Owner/Admin only (RBAC action logs.query). Empty params return the current snapshot. A provided levels map is merged into the live overrides; unset removes named overrides and restores inheritance. Any trace level needs a future traceUntil at most 24 hours ahead (E_INVALID_PARAMS reason=invalid-level).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "defaultLevel": {
      "$ref": "#/$defs/LogLevel",
      "description": "Live global default (core.logLevel in this process). Omitted: unchanged."
    },
    "levels": {
      "type": "object",
      "additionalProperties": {
        "$ref": "#/$defs/LogLevel"
      },
      "maxProperties": 256,
      "description": "Per-source live overrides to merge. Keys are source keys (`kind` or `kind:id`)."
    },
    "unset": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/LogSourceKey"
      },
      "maxItems": 256,
      "description": "Source keys whose live override is removed."
    },
    "traceUntil": {
      "type": [
        "string",
        "null"
      ],
      "maxLength": 40,
      "description": "RFC 3339 UTC expiry for any trace level; null clears it. E_INVALID_PARAMS reason=bad-timestamp when set and malformed."
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "defaultLevel",
    "levels",
    "traceUntil"
  ],
  "properties": {
    "defaultLevel": {
      "$ref": "#/$defs/LogLevel"
    },
    "levels": {
      "type": "object",
      "additionalProperties": {
        "$ref": "#/$defs/LogLevel"
      },
      "maxProperties": 256
    },
    "traceUntil": {
      "type": [
        "string",
        "null"
      ],
      "description": "RFC 3339 UTC; null when no trace expiry is armed."
    }
  }
}
```

### `logs.query`

**Stability:** experimental · since 1.5.0

**Served by:** core

Reads the protected log files under <home>/logs (rotated copies included) and returns matching records after redaction (D4, D111). Owner/Admin only (RBAC action logs.query). Files are streamed, never read whole; an unterminated last line is ignored and corrupt lines are counted in `corrupt`. Order defaults to newest first. from/to are inclusive RFC 3339 UTC bounds (E_INVALID_PARAMS reason=bad-timestamp | empty-range). traceId matches record.trace_id exactly; text remains a redacted-record substring.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "stream": {
      "$ref": "#/$defs/LogStream"
    },
    "minLevel": {
      "$ref": "#/$defs/LogLevel",
      "description": "Not valid with stream audit (E_INVALID_PARAMS reason=level-not-applicable)."
    },
    "component": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "description": "A file role, a record's source.id or source.kind; on the audit stream the first segment of the action."
    },
    "text": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256,
      "description": "Case-insensitive substring, matched against the redacted record (so a search cannot confirm a secret)."
    },
    "traceId": {
      "type": "string",
      "pattern": "^[0-9a-f]{32}$",
      "description": "Exact match on the record's trace_id."
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 1000
    },
    "cursor": {
      "type": "string",
      "minLength": 1,
      "maxLength": 512,
      "description": "From a previous result of the same call with the same filters (E_INVALID_PARAMS reason=bad-cursor | cursor-mismatch). Stable across appends and log rotation."
    },
    "from": {
      "type": "string",
      "maxLength": 40
    },
    "to": {
      "type": "string",
      "maxLength": 40
    },
    "order": {
      "enum": [
        "asc",
        "desc"
      ]
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/LogPage"
}
```

### `logs.tail`

**Stability:** experimental · since 1.5.0

**Served by:** core

Follows the log: without a cursor the newest `limit` matches (oldest first) and a cursor anchored at the newest line; with a cursor the matches after it, in order. waitMs (default 0) makes the call wait for the first new match (a long poll, ended early by the connection closing or the core stopping). The cursor survives log rotation. Owner/Admin only (RBAC action logs.query). traceId matches record.trace_id exactly. A push stream needs per-connection notifications the shared RPC server does not have yet; this call is the pull half.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "stream": {
      "$ref": "#/$defs/LogStream"
    },
    "minLevel": {
      "$ref": "#/$defs/LogLevel",
      "description": "Not valid with stream audit (E_INVALID_PARAMS reason=level-not-applicable)."
    },
    "component": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "description": "A file role, a record's source.id or source.kind; on the audit stream the first segment of the action."
    },
    "text": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256,
      "description": "Case-insensitive substring, matched against the redacted record (so a search cannot confirm a secret)."
    },
    "traceId": {
      "type": "string",
      "pattern": "^[0-9a-f]{32}$",
      "description": "Exact match on the record's trace_id."
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 1000
    },
    "cursor": {
      "type": "string",
      "minLength": 1,
      "maxLength": 512,
      "description": "From a previous result of the same call with the same filters (E_INVALID_PARAMS reason=bad-cursor | cursor-mismatch). Stable across appends and log rotation."
    },
    "waitMs": {
      "type": "integer",
      "minimum": 0,
      "maximum": 30000
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/LogPage"
}
```

### `audit.verify`

**Stability:** experimental · since 1.5.0

**Served by:** core

B5: verifies the hash-chained audit file (logs/audit-chain*.jsonl) and its anchor. Read-only on the log: every line must carry the SHA-256 of the line before it, sequence numbers must be gapless across rotated files, and the anchor (logs/audit-chain.anchor, a separate file) must match the newest line. Owner and Admin only (audit.read). A tampered, deleted or cut-off line is a finding, never an RPC error; findings name a file and a line, never record content. After `plur1bus audit reanchor` the result also lists the era boundaries (reanchors) and the chains set aside (previousChains, each checked only up to its first deviation); neither makes ok false. An unreadable log directory is E_STORAGE. An optional external pin (a sequence and hash recorded elsewhere) is checked under the same lock against the whole chain, rotated files included; pin-missing or pin-mismatch is a finding, and it detects a chain that was rewritten consistently. A successful explicit check also records its time in a private audit-chain.verified.json metadata sidecar; chain evidence is not changed. Failure to persist that time is E_STORAGE.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "pin": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "seq",
        "hash"
      ],
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "hash": {
          "type": "string",
          "pattern": "^[0-9a-f]{64}$"
        }
      },
      "description": "Externally recorded sequence/hash pair; pin-missing or pin-mismatch is a finding."
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "ok",
    "records",
    "files",
    "lastSeq",
    "lastHash",
    "anchor",
    "findings",
    "findingsTotal"
  ],
  "properties": {
    "ok": {
      "type": "boolean"
    },
    "records": {
      "type": "integer",
      "minimum": 0
    },
    "files": {
      "type": "integer",
      "minimum": 0
    },
    "lastSeq": {
      "type": "integer",
      "minimum": 0
    },
    "lastHash": {
      "type": [
        "string",
        "null"
      ],
      "pattern": "^[0-9a-f]{64}$",
      "description": "SHA-256 of the newest line; pin it outside the host to detect a rewrite of the whole chain."
    },
    "anchor": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "status",
        "seq"
      ],
      "properties": {
        "status": {
          "enum": [
            "match",
            "behind",
            "absent",
            "invalid",
            "ahead",
            "mismatch"
          ],
          "description": "behind: the anchor trails the newest line by a write that crashed before the anchor moved (not a finding); ahead: the chain is shorter than the anchor."
        },
        "seq": {
          "type": [
            "integer",
            "null"
          ],
          "minimum": 1
        }
      }
    },
    "findings": {
      "type": "array",
      "maxItems": 50,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "code",
          "file",
          "line",
          "seq"
        ],
        "properties": {
          "code": {
            "enum": [
              "line-malformed",
              "hash-mismatch",
              "seq-gap",
              "prefix-missing",
              "file-name-mismatch",
              "torn-tail",
              "anchor-missing",
              "anchor-invalid",
              "anchor-mismatch",
              "truncated",
              "pin-missing",
              "pin-mismatch"
            ]
          },
          "file": {
            "type": "string"
          },
          "line": {
            "type": [
              "integer",
              "null"
            ],
            "minimum": 1
          },
          "seq": {
            "type": [
              "integer",
              "null"
            ],
            "minimum": 1
          }
        }
      }
    },
    "findingsTotal": {
      "type": "integer",
      "minimum": 0,
      "description": "All findings; findings carries the first 50."
    },
    "reanchors": {
      "type": "array",
      "description": "Era boundaries in the current chain: each audit.chain.reanchored event, written by `plur1bus audit reanchor` as the first line of a new chain. A note, never a finding; it does not make ok false. Absent from cores older than this field.",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "seq",
          "file",
          "line",
          "at",
          "suffix"
        ],
        "properties": {
          "seq": {
            "type": "integer",
            "minimum": 1
          },
          "file": {
            "type": "string"
          },
          "line": {
            "type": "integer",
            "minimum": 1
          },
          "at": {
            "type": [
              "number",
              "null"
            ],
            "description": "The event's timestamp (ms since the epoch)."
          },
          "suffix": {
            "type": [
              "string",
              "null"
            ],
            "pattern": "^pre-reanchor-[0-9]{1,16}$",
            "description": "The suffix of the set-aside files the event names; null when it names none or not a valid one."
          }
        }
      }
    },
    "previousChains": {
      "type": "array",
      "description": "Chains a reanchor set aside as audit-chain*.pre-reanchor-<ms>, oldest first, each read only up to its first deviation. A deviation there is usually the reason for the reanchor and does not make ok false. Absent from cores older than this field.",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "suffix",
          "announced",
          "files",
          "records",
          "lastSeq",
          "lastHash",
          "intact",
          "firstBreak",
          "anchor"
        ],
        "properties": {
          "suffix": {
            "type": "string",
            "pattern": "^pre-reanchor-[0-9]{1,16}$"
          },
          "announced": {
            "type": "boolean",
            "description": "False when no reanchor event in the current chain names this suffix."
          },
          "files": {
            "type": "integer",
            "minimum": 0
          },
          "records": {
            "type": "integer",
            "minimum": 0,
            "description": "Lines read before the first deviation."
          },
          "lastSeq": {
            "type": "integer",
            "minimum": 0
          },
          "lastHash": {
            "type": [
              "string",
              "null"
            ],
            "pattern": "^[0-9a-f]{64}$"
          },
          "intact": {
            "type": "boolean",
            "description": "No deviation anywhere in the set and its own anchor matches (or trails by one write)."
          },
          "firstBreak": {
            "oneOf": [
              {
                "type": "null"
              },
              {
                "type": "object",
                "additionalProperties": false,
                "required": [
                  "code",
                  "file",
                  "line",
                  "seq"
                ],
                "properties": {
                  "code": {
                    "enum": [
                      "line-malformed",
                      "hash-mismatch",
                      "seq-gap",
                      "prefix-missing",
                      "file-name-mismatch",
                      "torn-tail"
                    ]
                  },
                  "file": {
                    "type": "string"
                  },
                  "line": {
                    "type": [
                      "integer",
                      "null"
                    ],
                    "minimum": 1
                  },
                  "seq": {
                    "type": [
                      "integer",
                      "null"
                    ],
                    "minimum": 1
                  }
                }
              }
            ],
            "description": "The first deviation, or null when the set was read to its end."
          },
          "anchor": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "status",
              "seq"
            ],
            "properties": {
              "status": {
                "enum": [
                  "match",
                  "behind",
                  "absent",
                  "invalid",
                  "ahead",
                  "mismatch"
                ]
              },
              "seq": {
                "type": [
                  "integer",
                  "null"
                ],
                "minimum": 1
              }
            }
          }
        }
      }
    }
  }
}
```

### `admin.embedding.probe`

**Stability:** experimental · since 1.3.0

**Served by:** core

Exercises the embedding provider once (engine EmbeddingService.probe); a successful result is memoized (cached: true) unless refresh is true. A provider failure is ok: false with error, never an RPC error. Bounded by 30 s and by the core's stop (error aborted).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "refresh": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "ok",
    "cached",
    "identity",
    "durationMs",
    "checkedAt"
  ],
  "properties": {
    "ok": {
      "type": "boolean"
    },
    "error": {
      "enum": [
        "aborted",
        "provider-failed",
        "invalid-vector",
        "dimension-mismatch"
      ]
    },
    "cached": {
      "type": "boolean"
    },
    "identity": {
      "$ref": "#/$defs/EmbeddingIdentity"
    },
    "durationMs": {
      "type": "number",
      "minimum": 0
    },
    "checkedAt": {
      "type": "number"
    }
  }
}
```

### `admin.embedding.serve`

**Stability:** experimental · since 1.3.0

**Served by:** core

Starts the engine's scoped-embedding IPC server (engine EmbeddingService.serve): address omitted = the engine's platform default, null = stop serving. Idempotent for the address already served. The token itself is never returned, only tokenPath. E_INVALID_PARAMS for a malformed address or a kind the platform does not use, E_CONFLICT when another address is served or the address is in use, E_STORAGE when the listener fails.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "address": {
      "oneOf": [
        {
          "$ref": "#/$defs/IpcAddress"
        },
        {
          "type": "null"
        }
      ]
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "address",
    "tokenPath",
    "identity"
  ],
  "properties": {
    "address": {
      "oneOf": [
        {
          "$ref": "#/$defs/IpcAddress"
        },
        {
          "type": "null"
        }
      ]
    },
    "tokenPath": {
      "type": [
        "string",
        "null"
      ]
    },
    "identity": {
      "oneOf": [
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "model",
            "dimensions",
            "fingerprintId"
          ],
          "properties": {
            "model": {
              "type": "string"
            },
            "dimensions": {
              "type": "integer",
              "minimum": 1
            },
            "fingerprintId": {
              "type": "string"
            }
          }
        },
        {
          "type": "null"
        }
      ]
    }
  }
}
```

### `admin.embedding.check`

**Stability:** experimental · since 1.7.0

**Served by:** core

What the changes of one config.set (plur1bus config set) do to the memory engine's embedding, before anything is written. effect unchanged keeps the running engine's vector space; write is another embedding over a store without data (or under an engine without a usable embedding), which config.set may write and the engine uses from its next start; move is another embedding over a store with data, which only a re-embedding migration reaches: target is what admin.reembed.plan takes, and canSwitch says whether the engine can validate a re-embedded generation (engine contract 1.17.0; without it the migration stops before its switch and the old model stays active). Refuses what the engine could not load, with nothing written: E_INVALID_PARAMS reason=embedding-model-unavailable (an unpinned local model, a block a migration cannot describe, a non-commercial model without its licence acceptance or under the commercial use class), E_CONFLICT reason=embedding-migration-required (a store with data embedded with a non-commercial model would lose its licence acceptance), E_DENIED reason=model-licence-required (a non-commercial memory model without a persisted licence confirmation) and the provider rules of the engine start (E_INVALID_PARAMS reason=engine-provider-config-incomplete, E_DENIED reason=privacy-acknowledgment-required or local-only).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "changes"
  ],
  "properties": {
    "changes": {
      "type": "array",
      "minItems": 1,
      "maxItems": 64,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "key",
          "value"
        ],
        "properties": {
          "key": {
            "type": "string",
            "minLength": 1
          },
          "value": {}
        }
      }
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "effect",
    "current",
    "target",
    "canSwitch"
  ],
  "properties": {
    "effect": {
      "enum": [
        "unchanged",
        "write",
        "move"
      ]
    },
    "current": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "provider",
        "model",
        "dimensions"
      ],
      "properties": {
        "provider": {
          "type": "string"
        },
        "model": {
          "type": "string"
        },
        "dimensions": {
          "type": "integer",
          "minimum": 0
        }
      }
    },
    "target": {
      "oneOf": [
        {
          "type": "null"
        },
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "provider",
            "model",
            "dimensions"
          ],
          "properties": {
            "provider": {
              "type": "string"
            },
            "model": {
              "type": "string"
            },
            "dimensions": {
              "type": "integer",
              "minimum": 1
            },
            "baseUrl": {
              "type": "string"
            },
            "apiKeyEnv": {
              "type": "string"
            },
            "queryPrefix": {
              "type": "string"
            },
            "passagePrefix": {
              "type": "string"
            }
          }
        }
      ]
    },
    "canSwitch": {
      "type": "boolean"
    }
  }
}
```

### `admin.reembed.plan`

**Stability:** experimental · since 1.5.0

**Served by:** core

M2 re-embedding migration, step 1 (per installation, not per agent). Builds the compatibility probe verdict for the active store against the target model and, when a migration is needed, the engine's plan: row, table, batch and provider-call counts, byte and free-disk estimates, the pause between batches. Nothing is copied. The confirmation token the engine issues stays in the core and is never returned. `plan` is null when the verdict is compatible or incompatible (with `reasons`). E_CONFLICT reason=migration-active while an earlier migration is unfinished; E_INVALID_PARAMS reason=plan-refused when the engine refuses the plan (e.g. not enough free disk). Every direction is allowed (local or cloud to local or cloud): without provider (or with local-transformers) the target is a pinned local model; any other provider is checked by the same rules as the engine start (model, dimensions and apiKeyEnv required, baseUrl except for openai; E_DENIED reason=privacy-acknowledgment-required without memory.embedding.privacyAck for a non-loopback endpoint, reason=local-only under privacy.localOnly, reason=egress-denied when the egress policy refuses the endpoint). The engine's plan probes a cloud provider with one short text; a cloud plan carries `cloud`: the cards whose text all goes to the provider and the estimated tokens (no cost: the harness has no money dimension).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "model"
  ],
  "properties": {
    "model": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "provider": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "pattern": "^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$",
      "description": "Target embedding provider; default local-transformers (a pinned local model)."
    },
    "baseUrl": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2048,
      "description": "OpenAI-compatible endpoint of a remote target (not for local-transformers); openai may leave it out."
    },
    "apiKeyEnv": {
      "type": "string",
      "pattern": "^[A-Za-z_][A-Za-z0-9_]{0,127}$",
      "description": "Name of the core's environment variable holding the remote target's key; the key itself is never sent."
    },
    "acknowledgePrivacy": {
      "type": "boolean",
      "description": "The calling person acknowledges now that every card text goes to this remote target (bound to provider and endpoint). Needed when memory.embedding.privacyAck does not already admit the target (e.g. cloud to cloud); the switch writes it as memory.embedding.privacyAck together with the new embedding block."
    },
    "dimensions": {
      "type": "integer",
      "minimum": 1,
      "maximum": 65536
    },
    "queryPrefix": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64
    },
    "passagePrefix": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64
    },
    "throttleMs": {
      "type": "integer",
      "minimum": 0,
      "maximum": 60000
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "probe",
    "plan"
  ],
  "properties": {
    "probe": {
      "$ref": "#/$defs/ReembedProbe"
    },
    "plan": {
      "oneOf": [
        {
          "$ref": "#/$defs/ReembedPlanSummary"
        },
        {
          "type": "null"
        }
      ]
    }
  }
}
```

### `admin.reembed.run`

**Stability:** experimental · since 1.5.0

**Served by:** core

Starts (or continues, after an abort or a halt) the planned migration in the background and returns at once with the checkpoint; follow it with admin.reembed.status. Copies in throttled batches, validates, and (unless switch is false) switches: one config.set that makes the new generation active at the next core start; the old generation is kept. Recall is answered by the old generation until then. With phase ready-to-switch it performs only the switch. E_NOT_FOUND reason=no-migration, E_CONFLICT reason=migration-running|not-runnable, E_NOT_AVAILABLE reason=switch-unavailable.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "switch": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "checkpoint"
  ],
  "properties": {
    "checkpoint": {
      "$ref": "#/$defs/ReembedCheckpoint"
    }
  }
}
```

### `admin.reembed.status`

**Stability:** experimental · since 1.5.0

**Served by:** core

The migration's checkpoint (null when none), the engine's own state for it, whether a run is active in this core, and progress counters.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "checkpoint",
    "engineState",
    "running",
    "progress"
  ],
  "properties": {
    "checkpoint": {
      "oneOf": [
        {
          "$ref": "#/$defs/ReembedCheckpoint"
        },
        {
          "type": "null"
        }
      ]
    },
    "engineState": {
      "type": [
        "string",
        "null"
      ]
    },
    "running": {
      "type": "boolean"
    },
    "progress": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "rows",
        "rowsDone",
        "batches",
        "batchesDone",
        "percent"
      ],
      "properties": {
        "rows": {
          "type": "integer",
          "minimum": 0
        },
        "rowsDone": {
          "type": "integer",
          "minimum": 0
        },
        "batches": {
          "type": "integer",
          "minimum": 0
        },
        "batchesDone": {
          "type": "integer",
          "minimum": 0
        },
        "percent": {
          "type": "integer",
          "minimum": 0,
          "maximum": 100
        }
      }
    }
  }
}
```

### `admin.reembed.abort`

**Stability:** experimental · since 1.5.0

**Served by:** core

Stops the migration at the next batch boundary (never mid-batch) and answers with the checkpoint, phase aborted. The copied generation stays and admin.reembed.run continues it. E_NOT_FOUND reason=no-migration, E_CONFLICT reason=not-abortable once it is switched or failed.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "checkpoint"
  ],
  "properties": {
    "checkpoint": {
      "$ref": "#/$defs/ReembedCheckpoint"
    }
  }
}
```

### `events.subscribe`

**Stability:** stable · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "names": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "subscriptionId"
  ],
  "properties": {
    "subscriptionId": {
      "type": "string"
    }
  }
}
```

### `events.unsubscribe`

**Stability:** stable · since 1.0.0

**Served by:** core

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "subscriptionId"
  ],
  "properties": {
    "subscriptionId": {
      "type": "string"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "removed"
  ],
  "properties": {
    "removed": {
      "type": "boolean"
    }
  }
}
```

### `supervisor.auth`

**Stability:** experimental · since 1.2.0

**Served by:** supervisor

The first call on a supervisor connection; token is the content of run/supervisor.token.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "token"
  ],
  "properties": {
    "token": {
      "type": "string",
      "minLength": 64,
      "maxLength": 64
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "rpc",
    "instanceId",
    "pid"
  ],
  "properties": {
    "rpc": {
      "type": "string"
    },
    "instanceId": {
      "type": "string"
    },
    "pid": {
      "type": "integer"
    },
    "capabilities": {
      "$ref": "#/$defs/Capabilities"
    }
  }
}
```

### `daemon.status`

**Stability:** experimental · since 1.2.0

**Served by:** supervisor

The supervisor's own state and one entry per supervised child.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "supervisor",
    "children"
  ],
  "properties": {
    "supervisor": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "process",
        "instanceId",
        "pid",
        "uptimeMs"
      ],
      "properties": {
        "process": {
          "$ref": "#/$defs/ProcessState"
        },
        "instanceId": {
          "type": "string"
        },
        "pid": {
          "type": "integer"
        },
        "uptimeMs": {
          "type": "integer"
        }
      }
    },
    "children": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ChildStatus"
      }
    },
    "cpu": {
      "description": "Experimental (1.6.0). The CPU cores every PLUR1BUS process runs on (`supervisor.maxCores`): `detected` cores the system lets the supervisor run on (what a container, cgroup or job allows, not an affinity it inherited; capped by a cgroup CPU quota), `maxCores` as configured (0: no limit), `effective` cores every process may use now, and `state`: `unlimited` (every core), `limited` (bound to `effective` cores), `unsupported` (this OS cannot bind processes to cores) or `failed` (the binding could not be applied; processes keep the binding they had). `reason` explains the last two.",
      "type": "object",
      "additionalProperties": false,
      "required": [
        "detected",
        "maxCores",
        "effective",
        "state"
      ],
      "properties": {
        "detected": {
          "type": "integer",
          "minimum": 1
        },
        "maxCores": {
          "type": "integer",
          "minimum": 0
        },
        "effective": {
          "type": "integer",
          "minimum": 1
        },
        "state": {
          "enum": [
            "unlimited",
            "limited",
            "unsupported",
            "failed"
          ]
        },
        "reason": {
          "type": "string"
        }
      }
    },
    "audit": {
      "$ref": "#/$defs/AuditHealth"
    },
    "config": {
      "description": "Experimental (1.3.0). The configuration the supervisor runs (B4): `revision` of the running configuration (null when no valid configuration runs, e.g. config.json was invalid at start) and the last hand edit of config.json it rejected (null once a valid file or a config.set replaced it).",
      "type": "object",
      "additionalProperties": false,
      "required": [
        "revision",
        "rejected"
      ],
      "properties": {
        "revision": {
          "type": [
            "string",
            "null"
          ]
        },
        "rejected": {
          "oneOf": [
            {
              "type": "object",
              "additionalProperties": false,
              "required": [
                "at",
                "errors"
              ],
              "properties": {
                "at": {
                  "type": "integer",
                  "description": "Wall time (ms) of the rejection."
                },
                "errors": {
                  "type": "array",
                  "items": {
                    "type": "string"
                  }
                }
              }
            },
            {
              "type": "null"
            }
          ]
        }
      }
    }
  }
}
```

### `daemon.start`

**Stability:** experimental · since 1.2.0

**Served by:** supervisor

Clears a crashed or stopped child's backoff and spawns it.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "role": {
      "enum": [
        "core"
      ]
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "accepted",
    "role"
  ],
  "properties": {
    "accepted": {
      "const": true
    },
    "role": {
      "enum": [
        "core"
      ]
    }
  }
}
```

### `daemon.stop`

**Stability:** experimental · since 1.2.0

**Served by:** supervisor

Replies first, then shuts every child down within budgetMs, removes the supervisor's run files and exits the supervisor.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "budgetMs": {
      "type": "integer",
      "minimum": 0,
      "maximum": 120000
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "accepted"
  ],
  "properties": {
    "accepted": {
      "const": true
    }
  }
}
```

### `config.get`

**Stability:** experimental · since 1.3.0

**Served by:** supervisor

The running configuration (spec §6.1, B5): the whole value, one key (dotted path) or one tier (key and tier are exclusive). `restartClass` is `live`, `core` or `module:<name>` for a key, else null; `restart` is the same class without the module name (the CLI's `config.get/1` field). `revision` identifies the running configuration (config.set's ifRevision). E_NOT_AVAILABLE reason=config-unavailable when no valid configuration runs.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "not": {
    "properties": {
      "key": {},
      "tier": {}
    },
    "required": [
      "key",
      "tier"
    ]
  },
  "properties": {
    "key": {
      "type": "string",
      "minLength": 1
    },
    "tier": {
      "enum": [
        "basic",
        "advanced"
      ]
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "key",
    "tier",
    "value",
    "restartClass",
    "restart",
    "revision"
  ],
  "properties": {
    "key": {
      "type": [
        "string",
        "null"
      ]
    },
    "tier": {
      "oneOf": [
        {
          "enum": [
            "basic",
            "advanced"
          ]
        },
        {
          "type": "null"
        }
      ]
    },
    "value": {},
    "restartClass": {
      "type": [
        "string",
        "null"
      ]
    },
    "restart": {
      "oneOf": [
        {
          "enum": [
            "live",
            "core",
            "module"
          ]
        },
        {
          "type": "null"
        }
      ]
    },
    "revision": {
      "type": "string"
    }
  }
}
```

### `config.set`

**Stability:** experimental · since 1.3.0

**Served by:** supervisor

Validates and applies all changes or none, writes config.json atomically and notifies config.watch subscribers (config.changed, source=set). dryRun only computes the plan. ifRevision refuses a configuration that changed since (E_CONFLICT reason=config-changed, ids.currentRevision). E_CONFIG_INVALID (detail: the joined errors) for a value the schema refuses; E_NOT_AVAILABLE reason=config-unavailable when no valid configuration runs. `restart` is the plan; `restarted` names the units restarted for it. A chain that refuses the audit rows does not block the set; `warnings` then lists audit-chain-unavailable. A failure to write audit.log still refuses it (E_INTERNAL).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "changes"
  ],
  "properties": {
    "changes": {
      "type": "array",
      "minItems": 1,
      "maxItems": 64,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "key",
          "value"
        ],
        "properties": {
          "key": {
            "type": "string",
            "minLength": 1
          },
          "value": {}
        }
      }
    },
    "dryRun": {
      "type": "boolean"
    },
    "ifRevision": {
      "type": "string",
      "minLength": 1
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "applied",
    "dryRun",
    "changed",
    "restart",
    "revision",
    "restarted",
    "durationMs"
  ],
  "properties": {
    "applied": {
      "type": "boolean"
    },
    "dryRun": {
      "type": "boolean"
    },
    "changed": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "restart": {
      "$ref": "#/$defs/RestartPlan"
    },
    "revision": {
      "type": "string",
      "description": "After an apply the new revision; on a dry run the current one."
    },
    "restarted": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "durationMs": {
      "type": "integer",
      "minimum": 0
    },
    "estimates": {
      "type": "object",
      "additionalProperties": {
        "type": [
          "integer",
          "null"
        ]
      },
      "description": "Estimated restart time (ms) per unit, null when unknown."
    },
    "warnings": {
      "type": "array",
      "items": {
        "enum": [
          "audit-chain-unavailable"
        ]
      },
      "description": "Present only when the set was applied with a caveat. `audit-chain-unavailable`: the configuration is saved, but the audit hash chain refused the audit rows (anchor missing or invalid, integrity mismatch, lock timeout); they are in audit.log with chain=refused and wait in the pending journal until the chain accepts appends again."
    }
  }
}
```

### `config.watch`

**Stability:** experimental · since 1.3.0

**Served by:** supervisor

Returns the running configuration and subscribes this connection to config.changed (B3). E_NOT_AVAILABLE reason=config-unavailable when no valid configuration runs.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "subscriptionId",
    "config",
    "revision"
  ],
  "properties": {
    "subscriptionId": {
      "type": "string"
    },
    "config": {
      "type": "object"
    },
    "revision": {
      "type": "string"
    }
  }
}
```

### `module.watch`

**Stability:** experimental · since 1.3.0

**Served by:** supervisor

Returns every module child's current state and subscribes this connection to module.state (B3).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "subscriptionId",
    "modules"
  ],
  "properties": {
    "subscriptionId": {
      "type": "string"
    },
    "modules": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ModuleState"
      }
    }
  }
}
```

### `module.list`

**Stability:** experimental · since 1.3.0

**Served by:** supervisor

Every installed module (modules/<name>/module.json) in directory order, with its supervised child (B14).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "modules"
  ],
  "properties": {
    "modules": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ModuleListEntry"
      }
    }
  }
}
```

### `module.start`

**Stability:** experimental · since 1.3.0

**Served by:** supervisor

Clears the module's backoff and starts it (a no-op while it runs); ends a module.stop. E_MODULE_UNKNOWN when no module of that name is installed; E_NOT_AVAILABLE with reason manifest-invalid, api-version-unsupported, scope-agent-unsupported, disabled, needs-unavailable, ext-revoked, ext-tampered or ext-incompatible when it cannot run (the last three: a module installed from a .p1x package is revoked, its installed files changed, or its compat no longer holds).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z][a-z0-9-]{0,62}$"
    },
    "budgetMs": {
      "type": "integer",
      "minimum": 0,
      "maximum": 120000
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "accepted",
    "name"
  ],
  "properties": {
    "accepted": {
      "const": true
    },
    "name": {
      "type": "string"
    }
  }
}
```

### `module.stop`

**Stability:** experimental · since 1.3.0

**Served by:** supervisor

Stops the module within budgetMs (default 10000); it stays stopped (reason stopped-by-request) until module.start or a supervisor restart. The persistent switch is modules.<name>.enabled (B13). E_MODULE_UNKNOWN when no module of that name is installed; E_NOT_AVAILABLE with reason manifest-invalid, api-version-unsupported, scope-agent-unsupported, disabled or needs-unavailable when it cannot run.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z][a-z0-9-]{0,62}$"
    },
    "budgetMs": {
      "type": "integer",
      "minimum": 0,
      "maximum": 120000
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "accepted",
    "name"
  ],
  "properties": {
    "accepted": {
      "const": true
    },
    "name": {
      "type": "string"
    }
  }
}
```

### `module.restart`

**Stability:** experimental · since 1.3.0

**Served by:** supervisor

Stops the module within budgetMs (default 10000) and starts it again (a requested restart: it never counts toward the give-up budget). E_MODULE_UNKNOWN when no module of that name is installed; E_NOT_AVAILABLE with reason manifest-invalid, api-version-unsupported, scope-agent-unsupported, disabled, needs-unavailable, ext-revoked, ext-tampered or ext-incompatible when it cannot run (the last three: a module installed from a .p1x package is revoked, its installed files changed, or its compat no longer holds).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z][a-z0-9-]{0,62}$"
    },
    "budgetMs": {
      "type": "integer",
      "minimum": 0,
      "maximum": 120000
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "accepted",
    "name"
  ],
  "properties": {
    "accepted": {
      "const": true
    },
    "name": {
      "type": "string"
    }
  }
}
```

### `module.graph`

**Stability:** experimental · since 1.3.0

**Served by:** supervisor

The module dependency graph (spec §6.6).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "$ref": "#/$defs/ModuleGraph"
}
```

### `module.install`

**Stability:** experimental · since 1.3.0

**Served by:** supervisor

Installs the module directory at path (B14): copied into modules/<name>.tmp-<pid>, then renamed to modules/<name>. Refused (E_INVALID_PARAMS, nothing copied) with reason not-a-directory, manifest-invalid, symlink, entry-outside or reserved-name. A running module of that name is stopped and started again; a new module starts unless modules.<name>.enabled is false. replaced: a module of that name was installed before.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "path"
  ],
  "properties": {
    "path": {
      "type": "string",
      "minLength": 1
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "version",
    "replaced"
  ],
  "properties": {
    "name": {
      "type": "string"
    },
    "version": {
      "type": "string"
    },
    "replaced": {
      "type": "boolean"
    }
  }
}
```

### `module.uninstall`

**Stability:** experimental · since 1.3.0

**Served by:** supervisor

Stops the module and removes modules/<name>; modules.<name> stays in config.json (B14). E_MODULE_UNKNOWN when no module of that name is installed.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9-]{0,63}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "removed"
  ],
  "properties": {
    "name": {
      "type": "string"
    },
    "removed": {
      "const": true
    }
  }
}
```

### `module.auth`

**Stability:** experimental · since 1.3.0

**Served by:** module

The first call on a module connection; token is the content of run/module-<name>.token.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "token"
  ],
  "properties": {
    "token": {
      "type": "string",
      "minLength": 64,
      "maxLength": 64
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "rpc",
    "instanceId",
    "pid",
    "module"
  ],
  "properties": {
    "rpc": {
      "type": "string"
    },
    "instanceId": {
      "type": "string"
    },
    "pid": {
      "type": "integer"
    },
    "module": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "name",
        "version",
        "apiVersion"
      ],
      "properties": {
        "name": {
          "type": "string"
        },
        "version": {
          "type": "string"
        },
        "apiVersion": {
          "type": "string"
        }
      }
    },
    "capabilities": {
      "$ref": "#/$defs/Capabilities"
    }
  }
}
```

### `module.status`

**Stability:** experimental · since 1.3.0

**Served by:** module

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "$ref": "#/$defs/ModuleStatus"
}
```

### `module.adopt`

**Stability:** experimental · since 1.3.0

**Served by:** module

Called by a supervisor on a running module to adopt it. nonce is the current content of run/supervisor.token; the connection it succeeds on becomes the module's lifeline. E_UNAUTHORIZED reason=adopt-nonce otherwise.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "nonce"
  ],
  "properties": {
    "nonce": {
      "type": "string",
      "minLength": 64,
      "maxLength": 64
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "status"
  ],
  "properties": {
    "status": {
      "$ref": "#/$defs/ModuleStatus"
    }
  }
}
```

### `module.shutdown`

**Stability:** experimental · since 1.3.0

**Served by:** module

Asks the module to stop within budgetMs; the process removes its run files and exits 0.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "budgetMs": {
      "type": "integer",
      "minimum": 0,
      "maximum": 120000
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "accepted"
  ],
  "properties": {
    "accepted": {
      "const": true
    }
  }
}
```

### `ext.list`

**Stability:** experimental · since 1.4.0

**Served by:** supervisor

Lists installed extensions (skills, modules, channels), optionally filtered by kind, plain state and the agent that has them. E_STORAGE reason=state-invalid when extensions/state.json cannot be read; an unreadable skills/index.json lists every skill as not enabled.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "kind": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ExtKind"
      }
    },
    "state": {
      "type": "array",
      "items": {
        "enum": [
          "installed",
          "enabled"
        ]
      }
    },
    "agent": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "items"
  ],
  "properties": {
    "items": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ExtItem"
      }
    }
  }
}
```

### `ext.show`

**Stability:** experimental · since 1.4.0

**Served by:** supervisor

One extension in detail. E_NOT_FOUND reason=extension-unknown when nothing of that name is installed. E_STORAGE reason=state-invalid|index-invalid|index-newer (extensions/state.json or skills/index.json cannot be read).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/ExtDetail"
}
```

### `ext.inspect`

**Stability:** experimental · since 1.4.0

**Served by:** supervisor

Audits a package file (.p1x, or a skill folder, .zip or .skill normalised to an unsigned package) in a worker process and keeps it for ten minutes; writes nothing under skills/, modules/ or extensions/. E_INVALID_PARAMS reason=package-invalid|signature-invalid|scripts-mismatch|archive-unsafe-entry|archive-unsupported|download-too-large|digest-mismatch|reserved-name|socket-path-too-long; E_CONFLICT reason=name-taken; E_NOT_AVAILABLE reason=incompatible|kind-unsupported; E_DENIED reason=policy-unsigned-disallowed|revoked; E_INTERNAL reason=worker-failed (the worker crashed or overran its 60 s; what it left is removed)|io; E_STORAGE reason=state-invalid|index-invalid|index-newer (extensions/state.json or skills/index.json cannot be read). What a refusal must show is in error.data.ext.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "source"
  ],
  "properties": {
    "source": {
      "oneOf": [
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "path"
          ],
          "properties": {
            "path": {
              "type": "string",
              "minLength": 1
            }
          }
        },
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "upload"
          ],
          "properties": {
            "upload": {
              "type": "string",
              "pattern": "^[A-Za-z0-9_-]{43}$",
              "description": "Since 1.7.0: one-use ten-minute upload ID, bound to this authenticated person; never a path."
            }
          }
        }
      ]
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/ExtInspection"
}
```

### `ext.inspection.get`

**Stability:** experimental · since 1.8.0

**Served by:** supervisor

Reads an unexpired inspection as the same authenticated human who created it, for the confirmation page. Does not install or consume it. Owner/Admin only; no caller-supplied identity. E_NOT_FOUND reason=inspection-expired for missing, expired or foreign inspection IDs.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "inspectionId"
  ],
  "properties": {
    "inspectionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/ExtInspection"
}
```

### `ext.install`

**Stability:** experimental · since 1.4.0

**Served by:** supervisor

Installs an inspected package, disabled unless enable is given (which needs acknowledge capabilities). Installing the identical package again is a no-op with replaced false. E_NOT_FOUND reason=inspection-expired; E_APPROVAL_REQUIRED reason=acknowledge-unsigned|acknowledge-unknown-signer|acknowledge-downgrade|acknowledge-capabilities; E_CONFLICT reason=busy|name-taken; E_DENIED reason=revoked|policy-unsigned-disallowed; E_INVALID_PARAMS reason=digest-mismatch|package-invalid|agents-not-supported; E_NOT_AVAILABLE reason=kind-unsupported; E_INTERNAL reason=worker-failed (the staging worker crashed or overran its 300 s; its staging and the inspection are removed, inspect again)|io; E_STORAGE reason=state-invalid|index-invalid|index-newer (extensions/state.json or skills/index.json cannot be read); E_LOCKED reason=skills-locked (another writer holds the skills index). What a refusal must show is in error.data.ext.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "inspectionId"
  ],
  "properties": {
    "inspectionId": {
      "type": "string",
      "minLength": 1
    },
    "acknowledge": {
      "type": "array",
      "items": {
        "enum": [
          "unsigned",
          "unknown-signer",
          "downgrade",
          "capabilities"
        ]
      }
    },
    "enable": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "agents"
      ],
      "properties": {
        "agents": {
          "$ref": "#/$defs/ExtAgents"
        }
      }
    },
    "members": {
      "type": "array",
      "maxItems": 256,
      "uniqueItems": true,
      "items": {
        "type": "string",
        "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
      }
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "version",
    "kind",
    "replaced",
    "state"
  ],
  "properties": {
    "name": {
      "type": "string"
    },
    "version": {
      "type": "string"
    },
    "kind": {
      "$ref": "#/$defs/ExtKind"
    },
    "replaced": {
      "type": "boolean"
    },
    "state": {
      "enum": [
        "installed",
        "enabled"
      ]
    }
  }
}
```

### `ext.uninstall`

**Stability:** experimental · since 1.4.0

**Served by:** supervisor

Moves an extension into the trash (kept extensions.trashDays days); purge also moves its data. E_NOT_FOUND reason=extension-unknown; E_CONFLICT reason=required-by|busy; E_DENIED reason=bundled (purge of a bundled item). E_LOCKED reason=skills-locked (another writer holds the skills index); E_STORAGE reason=state-invalid|index-invalid|index-newer (extensions/state.json or skills/index.json cannot be read); E_INTERNAL reason=io (a file could not be written; the change was rolled back). trashId is null when nothing went into the trash: a bundled skill is hidden, not moved. What a refusal must show is in error.data.ext.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "purge": {
      "type": "boolean"
    },
    "cascade": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "removed",
    "trashId",
    "purged"
  ],
  "properties": {
    "name": {
      "type": "string"
    },
    "removed": {
      "const": true
    },
    "trashId": {
      "type": [
        "string",
        "null"
      ],
      "description": "The trash entry to restore from; null for a bundled skill, which is hidden, not moved."
    },
    "purged": {
      "type": "boolean"
    }
  }
}
```

### `ext.restore`

**Stability:** experimental · since 1.4.0

**Served by:** supervisor

Restores an extension from the trash. E_NOT_FOUND reason=trash-expired; E_CONFLICT reason=name-taken|busy. E_LOCKED reason=skills-locked (another writer holds the skills index); E_STORAGE reason=state-invalid|index-invalid|index-newer (extensions/state.json or skills/index.json cannot be read); E_INTERNAL reason=io (a file could not be written; the change was rolled back).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "trashId"
  ],
  "properties": {
    "trashId": {
      "type": "string",
      "minLength": 1
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "version",
    "state"
  ],
  "properties": {
    "name": {
      "type": "string"
    },
    "version": {
      "type": "string"
    },
    "state": {
      "enum": [
        "installed",
        "enabled"
      ]
    }
  }
}
```

### `ext.enable`

**Stability:** experimental · since 1.4.0

**Served by:** supervisor

Enables an extension, for the given agents (skills only) or everywhere; dryRun runs every refusal and reports restart and heldBack without writing. E_NOT_FOUND reason=extension-unknown; E_AGENT_UNKNOWN; E_APPROVAL_REQUIRED reason=acknowledge-capabilities; E_NOT_AVAILABLE reason=needs-setup|incompatible|tampered; E_DENIED reason=revoked; E_INVALID_PARAMS reason=agents-not-supported (modules and channels); E_CONFLICT reason=busy. E_LOCKED reason=skills-locked (another writer holds the skills index); E_STORAGE reason=state-invalid|index-invalid|index-newer (extensions/state.json or skills/index.json cannot be read); E_INTERNAL reason=io (a file could not be written; the change was rolled back). What a refusal must show is in error.data.ext.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "agents": {
      "$ref": "#/$defs/ExtAgents"
    },
    "acknowledge": {
      "type": "array",
      "items": {
        "enum": [
          "capabilities"
        ]
      }
    },
    "dryRun": {
      "type": "boolean"
    },
    "expectedConsentSha256": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$",
      "description": "Since 1.7.0: atomically refuse a changed installed consent revision before activation."
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "state",
    "restart",
    "heldBack"
  ],
  "properties": {
    "name": {
      "type": "string"
    },
    "state": {
      "enum": [
        "installed",
        "enabled"
      ]
    },
    "restart": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "modules"
      ],
      "properties": {
        "modules": {
          "type": "array",
          "items": {
            "type": "string"
          }
        }
      }
    },
    "heldBack": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  }
}
```

### `ext.disable`

**Stability:** experimental · since 1.4.0

**Served by:** supervisor

Disables an extension, for the given agents (skills only) or everywhere; dryRun runs every refusal and reports restart and heldBack without writing. Disabling a module holds back the enabled modules that need it (listed in heldBack); it is never refused for them. E_NOT_FOUND reason=extension-unknown; E_AGENT_UNKNOWN; E_CONFLICT reason=busy; E_INVALID_PARAMS reason=agents-not-supported (modules and channels). E_LOCKED reason=skills-locked (another writer holds the skills index); E_STORAGE reason=state-invalid|index-invalid|index-newer (extensions/state.json or skills/index.json cannot be read); E_INTERNAL reason=io (a file could not be written; the change was rolled back).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "agents": {
      "$ref": "#/$defs/ExtAgents"
    },
    "dryRun": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "state",
    "restart",
    "heldBack"
  ],
  "properties": {
    "name": {
      "type": "string"
    },
    "state": {
      "enum": [
        "installed",
        "enabled"
      ]
    },
    "restart": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "modules"
      ],
      "properties": {
        "modules": {
          "type": "array",
          "items": {
            "type": "string"
          }
        }
      }
    },
    "heldBack": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  }
}
```

### `ext.watch`

**Stability:** experimental · since 1.4.0

**Served by:** supervisor

Returns every installed extension and subscribes this connection to ext.changed. E_STORAGE reason=state-invalid (extensions/state.json cannot be read; nothing is subscribed).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "subscriptionId",
    "items"
  ],
  "properties": {
    "subscriptionId": {
      "type": "string"
    },
    "items": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ExtItem"
      }
    }
  }
}
```

### `external.turn.start`

**Stability:** experimental · since 1.9.0

**Served by:** core

Start an external turn on an agent session via MCP or A2A.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "message",
    "audience"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "message": {
      "type": "string"
    },
    "audience": {
      "type": "string",
      "enum": [
        "mcp",
        "a2a"
      ]
    },
    "tokenId": {
      "type": "string"
    },
    "sessionId": {
      "type": "string"
    },
    "wait": {
      "type": "boolean"
    },
    "attachments": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "turnId",
    "state"
  ],
  "properties": {
    "sessionId": {
      "type": "string"
    },
    "turnId": {
      "type": "string"
    },
    "state": {
      "type": "string",
      "enum": [
        "running",
        "completed",
        "failed"
      ]
    },
    "reply": {
      "type": "string"
    },
    "error": {
      "type": "string"
    }
  }
}
```

### `external.turn.events`

**Stability:** experimental · since 1.9.0

**Served by:** core

Read events of an external turn session.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId"
  ],
  "properties": {
    "sessionId": {
      "type": "string"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "audience": {
      "type": "string",
      "enum": [
        "mcp",
        "a2a"
      ]
    },
    "tokenId": {
      "type": "string"
    },
    "afterSeq": {
      "type": "integer"
    },
    "limit": {
      "type": "integer"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "events",
    "lastSeq",
    "running"
  ],
  "properties": {
    "sessionId": {
      "type": "string"
    },
    "events": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SessionEvent"
      }
    },
    "lastSeq": {
      "type": "integer"
    },
    "running": {
      "type": "boolean"
    }
  }
}
```

### `external.turn.get`

**Stability:** experimental · since 1.9.0

**Served by:** core

Get session details and optional messages for an external turn session.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId"
  ],
  "properties": {
    "sessionId": {
      "type": "string"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "audience": {
      "type": "string",
      "enum": [
        "mcp",
        "a2a"
      ]
    },
    "tokenId": {
      "type": "string"
    },
    "messages": {
      "type": "integer"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "session",
    "runningTurnId"
  ],
  "properties": {
    "sessionId": {
      "type": "string"
    },
    "session": {
      "$ref": "#/$defs/SessionRecord"
    },
    "runningTurnId": {
      "type": [
        "string",
        "null"
      ]
    },
    "messages": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SessionMessage"
      }
    }
  }
}
```

### `external.turn.cancel`

**Stability:** experimental · since 1.9.0

**Served by:** core

Cancel an active turn on an external turn session.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId"
  ],
  "properties": {
    "sessionId": {
      "type": "string"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "audience": {
      "type": "string",
      "enum": [
        "mcp",
        "a2a"
      ]
    },
    "tokenId": {
      "type": "string"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "turnId",
    "cancelled"
  ],
  "properties": {
    "sessionId": {
      "type": "string"
    },
    "turnId": {
      "type": [
        "string",
        "null"
      ]
    },
    "cancelled": {
      "type": "boolean"
    }
  }
}
```

### `decision.status`

**Stability:** experimental · since 1.6.0

**Served by:** core

Human-only Owner/Admin aggregate decision health: selected and installed backends, counts, bounded latency window and error rate. Contains no prompts, transcripts, candidate names or model prose. F2 installs only the existing role backend.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "backend",
    "installed",
    "requests",
    "failures",
    "errorRate",
    "p50Ms",
    "p95Ms",
    "backends"
  ],
  "properties": {
    "backend": {
      "enum": [
        "role",
        "laya",
        "kev",
        "jev",
        "auto"
      ]
    },
    "installed": {
      "type": "array",
      "uniqueItems": true,
      "items": {
        "enum": [
          "role",
          "laya",
          "kev",
          "jev"
        ]
      }
    },
    "requests": {
      "type": "integer",
      "minimum": 0
    },
    "failures": {
      "type": "integer",
      "minimum": 0
    },
    "errorRate": {
      "type": "number",
      "minimum": 0,
      "maximum": 1
    },
    "p50Ms": {
      "type": "number",
      "minimum": 0
    },
    "p95Ms": {
      "type": "number",
      "minimum": 0
    },
    "backends": {
      "type": "object",
      "additionalProperties": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "requests",
          "failures"
        ],
        "properties": {
          "requests": {
            "type": "integer",
            "minimum": 0
          },
          "failures": {
            "type": "integer",
            "minimum": 0
          }
        }
      }
    }
  }
}
```

### `decision.test`

**Stability:** experimental · since 1.6.0

**Served by:** core

Human-only Owner/Admin bounded decision probe for one agent. Fixed synthetic parity choice, no caller prompt, tools, memory or transcript writes. Uses the production role router with budget, current privacy and auth. Returns aggregate outcome only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "ok",
    "durationMs",
    "outcome"
  ],
  "properties": {
    "ok": {
      "type": "boolean"
    },
    "durationMs": {
      "type": "number",
      "minimum": 0
    },
    "outcome": {
      "enum": [
        "accepted",
        "unavailable",
        "timeout",
        "invalid",
        "low-confidence",
        "privacy",
        "cancelled"
      ]
    },
    "backend": {
      "enum": [
        "role",
        "laya",
        "kev",
        "jev"
      ]
    }
  }
}
```

### `admin.engine.test`

**Stability:** experimental · since 1.6.0

**Served by:** core

Human-only Owner/Admin test of the active engine embedder or reranker through engine ports. Fixed small inputs, ten second deadline, no memory or session writes. May contact the configured provider or download local model artifacts under the host policy. Captioner is unsupported: this engine has no captioner role. Returns only safe failure classifications; never provider error messages or credentials.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "role"
  ],
  "properties": {
    "role": {
      "enum": [
        "embedder",
        "reranker",
        "captioner"
      ]
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "role",
    "ok",
    "durationMs"
  ],
  "properties": {
    "role": {
      "enum": [
        "embedder",
        "reranker",
        "captioner"
      ]
    },
    "ok": {
      "type": "boolean"
    },
    "durationMs": {
      "type": "integer",
      "minimum": 0
    },
    "model": {
      "type": "string",
      "maxLength": 256
    },
    "dimensions": {
      "type": "integer",
      "minimum": 1
    },
    "errorClass": {
      "enum": [
        "egress",
        "key",
        "download",
        "provider",
        "timeout",
        "unsupported"
      ]
    }
  }
}
```

### `models.test`

**Stability:** experimental · since 1.6.0

**Served by:** core

Human-only Owner/Admin model probe through the configured chat adapter and budget. Fixed prompt, no tools, memory or session writes. Ten second deadline. E_NOT_AVAILABLE reasons model-not-configured, model-test-timeout, model-test-failed. Embedding/reranking probes are not supported.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "model"
  ],
  "properties": {
    "model": {
      "type": "string",
      "minLength": 1,
      "maxLength": 1024
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "ok",
    "durationMs"
  ],
  "properties": {
    "ok": {
      "const": true
    },
    "durationMs": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

### `models.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

Lists models in the catalog, provider scan states, new model count, and warnings (D112).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "provider": {
      "type": "string"
    },
    "kind": {
      "$ref": "#/$defs/ModelKind"
    },
    "status": {
      "$ref": "#/$defs/CatalogModelStatus"
    },
    "newOnly": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "models",
    "providers",
    "newCount",
    "warnings"
  ],
  "properties": {
    "models": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ModelEntry"
      }
    },
    "providers": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ModelProviderState"
      }
    },
    "newCount": {
      "type": "integer",
      "minimum": 0
    },
    "warnings": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ModelScanWarning"
      }
    }
  }
}
```

### `models.scan`

**Stability:** experimental · since 1.5.0

**Served by:** core

Scans configured providers for available models, updating the catalog (D112).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "provider": {
      "type": "string"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "startedAt",
    "finishedAt",
    "providers"
  ],
  "properties": {
    "startedAt": {
      "type": "string"
    },
    "finishedAt": {
      "type": "string"
    },
    "providers": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ModelScanProviderResult"
      }
    }
  }
}
```

### `models.setOverride`

**Stability:** experimental · since 1.5.0

**Served by:** core

Sets or clears metadata overrides for a model, or creates a manual model entry (D112).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "provider",
    "id"
  ],
  "properties": {
    "provider": {
      "type": "string"
    },
    "id": {
      "type": "string"
    },
    "set": {
      "$ref": "#/$defs/ModelOverrides"
    },
    "clear": {
      "oneOf": [
        {
          "type": "array",
          "items": {
            "type": "string",
            "enum": [
              "displayName",
              "kind",
              "contextWindow",
              "capabilities",
              "aliases"
            ]
          }
        },
        {
          "type": "string",
          "enum": [
            "all"
          ]
        }
      ]
    },
    "create": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/ModelEntry"
}
```

### `models.removeManual`

**Stability:** experimental · since 1.5.0

**Served by:** core

Removes a manual model entry from the catalog (D112).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "provider",
    "id"
  ],
  "properties": {
    "provider": {
      "type": "string"
    },
    "id": {
      "type": "string"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "removed"
  ],
  "properties": {
    "removed": {
      "type": "boolean"
    }
  }
}
```

### `models.acknowledge`

**Stability:** experimental · since 1.5.0

**Served by:** core

Acknowledges newly discovered models, clearing the new-models indicator (D112).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "acknowledgedAt"
  ],
  "properties": {
    "acknowledgedAt": {
      "type": "string"
    }
  }
}
```

### `budget.status`

**Stability:** experimental · since 1.5.0

**Served by:** core

Usage per period (the current local day and month in the configured time zone) and per agent and model, plus every budget limit with its use and state (M2 L8, ADR-010 §4). Counts and ids only; never prompt content. Since 1.11.0, returns the active cacheReadWeight and additive freshInputTokens/countedTokens per period, agent and model. Raw inputTokens still includes cache reads and writes; countedTokens applies the active weight and rounds once per aggregate.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128,
      "description": "Only this agent's usage, and the global limits plus this agent's own"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "timeZone",
    "now",
    "periods",
    "limits"
  ],
  "properties": {
    "timeZone": {
      "type": "string"
    },
    "now": {
      "type": "string",
      "description": "RFC 3339"
    },
    "periods": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "period",
          "key",
          "start",
          "end",
          "total",
          "agents"
        ],
        "properties": {
          "period": {
            "enum": [
              "day",
              "month"
            ]
          },
          "key": {
            "type": "string",
            "description": "YYYY-MM-DD or YYYY-MM, local"
          },
          "start": {
            "type": "string"
          },
          "end": {
            "type": "string"
          },
          "total": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "events",
              "inputTokens",
              "outputTokens",
              "cacheReadTokens",
              "cacheWriteTokens"
            ],
            "properties": {
              "events": {
                "type": "integer",
                "minimum": 0
              },
              "inputTokens": {
                "type": "integer",
                "minimum": 0
              },
              "outputTokens": {
                "type": "integer",
                "minimum": 0
              },
              "cacheReadTokens": {
                "type": "integer",
                "minimum": 0
              },
              "cacheWriteTokens": {
                "type": "integer",
                "minimum": 0
              },
              "images": {
                "type": "integer",
                "minimum": 0,
                "description": "Generated images (media units; absent from an older core)"
              },
              "videoSeconds": {
                "type": "integer",
                "minimum": 0,
                "description": "Seconds of generated video, whole seconds rounded up (media units; absent from an older core)"
              },
              "freshInputTokens": {
                "type": "integer",
                "minimum": 0,
                "x-since": "1.11.0",
                "description": "Fresh input: sum of max(0, inputTokens - cacheReadTokens - cacheWriteTokens) per event. Absent from an older core."
              },
              "countedTokens": {
                "type": "integer",
                "minimum": 0,
                "x-since": "1.11.0",
                "description": "Input plus output with cache reads weighted at cacheReadWeight and capped to each event's input. Rounded up once per aggregate. Absent from an older core."
              }
            }
          },
          "agents": {
            "type": "array",
            "items": {
              "type": "object",
              "additionalProperties": false,
              "required": [
                "agentId",
                "total",
                "models"
              ],
              "properties": {
                "agentId": {
                  "type": "string"
                },
                "total": {
                  "type": "object",
                  "additionalProperties": false,
                  "required": [
                    "events",
                    "inputTokens",
                    "outputTokens",
                    "cacheReadTokens",
                    "cacheWriteTokens"
                  ],
                  "properties": {
                    "events": {
                      "type": "integer",
                      "minimum": 0
                    },
                    "inputTokens": {
                      "type": "integer",
                      "minimum": 0
                    },
                    "outputTokens": {
                      "type": "integer",
                      "minimum": 0
                    },
                    "cacheReadTokens": {
                      "type": "integer",
                      "minimum": 0
                    },
                    "cacheWriteTokens": {
                      "type": "integer",
                      "minimum": 0
                    },
                    "images": {
                      "type": "integer",
                      "minimum": 0,
                      "description": "Generated images (media units; absent from an older core)"
                    },
                    "videoSeconds": {
                      "type": "integer",
                      "minimum": 0,
                      "description": "Seconds of generated video, whole seconds rounded up (media units; absent from an older core)"
                    },
                    "freshInputTokens": {
                      "type": "integer",
                      "minimum": 0,
                      "x-since": "1.11.0",
                      "description": "Fresh input: sum of max(0, inputTokens - cacheReadTokens - cacheWriteTokens) per event. Absent from an older core."
                    },
                    "countedTokens": {
                      "type": "integer",
                      "minimum": 0,
                      "x-since": "1.11.0",
                      "description": "Input plus output with cache reads weighted at cacheReadWeight and capped to each event's input. Rounded up once per aggregate. Absent from an older core."
                    }
                  }
                },
                "models": {
                  "type": "array",
                  "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": [
                      "model",
                      "events",
                      "inputTokens",
                      "outputTokens",
                      "cacheReadTokens",
                      "cacheWriteTokens"
                    ],
                    "properties": {
                      "model": {
                        "type": "string"
                      },
                      "events": {
                        "type": "integer",
                        "minimum": 0
                      },
                      "inputTokens": {
                        "type": "integer",
                        "minimum": 0
                      },
                      "outputTokens": {
                        "type": "integer",
                        "minimum": 0
                      },
                      "cacheReadTokens": {
                        "type": "integer",
                        "minimum": 0
                      },
                      "cacheWriteTokens": {
                        "type": "integer",
                        "minimum": 0
                      },
                      "images": {
                        "type": "integer",
                        "minimum": 0
                      },
                      "videoSeconds": {
                        "type": "integer",
                        "minimum": 0
                      },
                      "freshInputTokens": {
                        "type": "integer",
                        "minimum": 0,
                        "x-since": "1.11.0",
                        "description": "Fresh input: sum of max(0, inputTokens - cacheReadTokens - cacheWriteTokens) per event. Absent from an older core."
                      },
                      "countedTokens": {
                        "type": "integer",
                        "minimum": 0,
                        "x-since": "1.11.0",
                        "description": "Input plus output with cache reads weighted at cacheReadWeight and capped to each event's input. Rounded up once per aggregate. Absent from an older core."
                      }
                    }
                  }
                }
              }
            }
          }
        }
      }
    },
    "limits": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/BudgetLimitState"
      }
    },
    "cacheReadWeight": {
      "type": "number",
      "minimum": 0,
      "maximum": 1,
      "x-since": "1.11.0",
      "description": "Active cache-read token weight; absent from a core predating RPC 1.11.0."
    }
  }
}
```

### `egress.status`

**Stability:** experimental · since 1.5.0

**Served by:** core

The outgoing-network policy in force (B4): normalised host allowlist, ports, loopback switch, configuration errors (a configuration with errors is deny-all) and counters of per-hop decisions by refusal reason. Read-only; never URLs or addresses.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "policy",
    "decisions",
    "since"
  ],
  "properties": {
    "policy": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "allowHosts",
        "allowPorts",
        "allowLoopback",
        "valid",
        "errors"
      ],
      "properties": {
        "allowHosts": {
          "type": "array",
          "items": {
            "type": "string"
          }
        },
        "allowPorts": {
          "type": "array",
          "items": {
            "type": "integer",
            "minimum": 1,
            "maximum": 65535
          }
        },
        "allowLoopback": {
          "type": "boolean"
        },
        "valid": {
          "type": "boolean"
        },
        "errors": {
          "type": "array",
          "items": {
            "type": "string"
          }
        }
      }
    },
    "decisions": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "allowed",
        "denied",
        "byReason"
      ],
      "properties": {
        "allowed": {
          "type": "integer",
          "minimum": 0
        },
        "denied": {
          "type": "integer",
          "minimum": 0
        },
        "byReason": {
          "type": "object",
          "additionalProperties": {
            "type": "integer",
            "minimum": 0
          }
        }
      }
    },
    "since": {
      "type": "string",
      "description": "RFC 3339: when the counters started (core start)"
    }
  }
}
```

### `budget.set`

**Stability:** experimental · since 1.5.0

**Served by:** core

Sets, changes or clears a budget limit and/or the time zone budget periods follow (M2 L8). A bound left out stays as it is; null clears it; a limit with no bound left is removed. Bounds are whole numbers in the limit's metric: `tokens` (input + output, output includes reported reasoning tokens), `images` (generated images) or `videoSeconds` (seconds of generated video, rounded up). A media-unit limit gates only media calls that use that unit; there is no money dimension. Since 1.11.0, also accepts cacheReadWeight (0 to 1, rounded to millionths); omitted settings and limits are preserved. Combined updates are atomic.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "minProperties": 1,
  "properties": {
    "limit": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "scope",
        "period",
        "metric"
      ],
      "properties": {
        "scope": {
          "enum": [
            "global",
            "agent"
          ]
        },
        "agentId": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128,
          "description": "Required for scope agent, refused for global"
        },
        "period": {
          "enum": [
            "day",
            "month"
          ]
        },
        "metric": {
          "enum": [
            "tokens",
            "images",
            "videoSeconds"
          ]
        },
        "soft": {
          "type": [
            "integer",
            "null"
          ],
          "minimum": 0
        },
        "hard": {
          "type": [
            "integer",
            "null"
          ],
          "minimum": 0
        }
      }
    },
    "timeZone": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "description": "An IANA zone name"
    },
    "cacheReadWeight": {
      "type": "number",
      "minimum": 0,
      "maximum": 1,
      "x-since": "1.11.0",
      "description": "Cache-read token weight; default 1 counts reads in full. Stored rounded to millionths. Omission preserves the active setting."
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "timeZone",
    "limits"
  ],
  "properties": {
    "timeZone": {
      "type": "string"
    },
    "limit": {
      "oneOf": [
        {
          "$ref": "#/$defs/BudgetLimit"
        },
        {
          "type": "null"
        }
      ],
      "description": "The limit as stored after the change; null when it was removed. Absent when no limit was supplied."
    },
    "limits": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/BudgetLimit"
      }
    },
    "cacheReadWeight": {
      "type": "number",
      "minimum": 0,
      "maximum": 1,
      "x-since": "1.11.0",
      "description": "Active cache-read token weight; absent from a core predating RPC 1.11.0."
    }
  }
}
```

### `admin.extensions.setup.get`

**Stability:** experimental · since 1.8.0

**Served by:** core

Declared extension secret slots and current availability, never values. Human Owner/Admin only; a missing backend leaves presence unknown. M-A7.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "available",
    "slots"
  ],
  "properties": {
    "name": {
      "type": "string"
    },
    "available": {
      "type": "boolean"
    },
    "slots": {
      "type": "array",
      "maxItems": 256,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "slot",
          "secret",
          "required",
          "present"
        ],
        "properties": {
          "slot": {
            "type": "string",
            "pattern": "^[A-Za-z][A-Za-z0-9_]{0,63}$"
          },
          "secret": {
            "type": "string",
            "maxLength": 133
          },
          "required": {
            "type": "boolean"
          },
          "present": {
            "type": [
              "boolean",
              "null"
            ]
          }
        }
      }
    }
  }
}
```

### `admin.extensions.setup.set`

**Stability:** experimental · since 1.8.0

**Served by:** core

Sets one installed extension's declared secret slot as ext:<name>:<slot>. Owner only. The value is write-only and never returned. M-A7.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "slot",
    "value"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "slot": {
      "type": "string",
      "pattern": "^[A-Za-z][A-Za-z0-9_]{0,63}$"
    },
    "value": {
      "type": "string",
      "minLength": 1,
      "maxLength": 65536
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "slot",
    "stored"
  ],
  "properties": {
    "name": {
      "type": "string"
    },
    "slot": {
      "type": "string"
    },
    "stored": {
      "const": true
    }
  }
}
```

### `admin.extensions.runtime.hold`

**Stability:** experimental · since 1.8.0

**Served by:** core

Stops an installed MCP registration and holds it while the supervisor changes its package. Direct local Owner connection only; API delegation and module credentials are refused. Returns metadata only. M-A7.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "held"
  ],
  "properties": {
    "name": {
      "type": "string"
    },
    "held": {
      "const": true
    }
  }
}
```

### `admin.extensions.runtime.release`

**Stability:** experimental · since 1.8.0

**Served by:** core

Releases a supervisor transaction hold and reconciles fresh MCP metadata. Direct local Owner connection only; API delegation and module credentials are refused. Returns metadata only. M-A7.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "released"
  ],
  "properties": {
    "name": {
      "type": "string"
    },
    "released": {
      "const": true
    }
  }
}
```

### `admin.extensions.runtime.status`

**Stability:** experimental · since 1.8.0

**Served by:** core

Current MCP runtime holdback metadata for the supervisor. Direct local Owner connection only; API delegation and module credentials are refused. Never returns paths or credentials. M-A7.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string"
    },
    "overlay": {
      "enum": [
        "needs-setup",
        "error"
      ]
    },
    "reason": {
      "enum": [
        "auth-required"
      ]
    }
  }
}
```

### `admin.extensions.auth.start`

**Stability:** experimental · since 1.8.0

**Served by:** core

Explicitly starts a bounded MCP login for this human Owner/Admin and server. Client registration is supplied as a real client ID and literal-loopback redirect URI pair, or by host configuration. Agent discovery never starts login. M-A8.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "dependentRequired": {
    "clientId": [
      "redirectUri"
    ],
    "redirectUri": [
      "clientId"
    ]
  },
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "clientId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2048,
      "pattern": "^[^\\u0000-\\u0020\\u007f]+$"
    },
    "redirectUri": {
      "type": "string",
      "maxLength": 2048,
      "format": "uri",
      "pattern": "^http://(?:127\\.0\\.0\\.1|\\[::1\\]):[0-9]{1,5}/"
    },
    "method": {
      "$ref": "#/$defs/ExtAuthMethod"
    },
    "pasteCallback": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/ExtAuthAttempt"
}
```

### `admin.extensions.auth.status`

**Stability:** experimental · since 1.8.0

**Served by:** core

Returns only this initiating human's extension login interaction metadata. Foreign attempts and agent callers are denied. M-A8.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "attemptId"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "attemptId": {
      "type": "string",
      "format": "uuid"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/ExtAuthAttempt"
}
```

### `admin.extensions.auth.submit`

**Stability:** experimental · since 1.8.0

**Served by:** core

Submits a write-only pasted MCP callback URL to this human's attempt. No callback code, verifier or credential is returned or logged. M-A8.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "attemptId",
    "callbackUrl"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "attemptId": {
      "type": "string",
      "format": "uuid"
    },
    "callbackUrl": {
      "type": "string",
      "minLength": 1,
      "maxLength": 8192
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/ExtAuthAttempt"
}
```

### `admin.extensions.auth.cancel`

**Stability:** experimental · since 1.8.0

**Served by:** core

Cancels this initiating human's MCP login and invalidates pending callback/device work. No token is returned. M-A8.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "attemptId"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "attemptId": {
      "type": "string",
      "format": "uuid"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/ExtAuthAttempt"
}
```

### `secret.status`

**Stability:** experimental · since 1.5.0

**Served by:** core

Which secret backend is in use (OS keyring first, then the opt-in encrypted file), why, and how many secrets it holds. Owner only (M2, ADR-005).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "$ref": "#/$defs/SecretStatus"
}
```

### `secret.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

Secret names and metadata, never values. Owner only (M2, ADR-005).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "secrets"
  ],
  "properties": {
    "secrets": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SecretMeta"
      }
    }
  }
}
```

### `auth.login.start`

**Stability:** experimental · since 1.5.0

**Served by:** core

Begins a provider OAuth login (OpenAI: Sign in with ChatGPT, PKCE on a 127.0.0.1 loopback listener). Returns the authorize URL, the loopback port and a login id for `auth.login.await` / `auth.login.cancel`. Human principals only; the Owner's own credentials (D110, ADR-005). The URL is single-use and is never logged.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {
    "provider": {
      "type": "string",
      "enum": [
        "openai"
      ]
    },
    "credentialId": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "attemptId",
    "authorizeUrl",
    "callbackPort"
  ],
  "properties": {
    "attemptId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "authorizeUrl": {
      "type": "string",
      "minLength": 1,
      "maxLength": 4096
    },
    "callbackPort": {
      "type": "integer",
      "minimum": 1,
      "maximum": 65535
    }
  }
}
```

### `auth.login.await`

**Stability:** experimental · since 1.5.0

**Served by:** core

Waits for a started login to finish (callback, timeout or cancel) and returns the stored credential's metadata. A login whose awaiting connection closes is cancelled. Failures carry `reason`: `state-mismatch`, `access-denied`, `login-timeout`, `login-cancelled`, `port-in-use` and the other closed login codes. Human principals only; Owner only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "attemptId"
  ],
  "properties": {
    "attemptId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/AuthCredential"
}
```

### `auth.login.cancel`

**Stability:** experimental · since 1.5.0

**Served by:** core

Cancels a pending login started by the caller; a waiting `auth.login.await` fails with reason `login-cancelled`. Human principals only; Owner only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "attemptId"
  ],
  "properties": {
    "attemptId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "cancelled"
  ],
  "properties": {
    "cancelled": {
      "type": "boolean"
    }
  }
}
```

### `auth.credentials.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

The caller's saved provider logins: ids, workspace and expiry, never a token or client id. Human principals only; Owner only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "credentials"
  ],
  "properties": {
    "credentials": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/AuthCredential"
      }
    }
  }
}
```

### `auth.logout`

**Stability:** experimental · since 1.5.0

**Served by:** core

Removes a saved provider login and its local token state (provider revocation is attempted). An unknown id is E_NOT_FOUND. Human principals only; Owner only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "loggedOut"
  ],
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "loggedOut": {
      "type": "boolean"
    }
  }
}
```

### `agent.pause`

**Stability:** experimental · since 1.5.0

**Served by:** core

Human-only lifecycle state. Paused agents admit no new work; archive retains all data. Unarchive preserves the pause flag.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "paused",
    "archived",
    "deleted"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "paused": {
      "type": "boolean"
    },
    "archived": {
      "type": "boolean"
    },
    "deleted": {
      "type": "boolean"
    }
  }
}
```

### `agent.resume`

**Stability:** experimental · since 1.5.0

**Served by:** core

Human-only lifecycle state. Paused agents admit no new work; archive retains all data. Unarchive preserves the pause flag.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "paused",
    "archived",
    "deleted"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "paused": {
      "type": "boolean"
    },
    "archived": {
      "type": "boolean"
    },
    "deleted": {
      "type": "boolean"
    }
  }
}
```

### `agent.archive`

**Stability:** experimental · since 1.5.0

**Served by:** core

Human-only lifecycle state. Paused agents admit no new work; archive retains all data. Unarchive preserves the pause flag.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "paused",
    "archived",
    "deleted"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "paused": {
      "type": "boolean"
    },
    "archived": {
      "type": "boolean"
    },
    "deleted": {
      "type": "boolean"
    }
  }
}
```

### `agent.unarchive`

**Stability:** experimental · since 1.5.0

**Served by:** core

Human-only lifecycle state. Paused agents admit no new work; archive retains all data. Unarchive preserves the pause flag.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "paused",
    "archived",
    "deleted"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "paused": {
      "type": "boolean"
    },
    "archived": {
      "type": "boolean"
    },
    "deleted": {
      "type": "boolean"
    }
  }
}
```

### `agent.export`

**Stability:** experimental · since 1.5.0

**Served by:** core

Secret-redacted UTF-8 JSON bundle with an Ed25519 signature of the SHA-256 manifest hash. offerOnly offers an export without reading data; the offer is actor-bound and valid for ten minutes. Agent-private/workspace engine cards plus the authenticated exporter's own user cards only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "offerOnly": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "offerId",
    "expiresAt"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "offerId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "expiresAt": {
      "type": "integer",
      "minimum": 0
    },
    "bundle": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "format",
        "files",
        "manifest",
        "manifestHash",
        "algorithm",
        "publicKey",
        "signature"
      ],
      "properties": {
        "format": {
          "enum": [
            "plur1bus.agent-export/1"
          ]
        },
        "files": {
          "type": "array",
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "path",
              "text"
            ],
            "properties": {
              "path": {
                "type": "string",
                "minLength": 1,
                "maxLength": 128
              },
              "text": {
                "type": "string"
              }
            }
          }
        },
        "manifest": {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "format",
            "agentId",
            "files"
          ],
          "properties": {
            "format": {
              "enum": [
                "plur1bus.agent-export/1"
              ]
            },
            "agentId": {
              "$ref": "#/$defs/AgentId"
            },
            "files": {
              "type": "array",
              "items": {
                "type": "object",
                "additionalProperties": false,
                "required": [
                  "path",
                  "bytes",
                  "sha256"
                ],
                "properties": {
                  "path": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 128
                  },
                  "bytes": {
                    "type": "integer",
                    "minimum": 0
                  },
                  "sha256": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": 64
                  }
                }
              }
            },
            "rights": {
              "type": "object",
              "additionalProperties": {
                "enum": [
                  "use",
                  "manage"
                ]
              }
            },
            "requiredSecrets": {
              "type": "array",
              "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": 128
              },
              "maxItems": 128,
              "uniqueItems": true
            }
          }
        },
        "manifestHash": {
          "type": "string",
          "minLength": 1,
          "maxLength": 64
        },
        "algorithm": {
          "enum": [
            "Ed25519"
          ]
        },
        "publicKey": {
          "type": "string",
          "minLength": 1,
          "maxLength": 256
        },
        "signature": {
          "type": "string",
          "minLength": 1,
          "maxLength": 256
        }
      }
    }
  }
}
```

### `agent.delete`

**Stability:** experimental · since 1.5.0

**Served by:** core

Archive-first erasure with typed display name and a live export offer. E_NOT_AVAILABLE engine-erasure-unavailable until the pinned engine supplies an erasure API. Never deletes a store directly.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "confirmName",
    "exportOfferId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "confirmName": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "exportOfferId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "deleted"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "deleted": {
      "type": "boolean"
    }
  }
}
```

### `user.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

People and role presets, Owner/Admin only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "users"
  ],
  "properties": {
    "users": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "displayName",
          "role"
        ],
        "properties": {
          "id": {
            "type": "string",
            "minLength": 1,
            "maxLength": 128
          },
          "disabled": {
            "type": "boolean"
          },
          "displayName": {
            "type": "string",
            "minLength": 1,
            "maxLength": 128
          },
          "role": {
            "enum": [
              "owner",
              "admin",
              "operator",
              "member",
              "viewer"
            ]
          }
        }
      }
    }
  }
}
```

### `user.disable`

**Stability:** experimental · since 1.6.0

**Served by:** core

Change Core person status; preserve rights, protect the last active Owner and audit.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "reason": {
      "type": "string",
      "maxLength": 200
    }
  },
  "required": [
    "userId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "disabled": {
      "type": "boolean"
    }
  },
  "required": [
    "userId",
    "disabled"
  ]
}
```

### `user.enable`

**Stability:** experimental · since 1.6.0

**Served by:** core

Change Core person status; preserve rights, protect the last active Owner and audit.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  },
  "required": [
    "userId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "disabled": {
      "type": "boolean"
    }
  },
  "required": [
    "userId",
    "disabled"
  ]
}
```

### `admin.api.person.resolve`

**Stability:** experimental · since 1.6.0

**Served by:** core

API credential only; never exposed to browsers or WebMCP.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  },
  "required": [
    "userId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `admin.api.invite.validate`

**Stability:** experimental · since 1.6.0

**Served by:** core

API credential only; never exposed to browsers or WebMCP.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "token": {
      "type": "string",
      "maxLength": 256
    }
  },
  "required": [
    "token"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "role": {
      "type": "string"
    }
  },
  "required": [
    "userId",
    "role"
  ]
}
```

### `user.role.set`

**Stability:** experimental · since 1.5.0

**Served by:** core

Assign a role preset; only an Owner may change ownership. Last Owner cannot be demoted. Audited.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "userId",
    "role"
  ],
  "properties": {
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "role": {
      "enum": [
        "owner",
        "admin",
        "operator",
        "member",
        "viewer"
      ]
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "userId",
    "role"
  ],
  "properties": {
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "role": {
      "enum": [
        "owner",
        "admin",
        "operator",
        "member",
        "viewer"
      ]
    }
  }
}
```

### `user.invite.create`

**Stability:** experimental · since 1.5.0

**Served by:** core

Create a human and a one-time Identity pairing invitation with a fixed role (never Owner). The pairing code is returned here only and lives at most 60 minutes; redeem/confirm through identity.pair.claim/confirm. With params.origin a shareable link (256-bit one-time token, valid ttlMinutes up to 30 days) is returned once as well; only the token hash is stored. Redeem the link through user.invite.redeem.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "displayName",
    "role",
    "channel"
  ],
  "properties": {
    "displayName": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "role": {
      "enum": [
        "owner",
        "admin",
        "operator",
        "member",
        "viewer"
      ]
    },
    "channel": {
      "type": "string",
      "minLength": 1,
      "maxLength": 32
    },
    "expiresInMinutes": {
      "type": "integer",
      "minimum": 1,
      "maximum": 60
    },
    "ttlMinutes": {
      "description": "Validity of the shareable link in minutes (presets 1h, 24h, 7d, 30d or a custom value up to 30 days). Exclusive with expiresInMinutes; default 60.",
      "type": "integer",
      "minimum": 1,
      "maximum": 43200
    },
    "origin": {
      "description": "Web origin (scheme://host[:port], no path) the shareable link is built on. Without it no link is created.",
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "userId",
    "role",
    "channel",
    "expiresAt",
    "code"
  ],
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "role": {
      "enum": [
        "owner",
        "admin",
        "operator",
        "member",
        "viewer"
      ]
    },
    "channel": {
      "type": "string",
      "minLength": 1,
      "maxLength": 32
    },
    "expiresAt": {
      "type": "integer",
      "minimum": 0
    },
    "code": {
      "type": "string",
      "minLength": 1,
      "maxLength": 16
    },
    "link": {
      "description": "Shareable one-time link, present only when params.origin was given. Shown exactly once: only its hash is stored.",
      "type": "string",
      "minLength": 1,
      "maxLength": 512
    }
  }
}
```

### `user.invite.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

Invitation metadata without codes or tokens. shareable invitations report their own state (pending, redeemed, revoked, expired) and keep it across restarts.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "invites"
  ],
  "properties": {
    "invites": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "userId",
          "role",
          "channel",
          "expiresAt",
          "state"
        ],
        "properties": {
          "id": {
            "type": "string",
            "minLength": 1,
            "maxLength": 128
          },
          "userId": {
            "type": "string",
            "minLength": 1,
            "maxLength": 128
          },
          "role": {
            "enum": [
              "owner",
              "admin",
              "operator",
              "member",
              "viewer"
            ]
          },
          "channel": {
            "type": "string",
            "minLength": 1,
            "maxLength": 32
          },
          "expiresAt": {
            "type": "integer",
            "minimum": 0
          },
          "state": {
            "enum": [
              "pending",
              "claimed",
              "confirmed",
              "declined",
              "expired",
              "revoked",
              "redeemed"
            ]
          },
          "shareable": {
            "type": "boolean"
          },
          "createdAt": {
            "type": "integer",
            "minimum": 0
          }
        }
      }
    }
  }
}
```

### `user.invite.revoke`

**Stability:** experimental · since 1.5.0

**Served by:** core

Revoke pending or claimed invitation proof before confirmation. A confirmed link must be unlinked through Identity.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "inviteId"
  ],
  "properties": {
    "inviteId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "revoked"
  ],
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "revoked": {
      "type": "boolean"
    }
  }
}
```

### `user.invite.redeem`

**Stability:** experimental · since 1.6.0

**Served by:** core

Redeems a shareable invitation link's one-time token exactly once and returns the invited person. An unknown, expired, revoked or already used token all answer the same E_INVITE_INVALID without a reason; failed attempts are rate-limited per connection and overall (E_DENIED reason=rate-limited). The token is never logged, audited or echoed.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "token"
  ],
  "properties": {
    "token": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "userId",
    "displayName",
    "role"
  ],
  "properties": {
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "displayName": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "role": {
      "enum": [
        "admin",
        "operator",
        "member",
        "viewer"
      ]
    }
  }
}
```

### `agent.owner.assign`

**Stability:** experimental · since 1.27.0

**Served by:** core

D134: an Owner or Admin assigns an active initial owner who can use an existing agent with no stored owner. Assigning the same owner is idempotent. Audited. An existing owner cannot be replaced.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "userId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "userId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

### `agent.rights.get`

**Stability:** experimental · since 1.5.0

**Served by:** core

List explicitly assigned per-agent rights, Owner/Admin only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "rights"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "rights": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "userId",
          "right"
        ],
        "properties": {
          "userId": {
            "type": "string",
            "minLength": 1,
            "maxLength": 128
          },
          "right": {
            "enum": [
              "use",
              "manage"
            ]
          }
        }
      }
    }
  }
}
```

### `agent.rights.set`

**Stability:** experimental · since 1.5.0

**Served by:** core

Assign use/manage; null revokes the explicit right. Role and token scopes still narrow it.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "userId",
    "right"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "right": {
      "enum": [
        "use",
        "manage",
        null
      ]
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "userId",
    "right"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "right": {
      "enum": [
        "use",
        "manage",
        null
      ]
    }
  }
}
```

### `breakglass.request`

**Stability:** experimental · since 1.5.0

**Served by:** core

Request an audited read-only window for another person. Affected person receives a durable notice; reason and window bounds come from breakglass configuration (defaults 10-500 trimmed characters, 1-60 minutes).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "targetUserId",
    "reason"
  ],
  "properties": {
    "targetUserId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "reason": {
      "type": "string",
      "minLength": 1,
      "maxLength": 10000
    },
    "windowMinutes": {
      "type": "integer",
      "minimum": 1,
      "maximum": 1440
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "holderUserId",
    "targetUserId",
    "reason",
    "issuedAt",
    "expiresAt"
  ],
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "holderUserId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "targetUserId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "reason": {
      "type": "string",
      "minLength": 1,
      "maxLength": 10000
    },
    "issuedAt": {
      "type": "integer",
      "minimum": 0
    },
    "expiresAt": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

### `inbox.list`

**Stability:** experimental · since 1.6.0

**Served by:** core

List the authenticated person's own inbox entries, newest first. Dismissed entries are hidden unless includeDismissed. A cursor from a previous page that is not valid fails with E_INBOX_CURSOR.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "kinds": {
      "type": "array",
      "uniqueItems": true,
      "maxItems": 8,
      "items": {
        "$ref": "#/$defs/InboxKind"
      }
    },
    "unreadOnly": {
      "type": "boolean"
    },
    "includeDismissed": {
      "type": "boolean"
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 200
    },
    "cursor": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "entries",
    "nextCursor"
  ],
  "properties": {
    "entries": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/InboxEntry"
      }
    },
    "nextCursor": {
      "type": [
        "string",
        "null"
      ]
    }
  }
}
```

### `inbox.count`

**Stability:** experimental · since 1.6.0

**Served by:** core

Unread, not dismissed inbox entries per kind (every kind is present) and the number of visible entries, for badges.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "unread",
    "total"
  ],
  "properties": {
    "unread": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "breakglass",
        "approval",
        "job-failed",
        "update",
        "media-index",
        "pairing",
        "channel",
        "system"
      ],
      "properties": {
        "breakglass": {
          "type": "integer",
          "minimum": 0
        },
        "approval": {
          "type": "integer",
          "minimum": 0
        },
        "job-failed": {
          "type": "integer",
          "minimum": 0
        },
        "update": {
          "type": "integer",
          "minimum": 0
        },
        "media-index": {
          "type": "integer",
          "minimum": 0
        },
        "pairing": {
          "type": "integer",
          "minimum": 0
        },
        "channel": {
          "type": "integer",
          "minimum": 0
        },
        "system": {
          "type": "integer",
          "minimum": 0
        }
      }
    },
    "total": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

### `inbox.markRead`

**Stability:** experimental · since 1.6.0

**Served by:** core

Mark the person's own entries read: `ids` (1-500) or `all: true`, exactly one of them. Ids of other people's entries change nothing. Returns how many entries changed.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "minProperties": 1,
  "properties": {
    "ids": {
      "type": "array",
      "minItems": 1,
      "maxItems": 500,
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 64
      }
    },
    "all": {
      "type": "boolean",
      "const": true
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "changed"
  ],
  "properties": {
    "changed": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

### `inbox.dismiss`

**Stability:** experimental · since 1.6.0

**Served by:** core

Dismiss the person's own entries (1-500 ids); they are hidden and count as read. Ids of other people's entries change nothing. Returns how many entries changed.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "ids"
  ],
  "properties": {
    "ids": {
      "type": "array",
      "minItems": 1,
      "maxItems": 500,
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 64
      }
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "changed"
  ],
  "properties": {
    "changed": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

### `breakglass.notices`

**Stability:** experimental · since 1.5.0

**Served by:** core

Read up to 200 durable break-glass notices affecting the authenticated person. Self-scoped; all human roles. Live grants still require Owner/Admin.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "notices"
  ],
  "properties": {
    "notices": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "kind",
          "userId",
          "grantId",
          "holderUserId",
          "reason",
          "expiresAt"
        ],
        "properties": {
          "kind": {
            "enum": [
              "granted"
            ]
          },
          "userId": {
            "type": "string"
          },
          "grantId": {
            "type": "string"
          },
          "holderUserId": {
            "type": "string"
          },
          "reason": {
            "type": "string"
          },
          "expiresAt": {
            "type": "integer"
          }
        }
      }
    }
  }
}
```

### `breakglass.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

List the authenticated holder's live grants; sweeps expiry and audits it.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "grants"
  ],
  "properties": {
    "grants": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "holderUserId",
          "targetUserId",
          "reason",
          "issuedAt",
          "expiresAt"
        ],
        "properties": {
          "id": {
            "type": "string",
            "minLength": 1,
            "maxLength": 128
          },
          "holderUserId": {
            "type": "string",
            "minLength": 1,
            "maxLength": 128
          },
          "targetUserId": {
            "type": "string",
            "minLength": 1,
            "maxLength": 128
          },
          "reason": {
            "type": "string",
            "minLength": 1,
            "maxLength": 500
          },
          "issuedAt": {
            "type": "integer",
            "minimum": 0
          },
          "expiresAt": {
            "type": "integer",
            "minimum": 0
          }
        }
      }
    }
  }
}
```

### `breakglass.revoke`

**Stability:** experimental · since 1.5.0

**Served by:** core

Revoke a read-only grant; only the holder or an Owner may revoke it.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "grantId"
  ],
  "properties": {
    "grantId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "revoked"
  ],
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "revoked": {
      "type": "boolean"
    }
  }
}
```

### `pairing.qr`

**Stability:** experimental · since 1.5.0

**Served by:** core

Read-only formatting of an existing, unexpired pairing link with packages/remote-access QR payload. Does not issue a code, verify an offer tag, pair or store a device. Owner/Admin people only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "link"
  ],
  "properties": {
    "link": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2331
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "link",
    "qr",
    "expiresAt"
  ],
  "properties": {
    "link": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2331
    },
    "qr": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "text",
        "mode",
        "errorCorrection",
        "length",
        "maxLength",
        "fits"
      ],
      "properties": {
        "text": {
          "type": "string",
          "minLength": 1,
          "maxLength": 2331
        },
        "mode": {
          "enum": [
            "byte"
          ]
        },
        "errorCorrection": {
          "enum": [
            "M"
          ]
        },
        "length": {
          "type": "integer",
          "minimum": 0
        },
        "maxLength": {
          "type": "integer",
          "minimum": 0
        },
        "fits": {
          "type": "boolean"
        }
      }
    },
    "expiresAt": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

### `auth.status`

**Stability:** experimental · since 1.5.0

**Served by:** core

Saved provider logins plus the number of logins in progress. Human principals only; Owner only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "credentials",
    "pendingLogins"
  ],
  "properties": {
    "credentials": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/AuthCredential"
      }
    },
    "pendingLogins": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

### `channel.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

Every known channel (the config schema's `channels.*` plus any registered with the switchboard): id, whether it is enabled, whether its secrets are all stored (`configured`), and its state and health. `host` is false while the core runs no switchboard, in which case every state is `not-registered`. Owner/Admin, people only (R3).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "host",
    "channels"
  ],
  "properties": {
    "host": {
      "type": "boolean"
    },
    "channels": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ChannelSummary"
      }
    }
  }
}
```

### `channel.crypto`

**Stability:** experimental · since 1.6.0

**Served by:** core

Experimental owner/admin SAS control for opt-in Matrix memory crypto. Non-persistent; verification is lost after restart. Confirm only after comparing displayed SAS with the peer device. Never returns private keys.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "action"
  ],
  "properties": {
    "id": {
      "const": "matrix",
      "type": "string"
    },
    "action": {
      "type": "string",
      "enum": [
        "start",
        "inspect",
        "accept",
        "confirm",
        "cancel"
      ]
    },
    "userId": {
      "type": "string",
      "maxLength": 255
    },
    "deviceId": {
      "type": "string",
      "maxLength": 255
    },
    "flowId": {
      "type": "string",
      "maxLength": 255
    },
    "confirmed": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true,
  "properties": {
    "flowId": {
      "type": "string"
    },
    "mode": {
      "type": "string",
      "enum": [
        "memory"
      ]
    },
    "warning": {
      "type": "string"
    },
    "done": {
      "type": "boolean"
    },
    "cancelled": {
      "type": "boolean"
    },
    "emoji": {
      "type": "array",
      "items": {
        "type": "object",
        "required": [
          "symbol",
          "description"
        ],
        "properties": {
          "symbol": {
            "type": "string"
          },
          "description": {
            "type": "string"
          }
        }
      }
    },
    "decimals": {
      "type": "array",
      "items": {
        "type": "integer"
      }
    }
  }
}
```

### `channel.get`

**Stability:** experimental · since 1.5.0

**Served by:** core

One channel in detail: effective configuration with every `*Secret` key shown as `{ secret: <name>, present }` (never a value), missing secrets, state, last error, a live health probe when it runs, the key's restart class and how `/link` pairing works on it. Unknown id is E_NOT_FOUND `unknown-channel`. Owner/Admin, people only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/ChannelId"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/ChannelDetail"
}
```

### `channel.enable`

**Stability:** experimental · since 1.5.0

**Served by:** core

Sets `channels.<id>.enabled` to true through the supervisor's `config.set`; the channel's module restarts per the key's restart class. Enabling a channel whose secrets are not stored succeeds and lists them in `missing`. A change that is already in effect writes nothing (`changed: false`). `reason`: `unknown-channel`, `not-configurable`, `config-not-writable` (no supervisor). Owner/Admin, people only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/ChannelId"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/ChannelToggle"
}
```

### `channel.disable`

**Stability:** experimental · since 1.5.0

**Served by:** core

Sets `channels.<id>.enabled` to false through the supervisor's `config.set`; the channel's module restarts (stops) per the key's restart class. Same errors as `channel.enable`. Owner/Admin, people only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/ChannelId"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/ChannelToggle"
}
```

### `channel.set`

**Stability:** experimental · since 1.5.0

**Served by:** core

Sets one key of a channel (`key` is the path under `channels.<id>`, e.g. `allowlist` or `imap.host`). Give exactly one of `value` (a JSON value) or `text` (the raw text, interpreted by the key's schema type so ids with leading zeros or 25 digits survive). The result is validated against the config schema before anything is written. A `*Secret` key takes a secret NAME: a value that looks like a credential is refused with `reason: secret-value` and is never echoed or stored. `reason`: `invalid-key`, `unknown-key`, `invalid-value` (`detail` names the schema complaint), `value-required`, `secret-value`, `unknown-channel`, `not-configurable`, `config-not-writable`. Owner/Admin, people only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "key"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/ChannelId"
    },
    "key": {
      "type": "string",
      "pattern": "^[A-Za-z][A-Za-z0-9]{0,63}(\\.[A-Za-z][A-Za-z0-9]{0,63}){0,3}$"
    },
    "value": {},
    "text": {
      "type": "string",
      "maxLength": 8192
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "key",
    "changed",
    "restart"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/ChannelId"
    },
    "key": {
      "type": "string"
    },
    "changed": {
      "type": "boolean"
    },
    "restart": {
      "$ref": "#/$defs/ChannelRestart"
    },
    "value": {},
    "secret": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "name",
        "present"
      ],
      "properties": {
        "name": {
          "type": "string"
        },
        "present": {
          "type": "boolean"
        }
      }
    }
  }
}
```

### `channel.test`

**Stability:** experimental · since 1.5.0

**Served by:** core

Health check of one channel (a live probe when it runs). With `sendOwner: true` it also sends one fixed test text to the caller's own linked identity on that channel (never to a recipient the caller names); that needs the write action. `reason`: `channel-not-running`, `owner-not-linked`, `send-failed`. Owner/Admin, people only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/ChannelId"
    },
    "sendOwner": {
      "type": "boolean",
      "default": false
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "ok",
    "state",
    "sent"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/ChannelId"
    },
    "ok": {
      "type": "boolean"
    },
    "state": {
      "type": "string"
    },
    "detail": {
      "type": "string"
    },
    "sent": {
      "type": "boolean"
    },
    "sentTo": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "linkId"
      ],
      "properties": {
        "linkId": {
          "type": "string"
        }
      }
    }
  }
}
```

### `channel.status`

**Stability:** experimental · since 1.5.0

**Served by:** core

All channels, compact: id, enabled, state, health and the last error. Owner/Admin, people only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "host",
    "channels"
  ],
  "properties": {
    "host": {
      "type": "boolean"
    },
    "channels": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "enabled",
          "state",
          "health"
        ],
        "properties": {
          "id": {
            "$ref": "#/$defs/ChannelId"
          },
          "enabled": {
            "type": "boolean"
          },
          "state": {
            "type": "string"
          },
          "health": {
            "$ref": "#/$defs/ChannelHealth"
          },
          "lastError": {
            "type": "string"
          }
        }
      }
    }
  }
}
```

### `media.search`

**Stability:** experimental · since 1.5.0

**Served by:** core

Searches the media index (image, video, audio) with text or by a medium it already knows: give exactly one of `text` and `likeMediaId`. A text query is embedded by the TEXT encoder of the MEDIA model (vectors of different spaces are never compared). `kinds` narrows the result, `limit` defaults to 20. With `fuseCaptions` the ranks are fused with the caption hits of the text index (reciprocal rank fusion over ranks, never over vectors). Results are filtered to the media the caller may read; an agent sees its own scope. Reasons: `text-or-like-required` / `text-and-like-exclusive` (E_INVALID_PARAMS). E_MEDIA_* codes: the media index refused or cannot run (capability, licence, “Only local models”, availability, dimension, unsupported kind). Every principal with read access; agents within their own scope.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {
    "text": {
      "type": "string",
      "minLength": 1,
      "maxLength": 4096
    },
    "likeMediaId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "kinds": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/MediaIndexKind"
      },
      "uniqueItems": true,
      "minItems": 1,
      "maxItems": 3
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 100,
      "default": 20
    },
    "fuseCaptions": {
      "type": "boolean",
      "default": false
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "hits"
  ],
  "properties": {
    "hits": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/MediaSearchHit"
      }
    }
  }
}
```

### `media.index.status`

**Stability:** experimental · since 1.5.0

**Served by:** core

State of the media index: whether it is enabled, provider, model, dimension and fingerprint, counts per state and the backfill progress. Every principal with read access (agents included).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "$ref": "#/$defs/MediaIndexStatus"
}
```

### `media.index.pause`

**Stability:** experimental · since 1.5.0

**Served by:** core

Pauses the background backfill of the media index (pausedReason `user`). Idempotent. Returns the new status. Owner/Admin, people only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "$ref": "#/$defs/MediaIndexStatus"
}
```

### `media.index.resume`

**Stability:** experimental · since 1.5.0

**Served by:** core

Resumes a paused backfill of the media index. Idempotent. Returns the new status. Owner/Admin, people only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {}
}
```

**result**

```json
{
  "$ref": "#/$defs/MediaIndexStatus"
}
```

### `media.index.reindex`

**Stability:** experimental · since 1.5.0

**Served by:** core

Starts a full re-index of the media index in the background. `confirm` must be true (E_INVALID_PARAMS reason=confirmation-required otherwise). Returns the new status. Owner/Admin, people only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "confirm"
  ],
  "properties": {
    "confirm": {
      "const": true
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/MediaIndexStatus"
}
```

### `media.caption.set`

**Stability:** experimental · since 1.5.0

**Served by:** core

Sets the caption of a medium (source `user`); the caption is a memory entry of the text index and is re-embedded. E_NOT_FOUND when the medium is unknown or the caller may not see it, E_DENIED when the caller may not edit it. People who may edit the medium; agents never.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "mediaId",
    "text"
  ],
  "properties": {
    "mediaId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "text": {
      "type": "string",
      "minLength": 1,
      "maxLength": 4096
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "ok"
  ],
  "properties": {
    "ok": {
      "const": true
    }
  }
}
```

### `secret.describe`

**Stability:** experimental · since 1.6.0

**Served by:** core

Owner and human only. Changes a secret description without supplying or exposing its value. Empty description clears it. Rejects any contiguous secret fragment of at least eight characters. Backend validates under its serialization; credential bytes and existing leases are unchanged. Audited before mutation.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "description"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^(?:[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}|ext:[a-z0-9][a-z0-9._-]{0,63}:[A-Za-z][A-Za-z0-9_]{0,63})$"
    },
    "description": {
      "type": "string",
      "maxLength": 200
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/SecretMeta"
}
```

### `secret.grants.list`

**Stability:** experimental · since 1.6.0

**Served by:** core

Owner and human only. Read-only effective agent lease grants and separately labelled config references. Agent leases are currently disabled, so grants is empty; a configuration reference never grants authority. No secret values or lease handles.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentLeasesEnabled",
    "grants",
    "references"
  ],
  "properties": {
    "agentLeasesEnabled": {
      "const": false
    },
    "grants": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": true
      }
    },
    "references": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "agentId",
          "name",
          "scope",
          "present",
          "leaseAllowed"
        ],
        "properties": {
          "agentId": {
            "type": "string"
          },
          "name": {
            "type": "string",
            "pattern": "^(?:[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}|ext:[a-z0-9][a-z0-9._-]{0,63}:[A-Za-z][A-Za-z0-9_]{0,63})$"
          },
          "scope": {
            "type": "array",
            "items": {
              "type": "string"
            }
          },
          "present": {
            "type": "boolean"
          },
          "leaseAllowed": {
            "const": false
          }
        }
      }
    }
  }
}
```

### `secret.set`

**Stability:** experimental · since 1.5.0

**Served by:** core

Creates or replaces a secret, with an optional description; leases on the old value are revoked. The value is write-only: the result carries metadata only. A value of fewer than 8 characters is accepted, but the log redactor does not mask values that short, so the result then carries a `warning`. Owner only; every call is audited (M2, ADR-005).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "value"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^(?:[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}|ext:[a-z0-9][a-z0-9._-]{0,63}:[A-Za-z][A-Za-z0-9_]{0,63})$"
    },
    "value": {
      "type": "string",
      "minLength": 1,
      "maxLength": 65536
    },
    "description": {
      "type": "string",
      "maxLength": 200,
      "description": "What the secret is for (one line of plain text, at most 200 characters, never the value); the agent's `secret_names` tool shows it. Absent: a replacement keeps the stored description. Empty: removes it."
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/SecretSetOutcome"
}
```

### `secret.get`

**Stability:** experimental · since 1.5.0

**Served by:** core

A secret's metadata; with `reveal: true` also its value, the only RPC that returns one. Owner only; the call is audited before the value is released (M2, ADR-005).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^(?:[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}|ext:[a-z0-9][a-z0-9._-]{0,63}:[A-Za-z][A-Za-z0-9_]{0,63})$"
    },
    "reveal": {
      "type": "boolean",
      "default": false
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "secret"
  ],
  "properties": {
    "secret": {
      "$ref": "#/$defs/SecretMeta"
    },
    "value": {
      "type": "string"
    }
  }
}
```

### `secret.delete`

**Stability:** experimental · since 1.5.0

**Served by:** core

Deletes a secret from every available backend and revokes its leases. Owner only; audited (M2, ADR-005).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^(?:[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}|ext:[a-z0-9][a-z0-9._-]{0,63}:[A-Za-z][A-Za-z0-9_]{0,63})$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "removed"
  ],
  "properties": {
    "removed": {
      "const": true
    }
  }
}
```

### `identity.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

Experimental (1.5.0, M3). Lists humans with their active linked channel identities (revoked ones with includeRevoked) and the pairings that still wait. Owner only: the CLI caller. Never contains a pairing code.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "includeRevoked": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "humans",
    "pairings"
  ],
  "properties": {
    "humans": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/IdentityHumanEntry"
      }
    },
    "pairings": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/IdentityPairing"
      }
    }
  }
}
```

### `identity.human.create`

**Stability:** experimental · since 1.5.0

**Served by:** core

Experimental (1.5.0, M3). Creates a human principal (an opaque UUIDv7 id). Owner only. Audited.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "displayName"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "displayName": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/IdentityHuman"
}
```

### `identity.link`

**Stability:** experimental · since 1.5.0

**Served by:** core

Experimental (1.5.0, M3). The owner links a channel identity to a human by hand (proof owner_manual); never inferred. E_CONFLICT when the identity is already linked (N:1: an identity belongs to at most one human). Owner only. Audited.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "humanId",
    "identity"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "humanId": {
      "type": "string",
      "minLength": 1
    },
    "identity": {
      "$ref": "#/$defs/IdentityHandle"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/IdentityLink"
}
```

### `identity.pair.start`

**Stability:** experimental · since 1.5.0

**Served by:** core

Experimental (1.5.0, M3). Mints a one-time pairing code for a human on a channel: 8 characters, valid 10 minutes, single use, at most 3 pending per human and channel. The code is in this result only, once; it is stored as a salted hash and never logged. Owner only. Audited.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "humanId",
    "channel"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "humanId": {
      "type": "string",
      "minLength": 1
    },
    "channel": {
      "type": "string",
      "pattern": "^[a-z][a-z0-9._-]{0,31}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "pairingId",
    "code",
    "channel",
    "expiresAt"
  ],
  "properties": {
    "pairingId": {
      "type": "string"
    },
    "code": {
      "type": "string"
    },
    "channel": {
      "type": "string"
    },
    "expiresAt": {
      "type": "integer"
    }
  }
}
```

### `identity.pair.claim`

**Stability:** experimental · since 1.5.0

**Served by:** core

Experimental (1.5.0, M3). A channel adapter relays a code a person sent from a channel identity. A match consumes the code and parks the claim for the owner (links nothing). A wrong, expired, reused or wrong-channel code is E_DENIED reason invalid-code; failures are rate limited per identity and overall (E_DENIED reason rate-limited, detail retryAfterMs=N). E_CONFLICT when the identity is already linked.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "code",
    "identity"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "code": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64
    },
    "identity": {
      "$ref": "#/$defs/IdentityHandle"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "pairingId",
    "state",
    "confirmBy"
  ],
  "properties": {
    "pairingId": {
      "type": "string"
    },
    "state": {
      "const": "awaiting-confirmation"
    },
    "confirmBy": {
      "type": "integer"
    }
  }
}
```

### `identity.pair.confirm`

**Stability:** experimental · since 1.5.0

**Served by:** core

Experimental (1.5.0, M3). The owner approves or declines a claimed pairing. Approving links the identity (proof pairing_code). Owner only. Audited. E_DENIED reason expired when the claim was not confirmed in time; E_CONFLICT when the pairing is not waiting or the identity was linked meanwhile.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "pairingId",
    "approve"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "pairingId": {
      "type": "string",
      "minLength": 1
    },
    "approve": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "pairingId",
    "state"
  ],
  "properties": {
    "pairingId": {
      "type": "string"
    },
    "state": {
      "$ref": "#/$defs/IdentityPairingState"
    },
    "link": {
      "$ref": "#/$defs/IdentityLink"
    }
  }
}
```

### `identity.unlink`

**Stability:** experimental · since 1.5.0

**Served by:** core

Experimental (1.5.0, M3). Revokes a link at once: the identity stops resolving to the human and leaves the union of linked principals. The record stays for the audit trail. Rows written under its v1 principal become unreadable to the human until it is linked again (ADR-007). Owner only. Audited.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "linkId"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "linkId": {
      "type": "string",
      "minLength": 1
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/IdentityLink"
}
```

### `session.model.get`

**Stability:** experimental · since 1.7.0

**Served by:** core

Read the owned session model profile, effective default, revision and reasoning choice. Incognito stays in RAM. Same transcript authorization as session.get.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "sessionId"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "sessionId": {
      "type": "string",
      "minLength": 1
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "profile",
    "defaultProfile",
    "revision",
    "reasoning"
  ],
  "properties": {
    "sessionId": {
      "type": "string"
    },
    "profile": {
      "type": [
        "string",
        "null"
      ]
    },
    "defaultProfile": {
      "type": [
        "string",
        "null"
      ]
    },
    "revision": {
      "type": "integer",
      "minimum": 0
    },
    "reasoning": {
      "$ref": "#/$defs/ChatReasoningChoice"
    }
  }
}
```

### `session.model.set`

**Stability:** experimental · since 1.7.0

**Served by:** core

Preview a model-profile switch and its cache/cost warning; applies only with confirmed=true and the preview revision. Own idle direct sessions only. Per-model stable prefixes are retained. reasoning (since the per-chat reasoning choice) sets the chat's reasoning level with the profile; absent keeps the stored choice.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "sessionId",
    "profile"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "sessionId": {
      "type": "string",
      "minLength": 1
    },
    "profile": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "confirmed": {
      "type": "boolean"
    },
    "expectedRevision": {
      "type": "integer",
      "minimum": 0
    },
    "reasoning": {
      "$ref": "#/$defs/ChatReasoningChoice"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "profile",
    "previousProfile",
    "revision",
    "applied",
    "warning"
  ],
  "properties": {
    "sessionId": {
      "type": "string"
    },
    "profile": {
      "type": "string"
    },
    "previousProfile": {
      "type": [
        "string",
        "null"
      ]
    },
    "revision": {
      "type": "integer",
      "minimum": 0
    },
    "applied": {
      "type": "boolean"
    },
    "warning": {
      "const": "cache-rebuild-cost-prefixes-preserved"
    },
    "reasoning": {
      "$ref": "#/$defs/ChatReasoningChoice"
    }
  }
}
```

### `session.create`

**Stability:** experimental · since 1.5.0

**Served by:** core

Opens a session for the caller (the owner is derived from the caller identity). Only direct and channel sessions are created here; card/project/acp sessions belong to their modules. A channel session needs chatKey and, per D21, at most one is active per chat: a second create is E_CONFLICT unless replaceActive archives the first (/new).

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "kind": {
      "enum": [
        "direct",
        "channel",
        "acp"
      ]
    },
    "title": {
      "type": "string",
      "maxLength": 200
    },
    "memoryMode": {
      "$ref": "#/$defs/MemoryMode"
    },
    "chatKey": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "replaceActive": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "session"
  ],
  "properties": {
    "session": {
      "$ref": "#/$defs/SessionRecord"
    }
  }
}
```

### `session.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authenticated metadata listing: Owner/Admin/Operator/Viewer may filter all owners and agents; Member sees only their own sessions. No transcripts; searching another owner's transcript is denied. Omitting owner and allOwners preserves own-session listing; allOwners=true selects all metadata.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "kind": {
      "$ref": "#/$defs/SessionKind"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "archived": {
      "enum": [
        "exclude",
        "only",
        "any"
      ]
    },
    "search": {
      "type": "string",
      "minLength": 1,
      "maxLength": 500
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 200
    },
    "owner": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "allOwners": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessions",
    "truncated"
  ],
  "properties": {
    "sessions": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SessionRecord"
      }
    },
    "truncated": {
      "type": "boolean"
    }
  }
}
```

### `session.get`

**Stability:** experimental · since 1.5.0

**Served by:** core

One session of the caller's (archived ones included), with the id of its running turn (if any) and, when messages is given, the last that many messages. Another owner's session is E_NOT_FOUND. Foreign transcripts require a live audited Break-Glass grant; the authenticated principal determines ownership.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "caller"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "messages": {
      "type": "integer",
      "minimum": 0,
      "maximum": 1000
    },
    "includeHidden": {
      "type": "boolean",
      "default": false,
      "description": "Also return the tool outputs the context view hides (hiddenToolOutputs). Off by default; it adds no rights, the same transcript gate applies."
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "session",
    "runningTurnId"
  ],
  "properties": {
    "session": {
      "$ref": "#/$defs/SessionRecord"
    },
    "runningTurnId": {
      "type": [
        "string",
        "null"
      ]
    },
    "messages": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SessionMessage"
      }
    },
    "hiddenToolOutputs": {
      "type": "array",
      "description": "Present only with includeHidden: the tool outputs hidden from the context view, with their originals from the event log.",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "ref",
          "reason",
          "name",
          "callId",
          "turnId",
          "output"
        ],
        "properties": {
          "ref": {
            "type": "string"
          },
          "reason": {
            "type": "string"
          },
          "name": {
            "type": "string"
          },
          "callId": {
            "type": "string"
          },
          "turnId": {
            "type": "string"
          },
          "args": {},
          "output": {
            "type": "string"
          },
          "isError": {
            "type": "boolean"
          }
        }
      }
    },
    "compaction": {
      "type": "object",
      "additionalProperties": false,
      "description": "Context-only hidden tool refs and applied summary original ranges. Full transcript is unchanged.",
      "required": [
        "hidden",
        "summaries"
      ],
      "properties": {
        "hidden": {
          "type": "array",
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "ref"
            ],
            "properties": {
              "ref": {
                "type": "string"
              },
              "reason": {
                "type": "string",
                "maxLength": 256
              }
            }
          }
        },
        "summaries": {
          "type": "array",
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "id",
              "fromSeq",
              "toSeq"
            ],
            "properties": {
              "id": {
                "type": "string"
              },
              "fromSeq": {
                "type": "integer",
                "minimum": 1
              },
              "toSeq": {
                "type": "integer",
                "minimum": 1
              }
            }
          }
        }
      }
    },
    "rewinds": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/RewindRecord"
      },
      "description": "Reversible path overlays, including undone overlays."
    },
    "rewindProposal": {
      "$ref": "#/$defs/RewindProposal"
    }
  }
}
```

### `session.resume`

**Stability:** experimental · since 1.5.0

**Served by:** core

Get plus the transcript (the last `limit` messages, default 100) and the last event seq, so a client can continue from the next one. An archived session is E_CONFLICT. Foreign transcripts require a live audited Break-Glass grant; the authenticated principal determines ownership.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "caller"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 1000
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "session",
    "runningTurnId",
    "messages",
    "lastEventSeq"
  ],
  "properties": {
    "session": {
      "$ref": "#/$defs/SessionRecord"
    },
    "runningTurnId": {
      "type": [
        "string",
        "null"
      ]
    },
    "messages": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SessionMessage"
      }
    },
    "lastEventSeq": {
      "type": "integer",
      "minimum": 0
    },
    "modelChanges": {
      "type": "array",
      "maxItems": 2000,
      "items": {
        "$ref": "#/$defs/SessionEvent"
      }
    },
    "rewinds": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/RewindRecord"
      },
      "description": "Reversible path overlays, including undone overlays."
    },
    "rewindProposal": {
      "$ref": "#/$defs/RewindProposal"
    }
  }
}
```

### `session.archive`

**Stability:** experimental · since 1.5.0

**Served by:** core

Archives a session (archive-first deletion: nothing is removed; there is no delete over RPC). Idempotent. A session with a running turn is E_CONFLICT.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "sessionId"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "session"
  ],
  "properties": {
    "session": {
      "$ref": "#/$defs/SessionRecord"
    }
  }
}
```

### `session.submit`

**Stability:** experimental · since 1.5.0

**Served by:** core

Submits one user message and starts a turn. Returns at once with state running (events follow as session.event notifications and through session.events), or, with wait, after the turn ended with its state, reply and error. One running turn per session (else E_CONFLICT turn-in-progress); no configured provider is E_NOT_AVAILABLE reason no-provider. Recall and capture happen once per turn inside the core; memory mode is the session's, never a parameter.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "sessionId",
    "text"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "text": {
      "type": "string",
      "minLength": 1,
      "maxLength": 200000
    },
    "wait": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "turnId",
    "messageId",
    "state"
  ],
  "properties": {
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "turnId": {
      "type": "string"
    },
    "messageId": {
      "type": "string"
    },
    "state": {
      "enum": [
        "running",
        "completed",
        "failed"
      ]
    },
    "reply": {
      "type": "string"
    },
    "error": {
      "type": "string"
    }
  }
}
```

### `session.events`

**Stability:** experimental · since 1.5.0

**Served by:** core

The session's persisted events after afterSeq (default 0), oldest first: the same stream session.event delivers, for replay and catch-up. running tells whether a turn is still producing events. Foreign transcripts require a live audited Break-Glass grant; the authenticated principal determines ownership.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "caller"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "afterSeq": {
      "type": "integer",
      "minimum": 0
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 2000
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "events",
    "lastSeq",
    "running"
  ],
  "properties": {
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "events": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/SessionEvent"
      }
    },
    "lastSeq": {
      "type": "integer",
      "minimum": 0
    },
    "running": {
      "type": "boolean"
    }
  }
}
```

### `session.cancel`

**Stability:** experimental · since 1.5.0

**Served by:** core

Cancels the session's running turn: it ends failed with error cancelled (what was already streamed stays stored; nothing is captured). Idempotent: with no running turn nothing happens and cancelled is false.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "sessionId"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "turnId",
    "cancelled"
  ],
  "properties": {
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "turnId": {
      "type": [
        "string",
        "null"
      ]
    },
    "cancelled": {
      "type": "boolean"
    }
  }
}
```

### `grant.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

D109 §4: the grants in the approval store, newest first, optionally filtered. Owner/Admin for general grants; with Rust, a member or operator may list their own memory.jobs.run grants with an explicit capability filter. Refused for every agent principal (RBAC humanOnly), and never a tool in an agent catalogue, the D103 index, WebMCP (the admin.* rule, B15) or the harness MCP server. limit defaults to 100; cursor comes from a previous result with the same filters (E_INVALID_PARAMS reason=bad-cursor). A broken approval chain lists the affected grants as suspended; it is not an error here.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agent": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "capability": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64
    },
    "state": {
      "$ref": "#/$defs/GrantState"
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 500
    },
    "cursor": {
      "type": "string",
      "minLength": 1,
      "maxLength": 512
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "grants"
  ],
  "properties": {
    "grants": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/GrantRecord"
      }
    },
    "nextCursor": {
      "type": "string"
    }
  }
}
```

### `grant.get`

**Stability:** experimental · since 1.5.0

**Served by:** core

D109 §4: one grant of the calling person. Owner/Admin only (RBAC action grant.read); refused for every agent principal. E_NOT_FOUND for an unknown id or another person's grant. A broken approval chain returns the grant as suspended.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/GrantId"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/GrantRecord"
}
```

### `grant.create`

**Stability:** experimental · since 1.5.0

**Served by:** core

D109 §4: a person gives an agent a standing permission (scope task, session or always; once grants are made only by approval.decide). The grant belongs to the calling person; the surface level is derived by the core from the connection and never accepted as a parameter. Owner/Admin for general grants. With Rust, a person may create an attested memory.jobs.run grant for an agent they can use, and revoke their own job grants. Agent principals are refused. Audited. E_DENIED reason=policy-never (the capability is never grantable: credential.entry, harness.admin, policy.bypass ...) | surface-untrusted (the connection's surface is below what the capability and scope need). E_INVALID_PARAMS reason=ceiling-exceeded (the scope is wider than the capability allows) | invalid-grant | duplicate-id. E_AGENT_UNKNOWN.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "capability",
    "agent",
    "scope"
  ],
  "properties": {
    "capability": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64
    },
    "agent": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "scope": {
      "enum": [
        "task",
        "session",
        "always"
      ]
    },
    "match": {
      "$ref": "#/$defs/GrantMatch"
    },
    "expiresAt": {
      "type": "string",
      "maxLength": 40
    },
    "taskId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "jobId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "delegable": {
      "type": "boolean"
    },
    "attest": {
      "type": "boolean",
      "description": "Since 1.27.0, request OS confirmation for the calling person's Rust background job grant."
    },
    "acknowledgedUnsandboxed": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/GrantRecord"
}
```

### `grant.revoke`

**Stability:** experimental · since 1.5.0

**Served by:** core

D109 §4: revokes a grant. Immediate: pending requests it covered return to asking and the next call of a running task is re-decided. Idempotent: revoking a revoked grant returns it unchanged. Owner/Admin for general grants. With Rust, a person may create an attested memory.jobs.run grant for an agent they can use, and revoke their own job grants. Agent principals are refused. Audited. E_NOT_FOUND for an unknown id.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/GrantId"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/GrantRecord"
}
```

### `approval.list`

**Stability:** experimental · since 1.5.0

**Served by:** core

D109 §5: approval requests, newest first. The pending queue is status=pending (there is no separate approval.pending method). Owner/Admin/Operator (RBAC action approval.read); refused for every agent principal. limit defaults to 100; cursor as in grant.list. Records never carry the nonce.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "status": {
      "$ref": "#/$defs/ApprovalStatus"
    },
    "agent": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 500
    },
    "cursor": {
      "type": "string",
      "minLength": 1,
      "maxLength": 512
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "approvals"
  ],
  "properties": {
    "approvals": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ApprovalRecord"
      }
    },
    "nextCursor": {
      "type": "string"
    }
  }
}
```

### `approval.get`

**Stability:** experimental · since 1.5.0

**Served by:** core

D109 §5: one approval request with everything a person needs to decide it. Owner/Admin/Operator (RBAC action approval.read); refused for every agent principal. E_NOT_FOUND for an unknown id.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/ApprovalId"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/ApprovalRecord"
}
```

### `approval.decide`

**Stability:** experimental · since 1.5.0

**Served by:** core

D109 §5: a person approves or denies a pending request; the first valid answer wins and the other surfaces close. approve may pick one of the request's grantOptions as `scope`; the narrowest is the default. The surface level is derived by the core from the connection and checked against the request's requiredSurface; nothing is ever approved by a timeout or a surface default. nonce is the request's one-time nonce, required where the answer is relayed by a channel. Owner/Admin only (RBAC action approval.decide), refused for every agent principal. Audited. E_NOT_FOUND for an unknown id. E_DENIED reason=surface-untrusted (the connection's surface is below requiredSurface) | approval-expired | approval-used (already decided or consumed) | approval-mismatch (nonce or binding differs). OS attestation (issue #192): a request that needs T2 and is decided on an unattested local connection (T1) can be lifted to T2 by ONE confirmation of the operating system (Touch ID, Windows Hello, UAC consent, polkit), valid for this approval only (bound to the request, scope and agent, used once, at most 60 s). Without `attest` such a call is E_APPROVAL_REQUIRED reason=attestation-required (detail = the method that will be asked, e.g. touch-id) and nothing is shown; with `attest: true` the core opens the OS dialog itself and decides at T2 when the person confirms. E_DENIED reason=attestation-failed (detail = cancelled | timeout | failed | replay | mismatch; the request stays pending); E_NOT_AVAILABLE reason=attestation-unavailable (no helper, container mode, no graphical session: the T1 limits stand); E_CONFLICT reason=attestation-in-progress (another decision of the same request is waiting for its dialog). Never for a nonce-relayed decision, an agent principal or a request that needs T3.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "decision"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/ApprovalId"
    },
    "decision": {
      "enum": [
        "approve",
        "deny"
      ]
    },
    "scope": {
      "$ref": "#/$defs/GrantScopeName"
    },
    "delegable": {
      "type": "boolean"
    },
    "attest": {
      "type": "boolean",
      "description": "Consent to the OS confirmation dialog this decision may need (see the method description). Default false."
    },
    "nonce": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "approval"
  ],
  "properties": {
    "approval": {
      "$ref": "#/$defs/ApprovalRecord"
    },
    "grant": {
      "anyOf": [
        {
          "$ref": "#/$defs/GrantRecord"
        },
        {
          "type": "null"
        }
      ],
      "description": "The grant created by an approval whose scope is wider than once; null otherwise."
    }
  }
}
```

### `approval.cancel`

**Stability:** experimental · since 1.5.0

**Served by:** core

D109 §5: withdraws a pending request (status cancelled); the waiting call receives a typed denial with a userAction sentence. Owner/Admin only (RBAC action approval.decide), refused for every agent principal. Audited. E_NOT_FOUND for an unknown id; E_CONFLICT when the request is no longer pending.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/ApprovalId"
    }
  }
}
```

**result**

```json
{
  "$ref": "#/$defs/ApprovalRecord"
}
```

### `approval.verify`

**Stability:** experimental · since 1.5.0

**Served by:** core

D109 §6/§9.7: verifies the HMAC-SHA256 chain of the approval store and additive Ed25519 signatures on decisions (the `1staid check approvals.integrity` check, on demand). Read-only. A broken chain is a finding (ok false, brokenAt, reason), never an RPC error; a broken chain suspends every grant after the break. Unsigned legacy entries remain valid. Owner/Admin/Operator (RBAC action approval.read); refused for every agent principal.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "ok",
    "entries",
    "head"
  ],
  "properties": {
    "ok": {
      "type": "boolean"
    },
    "entries": {
      "type": "integer",
      "minimum": 0
    },
    "head": {
      "anyOf": [
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "seq",
            "mac"
          ],
          "properties": {
            "seq": {
              "type": "integer",
              "minimum": 1
            },
            "mac": {
              "type": "string",
              "pattern": "^[0-9a-f]{64}$"
            }
          }
        },
        {
          "type": "null"
        }
      ],
      "description": "The newest entry; null for an empty chain. Pin it outside the host to detect a rewrite of the whole chain."
    },
    "brokenAt": {
      "type": "integer",
      "minimum": 1,
      "description": "First seq at which the chain does not hold. Present only when ok is false."
    },
    "reason": {
      "enum": [
        "seq-gap",
        "prev-mismatch",
        "mac-mismatch",
        "truncated",
        "head-mismatch",
        "malformed",
        "nonce-reuse",
        "binding-mismatch",
        "duplicate",
        "signature-mismatch"
      ],
      "description": "Present only when ok is false."
    },
    "signatures": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "unsignedLegacy",
        "signedOk",
        "signedBad",
        "report"
      ],
      "properties": {
        "unsignedLegacy": {
          "type": "integer",
          "minimum": 0
        },
        "signedOk": {
          "type": "integer",
          "minimum": 0
        },
        "signedBad": {
          "type": "integer",
          "minimum": 0
        },
        "report": {
          "enum": [
            "unsigned (legacy)",
            "signed-ok",
            "signed-bad"
          ]
        }
      },
      "description": "Additive Ed25519 status. Unsigned legacy entries remain valid."
    }
  }
}
```

### `approval.audit`

**Stability:** experimental · since 1.5.0

**Served by:** core

D109 §9.10: approval-related HMAC-chain entries of the calling person, newest first, redacted (no nonce, no raw payload). Owner/Admin/Operator (RBAC action approval.read); refused for every agent principal. limit defaults to 100. This is a view of the existing approval chain, not a second audit log.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 500
    },
    "cursor": {
      "type": "string",
      "minLength": 1,
      "maxLength": 512
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "entries"
  ],
  "properties": {
    "entries": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "seq",
          "ts",
          "kind",
          "refId"
        ],
        "properties": {
          "seq": {
            "type": "integer",
            "minimum": 1
          },
          "ts": {
            "type": "string"
          },
          "kind": {
            "type": "string",
            "minLength": 1,
            "maxLength": 64
          },
          "refId": {
            "type": "string",
            "minLength": 1,
            "maxLength": 128
          },
          "capability": {
            "type": "string",
            "minLength": 1,
            "maxLength": 64
          },
          "person": {
            "type": "string",
            "minLength": 1,
            "maxLength": 128
          }
        }
      }
    },
    "nextCursor": {
      "type": "string"
    }
  }
}
```

### `code.session.open`

**Stability:** experimental · since 1.19.0

**Served by:** core

Bind a human coding session to a canonical native Git worktree, optionally on a D115 card. Missing folder access is a Core-created D109 approval request for an interactive local CLI, decided with OS confirmation through approval.decide; session-only, no helper delegation. ACP and noninteractive callers refuse ungranted roots.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "agentId",
    "root"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "root": {
      "type": "string",
      "minLength": 1,
      "maxLength": 4096
    },
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "cardId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "memoryMode": {
      "$ref": "#/$defs/MemoryMode"
    },
    "interactive": {
      "type": "boolean",
      "description": "Local CLI presence. False means scripted input. A local T1 person may request a session-only folder grant, but approval.decide requires attest:true and OS T2 confirmation. ACP always refuses folder grants."
    }
  },
  "dependentRequired": {
    "projectId": [
      "cardId"
    ],
    "cardId": [
      "projectId"
    ]
  }
}
```

**result**

```json
{
  "oneOf": [
    {
      "type": "object",
      "additionalProperties": true,
      "required": [
        "state",
        "session",
        "root",
        "branch",
        "profile"
      ],
      "properties": {
        "state": {
          "enum": [
            "open"
          ]
        },
        "session": {
          "$ref": "#/$defs/SessionRecord"
        },
        "root": {
          "type": "string",
          "minLength": 1,
          "maxLength": 4096
        },
        "branch": {
          "type": [
            "string",
            "null"
          ],
          "maxLength": 1024
        },
        "profile": {
          "enum": [
            "coding"
          ]
        },
        "projectId": {
          "type": "string",
          "minLength": 1,
          "maxLength": 256
        },
        "cardId": {
          "type": "string",
          "minLength": 1,
          "maxLength": 256
        },
        "lastEventSeq": {
          "type": "integer",
          "minimum": 0,
          "description": "Durable event cursor at open; replay repairs subscription races."
        },
        "runningTurnId": {
          "type": [
            "string",
            "null"
          ]
        }
      }
    },
    {
      "type": "object",
      "additionalProperties": true,
      "required": [
        "state",
        "session",
        "root",
        "grant"
      ],
      "properties": {
        "state": {
          "enum": [
            "grant-required"
          ]
        },
        "session": {
          "$ref": "#/$defs/SessionRecord"
        },
        "root": {
          "type": "string",
          "minLength": 1,
          "maxLength": 4096
        },
        "grant": {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "path",
            "recursive",
            "capabilities",
            "scope",
            "approvalId"
          ],
          "properties": {
            "path": {
              "type": "string",
              "minLength": 1,
              "maxLength": 4096
            },
            "recursive": {
              "const": true
            },
            "capabilities": {
              "type": "array",
              "items": {
                "enum": [
                  "fs.read",
                  "fs.write"
                ]
              },
              "minItems": 2,
              "maxItems": 2,
              "uniqueItems": true
            },
            "scope": {
              "const": "session"
            },
            "approvalId": {
              "type": "string",
              "minLength": 1,
              "maxLength": 256,
              "description": "Core-created D109 request. Decide through approval.decide with scope session and attest true; never grant.create."
            }
          }
        }
      }
    }
  ]
}
```

### `code.session.diff`

**Stability:** experimental · since 1.19.0

**Served by:** core

Human-only paged worktree diff against HEAD, or the full inline patch of one session-scoped tool result. Uses hardened read-only Git; hooks, textconv and external diff never run. Output is redacted. Offloaded/legacy results without an inline patch explicitly report tool-diff-unavailable.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "sessionId"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "callId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "offset": {
      "type": "integer",
      "minimum": 0
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 65536
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true,
  "required": [
    "sessionId",
    "source",
    "diff",
    "offset",
    "nextOffset"
  ],
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "source": {
      "enum": [
        "worktree",
        "call"
      ]
    },
    "diff": {
      "type": "string"
    },
    "offset": {
      "type": "integer",
      "minimum": 0
    },
    "nextOffset": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    }
  }
}
```

### `code.session.check`

**Stability:** experimental · since 1.19.0

**Served by:** core

Human advisory /check command through the same D98 verifier plan and VerifierPort. Requires an idle bound coding session. Never moves a card, requires no independent review and creates no gate-reuse evidence; task.complete still runs the full D98 gate. A changed/uncommitted convention cannot opt into network. Closing the request connection cancels the verifier.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "sessionId"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "kind": {
      "enum": [
        "format",
        "lint",
        "typecheck",
        "test"
      ]
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true,
  "required": [
    "sessionId",
    "advisory",
    "ok",
    "checks"
  ],
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "advisory": {
      "const": true
    },
    "ok": {
      "type": "boolean"
    },
    "reason": {
      "type": "string",
      "maxLength": 256
    },
    "checks": {
      "type": "array",
      "maxItems": 4,
      "items": {
        "type": "object",
        "additionalProperties": true,
        "required": [
          "kind",
          "ok",
          "exitCode",
          "output"
        ],
        "properties": {
          "kind": {
            "enum": [
              "format",
              "lint",
              "typecheck",
              "test"
            ]
          },
          "ok": {
            "type": "boolean"
          },
          "exitCode": {
            "type": [
              "integer",
              "null"
            ]
          },
          "reason": {
            "type": "string",
            "maxLength": 256
          },
          "output": {
            "type": "string"
          }
        }
      }
    }
  }
}
```

### `code.session.mode`

**Stability:** experimental · since 1.21.0

**Served by:** core

Select chat or coding for one authenticated human ACP connection and its bound session. Only future turns use the selected tool profile; running turns retain theirs. The transition is audited and never creates or widens a D109 grant. ACP refuses ungranted folders.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "caller",
    "sessionId",
    "mode"
  ],
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "mode": {
      "enum": [
        "chat",
        "coding"
      ]
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true,
  "required": [
    "mode",
    "changed"
  ],
  "properties": {
    "mode": {
      "enum": [
        "chat",
        "coding"
      ]
    },
    "changed": {
      "type": "boolean"
    }
  }
}
```

### `chat.rewind`

**Stability:** experimental · since 1.18.0

**Served by:** core

D120 H4. Human-only, owned idle-session rewind or undo. Transcript messages/events remain append-only; hidden ranges and obsolete lessons never enter model context. files requests an approved D115 checkpoint restore; conversation-only by default.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "toSeq": {
      "anyOf": [
        {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        {
          "const": "last"
        }
      ]
    },
    "lesson": {
      "type": "string",
      "minLength": 1,
      "maxLength": 1567
    },
    "files": {
      "type": "boolean"
    },
    "undo": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128,
      "pattern": "^[A-Za-z0-9_-]+$"
    }
  },
  "required": [
    "sessionId"
  ],
  "oneOf": [
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "sessionId": {
          "$ref": "#/$defs/SessionId"
        },
        "toSeq": {
          "anyOf": [
            {
              "type": "integer",
              "minimum": 0,
              "maximum": 9007199254740991
            },
            {
              "const": "last"
            }
          ]
        },
        "lesson": {
          "type": "string",
          "minLength": 1,
          "maxLength": 1567
        },
        "files": {
          "type": "boolean"
        }
      },
      "required": [
        "sessionId",
        "toSeq"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "sessionId": {
          "$ref": "#/$defs/SessionId"
        },
        "undo": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128,
          "pattern": "^[A-Za-z0-9_-]+$"
        }
      },
      "required": [
        "sessionId",
        "undo"
      ]
    }
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "rewind"
  ],
  "properties": {
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "rewind": {
      "$ref": "#/$defs/RewindRecord"
    }
  }
}
```

### `session.rewind`

**Stability:** experimental · since 1.18.0

**Served by:** core

D120 H4. Human-only, owned idle-session rewind or undo. Transcript messages/events remain append-only; hidden ranges and obsolete lessons never enter model context. files requests an approved D115 checkpoint restore; conversation-only by default.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "toSeq": {
      "anyOf": [
        {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        {
          "const": "last"
        }
      ]
    },
    "lesson": {
      "type": "string",
      "minLength": 1,
      "maxLength": 1567
    },
    "files": {
      "type": "boolean"
    },
    "undo": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128,
      "pattern": "^[A-Za-z0-9_-]+$"
    }
  },
  "required": [
    "caller",
    "sessionId"
  ],
  "oneOf": [
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "caller": {
          "$ref": "#/$defs/CallerIdentity"
        },
        "sessionId": {
          "$ref": "#/$defs/SessionId"
        },
        "toSeq": {
          "anyOf": [
            {
              "type": "integer",
              "minimum": 0,
              "maximum": 9007199254740991
            },
            {
              "const": "last"
            }
          ]
        },
        "lesson": {
          "type": "string",
          "minLength": 1,
          "maxLength": 1567
        },
        "files": {
          "type": "boolean"
        }
      },
      "required": [
        "caller",
        "sessionId",
        "toSeq"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "caller": {
          "$ref": "#/$defs/CallerIdentity"
        },
        "sessionId": {
          "$ref": "#/$defs/SessionId"
        },
        "undo": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128,
          "pattern": "^[A-Za-z0-9_-]+$"
        }
      },
      "required": [
        "caller",
        "sessionId",
        "undo"
      ]
    }
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "rewind"
  ],
  "properties": {
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "rewind": {
      "$ref": "#/$defs/RewindRecord"
    }
  }
}
```

### `engine.adopt`

**Stability:** experimental · since 1.17.0

**Served by:** engine

Called by a supervisor on a running engine to adopt it. nonce is the current content of run/supervisor.token; the connection it succeeds on becomes the engine's lifeline.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "nonce"
  ],
  "properties": {
    "nonce": {
      "type": "string",
      "minLength": 64,
      "maxLength": 64
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "status"
  ],
  "properties": {
    "status": {
      "$ref": "#/$defs/EngineProcessStatus"
    }
  }
}
```

### `a2a.peer.add`

**Stability:** experimental · since 1.12.0

**Served by:** core

Register a pending Ed25519 peer pin. Owner person only; no network or automatic trust.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "$ref": "#/$defs/A2APeerId"
    },
    "cardUrl": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2048
    },
    "kid": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "publicKey": {
      "$ref": "#/$defs/A2APublicKey"
    },
    "credentialSecret": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "id",
    "cardUrl",
    "kid",
    "publicKey"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/A2APeer"
}
```

### `a2a.peer.list`

**Stability:** experimental · since 1.12.0

**Served by:** core

List outbound peer identities and trust states. Owner person only; no credentials or card text.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {},
  "required": []
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "peers": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/A2APeer"
      },
      "maxItems": 1024
    }
  },
  "required": [
    "peers"
  ]
}
```

### `a2a.peer.remove`

**Stability:** experimental · since 1.12.0

**Served by:** core

Revoke and remove an outbound peer, aborting its in-flight requests. Owner person only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "$ref": "#/$defs/A2APeerId"
    }
  },
  "required": [
    "id"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "$ref": "#/$defs/A2APeerId"
    },
    "removed": {
      "type": "boolean"
    }
  },
  "required": [
    "id",
    "removed"
  ]
}
```

### `a2a.peer.trust`

**Stability:** experimental · since 1.12.0

**Served by:** core

Explicitly approve the pending key fingerprint and revision after signature verification through the network.a2a policy gate. Owner person only.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "$ref": "#/$defs/A2APeerId"
    },
    "fingerprint": {
      "$ref": "#/$defs/A2AFingerprint"
    },
    "revision": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "id",
    "fingerprint",
    "revision"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/A2APeer"
}
```

### `project.repo.bind`

**Stability:** experimental · since 1.14.0

**Served by:** core

Bind a root project to a git repository. A person who is a project lead. Refuses bare repositories and paths under the harness home.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "repoPath": {
      "type": "string",
      "minLength": 1,
      "maxLength": 4096
    },
    "baseBranch": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "projectId",
    "repoPath",
    "baseBranch"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `project.repo.unbind`

**Stability:** experimental · since 1.14.0

**Served by:** core

Remove a root project's repository binding. A person who is a project lead.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "projectId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true
}
```

### `tools.hello`

**Stability:** experimental · since 1.15.0

**Served by:** tools

First call on a Core tools connection. The dedicated credential and recorded Core PID/instance establish the principal; where available the kernel peer PID must match run/core.pid. The first hello installs a process-wide 32-byte hex HMAC ticketKey for that Core start (D120 §11.2); further connections must present the same key. A new Core identity replaces the key and closes old Core connections. Neither credential is returned or logged. Supervisor lifecycle uses a separate control token.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "token",
    "ticketKey"
  ],
  "properties": {
    "token": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "ticketKey": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": true,
  "required": [
    "rpc",
    "instanceId",
    "pid",
    "capabilities"
  ],
  "properties": {
    "rpc": {
      "type": "string"
    },
    "instanceId": {
      "type": "string"
    },
    "pid": {
      "type": "integer",
      "minimum": 1
    },
    "capabilities": {
      "$ref": "#/$defs/Capabilities"
    }
  }
}
```

### `tools.health`

**Stability:** experimental · since 1.15.0

**Served by:** tools

Core-only tools readiness. A tools failure does not stop Core turns.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {}
}
```

**result**

```json
{
  "$ref": "#/$defs/ToolsHealth"
}
```

### `memory.importText.preview`

**Stability:** experimental · since 1.22.0

**Served by:** core

Parse and preview a memory export text from another AI assistant.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "text"
  ],
  "properties": {
    "text": {
      "type": "string",
      "maxLength": 1000000
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "entries",
    "recommendations",
    "status",
    "warnings"
  ],
  "properties": {
    "prompt": {
      "type": "string"
    },
    "entries": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ParsedMemoryEntry"
      }
    },
    "status": {
      "type": "string",
      "enum": [
        "complete",
        "more",
        "unrecognized"
      ]
    },
    "warnings": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "recommendations": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/MemoryEntryTarget"
      }
    }
  }
}
```

### `memory.importText.apply`

**Stability:** experimental · since 1.22.0

**Served by:** core

Apply a parsed memory export with target assignments.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "entries",
    "targets"
  ],
  "properties": {
    "entries": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ParsedMemoryEntry"
      },
      "maxItems": 5000
    },
    "targets": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/MemoryEntryTarget"
      },
      "maxItems": 5000
    },
    "dryRun": {
      "type": "boolean"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "imported",
    "linked",
    "proposedRules",
    "skipped",
    "reportPath"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "pattern": "^prompt-[0-9]+-[0-9a-f]+$"
    },
    "imported": {
      "type": "integer",
      "minimum": 0
    },
    "linked": {
      "type": "integer",
      "minimum": 0
    },
    "proposedRules": {
      "type": "integer",
      "minimum": 0
    },
    "skipped": {
      "type": "integer",
      "minimum": 0
    },
    "reportPath": {
      "type": "string"
    }
  }
}
```

### `memory.importText.rollback`

**Stability:** experimental · since 1.22.0

**Served by:** core

Roll back a prompt memory import run.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "pattern": "^prompt-[0-9]+-[0-9a-f]+$"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "rolledBack",
    "failed",
    "remaining",
    "keptModified",
    "unlinked",
    "preservedUserScope",
    "discardedProposals",
    "unhandledProposals"
  ],
  "properties": {
    "rolledBack": {
      "type": "integer",
      "minimum": 0
    },
    "failed": {
      "type": "integer",
      "minimum": 0
    },
    "remaining": {
      "type": "integer",
      "minimum": 0
    },
    "keptModified": {
      "type": "integer",
      "minimum": 0
    },
    "unlinked": {
      "type": "integer",
      "minimum": 0
    },
    "preservedUserScope": {
      "type": "integer",
      "minimum": 0
    },
    "discardedProposals": {
      "type": "integer",
      "minimum": 0
    },
    "unhandledProposals": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

### `memory.exportText`

**Stability:** experimental · since 1.22.0

**Served by:** core

Export stored memories formatted for portable text import.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "text",
    "entryCount"
  ],
  "properties": {
    "text": {
      "type": "string"
    },
    "entryCount": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

### `team.get`

**Stability:** experimental · since 1.24.0

**Served by:** core

D124 team data and decisions. Execution is deferred to PT-4b.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "runId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    }
  },
  "required": [
    "runId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "run": {
      "$ref": "#/$defs/TeamRun"
    }
  },
  "required": [
    "run"
  ]
}
```

### `team.list`

**Stability:** experimental · since 1.24.0

**Served by:** core

D124 team data and decisions. Execution is deferred to PT-4b.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "limit": {
      "type": "integer",
      "minimum": 1,
      "maximum": 100
    },
    "offset": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    }
  },
  "required": [
    "projectId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "runs": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamRun"
      },
      "maxItems": 100,
      "minItems": 0
    },
    "nextOffset": {
      "anyOf": [
        {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        {
          "type": "null"
        }
      ]
    }
  },
  "required": [
    "runs",
    "nextOffset"
  ]
}
```

### `team.create`

**Stability:** experimental · since 1.24.0

**Served by:** core

D124 team data and decisions. Execution is deferred to PT-4b.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "objective": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2000
    },
    "leadAgent": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "mode": {
      "type": "string",
      "enum": [
        "team",
        "best-of-n"
      ]
    },
    "cardId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  },
  "required": [
    "projectId",
    "objective",
    "leadAgent"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "run": {
      "$ref": "#/$defs/TeamRun"
    }
  },
  "required": [
    "run"
  ]
}
```

### `team.composition.confirm`

**Stability:** experimental · since 1.24.0

**Served by:** core

D124 team data and decisions. Execution is deferred to PT-4b.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "runId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "compositionHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "members": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamMember"
      },
      "maxItems": 64,
      "minItems": 1
    }
  },
  "required": [
    "runId",
    "compositionHash",
    "members"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "run": {
      "$ref": "#/$defs/TeamRun"
    }
  },
  "required": [
    "run"
  ]
}
```

### `team.plan.approve`

**Stability:** experimental · since 1.24.0

**Served by:** core

D124 team data and decisions. Execution is deferred to PT-4b.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "runId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "planHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "checkHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "compositionHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "scope": {
      "$ref": "#/$defs/TeamScope"
    }
  },
  "required": [
    "runId",
    "planHash",
    "checkHash",
    "compositionHash",
    "scope"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "run": {
      "$ref": "#/$defs/TeamRun"
    }
  },
  "required": [
    "run"
  ]
}
```

### `team.scope.extend`

**Stability:** experimental · since 1.24.0

**Served by:** core

D124 team data and decisions. Execution is deferred to PT-4b.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "runId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "planHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "checkHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "compositionHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "scope": {
      "$ref": "#/$defs/TeamScope"
    }
  },
  "required": [
    "runId",
    "planHash",
    "checkHash",
    "compositionHash",
    "scope"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "run": {
      "$ref": "#/$defs/TeamRun"
    }
  },
  "required": [
    "run"
  ]
}
```

### `team.pause`

**Stability:** experimental · since 1.24.0

**Served by:** core

D124 team data and decisions. Execution is deferred to PT-4b.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "runId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    }
  },
  "required": [
    "runId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "run": {
      "$ref": "#/$defs/TeamRun"
    }
  },
  "required": [
    "run"
  ]
}
```

### `team.resume`

**Stability:** experimental · since 1.24.0

**Served by:** core

D124 team data and decisions. Execution is deferred to PT-4b.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "runId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    }
  },
  "required": [
    "runId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "run": {
      "$ref": "#/$defs/TeamRun"
    }
  },
  "required": [
    "run"
  ]
}
```

### `team.cancel`

**Stability:** experimental · since 1.24.0

**Served by:** core

D124 team data and decisions. Execution is deferred to PT-4b.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "runId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    }
  },
  "required": [
    "runId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "run": {
      "$ref": "#/$defs/TeamRun"
    }
  },
  "required": [
    "run"
  ]
}
```

### `team.package.reassign`

**Stability:** experimental · since 1.24.0

**Served by:** core

D124 team data and decisions. Execution is deferred to PT-4b.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "runId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "packageId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "memberId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    }
  },
  "required": [
    "runId",
    "packageId",
    "memberId"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "run": {
      "$ref": "#/$defs/TeamRun"
    }
  },
  "required": [
    "run"
  ]
}
```

### `team.package.budget.set`

**Stability:** experimental · since 1.24.0

**Served by:** core

D124 team data and decisions. Execution is deferred to PT-4b.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "runId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "packageId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "tokenBudget": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "wallBudgetMs": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    }
  },
  "required": [
    "runId",
    "packageId",
    "tokenBudget",
    "wallBudgetMs"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "run": {
      "$ref": "#/$defs/TeamRun"
    }
  },
  "required": [
    "run"
  ]
}
```

### `team.budget.set`

**Stability:** experimental · since 1.24.0

**Served by:** core

D124 team data and decisions. Execution is deferred to PT-4b.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "runId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "sectionId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "tokenBudget": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "wallBudgetMs": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    }
  },
  "required": [
    "runId",
    "tokenBudget",
    "wallBudgetMs"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "run": {
      "$ref": "#/$defs/TeamRun"
    }
  },
  "required": [
    "run"
  ]
}
```

### `team.package.sync.set`

**Stability:** experimental · since 1.24.0

**Served by:** core

D124 team data and decisions. Execution is deferred to PT-4b.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "runId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "packageId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "mode": {
      "type": "string",
      "enum": [
        "auto",
        "notify-only",
        "at-review"
      ]
    }
  },
  "required": [
    "runId",
    "packageId",
    "mode"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "run": {
      "$ref": "#/$defs/TeamRun"
    }
  },
  "required": [
    "run"
  ]
}
```

### `tools.team.check`

**Stability:** experimental · since 1.24.0

**Served by:** tools

D124 pure Core-only team facts; no execution or filesystem access.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "plan": {
      "$ref": "#/$defs/TeamPlan"
    },
    "files": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamFile"
      },
      "maxItems": 4096
    },
    "workflows": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamWorkflow"
      },
      "maxItems": 256
    },
    "config": {
      "$ref": "#/$defs/TeamPolicy"
    },
    "sectionBranchPattern": {
      "$ref": "#/$defs/TeamGlob"
    }
  },
  "required": [
    "plan",
    "files",
    "workflows",
    "config",
    "sectionBranchPattern"
  ]
}
```

**result**

```json
{
  "$ref": "#/$defs/TeamPlanReport"
}
```

### `tools.team.diffcheck`

**Stability:** experimental · since 1.24.0

**Served by:** tools

D124 pure Core-only team facts; no execution or filesystem access.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "owns": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamOwnership"
      },
      "maxItems": 64
    },
    "interfaces": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamGlob"
      },
      "maxItems": 64
    },
    "files": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 1024
      },
      "maxItems": 4096
    }
  },
  "required": [
    "owns",
    "interfaces",
    "files"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "files": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamDiffEntry"
      },
      "maxItems": 4096
    }
  },
  "required": [
    "files"
  ]
}
```

### `tools.team.impact`

**Stability:** experimental · since 1.24.0

**Served by:** tools

D124 pure Core-only team facts; no execution or filesystem access.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "merged": {
      "$ref": "#/$defs/TeamMerged"
    },
    "running": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamImpactPackage"
      },
      "maxItems": 32
    }
  },
  "required": [
    "merged",
    "running"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "affected": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamImpactResult"
      },
      "maxItems": 32
    }
  },
  "required": [
    "affected"
  ]
}
```

### `tools.team.next`

**Stability:** experimental · since 1.24.0

**Served by:** tools

Pure D124 transition. Core supplies authenticated events and persists state plus outbox atomically; this method executes no actions.

**params**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "state": {
      "$ref": "#/$defs/TeamState"
    },
    "event": {
      "$ref": "#/$defs/TeamEvent"
    }
  },
  "required": [
    "state",
    "event"
  ]
}
```

**result**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "state": {
      "$ref": "#/$defs/TeamState"
    },
    "actions": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamAction"
      },
      "maxItems": 512
    }
  },
  "required": [
    "state",
    "actions"
  ]
}
```

## Notifications

Core notifications are delivered on the same connection to clients that called `events.subscribe`. Engine transport notifications are delivered on authenticated engine connections.

### `engine.capture.done`

**Stability:** experimental · since 1.7.0

**Served by:** engine

```json
{
  "x-server": "engine",
  "x-stability": "experimental",
  "x-since": "1.7.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "result"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "result": {
      "$ref": "#/$defs/EngineContractCaptureResultData"
    }
  }
}
```

### `egress.changed`

**Stability:** experimental · since 1.7.0

**Served by:** core

Engine policy cache invalidation; emitted when the core's egress policy changes.

```json
{
  "x-server": "core",
  "x-stability": "experimental",
  "x-since": "1.7.0",
  "type": "object",
  "additionalProperties": false,
  "properties": {},
  "description": "Engine policy cache invalidation; emitted when the core's egress policy changes."
}
```

### `import.progress`

**Stability:** experimental · since 1.8.0

**Served by:** supervisor

Bounded maintenance counters only; no source paths, content or secret values.

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "phase",
    "completed"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "phase": {
      "type": "string",
      "enum": [
        "detect",
        "plan",
        "preflight",
        "snapshot",
        "apply",
        "rollback",
        "verify",
        "complete"
      ]
    },
    "completed": {
      "type": "integer",
      "minimum": 0
    },
    "total": {
      "type": "integer",
      "minimum": 0
    },
    "entity": {
      "type": "string",
      "enum": [
        "agent",
        "skill",
        "memory",
        "store",
        "config",
        "secret",
        "extension"
      ]
    }
  },
  "x-stability": "experimental",
  "x-since": "1.8.0",
  "x-server": "supervisor",
  "description": "Bounded maintenance counters only; no source paths, content or secret values."
}
```

### `devices.trust.next`

**Stability:** experimental · since 1.6.0

**Served by:** core

Staged next certificate trust over authenticated current-trust connections; addressed only to paired device owners.

```json
{
  "description": "Staged next certificate trust over authenticated current-trust connections; addressed only to paired device owners.",
  "x-server": "core",
  "x-stability": "experimental",
  "x-since": "1.6.0",
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "type": {
      "const": "devices.trust.next"
    },
    "next": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "kind": {
          "enum": [
            "cert",
            "ca"
          ]
        },
        "pin": {
          "type": "string",
          "pattern": "^sha256:[A-Za-z0-9_-]{43}$"
        }
      },
      "required": [
        "kind",
        "pin"
      ]
    },
    "stagedAt": {
      "type": "integer",
      "minimum": 0
    }
  },
  "required": [
    "type",
    "next",
    "stagedAt"
  ]
}
```

### `api.account.changed`

**Stability:** experimental · since 1.6.0

**Served by:** core

Core person authority changed; connection-targeted to authenticated API service listeners only.

```json
{
  "x-server": "core",
  "x-stability": "experimental",
  "x-since": "1.6.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "userId"
  ],
  "properties": {
    "userId": {
      "type": "string"
    }
  },
  "description": "Core person authority changed; connection-targeted to authenticated API service listeners only."
}
```

### `voice.realtime.state`

**Stability:** experimental · since 1.6.0

**Served by:** core

Private Voice V3 event; delivered only to authenticated connections in the originating audience.

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    },
    "state": {
      "enum": [
        "starting",
        "running",
        "stopped",
        "failed"
      ]
    }
  },
  "required": [
    "sessionId",
    "agentId",
    "state"
  ],
  "x-stability": "experimental",
  "x-since": "1.6.0",
  "x-server": "core",
  "description": "Private Voice V3 event; delivered only to authenticated connections in the originating audience."
}
```

### `voice.realtime.transcript`

**Stability:** experimental · since 1.6.0

**Served by:** core

Private Voice V3 event; delivered only to authenticated connections in the originating audience.

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "sessionId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "agentId": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
    },
    "text": {
      "type": "string",
      "maxLength": 32768
    },
    "final": {
      "type": "boolean"
    }
  },
  "required": [
    "sessionId",
    "agentId",
    "text",
    "final"
  ],
  "x-stability": "experimental",
  "x-since": "1.6.0",
  "x-server": "core",
  "description": "Private Voice V3 event; delivered only to authenticated connections in the originating audience."
}
```

### `voice.download.progress`

**Stability:** experimental · since 1.6.0

**Served by:** core

Private Voice V3 event; delivered only to authenticated connections in the originating audience.

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "modelId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "receivedBytes": {
      "type": "integer",
      "minimum": 0
    },
    "totalBytes": {
      "type": "integer",
      "minimum": 0
    },
    "done": {
      "type": "boolean"
    },
    "error": {
      "type": "string"
    }
  },
  "required": [
    "modelId",
    "receivedBytes",
    "totalBytes",
    "done"
  ],
  "x-stability": "experimental",
  "x-since": "1.6.0",
  "x-server": "core",
  "description": "Private Voice V3 event; delivered only to authenticated connections in the originating audience."
}
```

### `inbox.changed`

**Stability:** experimental · since 1.6.0

**Served by:** core

The authenticated person's inbox changed; refresh with inbox.count / inbox.list. Carries no entry data. Opt-in and fail closed: withheld unless every subscriber that named it is that person.

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "change",
    "kinds"
  ],
  "x-server": "core",
  "x-stability": "experimental",
  "x-since": "1.6.0",
  "description": "The authenticated person's inbox changed; refresh with inbox.count / inbox.list. Carries no entry data. Opt-in and fail closed: withheld unless every subscriber that named it is that person.",
  "properties": {
    "change": {
      "type": "string",
      "enum": [
        "created",
        "read",
        "dismissed",
        "settled"
      ]
    },
    "kinds": {
      "type": "array",
      "uniqueItems": true,
      "maxItems": 8,
      "items": {
        "$ref": "#/$defs/InboxKind"
      }
    }
  }
}
```

### `project.card.changed`

**Stability:** experimental · since 1.6.0

**Served by:** core

Committed project board invalidation delivered only to current authorized readers. Refresh the project board, including reordered siblings.

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "cardId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "change": {
      "type": "string",
      "enum": [
        "create",
        "update",
        "move",
        "delete",
        "assign",
        "unassign",
        "archive",
        "unarchive",
        "add",
        "column-deleted"
      ]
    }
  },
  "required": [
    "projectId",
    "change"
  ],
  "x-server": "core",
  "x-stability": "experimental",
  "x-since": "1.6.0",
  "description": "Committed project board invalidation delivered only to current authorized readers. Refresh the project board, including reordered siblings."
}
```

### `project.column.changed`

**Stability:** experimental · since 1.6.0

**Served by:** core

Committed project board invalidation delivered only to current authorized readers. Refresh the project board, including reordered siblings.

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "columnId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "change": {
      "type": "string",
      "enum": [
        "create",
        "update",
        "move",
        "delete",
        "assign",
        "unassign",
        "archive",
        "unarchive",
        "add",
        "column-deleted"
      ]
    }
  },
  "required": [
    "projectId",
    "change"
  ],
  "x-server": "core",
  "x-stability": "experimental",
  "x-since": "1.6.0",
  "description": "Committed project board invalidation delivered only to current authorized readers. Refresh the project board, including reordered siblings."
}
```

### `breakglass.notice`

**Stability:** experimental · since 1.5.0

**Served by:** core

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "notice"
  ],
  "properties": {
    "notice": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "kind",
        "userId",
        "grantId",
        "holderUserId",
        "reason",
        "expiresAt"
      ],
      "properties": {
        "kind": {
          "enum": [
            "granted"
          ]
        },
        "userId": {
          "type": "string"
        },
        "grantId": {
          "type": "string"
        },
        "holderUserId": {
          "type": "string"
        },
        "reason": {
          "type": "string"
        },
        "expiresAt": {
          "type": "integer"
        }
      }
    }
  }
}
```

### `media.job.progress`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authorized connection receives job progress.

```json
{
  "description": "Authorized connection receives job progress.",
  "x-server": "core",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "jobId": {
      "type": "string",
      "pattern": "^[a-f0-9-]{36}$"
    },
    "agentId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "state": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "fraction": {
      "type": "number",
      "minimum": 0,
      "maximum": 1
    }
  },
  "required": [
    "jobId",
    "agentId",
    "state",
    "fraction"
  ]
}
```

### `media.job.finished`

**Stability:** experimental · since 1.5.0

**Served by:** core

Authorized connection receives job finished.

```json
{
  "description": "Authorized connection receives job finished.",
  "x-server": "core",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "jobId": {
      "type": "string",
      "pattern": "^[a-f0-9-]{36}$"
    },
    "agentId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "state": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "fraction": {
      "type": "number",
      "minimum": 0,
      "maximum": 1
    }
  },
  "required": [
    "jobId",
    "agentId",
    "state",
    "fraction"
  ]
}
```

### `core.state`

**Stability:** stable · since 1.0.0

**Served by:** core

```json
{
  "x-stability": "stable",
  "x-since": "1.0.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "process"
  ],
  "properties": {
    "process": {
      "$ref": "#/$defs/ProcessState"
    }
  }
}
```

### `agent.activity`

**Stability:** experimental · since 1.0.0

**Served by:** core

```json
{
  "x-stability": "experimental",
  "x-since": "1.0.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "activity"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "activity": {
      "$ref": "#/$defs/Activity"
    }
  }
}
```

### `engine.event`

**Stability:** experimental · since 1.0.0 · **deprecated** since 1.1.0, removal not before 2027-03-26; use harness event notifications: recall.completed, recall.degraded, recall.block-clipped, recall.block-dropped, job.run, memory.proposal (ADR-016 §6)

**Served by:** core (legacy); engine (transport projection since 1.7.0)

Every engine event forwarded verbatim: name is the EngineEventName, payload as emitted, agentId when the payload carries one. Delivered only to subscriptions that name engine.event in names (opt-in).

```json
{
  "x-stability": "experimental",
  "x-since": "1.0.0",
  "x-server": "core",
  "deprecated": true,
  "x-deprecated": {
    "since": "1.1.0",
    "removeAfter": "2027-03-26",
    "replacement": "harness event notifications: recall.completed, recall.degraded, recall.block-clipped, recall.block-dropped, job.run, memory.proposal (ADR-016 §6)"
  },
  "description": "Every engine event forwarded verbatim: name is the EngineEventName, payload as emitted, agentId when the payload carries one. Delivered only to subscriptions that name engine.event in names (opt-in).",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "payload"
  ],
  "properties": {
    "name": {
      "enum": [
        "dream.completed",
        "job.run",
        "acl.denied",
        "recall.degraded",
        "embedding.identity.changed",
        "recall.block-clipped",
        "recall.block-dropped",
        "recall.completed"
      ]
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "payload": {}
  },
  "x-engine-notification": {
    "x-server": "engine",
    "x-stability": "experimental",
    "x-since": "1.7.0",
    "type": "object",
    "additionalProperties": false,
    "required": [
      "name",
      "payload"
    ],
    "properties": {
      "name": {
        "$ref": "#/$defs/EngineContractEngineEventNameData"
      },
      "payload": {}
    }
  }
}
```

### `recall.completed`

**Stability:** experimental · since 1.1.0

**Served by:** core

One per recall attempt: total wall time and whether it degraded.

```json
{
  "x-stability": "experimental",
  "x-since": "1.1.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "description": "One per recall attempt: total wall time and whether it degraded.",
  "required": [
    "agentId",
    "totalMs",
    "degraded"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "totalMs": {
      "type": "number"
    },
    "degraded": {
      "oneOf": [
        {
          "$ref": "#/$defs/Degraded"
        },
        {
          "type": "null"
        }
      ]
    }
  }
}
```

### `recall.degraded`

**Stability:** experimental · since 1.1.0

**Served by:** core

A recall exited degraded (timeout, abort, pressure, store error, ...).

```json
{
  "x-stability": "experimental",
  "x-since": "1.1.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "description": "A recall exited degraded (timeout, abort, pressure, store error, ...).",
  "required": [
    "agentId",
    "degraded"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "degraded": {
      "$ref": "#/$defs/Degraded"
    }
  }
}
```

### `recall.block-clipped`

**Stability:** experimental · since 1.1.0

**Served by:** core

The inject-budget join clipped a context block from `from` to `to` characters.

```json
{
  "x-stability": "experimental",
  "x-since": "1.1.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "description": "The inject-budget join clipped a context block from `from` to `to` characters.",
  "required": [
    "agentId",
    "block",
    "from",
    "to",
    "reason"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "block": {
      "type": "string"
    },
    "from": {
      "type": "integer"
    },
    "to": {
      "type": "integer"
    },
    "reason": {
      "enum": [
        "global-cap",
        "memories-cap"
      ]
    }
  }
}
```

### `recall.block-dropped`

**Stability:** experimental · since 1.1.0

**Served by:** core

The inject-budget join dropped a context block (`to` is 0).

```json
{
  "x-stability": "experimental",
  "x-since": "1.1.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "description": "The inject-budget join dropped a context block (`to` is 0).",
  "required": [
    "agentId",
    "block",
    "from",
    "to",
    "reason"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "block": {
      "type": "string"
    },
    "from": {
      "type": "integer"
    },
    "to": {
      "type": "integer"
    },
    "reason": {
      "enum": [
        "global-cap",
        "memories-cap"
      ]
    }
  }
}
```

### `job.run`

**Stability:** experimental · since 1.1.0

**Served by:** core

One per finished job run (the ledger row without counts, cost and keys).

```json
{
  "x-stability": "experimental",
  "x-since": "1.1.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "description": "One per finished job run (the ledger row without counts, cost and keys).",
  "required": [
    "agentId",
    "runId",
    "job",
    "phase",
    "trigger",
    "outcome",
    "startedAt",
    "finishedAt",
    "durationMs",
    "attempt"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "runId": {
      "type": "string"
    },
    "job": {
      "type": "string"
    },
    "phase": {
      "oneOf": [
        {
          "enum": [
            "light",
            "rem",
            "deep"
          ]
        },
        {
          "type": "null"
        }
      ]
    },
    "trigger": {
      "$ref": "#/$defs/JobTrigger"
    },
    "outcome": {
      "$ref": "#/$defs/JobOutcome"
    },
    "reason": {
      "type": "string"
    },
    "startedAt": {
      "type": "integer"
    },
    "finishedAt": {
      "type": "integer"
    },
    "durationMs": {
      "type": "integer"
    },
    "attempt": {
      "type": "integer"
    }
  }
}
```

### `memory.proposal`

**Stability:** experimental · since 1.1.0

**Served by:** core

A change proposal against a shared copy was filed or resolved (D31). agentId is the sharer; delivered to subscriptions filtered to the sharer or the proposer. Agent ids are plain strings: a copy may come from another host's agent.

```json
{
  "x-stability": "experimental",
  "x-since": "1.1.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "description": "A change proposal against a shared copy was filed or resolved (D31). agentId is the sharer; delivered to subscriptions filtered to the sharer or the proposer. Agent ids are plain strings: a copy may come from another host's agent.",
  "required": [
    "agentId",
    "proposalId",
    "status",
    "sharerAgentId",
    "proposerAgentId",
    "sharedId"
  ],
  "properties": {
    "agentId": {
      "type": "string"
    },
    "proposalId": {
      "type": "string"
    },
    "status": {
      "$ref": "#/$defs/MemoryProposalStatus"
    },
    "sharerAgentId": {
      "type": "string"
    },
    "proposerAgentId": {
      "type": "string"
    },
    "sharedId": {
      "type": "string"
    }
  }
}
```

### `dream.completed`

**Stability:** experimental · since 1.1.0

**Served by:** core

Declared by the engine contract but not emitted by the pinned engine; no payload fields beyond agentId (G11).

```json
{
  "x-stability": "experimental",
  "x-since": "1.1.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "description": "Declared by the engine contract but not emitted by the pinned engine; no payload fields beyond agentId (G11).",
  "required": [
    "agentId"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

### `acl.denied`

**Stability:** experimental · since 1.1.0

**Served by:** core

Declared by the engine contract but not emitted by the pinned engine; no payload fields beyond agentId (G11).

```json
{
  "x-stability": "experimental",
  "x-since": "1.1.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "description": "Declared by the engine contract but not emitted by the pinned engine; no payload fields beyond agentId (G11).",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

### `embedding.identity.changed`

**Stability:** experimental · since 1.1.0

**Served by:** core

Declared by the engine contract but not emitted by the pinned engine; no payload fields beyond agentId (G11).

```json
{
  "x-stability": "experimental",
  "x-since": "1.1.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "description": "Declared by the engine contract but not emitted by the pinned engine; no payload fields beyond agentId (G11).",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    }
  }
}
```

### `config.changed`

**Stability:** experimental · since 1.3.0

**Served by:** supervisor

The running configuration changed (B3), sent on connections that called config.watch. `config` is the full new configuration; `source` is `set` (config.set) or `file` (a hand edit of config.json the watcher applied). `previousRevision` is null when no valid configuration ran before.

```json
{
  "x-stability": "experimental",
  "x-since": "1.3.0",
  "x-server": "supervisor",
  "type": "object",
  "additionalProperties": false,
  "description": "The running configuration changed (B3), sent on connections that called config.watch. `config` is the full new configuration; `source` is `set` (config.set) or `file` (a hand edit of config.json the watcher applied). `previousRevision` is null when no valid configuration ran before.",
  "required": [
    "revision",
    "previousRevision",
    "changed",
    "restart",
    "config",
    "source"
  ],
  "properties": {
    "revision": {
      "type": "string"
    },
    "previousRevision": {
      "type": [
        "string",
        "null"
      ]
    },
    "changed": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "restart": {
      "$ref": "#/$defs/RestartPlan"
    },
    "config": {
      "type": "object"
    },
    "source": {
      "enum": [
        "set",
        "file"
      ]
    }
  }
}
```

### `module.state`

**Stability:** experimental · since 1.3.0

**Served by:** supervisor

A module child's health changed (spawned, ready, degraded, orphaned, stopping, stopped or crashed), sent on connections that called module.watch.

```json
{
  "x-stability": "experimental",
  "x-since": "1.3.0",
  "x-server": "supervisor",
  "description": "A module child's health changed (spawned, ready, degraded, orphaned, stopping, stopped or crashed), sent on connections that called module.watch.",
  "$ref": "#/$defs/ModuleState"
}
```

### `ext.changed`

**Stability:** experimental · since 1.4.0

**Served by:** supervisor

An extension's kind, state, version or overlays changed (install, uninstall, restore, enable, disable, integrity), sent on connections that called ext.watch. `state` is installed or enabled, or removed once the extension was uninstalled (then version is the removed version and overlays is empty).

```json
{
  "x-stability": "experimental",
  "x-since": "1.4.0",
  "x-server": "supervisor",
  "type": "object",
  "additionalProperties": false,
  "description": "An extension's kind, state, version or overlays changed (install, uninstall, restore, enable, disable, integrity), sent on connections that called ext.watch. `state` is installed or enabled, or removed once the extension was uninstalled (then version is the removed version and overlays is empty).",
  "required": [
    "name",
    "kind",
    "state",
    "version",
    "overlays"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "kind": {
      "$ref": "#/$defs/ExtKind"
    },
    "state": {
      "enum": [
        "installed",
        "enabled",
        "removed"
      ]
    },
    "version": {
      "type": "string"
    },
    "overlays": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ExtOverlay"
      }
    }
  }
}
```

### `chat.models.changed`

**Stability:** experimental · since 1.7.0

**Served by:** core

Payload-free invalidation of chat model options after accepted privacy policy changes. Clients reread their authorized chat.model.get; no configuration, agent ID or credential is broadcast.

```json
{
  "x-stability": "experimental",
  "x-since": "1.7.0",
  "x-server": "core",
  "description": "Payload-free invalidation of chat model options after accepted privacy policy changes. Clients reread their authorized chat.model.get; no configuration, agent ID or credential is broadcast.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "at",
    "reason"
  ],
  "properties": {
    "at": {
      "type": "integer",
      "minimum": 0
    },
    "reason": {
      "const": "privacy"
    }
  }
}
```

### `models.changed`

**Stability:** experimental · since 1.5.0

**Served by:** core

Emitted when a scan alters available models in the catalog (D112).

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "x-server": "core",
  "description": "Emitted when a scan alters available models in the catalog (D112).",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "provider",
    "discovered",
    "reappeared",
    "unavailable",
    "at"
  ],
  "properties": {
    "provider": {
      "type": "string"
    },
    "discovered": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "reappeared": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "unavailable": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "at": {
      "type": "string"
    }
  }
}
```

### `session.event`

**Stability:** experimental · since 1.5.0

**Served by:** core

One event of a session's stream (turn.started, delta, tool.call, tool.result, turn.completed, turn.failed), sent as it is persisted. Delivered only to subscriptions that name session.event in names (opt-in); an agentId filter on the subscription applies. The same events are replayable with session.events.

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "description": "One event of a session's stream (turn.started, delta, tool.call, tool.result, turn.completed, turn.failed), sent as it is persisted. Delivered only to subscriptions that name session.event in names (opt-in); an agentId filter on the subscription applies. The same events are replayable with session.events.",
  "required": [
    "agentId",
    "event"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "event": {
      "$ref": "#/$defs/SessionEvent"
    }
  }
}
```

### `approval.requested`

**Stability:** experimental · since 1.5.0

**Served by:** core

D109 §5: a new approval request is pending. Opt-in (a subscription must name approval.requested in names) and delivered only to subscriptions of person principals with approval.read; never to an agent. The record carries no nonce.

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "description": "D109 §5: a new approval request is pending. Opt-in (a subscription must name approval.requested in names) and delivered only to subscriptions of person principals with approval.read; never to an agent. The record carries no nonce.",
  "required": [
    "approval"
  ],
  "properties": {
    "approval": {
      "$ref": "#/$defs/ApprovalRecord"
    }
  }
}
```

### `approval.resolved`

**Stability:** experimental · since 1.5.0

**Served by:** core

D109 §5: a request left pending (approved, denied, expired or cancelled). The first valid answer closes it on every surface. Opt-in (a subscription must name approval.resolved in names) and delivered only to subscriptions of person principals with approval.read; never to an agent.

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "description": "D109 §5: a request left pending (approved, denied, expired or cancelled). The first valid answer closes it on every surface. Opt-in (a subscription must name approval.resolved in names) and delivered only to subscriptions of person principals with approval.read; never to an agent.",
  "required": [
    "approval"
  ],
  "properties": {
    "approval": {
      "$ref": "#/$defs/ApprovalRecord"
    }
  }
}
```

### `approval.parked`

**Stability:** experimental · since 1.5.0

**Served by:** core

D109 §5: the foreground wait ended and the request stays open until TTL. Opt-in (a subscription must name approval.parked in names) and delivered only to subscriptions of person principals with approval.read; never to an agent. The record carries no nonce.

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "description": "D109 §5: the foreground wait ended and the request stays open until TTL. Opt-in (a subscription must name approval.parked in names) and delivered only to subscriptions of person principals with approval.read; never to an agent. The record carries no nonce.",
  "required": [
    "approval"
  ],
  "properties": {
    "approval": {
      "$ref": "#/$defs/ApprovalRecord"
    }
  }
}
```

### `grant.changed`

**Stability:** experimental · since 1.5.0

**Served by:** core

D109 §4: a grant was created, used, revoked, expired or suspended. Opt-in (a subscription must name grant.changed in names) and delivered only to subscriptions of person principals with grant.read; never to an agent.

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "x-server": "core",
  "type": "object",
  "additionalProperties": false,
  "description": "D109 §4: a grant was created, used, revoked, expired or suspended. Opt-in (a subscription must name grant.changed in names) and delivered only to subscriptions of person principals with grant.read; never to an agent.",
  "required": [
    "change",
    "grant"
  ],
  "properties": {
    "change": {
      "enum": [
        "created",
        "used",
        "revoked",
        "expired",
        "suspended"
      ]
    },
    "grant": {
      "$ref": "#/$defs/GrantRecord"
    }
  }
}
```

## Definitions

Shared `$defs` referenced above as `#/$defs/<Name>`.

### `EngineContractEngineCapabilitiesData`

```json
{
  "title": "EngineContractEngineCapabilitiesData",
  "type": "object",
  "properties": {
    "memoryLink": {
      "type": "boolean",
      "description": "`MemoryOps.link`, `MemoryCard.links`, unimport unlinks by run."
    },
    "recallStats": {
      "type": "boolean"
    },
    "knowledgePromotion": {
      "type": "boolean"
    },
    "memoryCuration": {
      "type": "boolean"
    }
  },
  "required": [
    "memoryLink",
    "recallStats",
    "knowledgePromotion",
    "memoryCuration"
  ],
  "additionalProperties": false,
  "description": "1.16.0: additive feature flags a host can test before calling an optional surface."
}
```

### `EngineContractAgentIdData`

```json
{
  "title": "EngineContractAgentIdData",
  "type": "string",
  "description": "Matches /^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/ (memory-host-runtime.js:30).",
  "pattern": "^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$"
}
```

### `EngineContractAgentStoreData`

```json
{
  "title": "EngineContractAgentStoreData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    }
  },
  "required": [
    "agentId"
  ],
  "additionalProperties": false,
  "description": "Agent Store in the engine contract."
}
```

### `EngineContractEngineStatusData`

```json
{
  "title": "EngineContractEngineStatusData",
  "type": "object",
  "properties": {
    "ready": {
      "type": "boolean"
    },
    "degraded": {
      "anyOf": [
        {
          "$ref": "#/$defs/EngineContractDegradedData"
        },
        {
          "type": "null"
        }
      ],
      "description": "1.8.0: derived from models — embedder failed → {reason:\"model-failed\",capability:\"embedding\"}; embedder loading → {reason:\"models-warming\",capability:\"embedding\"}; reranker failed → model-failed/\"reranker\"; reranker loading → models-warming/\"reranker\"; first match wins; otherwise null."
    },
    "agents": {
      "type": "number"
    },
    "contract": {
      "$ref": "#/$defs/EngineContractContractVersionData"
    },
    "storeSchema": {
      "type": "object",
      "properties": {
        "current": {
          "anyOf": [
            {
              "$ref": "#/$defs/EngineContractSchemaVersionData"
            },
            {
              "type": "null"
            }
          ]
        },
        "expected": {
          "$ref": "#/$defs/EngineContractSchemaVersionData"
        }
      },
      "required": [
        "current",
        "expected"
      ],
      "additionalProperties": false
    },
    "jobs": {
      "$ref": "#/$defs/EngineContractJobsHealthData",
      "description": "1.8.0"
    },
    "models": {
      "$ref": "#/$defs/EngineContractModelsStatusData",
      "description": "1.8.0"
    },
    "journal": {
      "anyOf": [
        {
          "$ref": "#/$defs/EngineContractJournalBacklogData"
        },
        {
          "type": "null"
        }
      ],
      "description": "1.8.0: null when the host reports none."
    },
    "sharedMemory": {
      "$ref": "#/$defs/EngineContractSharedMemorySupportData",
      "description": "1.8.0"
    }
  },
  "required": [
    "ready",
    "degraded",
    "agents",
    "contract",
    "storeSchema",
    "jobs",
    "models",
    "journal",
    "sharedMemory"
  ],
  "additionalProperties": false,
  "description": "Engine Status in the engine contract."
}
```

### `EngineContractDegradedData`

```json
{
  "title": "EngineContractDegradedData",
  "type": "object",
  "properties": {
    "reason": {
      "type": "string"
    },
    "capability": {
      "type": "string"
    },
    "detail": {
      "type": "string"
    },
    "identities": {
      "type": "array",
      "items": {
        "type": "object",
        "properties": {
          "identityId": {
            "type": "string"
          },
          "code": {
            "type": "string"
          }
        },
        "required": [
          "identityId",
          "code"
        ],
        "additionalProperties": false
      }
    }
  },
  "required": [
    "reason",
    "capability"
  ],
  "additionalProperties": false,
  "description": "Degraded in the engine contract."
}
```

### `EngineContractContractVersionData`

```json
{
  "title": "EngineContractContractVersionData",
  "type": "string",
  "enum": [
    "1.17.0",
    "1.18.0"
  ],
  "description": "types/engine.d.ts — the frozen PLUR1BUS engine contract. Contract version 1.17.0 (frozen at 1.0.0 on 2026-09-22, owner decision B8; amended seventeen times under the policy below — see the changelog at the end of this header). This file reconciles the four places Phase 0 sketched the same API differently (review-report finding S4). Where ADR-002 and engine-extraction.md §b.2 disagreed, B8 chose: - `Principal.trust: \"proved\" | \"inferred\"`   (not `proof: \"transport\"`) - `TurnOrigin` as a string union plus a separate `AgentContext` (not one `TurnOrigin` object) - `capture()` returns a non-blocking `CaptureHandle` (not `Promise<CaptureResult>`) - `RecallResult.degraded` is a structured object or null (not a boolean) `createEngine` (engine/create-engine.js) implements it from M1b-1 on. It is the shape both the plugin host adapter and the harness are written against, and it is checked by `npm run typecheck`. Amendment policy: \"frozen\" means 1.0.0 is never edited in place. Any change to an exported member's shape that an existing adapter could observe — a new required property, a removed or renamed member, a narrowed or widened union, a changed parameter or return type — forces a `ContractVersion` bump; only additions no adapter can observe (a comment, a new optional property on a type the engine alone constructs) may land without one. `ContractVersion`, the assertions in `types/engine.conformance.ts` and both adapters move together in a single PR, so the contract, its gate and its two consumers are never in disagreement at any commit. Changelog: 1.1.0 — SecurePathResult.reason gains \"acl-tool-unavailable\" (Task 5). 1.2.0 — HostServices.workspaceDir becomes async (Task 6). 1.3.0 — HostServices.configPath(), HostServices.routing?, HostServices.pathOverrides? (G1 closure, M1b-1 Task 11). 1.4.0 — Engine surface of createEngine (M1b-1): ContextBlock.chars; RecallResult.timing (replaces timings) and .deferrals; RecallQuery.budget optional; JobRun/JobRegistry/JobSpec per spec 3.3 (outcome gains \"abandoned\"); CheckpointReason gains \"session-end\"; Engine.close({ budgetMs }); Engine.channels; HostServices.capabilities?; EngineEventName gains recall.block-clipped/-dropped, recall.completed; createEngine testOptions. 1.4.1 — JobTrigger gains \"unknown\" (a crash row recovered from a corrupt, unreadable start marker; M1b-1 final review m2). 1.5.0 — MemoryOps types, Engine.memory (E1 Task 2); runCommand deprecated; MemoryState.tombstones number | null (E1-R11); HostCapabilities.memoryArchiveDir? (E1 Task 8). 1.6.0 — AdminOps.share/forget alias Engine.memory (deprecated); ObsidianOps with explicit paths; migrate over a store schema marker; MemoryOps.propose/proposals (D31); MemoryCard.sharedBy/sourceId; MemoryOpError.detail; \"memory.proposal\" event; EngineStatus.storeSchema (E2). 1.7.0 — EmbeddingService.probe(opts?) → EmbeddingProbeResult (identity, readiness, memoized); serve(address?: IpcAddress | null) → EmbeddingServeResult (real scoped IPC, in-process owner, no claim listener); HostCapabilities.pushCriticalButtons? typed (E3). 1.8.0 — EngineStatus.jobs/models/journal/sharedMemory, degraded derived from model readiness; Engine.models (status, warm); HostCapabilities.journalBacklog?; MemoryOpErrorCode \"unsupported\"; CaptureResult.reason \"duplicate-turn\" (E4). 1.9.0 — engine-config.schema.json with readAt/x-tier/x-sensitive and its types (EngineConfigSchema, EngineConfigKey, EngineConfigReadAt); RecallQuery.warmOnly; RecallTiming.totalMs covers queue wait and prelude (E5). 1.10.0 — additive engine-config keys from the 7.18.5–7.18.20 port (runtime.deferPostTurnLlm, diaryFromUserChats, captureChunkingJev, recall.fullTextTopRecords/fullTextMaxChars) and JobName \"post-turn-refine\"; adapter-only keys stay on the plugin host manifest; no breaking change to existing callers. 1.11.0 — MemoryOps.import (finished-card ingest with deterministic ids) and Engine.stores.adopt (copy-never-move store take-over with a sample cosine probe for legacy stores); MemoryCard.provenance/sourceRef optional; no breaking change to existing callers. 1.12.0 — MemoryOps.rebind / MemoryOps.unbind (manual N:1 channel-identity link; user-scope owner metadata only) and ADOPT_PROBE_MIN_ROWS = min(8, available); UserPrincipal accepts user:v1 and user:v2; MemoryOpErrorCode \"identity-already-bound\" | \"ledger-corrupt\" | \"lock-lost\"; no breaking change to existing callers. 1.13.0 — MemoryOps.unimport (roll back the cards one import run created; archive-first soft delete without a registry tombstone, key freed for re-import); MemoryImportRequest.importRunId optional; MemoryOpErrorCode \"lock-busy\"; no breaking change to existing callers. 1.14.0 — additive complete vector-space identities, routes and degraded notes. 1.15.0 — HostServices.fetch? (HostFetch: every outbound engine HTTP request goes through it when set); SecretStore becomes resolve(ref, purpose) (lease() kept optional and deprecated; it was never called) for provider `apiKeyRef`; ProviderCredentialConfig, RemoteRerankerConfig and the reranker providers jina | voyage | remote with baseUrl/protocol; no breaking change to existing callers (the engine called no SecretStore member before 1.15.0). Also: MemoryImportRequest without importRunId attributes each card to the run its sourceRef names (`;run=<id>`); MemoryUnimportRequest.importRunId also selects such lines; MemoryUnimportResult.derived.graphEdgesRemoved? / mirrorsArchived? / cleanupErrors? (unimport drops the undone cards' graph edges and archives their Obsidian mirrors). 1.17.0 — AdminOps.reembedding.validate({ id }) (the coordinator's validating → ready_to_switch step: target generation check and semantic recall probe, so a host that owns its switch can finish a migration); a failed validation rejects and leaves the record in validating; no breaking change to existing callers. 1.16.0 — MemoryOps.link(id, req, p, a) (owner decision 2026-10-19: attach an imported duplicate to an existing card as an additional source instead of storing a duplicate; sidecar `_links/`, the card row is never written; idempotent per sourceRef); MemoryCard.links? (show/list); MemoryUnimportResult.links? (unimport of a run unlinks that run's links, the card stays); Engine.capabilities (EngineCapabilities, `memoryLink: true`); no breaking change to existing callers."
}
```

### `EngineContractSchemaVersionData`

```json
{
  "title": "EngineContractSchemaVersionData",
  "type": "string",
  "description": "Schema Version in the engine contract."
}
```

### `EngineContractJobsHealthData`

```json
{
  "title": "EngineContractJobsHealthData",
  "type": "object",
  "properties": {
    "ledger": {
      "type": "string",
      "enum": [
        "ok",
        "unavailable"
      ]
    },
    "agents": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractAgentJobHealthData"
      }
    }
  },
  "required": [
    "ledger",
    "agents"
  ],
  "additionalProperties": false,
  "description": "Jobs Health in the engine contract."
}
```

### `EngineContractAgentJobHealthData`

```json
{
  "title": "EngineContractAgentJobHealthData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "lastRuns": {
      "type": "object",
      "additionalProperties": {
        "$ref": "#/$defs/EngineContractJobLastRunData"
      },
      "description": "Latest finished run per job (by finishedAt); jobs that never ran are absent."
    },
    "running": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractJobNameData"
      },
      "description": "Jobs with a run in flight in this process, sorted."
    },
    "breaker": {
      "$ref": "#/$defs/EngineContractBreakerStateData",
      "description": "rem/deep LLM-session breaker for the current UTC sweep, in-flight sessions included."
    },
    "unreadableLines": {
      "type": "number",
      "description": "Ledger lines that could not be parsed."
    }
  },
  "required": [
    "agentId",
    "lastRuns",
    "running",
    "breaker",
    "unreadableLines"
  ],
  "additionalProperties": false,
  "description": "Agent Job Health in the engine contract."
}
```

### `EngineContractJobLastRunData`

```json
{
  "title": "EngineContractJobLastRunData",
  "type": "object",
  "properties": {
    "runId": {
      "type": "string"
    },
    "outcome": {
      "$ref": "#/$defs/EngineContractJobOutcomeData"
    },
    "reason": {
      "type": "string"
    },
    "trigger": {
      "$ref": "#/$defs/EngineContractJobTriggerData"
    },
    "startedAt": {
      "type": "number"
    },
    "finishedAt": {
      "type": "number"
    },
    "attempt": {
      "type": "number"
    }
  },
  "required": [
    "runId",
    "outcome",
    "trigger",
    "startedAt",
    "finishedAt",
    "attempt"
  ],
  "additionalProperties": false,
  "description": "Job Last Run in the engine contract."
}
```

### `EngineContractJobOutcomeData`

```json
{
  "title": "EngineContractJobOutcomeData",
  "type": "string",
  "enum": [
    "completed",
    "skipped",
    "incomplete",
    "failed",
    "abandoned"
  ],
  "description": "Job Outcome in the engine contract."
}
```

### `EngineContractJobTriggerData`

```json
{
  "title": "EngineContractJobTriggerData",
  "type": "string",
  "enum": [
    "cron",
    "manual",
    "harness",
    "capture",
    "unknown"
  ],
  "description": "\"unknown\" only on a crash row recovered from a corrupt start marker (1.4.1)."
}
```

### `EngineContractJobNameData`

```json
{
  "title": "EngineContractJobNameData",
  "type": "string",
  "enum": [
    "persona-evolve",
    "afterthought",
    "consolidate-daily",
    "auto-accept-stale",
    "embedding-drain",
    "emotion-refine",
    "post-turn-refine",
    "classify-recent",
    "rem-dream",
    "skill-miner",
    "discover-semantic-links",
    "gc-run",
    "reminder-dispatch",
    "feedback-report",
    "proactive-check",
    "meta-reflect",
    "skill-benefit-backfill",
    "episodes-rebuild",
    "light-dream",
    "knowledge-update"
  ],
  "description": "Job Name in the engine contract."
}
```

### `EngineContractBreakerStateData`

```json
{
  "title": "EngineContractBreakerStateData",
  "type": "object",
  "properties": {
    "sweep": {
      "type": "string"
    },
    "sessions": {
      "type": "number"
    },
    "limit": {
      "type": "number"
    },
    "open": {
      "type": "boolean"
    }
  },
  "required": [
    "sweep",
    "sessions",
    "limit",
    "open"
  ],
  "additionalProperties": false,
  "description": "Breaker State in the engine contract."
}
```

### `EngineContractModelsStatusData`

```json
{
  "title": "EngineContractModelsStatusData",
  "type": "object",
  "properties": {
    "embedder": {
      "type": "object",
      "properties": {
        "state": {
          "$ref": "#/$defs/EngineContractModelStateData",
          "description": "loading: not confirmed yet (checkedAt null) or first probe running; the embedder is never \"disabled\"."
        },
        "warming": {
          "type": "boolean",
          "description": "true while a probe is in flight."
        },
        "checkedAt": {
          "anyOf": [
            {
              "type": "number"
            },
            {
              "type": "null"
            }
          ],
          "description": "Clock time of the completed probe that set `state`; null before any, and when disabled."
        },
        "error": {
          "anyOf": [
            {
              "$ref": "#/$defs/EngineContractEmbeddingProbeErrorData"
            },
            {
              "$ref": "#/$defs/EngineContractRerankerProbeErrorData"
            }
          ],
          "description": "Only when state === \"failed\"."
        },
        "identity": {
          "$ref": "#/$defs/EngineContractEmbeddingIdentityData"
        }
      },
      "required": [
        "state",
        "warming",
        "checkedAt",
        "identity"
      ],
      "additionalProperties": false
    },
    "reranker": {
      "type": "object",
      "properties": {
        "state": {
          "$ref": "#/$defs/EngineContractModelStateData",
          "description": "loading: not confirmed yet (checkedAt null) or first probe running; the embedder is never \"disabled\"."
        },
        "warming": {
          "type": "boolean",
          "description": "true while a probe is in flight."
        },
        "checkedAt": {
          "anyOf": [
            {
              "type": "number"
            },
            {
              "type": "null"
            }
          ],
          "description": "Clock time of the completed probe that set `state`; null before any, and when disabled."
        },
        "error": {
          "anyOf": [
            {
              "$ref": "#/$defs/EngineContractEmbeddingProbeErrorData"
            },
            {
              "$ref": "#/$defs/EngineContractRerankerProbeErrorData"
            }
          ],
          "description": "Only when state === \"failed\"."
        },
        "provider": {
          "anyOf": [
            {
              "type": "string"
            },
            {
              "type": "null"
            }
          ]
        }
      },
      "required": [
        "state",
        "warming",
        "checkedAt",
        "provider"
      ],
      "additionalProperties": false
    }
  },
  "required": [
    "embedder",
    "reranker"
  ],
  "additionalProperties": false,
  "description": "Models Status in the engine contract."
}
```

### `EngineContractModelStateData`

```json
{
  "title": "EngineContractModelStateData",
  "type": "string",
  "enum": [
    "loading",
    "ready",
    "failed",
    "disabled"
  ],
  "description": "Model State in the engine contract."
}
```

### `EngineContractEmbeddingProbeErrorData`

```json
{
  "title": "EngineContractEmbeddingProbeErrorData",
  "type": "string",
  "enum": [
    "aborted",
    "provider-failed",
    "invalid-vector",
    "dimension-mismatch"
  ],
  "description": "Embedding Probe Error in the engine contract."
}
```

### `EngineContractRerankerProbeErrorData`

```json
{
  "title": "EngineContractRerankerProbeErrorData",
  "type": "string",
  "enum": [
    "aborted",
    "provider-failed",
    "invalid-result"
  ],
  "description": "Reranker Probe Error in the engine contract."
}
```

### `EngineContractEmbeddingIdentityData`

```json
{
  "title": "EngineContractEmbeddingIdentityData",
  "type": "object",
  "properties": {
    "fingerprintId": {
      "type": "string"
    },
    "provider": {
      "type": "string"
    },
    "model": {
      "type": "string"
    },
    "dimensions": {
      "type": "number"
    },
    "space": {
      "$ref": "#/$defs/EngineContractVectorSpaceIdentityData",
      "description": "1.14.0: full vector-space identity for routing and cache isolation."
    }
  },
  "required": [
    "fingerprintId",
    "provider",
    "model",
    "dimensions"
  ],
  "additionalProperties": false,
  "description": "Embedding Identity in the engine contract."
}
```

### `EngineContractVectorSpaceIdentityData`

```json
{
  "title": "EngineContractVectorSpaceIdentityData",
  "type": "object",
  "properties": {
    "provider": {
      "type": "string"
    },
    "model": {
      "type": "string"
    },
    "revision": {
      "type": "string"
    },
    "dimension": {
      "type": "number"
    },
    "normalization": {
      "type": "string"
    },
    "prefixScheme": {
      "type": "string"
    },
    "instruction": {
      "type": "string"
    },
    "dtype": {
      "type": "string"
    },
    "artifacts": {
      "type": "array",
      "items": {
        "type": "object",
        "properties": {
          "path": {
            "type": "string"
          },
          "sha256": {
            "type": "string"
          }
        },
        "required": [
          "path",
          "sha256"
        ],
        "additionalProperties": false
      }
    },
    "tokenCap": {
      "anyOf": [
        {
          "type": "number"
        },
        {
          "type": "null"
        }
      ]
    },
    "pooling": {
      "type": "string"
    }
  },
  "required": [
    "provider",
    "model",
    "revision",
    "dimension",
    "normalization",
    "prefixScheme",
    "instruction",
    "dtype"
  ],
  "additionalProperties": false,
  "description": "Canonical vector-space identity; credentials and transport are excluded."
}
```

### `EngineContractJournalBacklogData`

```json
{
  "title": "EngineContractJournalBacklogData",
  "type": "object",
  "properties": {
    "entries": {
      "type": "number"
    },
    "oldestAt": {
      "anyOf": [
        {
          "type": "number"
        },
        {
          "type": "null"
        }
      ]
    }
  },
  "required": [
    "entries",
    "oldestAt"
  ],
  "additionalProperties": false,
  "description": "1.8.0: what the host knows about turns it journaled while the engine was unavailable."
}
```

### `EngineContractSharedMemorySupportData`

```json
{
  "title": "EngineContractSharedMemorySupportData",
  "type": "object",
  "properties": {
    "supported": {
      "type": "boolean"
    },
    "mode": {
      "$ref": "#/$defs/EngineContractSharedMemoryModeData"
    },
    "reason": {
      "type": "string",
      "enum": [
        "platform",
        "unsafe-root",
        "acl-tool-unavailable",
        "identity-changed"
      ],
      "description": "Why it is unsupported: the platform lacks a mode, the shared root failed its safety check, the Windows ACL reader is missing, or the root's identity changed during a lease (pool refuses until restart)."
    }
  },
  "required": [
    "supported",
    "mode"
  ],
  "additionalProperties": false,
  "description": "Shared Memory Support in the engine contract."
}
```

### `EngineContractSharedMemoryModeData`

```json
{
  "title": "EngineContractSharedMemoryModeData",
  "type": "string",
  "enum": [
    "fd-capability",
    "verified-path",
    "unavailable"
  ],
  "description": "Shared Memory Mode in the engine contract."
}
```

### `EngineContractRecallQueryData`

```json
{
  "title": "EngineContractRecallQueryData",
  "type": "object",
  "properties": {
    "query": {
      "type": "string"
    },
    "principal": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "agent": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    },
    "budget": {
      "type": "object",
      "properties": {
        "softMs": {
          "type": "number"
        },
        "hardMs": {
          "type": "number"
        },
        "capChars": {
          "type": "number"
        }
      },
      "additionalProperties": false
    },
    "compactedAt": {
      "anyOf": [
        {
          "type": "number"
        },
        {
          "type": "null"
        }
      ]
    },
    "previousUserTurnAt": {
      "anyOf": [
        {
          "type": "number"
        },
        {
          "type": "null"
        }
      ]
    },
    "validAt": {
      "type": "string"
    },
    "warmOnly": {
      "type": "boolean",
      "description": "1.9.0: run only the read-only heavy path (neo prelude reads, query embedding, read-only store open, vector search, rerank) and answer { blocks: [], degraded: null, timing } on success. Writes no memory data, no store, no file and no persistent embedding-cache row (embeds are memory-only, E5-R26), emits no event, never uses or fills the recall cache, never calls an LLM, runs at background (low, evictable) priority. It warms in-memory caches (the provider's embedding cache, loaded models, the neo worker); a cold local model cache still downloads model files, as any first model load does. A warm recall can also answer blocks [] with degraded \"warm-failed\" (the warm path failed), \"aborted\", \"timeout\", \"queue-full\" or \"pressure\" (shed at background priority), or \"engine-closed\"; a workspace whose policy disables memory answers an empty success."
    }
  },
  "required": [
    "query",
    "principal",
    "agent"
  ],
  "additionalProperties": false,
  "description": "Recall Query in the engine contract."
}
```

### `EngineContractPrincipalData`

```json
{
  "title": "EngineContractPrincipalData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "workspace": {
      "$ref": "#/$defs/EngineContractWorkspacePrincipalData"
    },
    "user": {
      "$ref": "#/$defs/EngineContractUserPrincipalData",
      "description": "Absent means the `user` ACL scope is unreachable (acl-middleware.js:139-159). Never accepted from an untrusted host."
    },
    "channel": {
      "$ref": "#/$defs/EngineContractChannelRefData"
    },
    "accountId": {
      "type": "string"
    },
    "chat": {
      "type": "object",
      "properties": {
        "id": {
          "type": "string"
        },
        "kind": {
          "$ref": "#/$defs/EngineContractChatKindData"
        }
      },
      "required": [
        "id",
        "kind"
      ],
      "additionalProperties": false
    },
    "trust": {
      "type": "string",
      "enum": [
        "proved",
        "inferred"
      ],
      "description": "\"inferred\" degrades every read and write to agent-private and never throws (memory-request-context.js:1405-1417)."
    }
  },
  "required": [
    "agentId",
    "workspace",
    "channel",
    "accountId",
    "chat",
    "trust"
  ],
  "additionalProperties": false,
  "description": "Principal in the engine contract."
}
```

### `EngineContractWorkspacePrincipalData`

```json
{
  "title": "EngineContractWorkspacePrincipalData",
  "type": "string",
  "description": "Workspace Principal in the engine contract.",
  "pattern": "^(?:workspace:v1:|workspace-dir:v1:)"
}
```

### `EngineContractUserPrincipalData`

```json
{
  "title": "EngineContractUserPrincipalData",
  "type": "string",
  "description": "`user:v1:` + sha256(JSON.stringify([channel, accountId, userId])), or from 1.12.0 `user:v2:` + sha256(harnessUserId). The v1 hash is the on-disk pool directory name and must not change (memory-request-context.js).",
  "pattern": "^user:v[12]:"
}
```

### `EngineContractChannelRefData`

```json
{
  "title": "EngineContractChannelRefData",
  "type": "string",
  "description": "Open vocabulary, host-declared. Replaces the closed four-value set at memory-request-context.js:24-25."
}
```

### `EngineContractChatKindData`

```json
{
  "title": "EngineContractChatKindData",
  "type": "string",
  "enum": [
    "direct",
    "dm",
    "group",
    "channel"
  ],
  "description": "Chat Kind in the engine contract."
}
```

### `EngineContractAgentContextData`

```json
{
  "title": "EngineContractAgentContextData",
  "type": "object",
  "properties": {
    "origin": {
      "$ref": "#/$defs/EngineContractTurnOriginData"
    },
    "background": {
      "type": "boolean",
      "description": "Fail-closed: unknown means true."
    },
    "jobId": {
      "type": "string"
    },
    "parentRunId": {
      "type": "string"
    }
  },
  "required": [
    "origin",
    "background"
  ],
  "additionalProperties": false,
  "description": "Agent Context in the engine contract."
}
```

### `EngineContractTurnOriginData`

```json
{
  "title": "EngineContractTurnOriginData",
  "type": "string",
  "enum": [
    "user",
    "cron",
    "subagent",
    "heartbeat",
    "system"
  ],
  "description": "Turn Origin in the engine contract."
}
```

### `EngineContractRecallOptionsData`

```json
{
  "title": "EngineContractRecallOptionsData",
  "type": "object",
  "properties": {
    "reranker": {
      "type": "string",
      "enum": [
        "on",
        "off"
      ],
      "description": "\"on\" uses the configured provider; if absent, recall continues with a diagnostic."
    }
  },
  "additionalProperties": false,
  "description": "Call-local overrides. Omitted settings use the configured engine behavior."
}
```

### `EngineContractRecallResultData`

```json
{
  "title": "EngineContractRecallResultData",
  "type": "object",
  "properties": {
    "diagnostics": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractPerCallDiagnosticData"
      }
    },
    "blocks": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractContextBlockData"
      }
    },
    "capChars": {
      "type": [
        "number",
        "null"
      ],
      "description": "Character cap, or null for the JSON representation of an uncapped non-finite limit (Infinity in Node)."
    },
    "degraded": {
      "anyOf": [
        {
          "$ref": "#/$defs/EngineContractDegradedData"
        },
        {
          "type": "null"
        }
      ],
      "description": "null means not degraded. Structured, never a bare boolean (B8)."
    },
    "trace": {
      "$ref": "#/$defs/EngineContractDecisionTraceData"
    },
    "timing": {
      "$ref": "#/$defs/EngineContractRecallTimingData"
    },
    "deferrals": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractDeferralData"
      }
    }
  },
  "required": [
    "blocks",
    "capChars",
    "degraded",
    "timing",
    "deferrals"
  ],
  "additionalProperties": false,
  "description": "Recall Result in the engine contract."
}
```

### `EngineContractPerCallDiagnosticData`

```json
{
  "title": "EngineContractPerCallDiagnosticData",
  "anyOf": [
    {
      "type": "object",
      "properties": {
        "feature": {
          "type": "string",
          "enum": [
            "reranker"
          ]
        },
        "reason": {
          "type": "string",
          "enum": [
            "reranker-not-configured"
          ]
        },
        "fallback": {
          "type": "string",
          "enum": [
            "unreranked"
          ]
        }
      },
      "required": [
        "feature",
        "reason",
        "fallback"
      ],
      "additionalProperties": false
    },
    {
      "type": "object",
      "properties": {
        "feature": {
          "type": "string",
          "enum": [
            "postTurnLlm"
          ]
        },
        "reason": {
          "type": "string",
          "enum": [
            "post-turn-refine-unscheduled"
          ]
        },
        "fallback": {
          "type": "string",
          "enum": [
            "inline"
          ]
        }
      },
      "required": [
        "feature",
        "reason",
        "fallback"
      ],
      "additionalProperties": false
    }
  ],
  "description": "Non-fatal, closed-code explanation of an unavailable requested option."
}
```

### `EngineContractContextBlockData`

```json
{
  "title": "EngineContractContextBlockData",
  "type": "object",
  "properties": {
    "name": {
      "$ref": "#/$defs/EngineContractContextBlockNameData"
    },
    "text": {
      "type": "string"
    },
    "droppable": {
      "type": "boolean"
    },
    "chars": {
      "type": "number",
      "description": "`text.length`."
    },
    "tokensEstimate": {
      "type": "number"
    }
  },
  "required": [
    "name",
    "text",
    "droppable",
    "chars"
  ],
  "additionalProperties": false,
  "description": "Context Block in the engine contract."
}
```

### `EngineContractContextBlockNameData`

```json
{
  "title": "EngineContractContextBlockNameData",
  "type": "string",
  "description": "Context Block Name in the engine contract."
}
```

### `EngineContractDecisionTraceData`

```json
{
  "title": "EngineContractDecisionTraceData",
  "type": "object",
  "properties": {},
  "additionalProperties": {},
  "description": "Decision Trace in the engine contract."
}
```

### `EngineContractRecallTimingData`

```json
{
  "title": "EngineContractRecallTimingData",
  "type": "object",
  "properties": {
    "phases": {
      "anyOf": [
        {
          "type": "object",
          "additionalProperties": {}
        },
        {
          "type": "null"
        }
      ]
    },
    "totalMs": {
      "type": "number"
    },
    "namespacePhases": {
      "type": "array",
      "items": {
        "type": "object",
        "properties": {
          "namespace": {
            "type": [
              "string",
              "null"
            ],
            "description": "Namespace identifier, or null for the default namespace. The pinned runtime returns null; see DRIFT.json."
          },
          "phase": {
            "type": "string"
          },
          "ms": {
            "type": "number"
          }
        },
        "required": [
          "namespace",
          "phase",
          "ms"
        ],
        "additionalProperties": false
      }
    }
  },
  "required": [
    "phases",
    "totalMs"
  ],
  "additionalProperties": false,
  "description": "1.9.0: `totalMs` runs from `Engine.recall` entry (for the plugin host hook path: assembler entry); `phases.completed` begins with `entry` (Engine.recall only), `queue` and `prelude`."
}
```

### `EngineContractDeferralData`

```json
{
  "title": "EngineContractDeferralData",
  "type": "object",
  "properties": {
    "block": {
      "$ref": "#/$defs/EngineContractContextBlockNameData"
    },
    "kind": {
      "type": "string",
      "enum": [
        "clipped",
        "dropped"
      ]
    },
    "from": {
      "type": "number"
    },
    "to": {
      "type": "number"
    },
    "reason": {
      "type": "string",
      "enum": [
        "global-cap",
        "memories-cap"
      ]
    }
  },
  "required": [
    "block",
    "kind",
    "from",
    "to",
    "reason"
  ],
  "additionalProperties": false,
  "description": "A block the host's joiner clipped or dropped to fit `capChars`."
}
```

### `EngineContractTurnRecordData`

```json
{
  "title": "EngineContractTurnRecordData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "principal": {
      "$ref": "#/$defs/EngineContractPrincipalData"
    },
    "agent": {
      "$ref": "#/$defs/EngineContractAgentContextData"
    },
    "messages": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractMessageData"
      }
    },
    "runId": {
      "type": "string"
    },
    "sessionKey": {
      "type": "string"
    },
    "incognito": {
      "type": "boolean",
      "description": "Classified by the host, fail-closed."
    }
  },
  "required": [
    "agentId",
    "principal",
    "agent",
    "messages",
    "incognito"
  ],
  "additionalProperties": false,
  "description": "Turn Record in the engine contract."
}
```

### `EngineContractMessageData`

```json
{
  "title": "EngineContractMessageData",
  "type": "object",
  "properties": {
    "role": {
      "type": "string",
      "enum": [
        "system",
        "user",
        "assistant",
        "tool"
      ]
    },
    "content": {
      "type": "string"
    }
  },
  "required": [
    "role",
    "content"
  ],
  "additionalProperties": false,
  "description": "Message in the engine contract."
}
```

### `EngineContractCaptureOptionsData`

```json
{
  "title": "EngineContractCaptureOptionsData",
  "type": "object",
  "properties": {
    "deferPostTurnLlm": {
      "type": "boolean"
    }
  },
  "additionalProperties": false,
  "description": "Call-local refinement scheduling; true requires postTurnRefineScheduled, otherwise inline + diagnostic."
}
```

### `EngineContractCaptureHandleData`

```json
{
  "title": "EngineContractCaptureHandleData",
  "type": "object",
  "properties": {
    "id": {
      "type": "string"
    },
    "acceptedAt": {
      "type": "number"
    }
  },
  "required": [
    "id",
    "acceptedAt"
  ],
  "additionalProperties": false,
  "description": "Non-blocking by contract (B8, ADR-002 \"capture returns in < 5 ms\"): the caller gets the handle immediately and may await `done` or abandon it."
}
```

### `EngineContractCaptureResultData`

```json
{
  "title": "EngineContractCaptureResultData",
  "type": "object",
  "properties": {
    "diagnostics": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractPerCallDiagnosticData"
      }
    },
    "stored": {
      "type": "number"
    },
    "skipped": {
      "type": "number"
    },
    "reason": {
      "type": "string",
      "description": "\"duplicate-turn\": the same turn was already captured (Q3, E4)."
    }
  },
  "required": [
    "stored",
    "skipped"
  ],
  "additionalProperties": false,
  "description": "Capture Result in the engine contract."
}
```

### `EngineContractCheckpointReasonData`

```json
{
  "title": "EngineContractCheckpointReasonData",
  "type": "string",
  "enum": [
    "compaction",
    "session-end",
    "shutdown",
    "manual"
  ],
  "description": "Checkpoint Reason in the engine contract."
}
```

### `EngineContractCheckpointResultData`

```json
{
  "title": "EngineContractCheckpointResultData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "reason": {
      "$ref": "#/$defs/EngineContractCheckpointReasonData"
    },
    "digest": {
      "type": "string",
      "description": "Idempotency key over the transcript digest."
    },
    "written": {
      "type": "boolean"
    }
  },
  "required": [
    "agentId",
    "reason",
    "digest",
    "written"
  ],
  "additionalProperties": false,
  "description": "Checkpoint Result in the engine contract."
}
```

### `EngineContractJobSpecData`

```json
{
  "title": "EngineContractJobSpecData",
  "type": "object",
  "properties": {
    "name": {
      "$ref": "#/$defs/EngineContractJobNameData"
    },
    "needsLlm": {
      "type": "boolean"
    },
    "singleton": {
      "type": "boolean"
    },
    "defaultSchedule": {
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "enum": [
            "cron",
            "every"
          ]
        },
        "expr": {
          "type": "string"
        },
        "timezone": {
          "type": "string"
        }
      },
      "required": [
        "kind",
        "expr"
      ],
      "additionalProperties": false
    },
    "phase": {
      "type": "string",
      "enum": [
        "light",
        "rem",
        "deep"
      ]
    }
  },
  "required": [
    "name",
    "needsLlm",
    "singleton"
  ],
  "additionalProperties": false,
  "description": "Job Spec in the engine contract."
}
```

### `EngineContractJobRunData`

```json
{
  "title": "EngineContractJobRunData",
  "type": "object",
  "properties": {
    "runId": {
      "type": "string"
    },
    "job": {
      "$ref": "#/$defs/EngineContractJobNameData"
    },
    "phase": {
      "anyOf": [
        {
          "type": "string",
          "enum": [
            "light"
          ]
        },
        {
          "type": "string",
          "enum": [
            "rem"
          ]
        },
        {
          "type": "string",
          "enum": [
            "deep"
          ]
        },
        {
          "type": "null"
        }
      ]
    },
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "trigger": {
      "$ref": "#/$defs/EngineContractJobTriggerData"
    },
    "startedAt": {
      "type": "number"
    },
    "finishedAt": {
      "type": "number"
    },
    "durationMs": {
      "type": "number"
    },
    "outcome": {
      "$ref": "#/$defs/EngineContractJobOutcomeData"
    },
    "reason": {
      "type": "string"
    },
    "attempt": {
      "type": "number"
    },
    "cost": {
      "$ref": "#/$defs/EngineContractJobCostData"
    },
    "counts": {
      "type": "object",
      "additionalProperties": {
        "type": "number"
      }
    },
    "idempotencyKey": {
      "type": "string"
    },
    "keys": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "pendingKeys": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "diary": {
      "type": "object",
      "properties": {
        "written": {
          "type": "boolean"
        },
        "reason": {
          "type": "string"
        }
      },
      "required": [
        "written"
      ],
      "additionalProperties": false
    },
    "migrated": {
      "type": "boolean"
    }
  },
  "required": [
    "runId",
    "job",
    "phase",
    "agentId",
    "trigger",
    "startedAt",
    "finishedAt",
    "durationMs",
    "outcome",
    "attempt",
    "cost",
    "counts"
  ],
  "additionalProperties": false,
  "description": "Job Run in the engine contract."
}
```

### `EngineContractJobCostData`

```json
{
  "title": "EngineContractJobCostData",
  "type": "object",
  "properties": {
    "ms": {
      "type": "number"
    },
    "provider": {
      "type": "string"
    },
    "model": {
      "type": "string"
    },
    "inputTokens": {
      "type": "number"
    },
    "outputTokens": {
      "type": "number"
    }
  },
  "required": [
    "ms"
  ],
  "additionalProperties": false,
  "description": "Job Cost in the engine contract."
}
```

### `EngineContractRerankHitData`

```json
{
  "title": "EngineContractRerankHitData",
  "type": "object",
  "properties": {
    "index": {
      "type": "number"
    },
    "score": {
      "type": "number"
    }
  },
  "required": [
    "index",
    "score"
  ],
  "additionalProperties": false,
  "description": "Rerank Hit in the engine contract."
}
```

### `EngineContractEmbeddingProbeResultData`

```json
{
  "title": "EngineContractEmbeddingProbeResultData",
  "type": "object",
  "properties": {
    "ok": {
      "type": "boolean",
      "description": "The provider returned a finite vector of `identity.dimensions`: the model is loaded and ready."
    },
    "error": {
      "$ref": "#/$defs/EngineContractEmbeddingProbeErrorData"
    },
    "cached": {
      "type": "boolean",
      "description": "true: the memoized result of an earlier successful probe of this engine; no provider call was made."
    },
    "identity": {
      "$ref": "#/$defs/EngineContractEmbeddingIdentityData"
    },
    "durationMs": {
      "type": "number",
      "description": "Provider call time of the probe that produced this result."
    },
    "checkedAt": {
      "type": "number",
      "description": "Clock time (host.clock) when that probe finished."
    }
  },
  "required": [
    "ok",
    "cached",
    "identity",
    "durationMs",
    "checkedAt"
  ],
  "additionalProperties": false,
  "description": "Embedding Probe Result in the engine contract."
}
```

### `EngineContractIpcAddressData`

```json
{
  "title": "EngineContractIpcAddressData",
  "type": "object",
  "properties": {
    "kind": {
      "type": "string",
      "enum": [
        "abstract-socket",
        "unix-socket",
        "named-pipe"
      ]
    },
    "address": {
      "type": "string"
    }
  },
  "required": [
    "kind",
    "address"
  ],
  "additionalProperties": false,
  "description": "Ipc Address in the engine contract."
}
```

### `EngineContractEmbeddingServeResultData`

```json
{
  "title": "EngineContractEmbeddingServeResultData",
  "type": "object",
  "properties": {
    "identity": {
      "anyOf": [
        {
          "$ref": "#/$defs/EngineContractEmbeddingEnvelopeIdentityData"
        },
        {
          "type": "null"
        }
      ]
    }
  },
  "required": [
    "identity"
  ],
  "additionalProperties": false,
  "description": "Embedding Serve Result in the engine contract."
}
```

### `EngineContractEmbeddingEnvelopeIdentityData`

```json
{
  "title": "EngineContractEmbeddingEnvelopeIdentityData",
  "type": "object",
  "properties": {
    "model": {
      "type": "string"
    },
    "dimensions": {
      "type": "number"
    },
    "fingerprintId": {
      "type": "string"
    }
  },
  "required": [
    "model",
    "dimensions",
    "fingerprintId"
  ],
  "additionalProperties": false,
  "description": "The values a client must put into the IPC envelope next to the token."
}
```

### `EngineContractMemoryStatsResultData`

```json
{
  "title": "EngineContractMemoryStatsResultData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "items": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractMemoryRecallStatData"
      }
    }
  },
  "required": [
    "agentId",
    "items"
  ],
  "additionalProperties": false,
  "description": "Memory Stats Result in the engine contract."
}
```

### `EngineContractMemoryRecallStatData`

```json
{
  "title": "EngineContractMemoryRecallStatData",
  "type": "object",
  "properties": {
    "id": {
      "type": "string"
    },
    "recalls": {
      "type": "number"
    },
    "distinctQueries": {
      "type": "number"
    },
    "lastRecalledAt": {
      "anyOf": [
        {
          "type": "number"
        },
        {
          "type": "null"
        }
      ],
      "description": "Epoch milliseconds, null when this card has not been recalled."
    }
  },
  "required": [
    "id",
    "recalls",
    "distinctQueries",
    "lastRecalledAt"
  ],
  "additionalProperties": false,
  "description": "Every member rejects with MemoryOpError `storage` (\"engine is closed\") after `Engine.close()`. `list` and `show` read the agent-private pool plus the workspace and user pools the principal can reach. `forget`, `correct` and `share` act on the caller's own agent-private cards. On a shared (workspace/user) copy (D31): `forget` by the sharing agent retracts the copy (archive-first, soft delete; `tombstoneId` is null because the original stays live); `correct` by the sharing agent refreshes it (corrects the original, shares the new version, then retracts the old copy; the result id is the new copy); any other agent answers `denied` and files `propose` instead; `share` of a copy is always `denied`. Proposals never change a memory until the sharer calls `proposals.accept`. A proposal belongs to the shared pool of its copy: `proposals.*` reach it only through a principal that can reach that pool (otherwise `list` omits it and `accept`/`reject` answer `not-found`)."
}
```

### `EngineContractMemoryPromotionResultData`

```json
{
  "title": "EngineContractMemoryPromotionResultData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "items": {
      "type": "array",
      "items": {
        "type": "object",
        "properties": {
          "id": {
            "type": "string"
          },
          "outcome": {
            "type": "string",
            "enum": [
              "promoted",
              "skipped"
            ]
          },
          "reason": {
            "$ref": "#/$defs/EngineContractMemoryPromotionReasonData"
          }
        },
        "required": [
          "id",
          "outcome",
          "reason"
        ],
        "additionalProperties": false
      }
    }
  },
  "required": [
    "agentId",
    "items"
  ],
  "additionalProperties": false,
  "description": "Memory Promotion Result in the engine contract."
}
```

### `EngineContractMemoryPromotionReasonData`

```json
{
  "title": "EngineContractMemoryPromotionReasonData",
  "type": "string",
  "enum": [
    "integrated",
    "disabled",
    "lock-busy",
    "not-found",
    "not-live",
    "scope-not-publishable",
    "importance-pending",
    "importance-below-threshold",
    "already-promoted",
    "cap-reached"
  ],
  "description": "Memory Promotion Reason in the engine contract."
}
```

### `EngineContractMemoryCurationListResultData`

```json
{
  "title": "EngineContractMemoryCurationListResultData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "items": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractMemoryCurationRecordData"
      }
    },
    "truncated": {
      "type": "boolean"
    }
  },
  "required": [
    "agentId",
    "items",
    "truncated"
  ],
  "additionalProperties": false,
  "description": "Memory Curation List Result in the engine contract."
}
```

### `EngineContractMemoryCurationRecordData`

```json
{
  "title": "EngineContractMemoryCurationRecordData",
  "type": "object",
  "properties": {
    "id": {
      "type": "string"
    },
    "status": {
      "type": "string"
    },
    "text": {
      "type": "string"
    },
    "category": {
      "anyOf": [
        {
          "type": "string"
        },
        {
          "type": "null"
        }
      ]
    }
  },
  "required": [
    "id",
    "status",
    "text",
    "category"
  ],
  "additionalProperties": false,
  "description": "Memory Curation Record in the engine contract."
}
```

### `EngineContractMemoryListQueryData`

```json
{
  "title": "EngineContractMemoryListQueryData",
  "type": "object",
  "properties": {
    "topic": {
      "type": "string",
      "description": "Topic query (vector search, best first). Exactly one of `topic` and `since` is required."
    },
    "since": {
      "type": "number",
      "description": "Epoch ms lower bound for a time listing (newest first)."
    },
    "until": {
      "type": "number",
      "description": "Epoch ms upper bound; only with `since`, and not before it. Default: now."
    },
    "limit": {
      "type": "number",
      "description": "Default 20, maximum 100."
    }
  },
  "additionalProperties": false,
  "description": "Memory List Query in the engine contract."
}
```

### `EngineContractMemoryListResultData`

```json
{
  "title": "EngineContractMemoryListResultData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "items": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractMemoryCardData"
      }
    },
    "truncated": {
      "type": "boolean"
    }
  },
  "required": [
    "agentId",
    "items",
    "truncated"
  ],
  "additionalProperties": false,
  "description": "Memory List Result in the engine contract."
}
```

### `EngineContractMemoryCardData`

```json
{
  "title": "EngineContractMemoryCardData",
  "type": "object",
  "properties": {
    "id": {
      "type": "string"
    },
    "scope": {
      "$ref": "#/$defs/EngineContractMemoryScopeData"
    },
    "text": {
      "type": "string"
    },
    "summary": {
      "type": "string"
    },
    "createdAt": {
      "anyOf": [
        {
          "type": "number"
        },
        {
          "type": "null"
        }
      ]
    },
    "origin": {
      "anyOf": [
        {
          "type": "string"
        },
        {
          "type": "null"
        }
      ]
    },
    "epistemicStatus": {
      "anyOf": [
        {
          "type": "string"
        },
        {
          "type": "null"
        }
      ]
    },
    "score": {
      "type": "number",
      "description": "Present on list results from a topic query; absent on show."
    },
    "sharedBy": {
      "$ref": "#/$defs/EngineContractAgentIdData",
      "description": "1.6.0, only on workspace/user copies: the sharing agent and its original card."
    },
    "sourceId": {
      "type": "string"
    },
    "provenance": {
      "type": "string",
      "enum": [
        "imported"
      ],
      "description": "1.11.0: set when the card was written by `memory.import`."
    },
    "sourceRef": {
      "type": "string",
      "description": "1.11.0: import source reference, truncated to ≤ 500 characters before store."
    },
    "links": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractMemoryLinkData"
      },
      "description": "1.16.0: additional sources attached by `memory.link` (oldest first); absent when there are none. Recorded per agent: only the linking agent's show/list report them."
    }
  },
  "required": [
    "id",
    "scope",
    "text",
    "summary",
    "createdAt",
    "origin",
    "epistemicStatus"
  ],
  "additionalProperties": false,
  "description": "Memory Card in the engine contract."
}
```

### `EngineContractMemoryScopeData`

```json
{
  "title": "EngineContractMemoryScopeData",
  "type": "string",
  "enum": [
    "agent-private",
    "workspace",
    "user"
  ],
  "description": "Memory Scope in the engine contract."
}
```

### `EngineContractMemoryLinkData`

```json
{
  "title": "EngineContractMemoryLinkData",
  "type": "object",
  "properties": {
    "linkId": {
      "type": "string",
      "description": "Deterministic over (agentId, card id, sourceRef); 32 hex characters."
    },
    "sourceRef": {
      "type": "string"
    },
    "provenance": {
      "$ref": "#/$defs/EngineContractMemoryImportProvenanceData"
    },
    "importRunId": {
      "anyOf": [
        {
          "type": "string"
        },
        {
          "type": "null"
        }
      ],
      "description": "The import run the link belongs to (explicit, or named in the sourceRef as `;run=<id>`); null when none."
    },
    "linkedAt": {
      "type": "number",
      "description": "Epoch ms."
    }
  },
  "required": [
    "linkId",
    "sourceRef",
    "provenance",
    "importRunId",
    "linkedAt"
  ],
  "additionalProperties": false,
  "description": "1.16.0: one additional source of a card, attached by `memory.link`."
}
```

### `EngineContractMemoryImportProvenanceData`

```json
{
  "title": "EngineContractMemoryImportProvenanceData",
  "type": "string",
  "enum": [
    "imported"
  ],
  "description": "Memory Import Provenance in the engine contract."
}
```

### `EngineContractMemoryForgetResultData`

```json
{
  "title": "EngineContractMemoryForgetResultData",
  "type": "object",
  "properties": {
    "id": {
      "type": "string"
    },
    "archived": {
      "type": "boolean"
    },
    "tombstoneId": {
      "anyOf": [
        {
          "type": "string"
        },
        {
          "type": "null"
        }
      ]
    },
    "alreadyForgotten": {
      "type": "boolean"
    }
  },
  "required": [
    "id",
    "archived",
    "tombstoneId",
    "alreadyForgotten"
  ],
  "additionalProperties": false,
  "description": "Memory Forget Result in the engine contract."
}
```

### `EngineContractMemoryCorrectResultData`

```json
{
  "title": "EngineContractMemoryCorrectResultData",
  "type": "object",
  "properties": {
    "id": {
      "type": "string"
    },
    "archived": {
      "type": "boolean",
      "enum": [
        true
      ]
    }
  },
  "required": [
    "id",
    "archived"
  ],
  "additionalProperties": false,
  "description": "`id` is the id of the corrected (new, live) version — `correct` supersedes the old row, and the caller's old id is no longer live (fix round 1, E1-R8)."
}
```

### `EngineContractMemoryShareResultData`

```json
{
  "title": "EngineContractMemoryShareResultData",
  "type": "object",
  "properties": {
    "sourceId": {
      "type": "string"
    },
    "sharedId": {
      "type": "string"
    },
    "target": {
      "type": "string",
      "enum": [
        "workspace",
        "user"
      ]
    }
  },
  "required": [
    "sourceId",
    "sharedId",
    "target"
  ],
  "additionalProperties": false,
  "description": "Memory Share Result in the engine contract."
}
```

### `EngineContractMemoryStateData`

```json
{
  "title": "EngineContractMemoryStateData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "cards": {
      "type": "object",
      "properties": {
        "agentPrivate": {
          "anyOf": [
            {
              "type": "number"
            },
            {
              "type": "null"
            }
          ]
        },
        "workspace": {
          "anyOf": [
            {
              "type": "number"
            },
            {
              "type": "null"
            }
          ]
        },
        "user": {
          "anyOf": [
            {
              "type": "number"
            },
            {
              "type": "null"
            }
          ]
        }
      },
      "required": [
        "agentPrivate",
        "workspace",
        "user"
      ],
      "additionalProperties": false
    },
    "tombstones": {
      "anyOf": [
        {
          "type": "number"
        },
        {
          "type": "null"
        }
      ],
      "description": "`null` means the tombstone registry was unreadable, never \"zero tombstones\"."
    },
    "archiveDir": {
      "type": "string",
      "description": "The archive root (e.g. `<stateDir>/memory/_archive`); per-agent archives land in `<archiveDir>/<agentId>/`."
    }
  },
  "required": [
    "agentId",
    "cards",
    "tombstones",
    "archiveDir"
  ],
  "additionalProperties": false,
  "description": "Memory State in the engine contract."
}
```

### `EngineContractMemoryProposeResultData`

```json
{
  "title": "EngineContractMemoryProposeResultData",
  "type": "object",
  "properties": {
    "proposalId": {
      "type": "string"
    },
    "sharedId": {
      "type": "string"
    },
    "sharerAgentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    }
  },
  "required": [
    "proposalId",
    "sharedId",
    "sharerAgentId"
  ],
  "additionalProperties": false,
  "description": "Memory Propose Result in the engine contract."
}
```

### `EngineContractMemoryProposalListQueryData`

```json
{
  "title": "EngineContractMemoryProposalListQueryData",
  "type": "object",
  "properties": {
    "status": {
      "$ref": "#/$defs/EngineContractMemoryProposalStatusData"
    },
    "limit": {
      "type": "number"
    }
  },
  "additionalProperties": false,
  "description": "Memory Proposal List Query in the engine contract."
}
```

### `EngineContractMemoryProposalStatusData`

```json
{
  "title": "EngineContractMemoryProposalStatusData",
  "type": "string",
  "enum": [
    "pending",
    "accepted",
    "rejected",
    "stale"
  ],
  "description": "Memory Proposal Status in the engine contract."
}
```

### `EngineContractMemoryProposalListResultData`

```json
{
  "title": "EngineContractMemoryProposalListResultData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "items": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractMemoryProposalData"
      },
      "description": "Proposals the agent filed or received, newest first."
    },
    "truncated": {
      "type": "boolean"
    },
    "unreadable": {
      "type": "number",
      "description": "Proposal files that could not be parsed; never silently dropped."
    }
  },
  "required": [
    "agentId",
    "items",
    "truncated",
    "unreadable"
  ],
  "additionalProperties": false,
  "description": "Memory Proposal List Result in the engine contract."
}
```

### `EngineContractMemoryProposalData`

```json
{
  "title": "EngineContractMemoryProposalData",
  "type": "object",
  "properties": {
    "id": {
      "type": "string"
    },
    "sharedId": {
      "type": "string",
      "description": "The shared copy the proposal was filed against and the sharer's original behind it."
    },
    "sourceId": {
      "type": "string"
    },
    "target": {
      "type": "string",
      "enum": [
        "workspace",
        "user"
      ]
    },
    "sharerAgentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "proposerAgentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "oldText": {
      "type": "string"
    },
    "newText": {
      "type": "string"
    },
    "note": {
      "anyOf": [
        {
          "type": "string"
        },
        {
          "type": "null"
        }
      ]
    },
    "createdAt": {
      "type": "number"
    },
    "status": {
      "$ref": "#/$defs/EngineContractMemoryProposalStatusData"
    },
    "resolvedAt": {
      "anyOf": [
        {
          "type": "number"
        },
        {
          "type": "null"
        }
      ]
    },
    "resultId": {
      "anyOf": [
        {
          "type": "string"
        },
        {
          "type": "null"
        }
      ],
      "description": "accepted: the id of the refreshed shared copy."
    },
    "resolutionNote": {
      "anyOf": [
        {
          "type": "string"
        },
        {
          "type": "null"
        }
      ]
    }
  },
  "required": [
    "id",
    "sharedId",
    "sourceId",
    "target",
    "sharerAgentId",
    "proposerAgentId",
    "oldText",
    "newText",
    "note",
    "createdAt",
    "status",
    "resolvedAt",
    "resultId",
    "resolutionNote"
  ],
  "additionalProperties": false,
  "description": "Memory Proposal in the engine contract."
}
```

### `EngineContractMemoryProposalAcceptResultData`

```json
{
  "title": "EngineContractMemoryProposalAcceptResultData",
  "type": "object",
  "properties": {
    "proposalId": {
      "type": "string"
    },
    "id": {
      "type": "string"
    },
    "sourceId": {
      "type": "string"
    }
  },
  "required": [
    "proposalId",
    "id",
    "sourceId"
  ],
  "additionalProperties": false,
  "description": "`id` is the refreshed shared copy, `sourceId` the corrected original (both new ids)."
}
```

### `EngineContractMemoryProposalRejectResultData`

```json
{
  "title": "EngineContractMemoryProposalRejectResultData",
  "type": "object",
  "properties": {
    "proposalId": {
      "type": "string"
    },
    "status": {
      "type": "string",
      "enum": [
        "rejected"
      ]
    }
  },
  "required": [
    "proposalId",
    "status"
  ],
  "additionalProperties": false,
  "description": "Memory Proposal Reject Result in the engine contract."
}
```

### `EngineContractMemoryImportRequestData`

```json
{
  "title": "EngineContractMemoryImportRequestData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "principal": {
      "$ref": "#/$defs/EngineContractPrincipalData",
      "description": "Card ACL binding (A1). Must share `agentId` with `p` and `req.agentId`."
    },
    "cards": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractMemoryImportCardInputData"
      }
    },
    "dryRun": {
      "type": "boolean"
    },
    "importRunId": {
      "type": "string",
      "description": "1.13.0: `/^[A-Za-z0-9_-]{1,64}$/`. Recorded on every ledger line this call writes; `unimport` selects by it. 1.15.0: when absent, a card whose `sourceRef` carries exactly one segment `;run=<id>` (same pattern, sourceRef shorter than the 500-char cap) is recorded under that run, with its digest."
    }
  },
  "required": [
    "agentId",
    "principal",
    "cards"
  ],
  "additionalProperties": false,
  "description": "Memory Import Request in the engine contract."
}
```

### `EngineContractMemoryImportCardInputData`

```json
{
  "title": "EngineContractMemoryImportCardInputData",
  "type": "object",
  "properties": {
    "idempotencyKey": {
      "type": "string",
      "description": "Stable caller key; a second call with the same key and agent is a resume."
    },
    "text": {
      "type": "string"
    },
    "kind": {
      "type": "string",
      "description": "Mapped onto `MemoryCard` category; omitted → auto-categorise."
    },
    "createdAt": {
      "type": "number"
    },
    "provenance": {
      "$ref": "#/$defs/EngineContractMemoryImportProvenanceData"
    },
    "sourceRef": {
      "type": "string",
      "description": "Truncated to ≤ 500 characters before store."
    },
    "scope": {
      "$ref": "#/$defs/EngineContractMemoryScopeData"
    }
  },
  "required": [
    "idempotencyKey",
    "text",
    "provenance"
  ],
  "additionalProperties": false,
  "description": "Memory Import Card Input in the engine contract."
}
```

### `EngineContractMemoryImportResultData`

```json
{
  "title": "EngineContractMemoryImportResultData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "dryRun": {
      "type": "boolean"
    },
    "created": {
      "type": "number"
    },
    "matchedExisting": {
      "type": "number"
    },
    "rejected": {
      "type": "number"
    },
    "cards": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractMemoryImportCardResultData"
      }
    }
  },
  "required": [
    "agentId",
    "dryRun",
    "created",
    "matchedExisting",
    "rejected",
    "cards"
  ],
  "additionalProperties": false,
  "description": "Memory Import Result in the engine contract."
}
```

### `EngineContractMemoryImportCardResultData`

```json
{
  "title": "EngineContractMemoryImportCardResultData",
  "type": "object",
  "properties": {
    "idempotencyKey": {
      "type": "string"
    },
    "outcome": {
      "$ref": "#/$defs/EngineContractMemoryImportOutcomeData"
    },
    "id": {
      "type": "string",
      "description": "Set on created and matched-existing. Omitted on dry-run created."
    },
    "reason": {
      "anyOf": [
        {
          "$ref": "#/$defs/EngineContractMemoryImportRejectReasonData"
        },
        {
          "type": "string",
          "enum": [
            "already-imported"
          ]
        },
        {
          "type": "string",
          "enum": [
            "duplicate-in-batch"
          ]
        }
      ],
      "description": "Machine-stable; never card text. `already-imported` / `duplicate-in-batch` only with matched-existing."
    }
  },
  "required": [
    "idempotencyKey",
    "outcome"
  ],
  "additionalProperties": false,
  "description": "Memory Import Card Result in the engine contract."
}
```

### `EngineContractMemoryImportOutcomeData`

```json
{
  "title": "EngineContractMemoryImportOutcomeData",
  "type": "string",
  "enum": [
    "created",
    "matched-existing",
    "rejected"
  ],
  "description": "Memory Import Outcome in the engine contract."
}
```

### `EngineContractMemoryImportRejectReasonData`

```json
{
  "title": "EngineContractMemoryImportRejectReasonData",
  "type": "string",
  "enum": [
    "invalid-input",
    "tombstone-blocked",
    "principal-unresolved",
    "empty-text",
    "provenance-not-imported",
    "previously-imported-deleted",
    "aborted",
    "storage"
  ],
  "description": "Memory Import Reject Reason in the engine contract."
}
```

### `EngineContractMemoryRebindRequestData`

```json
{
  "title": "EngineContractMemoryRebindRequestData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "fromIdentity": {
      "$ref": "#/$defs/EngineContractMemoryRebindFromIdentityData"
    },
    "toUser": {
      "type": "string",
      "description": "Harness user id; hashed to `user:v2:` by the engine."
    },
    "dryRun": {
      "type": "boolean",
      "description": "Defaults to true. Writes only when explicitly `false`."
    }
  },
  "required": [
    "agentId",
    "fromIdentity",
    "toUser"
  ],
  "additionalProperties": false,
  "description": "Memory Rebind Request in the engine contract."
}
```

### `EngineContractMemoryRebindFromIdentityData`

```json
{
  "title": "EngineContractMemoryRebindFromIdentityData",
  "type": "object",
  "properties": {
    "channel": {
      "$ref": "#/$defs/EngineContractChannelRefData",
      "description": "Channel name, e.g. \"telegram\"."
    },
    "identityKey": {
      "type": "string",
      "description": "Opaque channel user id (the third v1-hash tuple member)."
    },
    "accountId": {
      "type": "string",
      "description": "Bot account id; omitted → `\"default\"`, matching live capture."
    }
  },
  "required": [
    "channel",
    "identityKey"
  ],
  "additionalProperties": false,
  "description": "Memory Rebind From Identity in the engine contract."
}
```

### `EngineContractMemoryRebindResultData`

```json
{
  "title": "EngineContractMemoryRebindResultData",
  "type": "object",
  "properties": {
    "rebindId": {
      "type": "string"
    },
    "matched": {
      "type": "number"
    },
    "rebound": {
      "type": "number"
    },
    "skipped": {
      "type": "number"
    },
    "dryRun": {
      "type": "boolean"
    }
  },
  "required": [
    "rebindId",
    "matched",
    "rebound",
    "skipped",
    "dryRun"
  ],
  "additionalProperties": false,
  "description": "Memory Rebind Result in the engine contract."
}
```

### `EngineContractMemoryUnbindRequestData`

```json
{
  "title": "EngineContractMemoryUnbindRequestData",
  "type": "object",
  "properties": {
    "rebindId": {
      "type": "string"
    },
    "dryRun": {
      "type": "boolean"
    }
  },
  "required": [
    "rebindId"
  ],
  "additionalProperties": false,
  "description": "Memory Unbind Request in the engine contract."
}
```

### `EngineContractMemoryUnbindResultData`

```json
{
  "title": "EngineContractMemoryUnbindResultData",
  "type": "object",
  "properties": {
    "rebindId": {
      "type": "string"
    },
    "matched": {
      "type": "number"
    },
    "unbound": {
      "type": "number"
    },
    "skipped": {
      "type": "number"
    },
    "skippedModified": {
      "type": "number"
    },
    "dryRun": {
      "type": "boolean"
    }
  },
  "required": [
    "rebindId",
    "matched",
    "unbound",
    "skipped",
    "skippedModified",
    "dryRun"
  ],
  "additionalProperties": false,
  "description": "Memory Unbind Result in the engine contract."
}
```

### `EngineContractMemoryUnimportRequestData`

```json
{
  "title": "EngineContractMemoryUnimportRequestData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "importRunId": {
      "type": "string",
      "description": "Required; selects the `_imports/` ledger lines of this run: written with this `importRunId`, or (1.15.0) without one but with a `sourceRef` carrying the segment `;run=<importRunId>`."
    },
    "idempotencyKeys": {
      "type": "array",
      "items": {
        "type": "string"
      },
      "description": "Optional narrowing filter (≤ 500); never widens the selection."
    },
    "dryRun": {
      "type": "boolean",
      "description": "Defaults to true. Writes only when explicitly `false`."
    },
    "force": {
      "type": "boolean",
      "description": "Also undo cards kept as `content-changed`, `metadata-changed` or `edited`. Never `superseded`, `shared`, `rebound`, `binding-changed`, `other-run`, forgotten or missing cards."
    },
    "principal": {
      "$ref": "#/$defs/EngineContractPrincipalData",
      "description": "Optional card ACL binding used at import; its workspace/user pools are searched for shared copies too. Must share `agentId`."
    }
  },
  "required": [
    "agentId",
    "importRunId"
  ],
  "additionalProperties": false,
  "description": "Memory Unimport Request in the engine contract."
}
```

### `EngineContractMemoryUnimportResultData`

```json
{
  "title": "EngineContractMemoryUnimportResultData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "importRunId": {
      "type": "string"
    },
    "dryRun": {
      "type": "boolean"
    },
    "selected": {
      "type": "number",
      "description": "Cards attributed to this run (after the key filter)."
    },
    "unimported": {
      "type": "number"
    },
    "keptModified": {
      "type": "number"
    },
    "alreadyForgotten": {
      "type": "number"
    },
    "alreadyUnimported": {
      "type": "number"
    },
    "missing": {
      "type": "number"
    },
    "failed": {
      "type": "number"
    },
    "remaining": {
      "type": "number",
      "description": "Selected cards not visited in this call (abort). A rerun visits them."
    },
    "cards": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractMemoryUnimportCardResultData"
      }
    },
    "derived": {
      "type": "object",
      "properties": {
        "jobsSinceImport": {
          "type": "array",
          "items": {
            "$ref": "#/$defs/EngineContractJobNameData"
          }
        },
        "graphEdgesRemoved": {
          "type": "number"
        },
        "mirrorsArchived": {
          "type": "number"
        },
        "cleanupErrors": {
          "type": "number"
        }
      },
      "required": [
        "jobsSinceImport"
      ],
      "additionalProperties": false,
      "description": "Derivation-capable jobs with a run that finished after the earliest selected import. 1.15.0, apply only (absent on dryRun or when nothing was undone): graph edges of the undone cards removed from the canonical neo journal, their Obsidian mirror notes moved into the archive (`{archiveDir}/obsidian-mirrors/`), and best-effort cleanup failures (logged, the cards stay undone; a rerun retries the cleanup)."
    },
    "links": {
      "$ref": "#/$defs/EngineContractMemoryUnimportLinksResultData",
      "description": "1.16.0: present when the run made links (`memory.link`). Unlinking never writes the linked card."
    }
  },
  "required": [
    "agentId",
    "importRunId",
    "dryRun",
    "selected",
    "unimported",
    "keptModified",
    "alreadyForgotten",
    "alreadyUnimported",
    "missing",
    "failed",
    "remaining",
    "cards",
    "derived"
  ],
  "additionalProperties": false,
  "description": "Memory Unimport Result in the engine contract."
}
```

### `EngineContractMemoryUnimportCardResultData`

```json
{
  "title": "EngineContractMemoryUnimportCardResultData",
  "type": "object",
  "properties": {
    "idempotencyKey": {
      "type": "string"
    },
    "id": {
      "type": "string"
    },
    "outcome": {
      "$ref": "#/$defs/EngineContractMemoryUnimportOutcomeData"
    },
    "reason": {
      "anyOf": [
        {
          "$ref": "#/$defs/EngineContractMemoryUnimportKeptReasonData"
        },
        {
          "type": "string",
          "enum": [
            "storage"
          ]
        },
        {
          "type": "string",
          "enum": [
            "aborted"
          ]
        }
      ],
      "description": "`kept-modified`: the kept reason. `failed`: \"storage\" | \"aborted\"."
    }
  },
  "required": [
    "idempotencyKey",
    "id",
    "outcome"
  ],
  "additionalProperties": false,
  "description": "Memory Unimport Card Result in the engine contract."
}
```

### `EngineContractMemoryUnimportOutcomeData`

```json
{
  "title": "EngineContractMemoryUnimportOutcomeData",
  "type": "string",
  "enum": [
    "unimported",
    "kept-modified",
    "already-forgotten",
    "already-unimported",
    "missing",
    "failed"
  ],
  "description": "Memory Unimport Outcome in the engine contract."
}
```

### `EngineContractMemoryUnimportKeptReasonData`

```json
{
  "title": "EngineContractMemoryUnimportKeptReasonData",
  "type": "string",
  "enum": [
    "superseded",
    "content-changed",
    "binding-changed",
    "metadata-changed",
    "edited",
    "shared",
    "rebound",
    "other-run"
  ],
  "description": "Memory Unimport Kept Reason in the engine contract."
}
```

### `EngineContractMemoryUnimportLinksResultData`

```json
{
  "title": "EngineContractMemoryUnimportLinksResultData",
  "type": "object",
  "properties": {
    "selected": {
      "type": "number",
      "description": "Links this run made (after the key filter; a link without a key is not selected when a filter is set)."
    },
    "unlinked": {
      "type": "number"
    },
    "alreadyUnlinked": {
      "type": "number"
    },
    "items": {
      "type": "array",
      "items": {
        "type": "object",
        "properties": {
          "linkId": {
            "type": "string"
          },
          "id": {
            "type": "string"
          },
          "outcome": {
            "$ref": "#/$defs/EngineContractMemoryUnimportLinkOutcomeData"
          }
        },
        "required": [
          "linkId",
          "id",
          "outcome"
        ],
        "additionalProperties": false
      },
      "description": "One entry per handled link; empty after an abort (a rerun handles them)."
    }
  },
  "required": [
    "selected",
    "unlinked",
    "alreadyUnlinked",
    "items"
  ],
  "additionalProperties": false,
  "description": "Memory Unimport Links Result in the engine contract."
}
```

### `EngineContractMemoryUnimportLinkOutcomeData`

```json
{
  "title": "EngineContractMemoryUnimportLinkOutcomeData",
  "type": "string",
  "enum": [
    "unlinked",
    "already-unlinked"
  ],
  "description": "Memory Unimport Link Outcome in the engine contract."
}
```

### `EngineContractMemoryLinkRequestData`

```json
{
  "title": "EngineContractMemoryLinkRequestData",
  "type": "object",
  "properties": {
    "sourceRef": {
      "type": "string",
      "description": "1–500 characters after trim (longer is `invalid-input`, never truncated: it is the idempotency key)."
    },
    "provenance": {
      "$ref": "#/$defs/EngineContractMemoryImportProvenanceData"
    },
    "importRunId": {
      "type": "string",
      "description": "`/^[A-Za-z0-9_-]{1,64}$/`. Absent: the run named in `sourceRef` (`;run=<id>`, rules as for import), else none."
    },
    "idempotencyKey": {
      "type": "string",
      "description": "The importer's key for the duplicate card (1–256); `unimport`'s `idempotencyKeys` filter matches it."
    },
    "dryRun": {
      "type": "boolean",
      "description": "Default false. True: checks and classifies, writes nothing, takes no lock."
    }
  },
  "required": [
    "sourceRef",
    "provenance"
  ],
  "additionalProperties": false,
  "description": "1.16.0: argument of `MemoryOps.link`."
}
```

### `EngineContractMemoryLinkResultData`

```json
{
  "title": "EngineContractMemoryLinkResultData",
  "type": "object",
  "properties": {
    "id": {
      "type": "string"
    },
    "linkId": {
      "type": "string"
    },
    "outcome": {
      "$ref": "#/$defs/EngineContractMemoryLinkOutcomeData"
    },
    "importRunId": {
      "anyOf": [
        {
          "type": "string"
        },
        {
          "type": "null"
        }
      ]
    },
    "dryRun": {
      "type": "boolean"
    }
  },
  "required": [
    "id",
    "linkId",
    "outcome",
    "importRunId",
    "dryRun"
  ],
  "additionalProperties": false,
  "description": "Memory Link Result in the engine contract."
}
```

### `EngineContractMemoryLinkOutcomeData`

```json
{
  "title": "EngineContractMemoryLinkOutcomeData",
  "type": "string",
  "enum": [
    "linked",
    "already-linked",
    "already-source"
  ],
  "description": "`linked`: a new link was written. `already-linked`: this sourceRef is already linked (no-op; `importRunId` is the existing link's run). `already-source`: the card was itself imported from this sourceRef (no-op, `importRunId` null)."
}
```

### `EngineContractMigrationResultData`

```json
{
  "title": "EngineContractMigrationResultData",
  "type": "object",
  "properties": {
    "from": {
      "$ref": "#/$defs/EngineContractSchemaVersionData"
    },
    "to": {
      "$ref": "#/$defs/EngineContractSchemaVersionData"
    },
    "applied": {
      "type": "boolean"
    }
  },
  "required": [
    "from",
    "to",
    "applied"
  ],
  "additionalProperties": false,
  "description": "`applied` is false when `from === to`. Both are decimal strings (\"0\" = a store written before any marker existed)."
}
```

### `EngineContractObsidianDetectResultData`

```json
{
  "title": "EngineContractObsidianDetectResultData",
  "type": "object",
  "properties": {
    "agentId": {
      "$ref": "#/$defs/EngineContractAgentIdData"
    },
    "vaults": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractObsidianVaultCandidateData"
      }
    }
  },
  "required": [
    "agentId",
    "vaults"
  ],
  "additionalProperties": false,
  "description": "Obsidian Detect Result in the engine contract."
}
```

### `EngineContractObsidianVaultCandidateData`

```json
{
  "title": "EngineContractObsidianVaultCandidateData",
  "type": "object",
  "properties": {
    "path": {
      "type": "string",
      "description": "Absolute, normalised path. Input may be `~/…` or home-relative; the engine expands it."
    },
    "isVault": {
      "type": "boolean",
      "description": "`.obsidian/workspace.json` or `.obsidian/app.json` exists."
    },
    "confirmed": {
      "type": "boolean",
      "description": "A confirmation receipt for this agent, workspace and vault exists (lib/obsidian-vault-authority.js)."
    },
    "source": {
      "type": "string",
      "enum": [
        "config",
        "workspace",
        "candidate"
      ]
    }
  },
  "required": [
    "path",
    "isVault",
    "confirmed",
    "source"
  ],
  "additionalProperties": false,
  "description": "Obsidian Vault Candidate in the engine contract."
}
```

### `EngineContractObsidianPrepareResultData`

```json
{
  "title": "EngineContractObsidianPrepareResultData",
  "type": "object",
  "properties": {
    "nonce": {
      "type": "string"
    },
    "expiresAt": {
      "type": "number"
    },
    "vaultPath": {
      "type": "string"
    },
    "vaultDigest": {
      "type": "string"
    }
  },
  "required": [
    "nonce",
    "expiresAt",
    "vaultPath",
    "vaultDigest"
  ],
  "additionalProperties": false,
  "description": "Obsidian Prepare Result in the engine contract."
}
```

### `EngineContractObsidianConfirmResultData`

```json
{
  "title": "EngineContractObsidianConfirmResultData",
  "type": "object",
  "properties": {
    "confirmed": {
      "type": "boolean",
      "enum": [
        true
      ]
    },
    "vaultPath": {
      "type": "string"
    },
    "vaultDigest": {
      "type": "string"
    },
    "alreadyConfirmed": {
      "type": "boolean"
    }
  },
  "required": [
    "confirmed",
    "vaultPath",
    "vaultDigest",
    "alreadyConfirmed"
  ],
  "additionalProperties": false,
  "description": "Obsidian Confirm Result in the engine contract."
}
```

### `EngineContractStoreAdoptRequestData`

```json
{
  "title": "EngineContractStoreAdoptRequestData",
  "type": "object",
  "properties": {
    "path": {
      "type": "string",
      "description": "Absolute store root (the path `createEngine` would use as `baseDbPath`)."
    },
    "expectedIdentity": {
      "$ref": "#/$defs/EngineContractEmbeddingIdentityData"
    },
    "dryRun": {
      "type": "boolean"
    }
  },
  "required": [
    "path",
    "expectedIdentity"
  ],
  "additionalProperties": false,
  "description": "Store Adopt Request in the engine contract."
}
```

### `EngineContractStoreAdoptResultData`

```json
{
  "title": "EngineContractStoreAdoptResultData",
  "type": "object",
  "properties": {
    "verdict": {
      "type": "string",
      "enum": [
        "ok",
        "incompatible"
      ]
    },
    "dryRun": {
      "type": "boolean"
    },
    "reason": {
      "$ref": "#/$defs/EngineContractStoreAdoptIncompatibleReasonData"
    },
    "storeSchema": {
      "type": "object",
      "properties": {
        "current": {
          "anyOf": [
            {
              "$ref": "#/$defs/EngineContractSchemaVersionData"
            },
            {
              "type": "null"
            }
          ]
        },
        "expected": {
          "$ref": "#/$defs/EngineContractSchemaVersionData"
        }
      },
      "required": [
        "current",
        "expected"
      ],
      "additionalProperties": false
    },
    "identity": {
      "anyOf": [
        {
          "$ref": "#/$defs/EngineContractEmbeddingIdentityData"
        },
        {
          "type": "null"
        }
      ]
    },
    "identitySource": {
      "$ref": "#/$defs/EngineContractStoreAdoptIdentitySourceData",
      "description": "How identity was established when a check ran."
    }
  },
  "required": [
    "verdict",
    "dryRun"
  ],
  "additionalProperties": false,
  "description": "Store Adopt Result in the engine contract."
}
```

### `EngineContractStoreAdoptIncompatibleReasonData`

```json
{
  "title": "EngineContractStoreAdoptIncompatibleReasonData",
  "type": "string",
  "enum": [
    "path-unreadable",
    "not-a-store",
    "schema-unreadable",
    "schema-mismatch",
    "identity-unreadable",
    "identity-mismatch",
    "identity-unverifiable",
    "dimension-mismatch",
    "target-running"
  ],
  "description": "Store Adopt Incompatible Reason in the engine contract."
}
```

### `EngineContractStoreAdoptIdentitySourceData`

```json
{
  "title": "EngineContractStoreAdoptIdentitySourceData",
  "type": "string",
  "enum": [
    "manifest",
    "probe"
  ],
  "description": "Store Adopt Identity Source in the engine contract."
}
```

### `EngineContractLlmParamsData`

```json
{
  "title": "EngineContractLlmParamsData",
  "type": "object",
  "properties": {
    "messages": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineContractMessageData"
      }
    },
    "model": {
      "type": "string"
    },
    "temperature": {
      "type": "number"
    },
    "maxTokens": {
      "type": "number"
    }
  },
  "required": [
    "messages"
  ],
  "additionalProperties": false,
  "description": "Llm Params in the engine contract."
}
```

### `EngineContractLlmResultData`

```json
{
  "title": "EngineContractLlmResultData",
  "type": "object",
  "properties": {
    "text": {
      "type": "string"
    },
    "model": {
      "type": "string"
    },
    "usage": {
      "type": "object",
      "properties": {
        "inputTokens": {
          "type": "number"
        },
        "outputTokens": {
          "type": "number"
        }
      },
      "additionalProperties": false
    }
  },
  "required": [
    "text"
  ],
  "additionalProperties": false,
  "description": "Llm Result in the engine contract."
}
```

### `EngineContractEngineEventNameData`

```json
{
  "title": "EngineContractEngineEventNameData",
  "type": "string",
  "enum": [
    "dream.completed",
    "job.run",
    "acl.denied",
    "recall.degraded",
    "embedding.identity.changed",
    "recall.block-clipped",
    "recall.block-dropped",
    "recall.completed",
    "memory.proposal"
  ],
  "description": "Engine Event Name in the engine contract."
}
```

### `EngineDelegation`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "clientId",
    "token"
  ],
  "properties": {
    "clientId": {
      "const": "plur1bus-engine"
    },
    "token": {
      "type": "string",
      "pattern": "^[a-fA-F0-9]{64}$"
    }
  }
}
```

### `FrontDoorLink`

```json
{
  "description": "Phase 4 (P4-10, x-since 1.25.0, experimental, removed at the 0.1 cut by P4-90): the front door's credential on a link to the legacy core behind it (core-legacy). Only the Rust front door sends it, and only to core-legacy, which refuses a `core.auth` without it; every other server, the front door included, refuses a `core.auth` that carries it (E_UNAUTHORIZED reason=front-door-link). `token` is the content of run/core-legacy.token. `caller` is the kind of principal the front door authenticated from the rest of the same params; core-legacy re-verifies those credentials itself and refuses the link when its own finding differs. `front-door` (since 1.27.0, P4-12 flip A2) is the front door's own control link: owner credentials, verified the same way, and the only connection on which core-legacy serves `legacy.*` methods.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "token",
    "caller"
  ],
  "properties": {
    "token": {
      "type": "string",
      "pattern": "^[0-9a-f]{64}$"
    },
    "caller": {
      "enum": [
        "owner",
        "api",
        "engine",
        "client",
        "front-door"
      ]
    }
  }
}
```

### `EngineTransportEvent`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "payload"
  ],
  "properties": {
    "name": {
      "$ref": "#/$defs/EngineContractEngineEventNameData"
    },
    "payload": {}
  }
}
```

### `MemoryCurationRecord`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "status",
    "text",
    "category"
  ],
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 200
    },
    "status": {
      "enum": [
        "candidate",
        "conflict",
        "stale"
      ]
    },
    "text": {
      "type": "string"
    },
    "category": {
      "type": [
        "string",
        "null"
      ]
    }
  }
}
```

### `UserJob`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "agentId",
    "prompt",
    "schedule",
    "enabled",
    "id",
    "kind",
    "needsLlm",
    "singleton",
    "runAs",
    "createdBy",
    "createdAt",
    "updatedAt",
    "nextRunAt"
  ],
  "properties": {
    "name": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "prompt": {
      "type": "string",
      "minLength": 1,
      "maxLength": 4000
    },
    "schedule": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "cron",
        "timezone"
      ],
      "properties": {
        "cron": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "timezone": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      }
    },
    "enabled": {
      "type": "boolean"
    },
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "kind": {
      "const": "user"
    },
    "needsLlm": {
      "const": true
    },
    "singleton": {
      "const": true
    },
    "runAs": {
      "type": "string"
    },
    "createdBy": {
      "type": "string"
    },
    "createdAt": {
      "type": "integer",
      "minimum": 0
    },
    "updatedAt": {
      "type": "integer",
      "minimum": 0
    },
    "nextRunAt": {
      "type": [
        "integer",
        "null"
      ]
    },
    "disabledReason": {
      "enum": [
        "skipped_owner_inactive",
        "skipped_no_rights",
        "skipped_agent_missing"
      ]
    },
    "deliveryTarget": {
      "type": "string",
      "maxLength": 64,
      "description": "Own validated delivery target; empty disables delivery."
    }
  }
}
```

### `UserJobRun`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "jobId",
    "job",
    "kind",
    "runAs",
    "runAsDisplayName",
    "trigger",
    "startedAt",
    "finishedAt",
    "durationMs",
    "outcome",
    "agentId"
  ],
  "properties": {
    "runId": {
      "type": "string"
    },
    "jobId": {
      "type": "string"
    },
    "job": {
      "type": "string"
    },
    "runAs": {
      "type": "string"
    },
    "runAsDisplayName": {
      "type": "string"
    },
    "kind": {
      "const": "user"
    },
    "trigger": {
      "const": "recurring"
    },
    "startedAt": {
      "type": "integer",
      "minimum": 0
    },
    "finishedAt": {
      "type": "integer",
      "minimum": 0
    },
    "durationMs": {
      "type": "integer",
      "minimum": 0
    },
    "outcome": {
      "enum": [
        "running",
        "completed",
        "failed",
        "abandoned",
        "skipped_owner_inactive",
        "skipped_no_rights",
        "skipped_agent_missing",
        "skipped_agent_inactive",
        "skipped_budget",
        "approval_timeout"
      ]
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "requestedBy": {
      "type": "string",
      "description": "Authenticated person who requested a manual run; runAs remains the execution identity."
    }
  }
}
```

### `VoiceProfileName`

```json
{
  "enum": [
    "fast",
    "quality"
  ]
}
```

### `VoiceFeatureName`

```json
{
  "enum": [
    "autoRecall",
    "promptEnrichment",
    "reranker",
    "decisionService",
    "postTurnRefine",
    "memoryWrite",
    "compaction",
    "toolSchemas"
  ]
}
```

### `VoiceFeatureMode`

```json
{
  "enum": [
    "on",
    "deferred",
    "off",
    "reduced"
  ]
}
```

### `VoiceFeatureEffective`

```json
{
  "enum": [
    "applied",
    "engine-fixed"
  ]
}
```

### `VoiceFeatureSetting`

```json
{
  "type": "object",
  "additionalProperties": false,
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
      "type": "integer",
      "minimum": 0,
      "maximum": 60000
    }
  },
  "required": [
    "mode"
  ]
}
```

### `VoiceFeatures`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "autoRecall": {
      "type": "object",
      "additionalProperties": false,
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
          "type": "integer",
          "minimum": 0,
          "maximum": 60000
        }
      },
      "required": [
        "mode"
      ]
    },
    "promptEnrichment": {
      "type": "object",
      "additionalProperties": false,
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
          "type": "integer",
          "minimum": 0,
          "maximum": 60000
        }
      },
      "required": [
        "mode"
      ]
    },
    "reranker": {
      "type": "object",
      "additionalProperties": false,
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
          "type": "integer",
          "minimum": 0,
          "maximum": 60000
        }
      },
      "required": [
        "mode"
      ]
    },
    "decisionService": {
      "type": "object",
      "additionalProperties": false,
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
          "type": "integer",
          "minimum": 0,
          "maximum": 60000
        }
      },
      "required": [
        "mode"
      ]
    },
    "postTurnRefine": {
      "type": "object",
      "additionalProperties": false,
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
          "type": "integer",
          "minimum": 0,
          "maximum": 60000
        }
      },
      "required": [
        "mode"
      ]
    },
    "memoryWrite": {
      "type": "object",
      "additionalProperties": false,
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
          "type": "integer",
          "minimum": 0,
          "maximum": 60000
        }
      },
      "required": [
        "mode"
      ]
    },
    "compaction": {
      "type": "object",
      "additionalProperties": false,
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
          "type": "integer",
          "minimum": 0,
          "maximum": 60000
        }
      },
      "required": [
        "mode"
      ]
    },
    "toolSchemas": {
      "type": "object",
      "additionalProperties": false,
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
          "type": "integer",
          "minimum": 0,
          "maximum": 60000
        }
      },
      "required": [
        "mode"
      ]
    }
  },
  "required": [
    "autoRecall",
    "promptEnrichment",
    "reranker",
    "decisionService",
    "postTurnRefine",
    "memoryWrite",
    "compaction",
    "toolSchemas"
  ]
}
```

### `VoiceFeatureState`

```json
{
  "type": "object",
  "additionalProperties": false,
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
      "type": "integer",
      "minimum": 0,
      "maximum": 60000
    },
    "effective": {
      "$ref": "#/$defs/VoiceFeatureEffective"
    }
  },
  "required": [
    "mode",
    "effective"
  ]
}
```

### `VoiceRealtimeProfileInput`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "enabled": {
      "type": "boolean"
    },
    "endpointingMs": {
      "type": "integer",
      "minimum": 200,
      "maximum": 2000
    },
    "speculative": {
      "type": "boolean"
    },
    "ackSound": {
      "type": "boolean"
    },
    "features": {
      "$ref": "#/$defs/VoiceFeatures"
    }
  },
  "required": [
    "enabled",
    "endpointingMs",
    "speculative",
    "ackSound",
    "features"
  ]
}
```

### `VoiceRealtimeProfile`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "enabled": {
      "type": "boolean"
    },
    "endpointingMs": {
      "type": "integer",
      "minimum": 200,
      "maximum": 2000
    },
    "speculative": {
      "type": "boolean"
    },
    "ackSound": {
      "type": "boolean"
    },
    "features": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "autoRecall": {
          "$ref": "#/$defs/VoiceFeatureState"
        },
        "promptEnrichment": {
          "$ref": "#/$defs/VoiceFeatureState"
        },
        "reranker": {
          "$ref": "#/$defs/VoiceFeatureState"
        },
        "decisionService": {
          "$ref": "#/$defs/VoiceFeatureState"
        },
        "postTurnRefine": {
          "$ref": "#/$defs/VoiceFeatureState"
        },
        "memoryWrite": {
          "$ref": "#/$defs/VoiceFeatureState"
        },
        "compaction": {
          "$ref": "#/$defs/VoiceFeatureState"
        },
        "toolSchemas": {
          "$ref": "#/$defs/VoiceFeatureState"
        }
      },
      "required": [
        "autoRecall",
        "promptEnrichment",
        "reranker",
        "decisionService",
        "postTurnRefine",
        "memoryWrite",
        "compaction",
        "toolSchemas"
      ]
    }
  },
  "required": [
    "enabled",
    "endpointingMs",
    "speculative",
    "ackSound",
    "features"
  ]
}
```

### `VoiceOverride`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "language": {
      "type": "string",
      "minLength": 1,
      "maxLength": 16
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
      "type": "integer",
      "minimum": 200,
      "maximum": 2000
    },
    "speculative": {
      "type": "boolean"
    },
    "ackSound": {
      "type": "boolean"
    },
    "features": {
      "$ref": "#/$defs/VoiceFeatureOverrides"
    }
  },
  "required": []
}
```

### `VoiceModel`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "modelId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "role": {
      "enum": [
        "asr",
        "tts",
        "vad"
      ]
    },
    "sizeBytes": {
      "type": "integer",
      "minimum": 0
    },
    "licenceId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "needsConfirmation": {
      "type": "boolean"
    },
    "installed": {
      "type": "boolean"
    }
  },
  "required": [
    "modelId",
    "role",
    "sizeBytes",
    "licenceId",
    "needsConfirmation",
    "installed"
  ]
}
```

### `VoiceProfileModels`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "models": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/VoiceModel"
      }
    }
  },
  "required": [
    "models"
  ]
}
```

### `VoiceLanguage`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "language": {
      "type": "string",
      "minLength": 1,
      "maxLength": 16
    },
    "profiles": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "fast": {
          "$ref": "#/$defs/VoiceProfileModels"
        },
        "quality": {
          "$ref": "#/$defs/VoiceProfileModels"
        }
      },
      "required": []
    }
  },
  "required": [
    "language",
    "profiles"
  ]
}
```

### `VoiceDownloadProgress`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "modelId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "receivedBytes": {
      "type": "integer",
      "minimum": 0
    },
    "totalBytes": {
      "type": "integer",
      "minimum": 0
    },
    "done": {
      "type": "boolean"
    },
    "error": {
      "type": "string"
    }
  },
  "required": [
    "modelId",
    "receivedBytes",
    "totalBytes",
    "done"
  ]
}
```

### `VoiceMetrics`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "speechEndToFirstAudio": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "medianMs": {
          "type": "number",
          "minimum": 0
        },
        "p95Ms": {
          "type": "number",
          "minimum": 0
        },
        "samples": {
          "type": "integer",
          "minimum": 0
        }
      },
      "required": [
        "medianMs",
        "p95Ms",
        "samples"
      ]
    },
    "featureCost": {
      "type": "object",
      "additionalProperties": {
        "type": "object",
        "additionalProperties": false,
        "properties": {
          "medianMs": {
            "type": "number",
            "minimum": 0
          },
          "p95Ms": {
            "type": "number",
            "minimum": 0
          }
        },
        "required": [
          "medianMs",
          "p95Ms"
        ]
      }
    },
    "windowSec": {
      "type": "integer",
      "minimum": 1
    }
  },
  "required": [
    "speechEndToFirstAudio",
    "featureCost",
    "windowSec"
  ]
}
```

### `VoiceFeatureOverrides`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "autoRecall": {
      "$ref": "#/$defs/VoiceFeatureSetting"
    },
    "promptEnrichment": {
      "$ref": "#/$defs/VoiceFeatureSetting"
    },
    "reranker": {
      "$ref": "#/$defs/VoiceFeatureSetting"
    },
    "decisionService": {
      "$ref": "#/$defs/VoiceFeatureSetting"
    },
    "postTurnRefine": {
      "$ref": "#/$defs/VoiceFeatureSetting"
    },
    "memoryWrite": {
      "$ref": "#/$defs/VoiceFeatureSetting"
    },
    "compaction": {
      "$ref": "#/$defs/VoiceFeatureSetting"
    },
    "toolSchemas": {
      "$ref": "#/$defs/VoiceFeatureSetting"
    }
  }
}
```

### `VoiceErrorCode`

```json
{
  "enum": [
    "E_VOICE_LICENCE",
    "E_VOICE_LICENSE",
    "E_VOICE_BUDGET",
    "E_VOICE_UNAVAILABLE"
  ]
}
```

### `BoardActor`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "kind": {
      "type": "string",
      "enum": [
        "person",
        "agent"
      ]
    },
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  },
  "required": [
    "kind",
    "id"
  ]
}
```

### `BoardColumn`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "title": {
      "type": [
        "string",
        "null"
      ]
    },
    "titleKey": {
      "type": [
        "string",
        "null"
      ]
    },
    "position": {
      "type": "integer",
      "minimum": 0
    },
    "wipLimit": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 1
    }
  },
  "required": [
    "id",
    "title",
    "titleKey",
    "position",
    "wipLimit"
  ]
}
```

### `BoardLink`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "kind": {
      "type": "string",
      "enum": [
        "session",
        "job",
        "media",
        "url"
      ]
    },
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 4096
    }
  },
  "required": [
    "kind",
    "id"
  ]
}
```

### `BoardCard`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "title": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "description": {
      "type": "string",
      "maxLength": 65536
    },
    "labels": {
      "type": "array",
      "maxItems": 32,
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 64
      }
    },
    "priority": {
      "type": "string",
      "enum": [
        "none",
        "low",
        "normal",
        "high",
        "urgent"
      ]
    },
    "dueAt": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    },
    "links": {
      "type": "array",
      "maxItems": 64,
      "items": {
        "$ref": "#/$defs/BoardLink"
      }
    },
    "columnId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "position": {
      "type": "integer",
      "minimum": 0
    },
    "assignees": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/BoardActor"
      }
    },
    "createdBy": {
      "$ref": "#/$defs/BoardActor"
    },
    "updatedBy": {
      "$ref": "#/$defs/BoardActor"
    },
    "createdAt": {
      "type": "integer",
      "minimum": 0
    },
    "updatedAt": {
      "type": "integer",
      "minimum": 0
    },
    "archived": {
      "type": "boolean"
    }
  },
  "required": [
    "id",
    "projectId",
    "title",
    "description",
    "labels",
    "priority",
    "dueAt",
    "links",
    "columnId",
    "position",
    "assignees",
    "createdBy",
    "updatedBy",
    "createdAt",
    "updatedAt",
    "archived"
  ]
}
```

### `BoardActivity`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "cardId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "kind": {
      "type": "string",
      "enum": [
        "created",
        "updated",
        "moved",
        "assigned",
        "unassigned",
        "commented",
        "archived",
        "unarchived"
      ]
    },
    "actor": {
      "$ref": "#/$defs/BoardActor"
    },
    "at": {
      "type": "integer",
      "minimum": 0
    },
    "detail": {
      "type": "string"
    }
  },
  "required": [
    "id",
    "cardId",
    "kind",
    "actor",
    "at",
    "detail"
  ]
}
```

### `BoardComment`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "cardId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "author": {
      "$ref": "#/$defs/BoardActor"
    },
    "text": {
      "type": "string",
      "maxLength": 65536
    },
    "createdAt": {
      "type": "integer",
      "minimum": 0
    }
  },
  "required": [
    "id",
    "cardId",
    "author",
    "text",
    "createdAt"
  ]
}
```

### `Device`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "name",
    "platform",
    "publicKey",
    "fingerprint",
    "pairedBy",
    "pairedAt",
    "lastSeenAt",
    "scope",
    "revoked"
  ],
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^dev_[a-f0-9-]{36}$"
    },
    "name": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "platform": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64
    },
    "publicKey": {
      "type": "string",
      "maxLength": 4096,
      "description": "Canonical base64 DER Ed25519 SubjectPublicKeyInfo."
    },
    "fingerprint": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "pairedBy": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "pairedAt": {
      "type": "integer",
      "minimum": 0,
      "description": "Epoch milliseconds."
    },
    "lastSeenAt": {
      "type": "integer",
      "minimum": 0,
      "description": "Epoch milliseconds."
    },
    "revokedAt": {
      "type": "integer",
      "minimum": 0,
      "description": "Epoch milliseconds."
    },
    "revokedBy": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "scope": {
      "type": "array",
      "maxItems": 128,
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 128
      }
    },
    "revoked": {
      "type": "boolean"
    }
  }
}
```

### `ErrorCode`

```json
{
  "type": "string",
  "enum": [
    "E_UNAUTHORIZED",
    "E_RPC_VERSION",
    "E_NOT_AVAILABLE",
    "E_CORE_UNAVAILABLE",
    "E_INVALID_PARAMS",
    "E_AGENT_UNKNOWN",
    "E_AGENT_EXISTS",
    "E_AGENT_RIGHTS",
    "E_AGENT_SECRETS_MISSING",
    "E_CONFIG_INVALID",
    "E_MODULE_UNKNOWN",
    "E_INTERNAL",
    "E_LOCKED",
    "E_NOT_FOUND",
    "E_DENIED",
    "E_APPROVAL_REQUIRED",
    "E_CONFLICT",
    "E_STORAGE",
    "E_MEDIA_CAPABILITY",
    "E_MEDIA_LICENSE",
    "E_MEDIA_PRIVACY",
    "E_MEDIA_UNAVAILABLE",
    "E_MEDIA_DIMENSION",
    "E_MEDIA_UNSUPPORTED_KIND",
    "E_PROJECT_WIP_LIMIT",
    "E_INBOX_CURSOR",
    "E_INVITE_INVALID",
    "E_VOICE_BUDGET",
    "E_VOICE_LICENSE",
    "E_VOICE_UNAVAILABLE",
    "E_VOICE_LICENCE"
  ]
}
```

### `ErrorObject`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "code",
    "message"
  ],
  "properties": {
    "code": {
      "type": "integer",
      "description": "JSON-RPC numeric code: -32600 invalid request, -32601 method not found, -32602 invalid params, -32000 application error"
    },
    "message": {
      "type": "string"
    },
    "data": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "error"
      ],
      "properties": {
        "error": {
          "$ref": "#/$defs/ErrorCode"
        },
        "reason": {
          "type": "string"
        },
        "detail": {
          "type": "string"
        },
        "ext": {
          "type": "object",
          "description": "Experimental (1.4.0). What an ext.* refusal shows: the capability disclosure of acknowledge-capabilities (name, id, version, kind, trust, capabilities, scripts, authority; an install's acknowledge-* carries the ExtInspection instead, plus authority and previousCapabilities), dependents of required-by, paths of tampered, name, installedKind and installedId of name-taken, disabledDependents of an uninstall that failed after its cascade."
        },
        "ids": {
          "type": "object",
          "additionalProperties": {
            "type": "string"
          },
          "description": "Non-secret ids a caller needs to recover, e.g. the source and shared copy of a half-finished shared-copy refresh"
        }
      }
    }
  }
}
```

### `Id`

```json
{
  "type": [
    "integer",
    "string"
  ]
}
```

### `ApiPrincipal`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "userId",
    "kind",
    "role"
  ],
  "properties": {
    "userId": {
      "type": "string",
      "pattern": "^[a-zA-Z0-9][a-zA-Z0-9_-]{0,255}$"
    },
    "kind": {
      "enum": [
        "person",
        "agent"
      ]
    },
    "role": {
      "enum": [
        "owner",
        "admin",
        "operator",
        "member",
        "viewer"
      ]
    },
    "agentRights": {
      "type": "object",
      "additionalProperties": {
        "enum": [
          "use",
          "manage"
        ]
      }
    },
    "projectRights": {
      "type": "object",
      "additionalProperties": {
        "enum": [
          "member",
          "lead",
          "worker",
          "reviewer"
        ]
      }
    },
    "tokenScopes": {
      "type": "array",
      "items": {
        "type": "string",
        "maxLength": 256
      }
    }
  }
}
```

### `ApiDelegation`

```json
{
  "description": "Local-only API registration credential, separate from core.token, with request principal. Never forwarded from the browser. The core remains authoritative for stored roles and rights.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "clientId",
    "token"
  ],
  "properties": {
    "clientId": {
      "const": "harness-api"
    },
    "token": {
      "type": "string"
    },
    "principal": {
      "$ref": "#/$defs/ApiPrincipal"
    },
    "transport": {
      "type": "string",
      "enum": [
        "loopback",
        "remote"
      ],
      "x-since": "1.8.0",
      "description": "API-verified HTTP transport locality; never accepted from browser fields or forwarding headers."
    }
  }
}
```

### `Request`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "jsonrpc",
    "id",
    "method"
  ],
  "properties": {
    "jsonrpc": {
      "const": "2.0"
    },
    "id": {
      "$ref": "#/$defs/Id"
    },
    "method": {
      "type": "string"
    },
    "params": {
      "type": "object"
    },
    "api": {
      "$ref": "#/$defs/ApiDelegation"
    }
  }
}
```

### `Response`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "jsonrpc",
    "id"
  ],
  "properties": {
    "jsonrpc": {
      "const": "2.0"
    },
    "id": {
      "$ref": "#/$defs/Id"
    },
    "result": {},
    "error": {
      "$ref": "#/$defs/ErrorObject"
    }
  }
}
```

### `Notification`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "jsonrpc",
    "method",
    "params"
  ],
  "properties": {
    "jsonrpc": {
      "const": "2.0"
    },
    "method": {
      "type": "string"
    },
    "params": {
      "type": "object"
    },
    "connectionId": {
      "type": "string"
    },
    "audience": {
      "type": [
        "array",
        "null"
      ],
      "items": {
        "oneOf": [
          {
            "type": "string"
          },
          {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "connectionId"
            ],
            "properties": {
              "connectionId": {
                "type": "string"
              }
            }
          },
          {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "personId"
            ],
            "properties": {
              "personId": {
                "type": "string"
              }
            }
          }
        ]
      }
    }
  }
}
```

### `AgentId`

```json
{
  "type": "string",
  "pattern": "^[a-z0-9][a-z0-9_-]{0,63}$"
}
```

### `CacheMissCauses`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "first-request",
    "model-changed",
    "tools-changed",
    "system-changed",
    "snapshot-changed",
    "ttl-expired",
    "provider"
  ],
  "properties": {
    "first-request": {
      "type": "integer",
      "minimum": 0
    },
    "model-changed": {
      "type": "integer",
      "minimum": 0
    },
    "tools-changed": {
      "type": "integer",
      "minimum": 0
    },
    "system-changed": {
      "type": "integer",
      "minimum": 0
    },
    "snapshot-changed": {
      "type": "integer",
      "minimum": 0
    },
    "ttl-expired": {
      "type": "integer",
      "minimum": 0
    },
    "provider": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

### `CacheLedgerRow`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "provider",
    "agentId",
    "model",
    "calls",
    "uncachedCalls",
    "inputTokens",
    "outputTokens",
    "cacheReadTokens",
    "cacheWriteTokens",
    "cachingInputTokens",
    "hitRatio",
    "hitRatioCaching"
  ],
  "properties": {
    "provider": {
      "type": "string",
      "maxLength": 128
    },
    "agentId": {
      "type": "string",
      "maxLength": 128
    },
    "model": {
      "type": "string",
      "maxLength": 256
    },
    "calls": {
      "type": "integer",
      "minimum": 0
    },
    "uncachedCalls": {
      "type": "integer",
      "minimum": 0
    },
    "inputTokens": {
      "type": "integer",
      "minimum": 0
    },
    "outputTokens": {
      "type": "integer",
      "minimum": 0
    },
    "cacheReadTokens": {
      "type": "integer",
      "minimum": 0
    },
    "cacheWriteTokens": {
      "type": "integer",
      "minimum": 0
    },
    "cachingInputTokens": {
      "type": "integer",
      "minimum": 0
    },
    "hitRatio": {
      "type": "number",
      "minimum": 0,
      "maximum": 1
    },
    "hitRatioCaching": {
      "type": "number",
      "minimum": 0,
      "maximum": 1
    }
  }
}
```

### `CacheModelSummary`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "model",
    "turns",
    "inputTokens",
    "cacheReadTokens",
    "cacheCreationTokens",
    "totalInputTokens",
    "hitRatio",
    "hits",
    "misses",
    "notCacheable",
    "missCauses"
  ],
  "properties": {
    "model": {
      "type": "string",
      "maxLength": 256
    },
    "turns": {
      "type": "integer",
      "minimum": 0
    },
    "inputTokens": {
      "type": "integer",
      "minimum": 0
    },
    "cacheReadTokens": {
      "type": "integer",
      "minimum": 0
    },
    "cacheCreationTokens": {
      "type": "integer",
      "minimum": 0
    },
    "totalInputTokens": {
      "type": "integer",
      "minimum": 0
    },
    "hitRatio": {
      "type": "number",
      "minimum": 0,
      "maximum": 1
    },
    "hits": {
      "type": "integer",
      "minimum": 0
    },
    "misses": {
      "type": "integer",
      "minimum": 0
    },
    "notCacheable": {
      "type": "integer",
      "minimum": 0
    },
    "missCauses": {
      "$ref": "#/$defs/CacheMissCauses"
    }
  }
}
```

### `CacheSessionSummary`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "agentId",
    "models"
  ],
  "properties": {
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "models": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/CacheModelSummary"
      }
    }
  }
}
```

### `SessionKey`

```json
{
  "type": "string",
  "minLength": 1,
  "maxLength": 256
}
```

### `CallerIdentity`

```json
{
  "description": "What the CLI knows about the caller. The core turns it into an engine Principal; a client can never supply trust, origin or incognito.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "channel",
    "accountId",
    "userId"
  ],
  "properties": {
    "channel": {
      "type": "string",
      "enum": [
        "cli"
      ]
    },
    "accountId": {
      "type": "string",
      "minLength": 1
    },
    "userId": {
      "type": "string",
      "minLength": 1
    }
  }
}
```

### `Message`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "role",
    "content"
  ],
  "properties": {
    "role": {
      "enum": [
        "system",
        "user",
        "assistant",
        "tool"
      ]
    },
    "content": {
      "type": "string"
    }
  }
}
```

### `Degraded`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "reason",
    "capability"
  ],
  "properties": {
    "reason": {
      "type": "string"
    },
    "capability": {
      "type": "string"
    },
    "detail": {
      "type": "string"
    }
  }
}
```

### `ContextBlock`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "text",
    "droppable",
    "chars"
  ],
  "properties": {
    "name": {
      "type": "string"
    },
    "text": {
      "type": "string"
    },
    "droppable": {
      "type": "boolean"
    },
    "chars": {
      "type": "integer"
    },
    "tokensEstimate": {
      "type": "integer"
    }
  }
}
```

### `Deferral`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "block",
    "kind",
    "from",
    "to",
    "reason"
  ],
  "properties": {
    "block": {
      "type": "string"
    },
    "kind": {
      "enum": [
        "clipped",
        "dropped"
      ]
    },
    "from": {
      "type": "integer"
    },
    "to": {
      "type": "integer"
    },
    "reason": {
      "enum": [
        "global-cap",
        "memories-cap"
      ]
    }
  }
}
```

### `RecallTiming`

```json
{
  "type": "object",
  "additionalProperties": true,
  "required": [
    "totalMs"
  ],
  "properties": {
    "totalMs": {
      "type": "number"
    },
    "phases": {
      "type": [
        "object",
        "null"
      ]
    }
  }
}
```

### `Activity`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "state",
    "since"
  ],
  "properties": {
    "state": {
      "enum": [
        "idle",
        "recalling",
        "capturing",
        "checkpointing",
        "dreaming",
        "consolidating",
        "maintenance"
      ]
    },
    "since": {
      "type": "integer"
    },
    "phase": {
      "enum": [
        "light",
        "rem",
        "deep"
      ]
    },
    "job": {
      "type": "string"
    }
  }
}
```

### `ProcessState`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "state"
  ],
  "properties": {
    "state": {
      "enum": [
        "starting",
        "ready",
        "degraded",
        "orphaned",
        "stopping",
        "stopped",
        "crashed"
      ]
    },
    "reason": {
      "type": "string"
    },
    "since": {
      "type": "integer"
    }
  }
}
```

### `AuditHealth`

```json
{
  "description": "Experimental cached audit operational metadata for human Owner/Admin with audit.read only. Omitted for all other callers; the public status remains available under its existing policy. At most one read-only metadata scan per 30 seconds, hashing only the latest two complete rows. No record details. state=ok describes whether the observed tail/anchor allows appends, not verification of history. Status never heals or modifies chain evidence.",
  "x-stability": "experimental",
  "x-since": "1.6.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "state",
    "reason",
    "lastSeq",
    "observedAt",
    "lastVerifiedAt",
    "pendingLines",
    "pendingDropped",
    "pending",
    "lastAnchorAdvanced",
    "lastReanchor"
  ],
  "properties": {
    "state": {
      "enum": [
        "ok",
        "refusing"
      ]
    },
    "reason": {
      "type": [
        "string",
        "null"
      ],
      "description": "Writer refusal code or audit-unreadable. This is a cached tail/anchor observation, not historical verification."
    },
    "lastSeq": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    },
    "observedAt": {
      "type": "integer",
      "minimum": 0
    },
    "lastVerifiedAt": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0,
      "description": "Last successful explicit audit.verify in epoch ms; persisted across Core/Supervisor restarts. Null until known. Later appends do not change this time."
    },
    "pendingLines": {
      "type": "integer",
      "minimum": 0,
      "description": "Total number of rows observed in the pending journal (not only the sample in `pending`)."
    },
    "pendingDropped": {
      "type": "integer",
      "minimum": 0
    },
    "pending": {
      "type": "array",
      "maxItems": 50,
      "description": "Metadata of the newest pending rows, oldest first, at most 50 (AUDIT_PENDING_SAMPLE). `pendingLines` is the total; when it exceeds the length of this array only the newest rows are shown.",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "at",
          "actor",
          "action",
          "reason"
        ],
        "properties": {
          "at": {
            "type": [
              "integer",
              "null"
            ],
            "minimum": 0
          },
          "actor": {
            "oneOf": [
              {
                "type": "object",
                "additionalProperties": false,
                "required": [
                  "user",
                  "host"
                ],
                "properties": {
                  "user": {
                    "type": "string",
                    "maxLength": 128
                  },
                  "host": {
                    "type": "string",
                    "maxLength": 128
                  }
                }
              },
              {
                "type": "null"
              }
            ]
          },
          "action": {
            "type": "string",
            "maxLength": 128
          },
          "reason": {
            "type": [
              "string",
              "null"
            ]
          }
        }
      }
    },
    "lastAnchorAdvanced": {
      "oneOf": [
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "at",
            "actor"
          ],
          "properties": {
            "at": {
              "type": [
                "integer",
                "null"
              ],
              "minimum": 0
            },
            "actor": {
              "oneOf": [
                {
                  "type": "object",
                  "additionalProperties": false,
                  "required": [
                    "user",
                    "host"
                  ],
                  "properties": {
                    "user": {
                      "type": "string",
                      "maxLength": 128
                    },
                    "host": {
                      "type": "string",
                      "maxLength": 128
                    }
                  }
                },
                {
                  "type": "null"
                }
              ]
            }
          }
        },
        {
          "type": "null"
        }
      ]
    },
    "lastReanchor": {
      "oneOf": [
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "at",
            "actor"
          ],
          "properties": {
            "at": {
              "type": [
                "integer",
                "null"
              ],
              "minimum": 0
            },
            "actor": {
              "oneOf": [
                {
                  "type": "object",
                  "additionalProperties": false,
                  "required": [
                    "user",
                    "host"
                  ],
                  "properties": {
                    "user": {
                      "type": "string",
                      "maxLength": 128
                    },
                    "host": {
                      "type": "string",
                      "maxLength": 128
                    }
                  }
                },
                {
                  "type": "null"
                }
              ]
            }
          }
        },
        {
          "type": "null"
        }
      ]
    }
  }
}
```

### `CoreStatus`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "process",
    "contract",
    "rpc",
    "instanceId",
    "pid",
    "uptimeMs",
    "engine",
    "agents"
  ],
  "properties": {
    "backgroundWork": {
      "$ref": "#/$defs/BackgroundWork"
    },
    "learning": {
      "description": "Owner-only, content-free learning store health; null when composition failed.",
      "type": [
        "object",
        "null"
      ],
      "additionalProperties": false,
      "properties": {
        "schema": {
          "type": "integer"
        },
        "integrity": {
          "type": "boolean"
        },
        "pending": {
          "type": "integer",
          "minimum": 0
        },
        "waitingH3": {
          "type": "integer",
          "minimum": 0
        },
        "breakers": {
          "type": "integer",
          "minimum": 0
        }
      },
      "required": [
        "schema",
        "integrity",
        "pending",
        "waitingH3",
        "breakers"
      ]
    },
    "process": {
      "$ref": "#/$defs/ProcessState"
    },
    "contract": {
      "type": "string"
    },
    "rpc": {
      "type": "string"
    },
    "instanceId": {
      "type": "string"
    },
    "pid": {
      "type": "integer"
    },
    "uptimeMs": {
      "type": "integer"
    },
    "engine": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "ready",
        "degraded"
      ],
      "properties": {
        "ready": {
          "type": "boolean"
        },
        "degraded": {
          "oneOf": [
            {
              "$ref": "#/$defs/Degraded"
            },
            {
              "type": "null"
            }
          ]
        },
        "models": {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "embedder",
            "reranker"
          ],
          "description": "Per-model readiness (E4, spec §6.3); absent before the engine reports it.",
          "properties": {
            "embedder": {
              "$ref": "#/$defs/ModelStatus"
            },
            "reranker": {
              "$ref": "#/$defs/ModelStatus"
            }
          }
        },
        "sharedMemory": {
          "$ref": "#/$defs/SharedMemoryStatus"
        },
        "storeSchema": {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "current",
            "expected"
          ],
          "properties": {
            "current": {
              "oneOf": [
                {
                  "type": "string"
                },
                {
                  "type": "null"
                }
              ]
            },
            "expected": {
              "type": "string"
            }
          }
        }
      }
    },
    "agents": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "agentId",
          "activity"
        ],
        "properties": {
          "agentId": {
            "$ref": "#/$defs/AgentId"
          },
          "activity": {
            "$ref": "#/$defs/Activity"
          }
        }
      }
    },
    "journalBacklog": {
      "type": "integer",
      "description": "Complete lines still in state/journal (live and `.replaying-*` files) as the engine's journal status reports them (E4), or the start replay's kept count when the engine reports none."
    },
    "journalReplay": {
      "$ref": "#/$defs/JournalReplayStatus"
    },
    "jobs": {
      "$ref": "#/$defs/JobsStatus"
    },
    "webSearch": {
      "$ref": "#/$defs/WebSearchStatus"
    },
    "config": {
      "$ref": "#/$defs/CoreConfigStatus"
    },
    "audit": {
      "$ref": "#/$defs/AuditHealth"
    },
    "deprecationsUsed": {
      "type": "array",
      "items": {
        "type": "string"
      },
      "description": "Deprecated methods/notifications used at least once since start, as `method:<name>`/`notification:<name>`, sorted (ADR-016 §5, S13)."
    },
    "providers": {
      "description": "Optional managed-provider transport counters; never paths, credentials or request content.",
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "apple-fm": {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "transport"
          ],
          "properties": {
            "transport": {
              "type": "object",
              "additionalProperties": false,
              "required": [
                "unix"
              ],
              "properties": {
                "unix": {
                  "type": "object",
                  "additionalProperties": false,
                  "required": [
                    "ok",
                    "refused"
                  ],
                  "properties": {
                    "ok": {
                      "type": "integer",
                      "minimum": 0
                    },
                    "refused": {
                      "type": "object",
                      "additionalProperties": false,
                      "required": [
                        "platform",
                        "socket-untrusted",
                        "socket-path-too-long",
                        "unavailable"
                      ],
                      "properties": {
                        "platform": {
                          "type": "integer",
                          "minimum": 0
                        },
                        "socket-untrusted": {
                          "type": "integer",
                          "minimum": 0
                        },
                        "socket-path-too-long": {
                          "type": "integer",
                          "minimum": 0
                        },
                        "unavailable": {
                          "type": "integer",
                          "minimum": 0
                        }
                      }
                    }
                  }
                }
              }
            }
          }
        }
      }
    },
    "tools": {
      "$ref": "#/$defs/ToolsServiceStatus"
    }
  }
}
```

### `WebSearchStatus`

```json
{
  "description": "Experimental (1.6.0). The state of web.search: which sidecar answers it and what the last attempt showed. Configuration plus the outcome of the last search; no probe runs for this call. `state` is `off` (sidecars.searxng.mode is off), `not-running` (bundled, but the container layer published no address), `misconfigured` (a bad or missing URL), `unknown` (configured, not yet used), `ok`, `unreachable` (connection refused or timed out) or `error` (any other failure, see `lastError`). Never carries a query or a result.",
  "x-stability": "experimental",
  "x-since": "1.6.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "provider",
    "mode",
    "state",
    "endpoint"
  ],
  "properties": {
    "provider": {
      "const": "searxng"
    },
    "mode": {
      "enum": [
        "bundled",
        "remote",
        "off"
      ]
    },
    "state": {
      "enum": [
        "off",
        "not-running",
        "misconfigured",
        "unknown",
        "ok",
        "unreachable",
        "error"
      ]
    },
    "endpoint": {
      "type": [
        "string",
        "null"
      ],
      "description": "Origin and path prefix of the configured SearXNG, without credentials."
    },
    "lastCheckedAt": {
      "type": "string",
      "description": "ISO time of the last search attempt."
    },
    "lastError": {
      "type": "string",
      "description": "The web tool failure code of the last attempt, when it failed."
    }
  }
}
```

### `CoreConfigStatus`

```json
{
  "description": "Experimental (1.3.0). The configuration the core runs (B7): `source` is `supervisor` (its `config.watch` snapshot and every `config.changed` since) or `file` (config.json read at start, when no supervisor answered). `revision` is the supervisor's revision of it, null for the file. `restartPending` is true when it differs from the configuration the core started with in a `core`-class key; the supervisor then restarts the core once. Absent before the core has read its configuration.",
  "x-stability": "experimental",
  "x-since": "1.3.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "revision",
    "source",
    "restartPending"
  ],
  "properties": {
    "revision": {
      "type": [
        "string",
        "null"
      ]
    },
    "source": {
      "type": "string",
      "enum": [
        "supervisor",
        "file"
      ]
    },
    "restartPending": {
      "type": "boolean"
    }
  }
}
```

### `JournalReplayStatus`

```json
{
  "description": "Experimental (1.3.0). The journal replay a core runs in the background after `ready` (B2): `ready` no longer means the journal is drained. `replayed` counts the lines that left the journal so far; `pendingRemoval` those among them still in the `.replaying-*` file in progress (it is removed when the replay finishes that file, so journal counts include them until then); `kept` is the on-disk count after the last pass and `passes` the number of passes, both set when the replay ends. `aborted` is a stop that left lines unreplayed (they stay for the next start), `failed` a replay that could not read the journal. An empty journal is `done` with zeros at start. Absent before the core is ready.",
  "x-stability": "experimental",
  "x-since": "1.3.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "state",
    "replayed",
    "pendingRemoval",
    "kept",
    "passes",
    "startedAt",
    "finishedAt"
  ],
  "properties": {
    "state": {
      "type": "string",
      "enum": [
        "replaying",
        "done",
        "aborted",
        "failed"
      ]
    },
    "replayed": {
      "type": "integer",
      "minimum": 0
    },
    "pendingRemoval": {
      "type": "integer",
      "minimum": 0
    },
    "kept": {
      "type": "integer",
      "minimum": 0
    },
    "passes": {
      "type": "integer",
      "minimum": 0
    },
    "startedAt": {
      "type": "integer",
      "description": "Wall time (ms) the replay started."
    },
    "finishedAt": {
      "type": [
        "integer",
        "null"
      ],
      "description": "Wall time (ms) the replay ended; null while it runs."
    }
  }
}
```

### `JobsStatus`

```json
{
  "description": "Experimental (1.2.0). Job health as the engine reports it (E4 `EngineStatus.jobs`), flattened on purpose (ruling H3-R6): of the engine's breaker only `open` is kept (as `breakerOpen`; its sweep, session count and limit are dropped), and of each last run only `outcome`, `reason` and `finishedAt` (its runId, trigger, startedAt and attempt are dropped; `jobs.history` has them). Absent before the engine reports it.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "ledger",
    "agents"
  ],
  "properties": {
    "ledger": {
      "enum": [
        "ok",
        "unavailable"
      ]
    },
    "agents": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "agentId",
          "running",
          "breakerOpen",
          "unreadableLines",
          "lastRuns"
        ],
        "properties": {
          "agentId": {
            "$ref": "#/$defs/AgentId"
          },
          "running": {
            "type": "array",
            "items": {
              "type": "string"
            },
            "description": "jobs with a run in flight in this process, sorted"
          },
          "breakerOpen": {
            "type": "boolean",
            "description": "the rem/deep LLM-session breaker is open for the current UTC sweep"
          },
          "unreadableLines": {
            "type": "integer",
            "minimum": 0,
            "description": "job ledger lines that could not be parsed"
          },
          "lastRuns": {
            "type": "object",
            "description": "latest finished run per job name; jobs that never ran are absent",
            "additionalProperties": {
              "type": "object",
              "additionalProperties": false,
              "required": [
                "outcome",
                "finishedAt"
              ],
              "properties": {
                "outcome": {
                  "$ref": "#/$defs/JobOutcome"
                },
                "reason": {
                  "type": "string"
                },
                "finishedAt": {
                  "type": "integer"
                }
              }
            }
          }
        }
      }
    }
  }
}
```

### `ModelStatus`

```json
{
  "description": "One model's readiness as the engine reports it (E4). `loading` has `checkedAt: null`; after a completed probe the state stays `ready`/`failed` and a running re-probe shows `warming: true`. `error` only when `failed`. `id`: the embedder's model name or the reranker's provider; null when unknown.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "state",
    "warming",
    "checkedAt",
    "id"
  ],
  "properties": {
    "state": {
      "enum": [
        "loading",
        "ready",
        "failed",
        "disabled"
      ]
    },
    "warming": {
      "type": "boolean"
    },
    "checkedAt": {
      "type": [
        "integer",
        "null"
      ],
      "description": "epoch ms of the completed probe that set `state`"
    },
    "error": {
      "type": "string"
    },
    "id": {
      "type": [
        "string",
        "null"
      ]
    }
  }
}
```

### `SharedMemoryStatus`

```json
{
  "description": "Whether explicit shared memory (share/proposals) is available on this platform (E4). \"fd-capability\": the Linux file-descriptor mode; \"verified-path\": the path-verified mode the engine uses on macOS and Windows (since engine E4.2); \"unavailable\": neither works here (`reason` says why).",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "supported",
    "mode"
  ],
  "properties": {
    "supported": {
      "type": "boolean"
    },
    "mode": {
      "enum": [
        "fd-capability",
        "verified-path",
        "unavailable"
      ]
    },
    "reason": {
      "type": "string"
    }
  }
}
```

### `CrashReason`

```json
{
  "description": "Experimental (1.3.0). The supervisor's crash-reason vocabulary (ADR-012 §10): `ChildStatus.process.reason` of a crashed child and `ChildStatus.lastExit.reason` take these values. `gave-up`: the child exited five times inside the give-up window and is not restarted on its own (its last exit is in `lastExit`); `manifest-invalid` and `api-version-unsupported` are module-only (B12). `engine-lock-held` (core only, added within 1.25.0 / RE-D172, additive under ADR-016 §2): the node engine is selected but run/engine.process.lock stayed held past the engine's orphan grace plus 5 s, so the core is not started beside a writing Rust engine until `daemon start`. A Rust engine's own exit 3 is `lock-held`, retried with backoff until it has lasted 660 s × the time scale, then crashed for good. Documentation: the fields stay plain strings.",
  "x-stability": "experimental",
  "x-since": "1.3.0",
  "enum": [
    "lock-held",
    "config-invalid",
    "engine-contract",
    "ready-timeout",
    "adopted-exit",
    "manifest-invalid",
    "api-version-unsupported",
    "gave-up",
    "engine-lock-held",
    "none"
  ]
}
```

### `ChildStatus`

```json
{
  "description": "One supervised child process as the supervisor sees it. A crashed child's `process.reason` and `lastExit.reason` are $defs/CrashReason values.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "role",
    "process",
    "pid",
    "instanceId",
    "adopted",
    "restarts",
    "lastExit",
    "nextRestartAt"
  ],
  "properties": {
    "role": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9-]{0,63}$"
    },
    "process": {
      "$ref": "#/$defs/ProcessState"
    },
    "pid": {
      "type": [
        "integer",
        "null"
      ]
    },
    "instanceId": {
      "type": [
        "string",
        "null"
      ]
    },
    "adopted": {
      "type": "boolean",
      "description": "true when the supervisor adopted a running child instead of spawning it"
    },
    "restarts": {
      "type": "integer",
      "minimum": 0
    },
    "lastExit": {
      "oneOf": [
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "code",
            "signal",
            "at",
            "reason"
          ],
          "properties": {
            "code": {
              "type": [
                "integer",
                "null"
              ]
            },
            "signal": {
              "type": [
                "string",
                "null"
              ]
            },
            "at": {
              "type": "integer"
            },
            "reason": {
              "type": [
                "string",
                "null"
              ]
            }
          }
        },
        {
          "type": "null"
        }
      ]
    },
    "nextRestartAt": {
      "type": [
        "integer",
        "null"
      ],
      "description": "epoch ms of the scheduled restart; null when none is scheduled"
    },
    "kind": {
      "enum": [
        "core",
        "module",
        "api",
        "tools",
        "engine"
      ],
      "description": "Experimental (1.3.0). Whether the child is Core, HTTP API, an installable module, the native tools service (since 1.15.0 / D120 H1-1), or the native Rust engine (`engine`, added within 1.25.0 / RE-D172: present only while engine.implementation is rust, listed right after the core; a new enum member in a result is additive under ADR-016 §2, so the RPC version stays 1.25.0); absent from supervisors before 1.3.0."
    }
  }
}
```

### `ModuleState`

```json
{
  "description": "Experimental (1.3.0). A module child's health as the supervisor sees it (module.watch, module.state): its name, its ChildStatus process state, and its pid and instance id while a process runs.",
  "x-stability": "experimental",
  "x-since": "1.3.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "process",
    "pid",
    "instanceId"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9-]{0,63}$"
    },
    "process": {
      "$ref": "#/$defs/ProcessState"
    },
    "pid": {
      "type": [
        "integer",
        "null"
      ]
    },
    "instanceId": {
      "type": [
        "string",
        "null"
      ]
    }
  }
}
```

### `ModuleStatus`

```json
{
  "description": "Experimental (1.3.0). A module process's own status (module.status, module.adopt): its process state, its manifest identity, and its link to the core.",
  "x-stability": "experimental",
  "x-since": "1.3.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "process",
    "name",
    "version",
    "apiVersion",
    "instanceId",
    "pid",
    "uptimeMs",
    "core"
  ],
  "properties": {
    "process": {
      "$ref": "#/$defs/ProcessState"
    },
    "name": {
      "type": "string",
      "pattern": "^[a-z][a-z0-9-]{0,62}$"
    },
    "version": {
      "type": "string"
    },
    "apiVersion": {
      "type": "string"
    },
    "instanceId": {
      "type": "string"
    },
    "pid": {
      "type": "integer"
    },
    "uptimeMs": {
      "type": "integer",
      "minimum": 0
    },
    "core": {
      "enum": [
        "connected",
        "reconnecting",
        "not-needed"
      ],
      "description": "connected or reconnecting when the manifest needs the core; not-needed otherwise"
    },
    "detail": {
      "type": "object",
      "description": "what the module reports about itself (ModuleContext.setDetail)"
    }
  }
}
```

### `ModuleListEntry`

```json
{
  "description": "Experimental (1.3.0). One installed module (module.list, B14): its manifest identity (null fields when the manifest is invalid), whether modules.<name>.enabled lets it run, why it cannot start (manifest errors, a needs-cycle, an unresolved need, an unsupported apiVersion), its child while a supervisor runs it (null without a supervisor or before it has a slot), and the last module.status detail the supervisor polled (null when none).",
  "x-stability": "experimental",
  "x-since": "1.3.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "version",
    "apiVersion",
    "priority",
    "band",
    "scope",
    "provides",
    "consumes",
    "needs",
    "enabled",
    "errors",
    "child"
  ],
  "properties": {
    "name": {
      "type": "string",
      "minLength": 1
    },
    "version": {
      "type": [
        "string",
        "null"
      ]
    },
    "apiVersion": {
      "type": [
        "string",
        "null"
      ]
    },
    "priority": {
      "type": [
        "integer",
        "null"
      ]
    },
    "band": {
      "type": [
        "string",
        "null"
      ]
    },
    "scope": {
      "type": [
        "string",
        "null"
      ]
    },
    "provides": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "consumes": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "needs": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "enabled": {
      "type": "boolean"
    },
    "errors": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "child": {
      "oneOf": [
        {
          "$ref": "#/$defs/ChildStatus"
        },
        {
          "type": "null"
        }
      ]
    },
    "detail": {
      "type": [
        "object",
        "null"
      ]
    },
    "availableVersion": {
      "type": "string"
    },
    "updateBlockedReason": {
      "type": "string",
      "enum": [
        "minFromVersion",
        "signature"
      ]
    },
    "feedCheckedAt": {
      "type": "string",
      "format": "date-time"
    }
  }
}
```

### `ModuleGraph`

```json
{
  "description": "Experimental (1.3.0). The module dependency graph (module.graph, spec §6.6): the core node first, then every installed module (valid: false with null fields for an invalid manifest); needs-edges and consumes-edges (with the capability); the needs-cycles (members sorted); and what does not resolve (a needs naming a missing or invalid module, a consumes without a provider).",
  "x-stability": "experimental",
  "x-since": "1.3.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "nodes",
    "edges",
    "cycles",
    "unresolved"
  ],
  "properties": {
    "nodes": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "name",
          "version",
          "priority",
          "band",
          "scope",
          "extensionPoints",
          "valid"
        ],
        "properties": {
          "name": {
            "type": "string"
          },
          "version": {
            "type": [
              "string",
              "null"
            ]
          },
          "priority": {
            "type": [
              "integer",
              "null"
            ]
          },
          "band": {
            "type": [
              "string",
              "null"
            ]
          },
          "scope": {
            "type": [
              "string",
              "null"
            ]
          },
          "extensionPoints": {
            "type": "object",
            "additionalProperties": {
              "enum": [
                "chain",
                "collect"
              ]
            }
          },
          "valid": {
            "type": "boolean"
          }
        }
      }
    },
    "edges": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "from",
          "to",
          "kind"
        ],
        "properties": {
          "from": {
            "type": "string"
          },
          "to": {
            "type": "string"
          },
          "kind": {
            "enum": [
              "needs",
              "consumes"
            ]
          },
          "capability": {
            "type": "string"
          }
        }
      }
    },
    "cycles": {
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "string"
        }
      }
    },
    "unresolved": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "from",
          "kind"
        ],
        "properties": {
          "from": {
            "type": "string"
          },
          "kind": {
            "enum": [
              "needs",
              "consumes"
            ]
          },
          "name": {
            "type": "string"
          },
          "capability": {
            "type": "string"
          }
        }
      }
    }
  }
}
```

### `JobTrigger`

```json
{
  "enum": [
    "cron",
    "manual",
    "harness",
    "capture",
    "unknown"
  ]
}
```

### `JobOutcome`

```json
{
  "enum": [
    "completed",
    "skipped",
    "incomplete",
    "failed",
    "abandoned"
  ]
}
```

### `JobRun`

```json
{
  "type": "object",
  "additionalProperties": true,
  "required": [
    "runId",
    "job",
    "agentId",
    "trigger",
    "startedAt",
    "finishedAt",
    "durationMs",
    "outcome",
    "attempt"
  ],
  "properties": {
    "runId": {
      "type": "string"
    },
    "job": {
      "type": "string"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "trigger": {
      "$ref": "#/$defs/JobTrigger"
    },
    "startedAt": {
      "type": "integer"
    },
    "finishedAt": {
      "type": "integer"
    },
    "durationMs": {
      "type": "integer"
    },
    "outcome": {
      "$ref": "#/$defs/JobOutcome"
    },
    "reason": {
      "type": "string"
    },
    "attempt": {
      "type": "integer"
    }
  }
}
```

### `SystemJobRun`

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "job",
    "kind",
    "trigger",
    "startedAt",
    "finishedAt",
    "durationMs",
    "outcome",
    "attempt"
  ],
  "properties": {
    "runId": {
      "type": "string"
    },
    "job": {
      "type": "string"
    },
    "kind": {
      "const": "system"
    },
    "trigger": {
      "$ref": "#/$defs/JobTrigger"
    },
    "startedAt": {
      "type": "integer"
    },
    "finishedAt": {
      "type": "integer"
    },
    "durationMs": {
      "type": "integer"
    },
    "outcome": {
      "$ref": "#/$defs/JobOutcome"
    },
    "reason": {
      "type": "string"
    },
    "runningRunId": {
      "type": "string"
    },
    "attempt": {
      "type": "integer"
    },
    "args": {
      "type": "object"
    }
  }
}
```

### `DreamPhase`

```json
{
  "enum": [
    "light",
    "rem",
    "deep"
  ]
}
```

### `DreamOutcome`

```json
{
  "enum": [
    "completed",
    "skipped",
    "failed",
    "aborted"
  ]
}
```

### `DreamTrigger`

```json
{
  "enum": [
    "cron",
    "importance",
    "manual",
    "catchup"
  ]
}
```

### `DreamRun`

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "description": "One row of the dream run ledger (ADR-009 dream_run). outcome is null while the run is open; every outcome other than completed carries a reason.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "agentId",
    "phase",
    "jobId",
    "idempotencyKey",
    "claimed",
    "trigger",
    "startedAt",
    "outcome",
    "reason",
    "counts"
  ],
  "properties": {
    "runId": {
      "type": "string"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "phase": {
      "$ref": "#/$defs/DreamPhase"
    },
    "jobId": {
      "type": "string"
    },
    "partition": {
      "type": [
        "string",
        "null"
      ]
    },
    "idempotencyKey": {
      "type": "string"
    },
    "claimed": {
      "type": "boolean",
      "description": "True when this run holds the key that makes a rerun over the same corpus and window an idempotent skip."
    },
    "trigger": {
      "$ref": "#/$defs/DreamTrigger"
    },
    "scheduledFor": {
      "type": [
        "integer",
        "null"
      ]
    },
    "startedAt": {
      "type": "integer"
    },
    "finishedAt": {
      "type": [
        "integer",
        "null"
      ]
    },
    "durationMs": {
      "type": [
        "integer",
        "null"
      ]
    },
    "outcome": {
      "oneOf": [
        {
          "$ref": "#/$defs/DreamOutcome"
        },
        {
          "type": "null"
        }
      ]
    },
    "reason": {
      "type": [
        "string",
        "null"
      ]
    },
    "counts": {
      "type": "object",
      "additionalProperties": {
        "type": "integer"
      }
    },
    "tokensIn": {
      "type": [
        "integer",
        "null"
      ]
    },
    "tokensOut": {
      "type": [
        "integer",
        "null"
      ]
    },
    "logPath": {
      "type": [
        "string",
        "null"
      ]
    },
    "error": {
      "oneOf": [
        {
          "type": "null"
        },
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "message"
          ],
          "properties": {
            "message": {
              "type": "string"
            },
            "name": {
              "type": "string"
            }
          }
        }
      ]
    }
  }
}
```

### `DreamSchedule`

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "phase",
    "cron",
    "timezone",
    "enabled",
    "staggerOffsetS",
    "nextRunAt"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "phase": {
      "$ref": "#/$defs/DreamPhase"
    },
    "cron": {
      "type": "string"
    },
    "timezone": {
      "type": "string",
      "description": "IANA zone, stored explicitly."
    },
    "enabled": {
      "type": "boolean"
    },
    "staggerOffsetS": {
      "type": "integer",
      "minimum": 0
    },
    "nextRunAt": {
      "type": [
        "integer",
        "null"
      ]
    }
  }
}
```

### `EngineDreamSchedulePlan`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "cron",
    "timezone",
    "enabled",
    "nextRunAt"
  ],
  "properties": {
    "cron": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256,
      "pattern": "^[^\\u0000-\\u001f\\u007f-\\u009f]+$"
    },
    "timezone": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128,
      "pattern": "^[^\\u0000-\\u001f\\u007f-\\u009f]+$"
    },
    "enabled": {
      "type": "boolean"
    },
    "nextRunAt": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0,
      "maximum": 9007199254740991
    }
  }
}
```

### `EngineDreamPhaseStatus`

```json
{
  "x-stability": "experimental",
  "x-since": "1.28.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "phase",
    "enabled",
    "cron",
    "timezone",
    "staggerOffsetS",
    "nextRunAt",
    "lastRun",
    "breaker",
    "importance"
  ],
  "properties": {
    "phase": {
      "$ref": "#/$defs/DreamPhase"
    },
    "enabled": {
      "type": "boolean"
    },
    "cron": {
      "type": "string"
    },
    "timezone": {
      "type": "string"
    },
    "staggerOffsetS": {
      "type": "integer"
    },
    "nextRunAt": {
      "type": [
        "integer",
        "null"
      ]
    },
    "lastRun": {
      "oneOf": [
        {
          "$ref": "#/$defs/DreamRun"
        },
        {
          "type": "null"
        }
      ]
    },
    "breaker": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "state",
        "until",
        "reason"
      ],
      "properties": {
        "state": {
          "enum": [
            "closed",
            "open"
          ]
        },
        "until": {
          "type": [
            "integer",
            "null"
          ]
        },
        "reason": {
          "type": [
            "string",
            "null"
          ]
        }
      }
    },
    "importance": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "accumulated",
        "capturesSinceRun"
      ],
      "properties": {
        "accumulated": {
          "type": "number"
        },
        "capturesSinceRun": {
          "type": "integer"
        }
      }
    }
  }
}
```

### `EngineDreamsStatusAgent`

```json
{
  "x-stability": "experimental",
  "x-since": "1.28.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agentId",
    "phases"
  ],
  "properties": {
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "phases": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/EngineDreamPhaseStatus"
      }
    }
  }
}
```

### `DreamPhaseStatus`

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "phase",
    "enabled",
    "cron",
    "timezone",
    "staggerOffsetS",
    "nextRunAt",
    "running",
    "lastRun",
    "breaker",
    "importance"
  ],
  "properties": {
    "phase": {
      "$ref": "#/$defs/DreamPhase"
    },
    "enabled": {
      "type": "boolean"
    },
    "cron": {
      "type": "string"
    },
    "timezone": {
      "type": "string"
    },
    "staggerOffsetS": {
      "type": "integer"
    },
    "nextRunAt": {
      "type": [
        "integer",
        "null"
      ]
    },
    "running": {
      "type": "boolean"
    },
    "lastRun": {
      "oneOf": [
        {
          "$ref": "#/$defs/DreamRun"
        },
        {
          "type": "null"
        }
      ]
    },
    "breaker": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "state",
        "until",
        "reason",
        "sessionsUsed",
        "limit"
      ],
      "properties": {
        "state": {
          "enum": [
            "closed",
            "open"
          ]
        },
        "until": {
          "type": [
            "integer",
            "null"
          ]
        },
        "reason": {
          "type": [
            "string",
            "null"
          ]
        },
        "sessionsUsed": {
          "type": "integer"
        },
        "limit": {
          "type": "integer"
        }
      }
    },
    "importance": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "accumulated",
        "threshold",
        "capturesSinceRun",
        "minCorpus"
      ],
      "properties": {
        "accumulated": {
          "type": "number"
        },
        "threshold": {
          "type": "number"
        },
        "capturesSinceRun": {
          "type": "integer"
        },
        "minCorpus": {
          "type": "integer"
        }
      }
    }
  }
}
```

### `DreamPlan`

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "description": "What dreams.run with dryRun answers: the guard chain evaluated without a ledger row or an engine call.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "dryRun",
    "wouldRun",
    "reason",
    "jobs",
    "idempotencyKey",
    "counts"
  ],
  "properties": {
    "dryRun": {
      "const": true
    },
    "wouldRun": {
      "type": "boolean"
    },
    "reason": {
      "type": [
        "string",
        "null"
      ]
    },
    "jobs": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "idempotencyKey": {
      "type": "string"
    },
    "counts": {
      "type": "object",
      "additionalProperties": {
        "type": "integer"
      }
    }
  }
}
```

### `Stability`

```json
{
  "type": "string",
  "enum": [
    "experimental",
    "stable"
  ]
}
```

### `Deprecation`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "since",
    "removeAfter",
    "replacement"
  ],
  "properties": {
    "since": {
      "type": "string"
    },
    "removeAfter": {
      "type": "string",
      "format": "date"
    },
    "replacement": {
      "type": "string"
    }
  }
}
```

### `CapabilityEntry`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "stability",
    "since"
  ],
  "properties": {
    "stability": {
      "$ref": "#/$defs/Stability"
    },
    "since": {
      "type": "string"
    },
    "deprecated": {
      "$ref": "#/$defs/Deprecation"
    }
  }
}
```

### `Capabilities`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "methods",
    "notifications",
    "extensionPoints",
    "features"
  ],
  "properties": {
    "methods": {
      "type": "object",
      "additionalProperties": {
        "$ref": "#/$defs/CapabilityEntry"
      }
    },
    "notifications": {
      "type": "object",
      "additionalProperties": {
        "$ref": "#/$defs/CapabilityEntry"
      }
    },
    "extensionPoints": {
      "type": "object",
      "additionalProperties": {
        "$ref": "#/$defs/CapabilityEntry"
      }
    },
    "features": {
      "type": "array",
      "items": {
        "type": "string"
      },
      "uniqueItems": true
    }
  }
}
```

### `JournalLine`

```json
{
  "description": "One line of state/journal/<agentId>.jsonl, written by the CLI when the core is unavailable, replayed by the core at start.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "v",
    "id",
    "at",
    "agentId",
    "caller",
    "messages"
  ],
  "properties": {
    "v": {
      "const": 1
    },
    "id": {
      "type": "string",
      "format": "uuid"
    },
    "at": {
      "type": "integer"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "sessionKey": {
      "$ref": "#/$defs/SessionKey"
    },
    "caller": {
      "$ref": "#/$defs/CallerIdentity"
    },
    "messages": {
      "type": "array",
      "minItems": 1,
      "items": {
        "$ref": "#/$defs/Message"
      }
    }
  }
}
```

### `ExtAuthMethod`

```json
{
  "description": "Human-selected MCP login ladder method (M-A8).",
  "x-stability": "experimental",
  "x-since": "1.8.0",
  "enum": [
    "device_code",
    "loopback_pkce",
    "loopback_ssh",
    "paste_callback"
  ]
}
```

### `ExtAuthAttempt`

```json
{
  "description": "One person's bounded extension sign-in interaction. Credentials, verifiers and callback codes are never returned.",
  "x-stability": "experimental",
  "x-since": "1.8.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "attemptId",
    "name",
    "status",
    "expiresAt"
  ],
  "properties": {
    "attemptId": {
      "type": "string",
      "format": "uuid"
    },
    "name": {
      "type": "string"
    },
    "status": {
      "enum": [
        "starting",
        "awaiting-callback",
        "awaiting-device",
        "authorized",
        "failed",
        "cancelled",
        "expired"
      ]
    },
    "expiresAt": {
      "type": "integer",
      "minimum": 0
    },
    "method": {
      "$ref": "#/$defs/ExtAuthMethod"
    },
    "authorizationUrl": {
      "type": "string",
      "maxLength": 16384,
      "format": "uri"
    },
    "redirectUri": {
      "type": "string",
      "maxLength": 2048,
      "format": "uri"
    },
    "sshHint": {
      "type": "string",
      "maxLength": 4096
    },
    "device": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "userCode",
        "verificationUri"
      ],
      "properties": {
        "userCode": {
          "type": "string",
          "maxLength": 2048
        },
        "verificationUri": {
          "type": "string",
          "format": "uri",
          "maxLength": 4096
        },
        "verificationUriComplete": {
          "type": "string",
          "format": "uri",
          "maxLength": 8192
        }
      }
    }
  }
}
```

### `ExtKind`

```json
{
  "description": "Experimental (1.4.0). The kind of an extension: skill, module and channel since X1; mcp-server and bundle added in 1.7.0 (X2).",
  "x-stability": "experimental",
  "x-since": "1.4.0",
  "enum": [
    "skill",
    "module",
    "channel",
    "mcp-server",
    "bundle"
  ]
}
```

### `ExtOverlay`

```json
{
  "description": "Experimental (1.4.0). A derived condition shown instead of the plain state; it never changes the configuration: `needs-setup` (a required secret slot is unfilled), `tampered` (installed files differ from state.json), `revoked` (a revocation matches), `incompatible` (compat no longer holds), `error` (an item in an error state, e.g. a module that gave up, spec 6.2).",
  "x-stability": "experimental",
  "x-since": "1.4.0",
  "enum": [
    "needs-setup",
    "incompatible",
    "revoked",
    "tampered",
    "error"
  ]
}
```

### `ExtTrustTier`

```json
{
  "description": "Experimental (1.4.0). Where an item stands on trust: release (bundled with a release), first-party (signed by a pinned key), unknown-signer (signed by a key the harness does not trust), unsigned, imported (from a skills import) or dev (a local module directory).",
  "x-stability": "experimental",
  "x-since": "1.4.0",
  "enum": [
    "release",
    "first-party",
    "unknown-signer",
    "unsigned",
    "imported",
    "dev"
  ]
}
```

### `ExtAgents`

```json
{
  "description": "Experimental (1.4.0). `\"all\"` or the agents an item is enabled for.",
  "x-stability": "experimental",
  "x-since": "1.4.0",
  "oneOf": [
    {
      "const": "all"
    },
    {
      "type": "array",
      "items": {
        "$ref": "#/$defs/AgentId"
      }
    }
  ]
}
```

### `ExtScript`

```json
{
  "description": "Experimental (1.4.0). One executable file of a package: its path inside the package, its size in bytes, and its first line when it starts with a shebang.",
  "x-stability": "experimental",
  "x-since": "1.4.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "path",
    "size"
  ],
  "properties": {
    "path": {
      "type": "string"
    },
    "size": {
      "type": "integer",
      "minimum": 0
    },
    "firstLine": {
      "type": "string"
    },
    "license": {
      "type": "string",
      "description": "Since 1.7.0: executable-specific licence when declared; otherwise the package licence applies."
    }
  }
}
```

### `ExtTrust`

```json
{
  "description": "Experimental (1.4.0). The trust verdict of a package: the tier, the signing key id when a signature was present, and the label of the trusted key that verified it.",
  "x-stability": "experimental",
  "x-since": "1.4.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "tier"
  ],
  "properties": {
    "tier": {
      "$ref": "#/$defs/ExtTrustTier"
    },
    "keyId": {
      "type": "string"
    },
    "label": {
      "type": "string"
    },
    "subject": {
      "type": "string",
      "description": "Since 1.7.0: certificate subject when the package carries an X.509 signer."
    }
  }
}
```

### `ExtItem`

```json
{
  "description": "Experimental (1.4.0). One installed extension (ext.list, ext.watch): name, package id (null without a package), kind, version, source (file, bundled, local, ...), trust tier, plain state, derived overlays, whether it is enabled at all, and the agents that effectively have it (skills; \"all\" for modules and channels).",
  "x-stability": "experimental",
  "x-since": "1.4.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "id",
    "kind",
    "version",
    "source",
    "trust",
    "state",
    "overlays",
    "enabled",
    "agents"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "id": {
      "type": [
        "string",
        "null"
      ]
    },
    "kind": {
      "$ref": "#/$defs/ExtKind"
    },
    "version": {
      "type": "string"
    },
    "source": {
      "type": "string"
    },
    "trust": {
      "$ref": "#/$defs/ExtTrustTier"
    },
    "state": {
      "enum": [
        "installed",
        "enabled"
      ]
    },
    "overlays": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ExtOverlay"
      }
    },
    "enabled": {
      "type": "boolean"
    },
    "agents": {
      "$ref": "#/$defs/ExtAgents"
    },
    "integrity": {
      "enum": [
        "ok",
        "tampered",
        "unchecked"
      ]
    },
    "partial": {
      "type": "boolean"
    },
    "members": {
      "type": "array",
      "maxItems": 256,
      "items": {
        "$ref": "#/$defs/ExtBundleMember"
      }
    }
  }
}
```

### `ExtDetail`

```json
{
  "description": "Experimental (1.4.0). ext.show: the item, its manifest, capabilities and scripts, the trust verdict, a files summary, the extensions that depend on it, and its trash entries.",
  "x-stability": "experimental",
  "x-since": "1.4.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "item",
    "manifest",
    "capabilities",
    "scripts",
    "trust",
    "files",
    "dependents",
    "trash"
  ],
  "properties": {
    "item": {
      "$ref": "#/$defs/ExtItem"
    },
    "manifest": {
      "type": [
        "object",
        "null"
      ]
    },
    "capabilities": {
      "type": "object"
    },
    "scripts": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ExtScript"
      }
    },
    "trust": {
      "$ref": "#/$defs/ExtTrust"
    },
    "files": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "count",
        "bytes"
      ],
      "properties": {
        "count": {
          "type": "integer",
          "minimum": 0
        },
        "bytes": {
          "type": "integer",
          "minimum": 0
        }
      }
    },
    "dependents": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "trash": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "trashId",
          "version",
          "removedAt"
        ],
        "properties": {
          "trashId": {
            "type": "string"
          },
          "version": {
            "type": "string"
          },
          "removedAt": {
            "type": "string",
            "format": "date-time"
          }
        }
      }
    },
    "members": {
      "type": "array",
      "maxItems": 256,
      "items": {
        "$ref": "#/$defs/ExtBundleMember"
      }
    },
    "memberInspections": {
      "type": "array",
      "maxItems": 256,
      "items": {
        "$ref": "#/$defs/ExtBundleMemberInspection"
      }
    },
    "consentSha256": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$",
      "description": "Since 1.7.0: installed bundle consent revision, binding the parent archive and selected member identities, digests, trust and declared rights."
    }
  }
}
```

### `ExtInspection`

```json
{
  "description": "Experimental (1.4.0). ext.inspect (spec 10.2): the id to install with and its expiry (RFC 3339 UTC), the package sha256, the manifest, the trust verdict, the checks (pass, warn or fail), the declared capabilities, the executable files, the requirements, and what an install would replace (with the capability changes).",
  "x-stability": "experimental",
  "x-since": "1.4.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "inspectionId",
    "expiresAt",
    "sha256",
    "manifest",
    "trust",
    "checks",
    "capabilities",
    "scripts",
    "requires"
  ],
  "properties": {
    "inspectionId": {
      "type": "string"
    },
    "expiresAt": {
      "type": "string",
      "format": "date-time"
    },
    "sha256": {
      "type": "string",
      "pattern": "^[0-9a-f]{64}$"
    },
    "manifest": {
      "type": "object"
    },
    "trust": {
      "$ref": "#/$defs/ExtTrust"
    },
    "checks": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "status",
          "detail"
        ],
        "properties": {
          "id": {
            "type": "string"
          },
          "status": {
            "enum": [
              "pass",
              "warn",
              "fail"
            ]
          },
          "detail": {
            "type": "string"
          }
        }
      }
    },
    "capabilities": {
      "type": "object"
    },
    "scripts": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ExtScript"
      }
    },
    "requires": {
      "type": "object"
    },
    "replaces": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "version",
        "capabilityDiff"
      ],
      "properties": {
        "version": {
          "type": "string"
        },
        "capabilityDiff": {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "changed"
          ],
          "properties": {
            "changed": {
              "type": "array",
              "items": {
                "type": "string"
              }
            }
          }
        }
      }
    },
    "members": {
      "type": "array",
      "maxItems": 256,
      "items": {
        "$ref": "#/$defs/ExtBundleMemberInspection"
      }
    }
  }
}
```

### `ImportFamily`

```json
{
  "type": "string",
  "minLength": 1,
  "maxLength": 64,
  "pattern": "^[a-z][a-z0-9-]{0,63}$",
  "description": "Source catalog identifier; the importer validates membership in its supported source catalog."
}
```

### `ImportSource`

```json
{
  "oneOf": [
    {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "kind",
        "family"
      ],
      "properties": {
        "kind": {
          "const": "auto"
        },
        "family": {
          "$ref": "#/$defs/ImportFamily"
        }
      }
    },
    {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "kind",
        "family",
        "path"
      ],
      "properties": {
        "kind": {
          "const": "path"
        },
        "family": {
          "$ref": "#/$defs/ImportFamily"
        },
        "path": {
          "type": "string",
          "minLength": 1,
          "maxLength": 4096
        },
        "profile": {
          "type": "string",
          "minLength": 1,
          "maxLength": 256
        }
      }
    },
    {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "kind",
        "family",
        "distro",
        "path"
      ],
      "properties": {
        "kind": {
          "const": "wsl"
        },
        "family": {
          "$ref": "#/$defs/ImportFamily"
        },
        "distro": {
          "type": "string",
          "minLength": 1,
          "maxLength": 256
        },
        "path": {
          "type": "string",
          "minLength": 1,
          "maxLength": 4096
        },
        "probeStopped": {
          "type": "boolean"
        }
      }
    },
    {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "kind",
        "family",
        "connectionId",
        "path"
      ],
      "properties": {
        "kind": {
          "const": "ssh"
        },
        "family": {
          "$ref": "#/$defs/ImportFamily"
        },
        "connectionId": {
          "type": "string",
          "minLength": 1,
          "maxLength": 64,
          "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
        },
        "path": {
          "type": "string",
          "minLength": 1,
          "maxLength": 4096
        },
        "profile": {
          "type": "string",
          "minLength": 1,
          "maxLength": 256
        }
      }
    },
    {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "kind",
        "family",
        "snapshotId"
      ],
      "properties": {
        "kind": {
          "const": "snapshot"
        },
        "family": {
          "$ref": "#/$defs/ImportFamily"
        },
        "snapshotId": {
          "type": "string",
          "minLength": 1,
          "maxLength": 43,
          "pattern": "^[A-Za-z0-9_-]{43}$"
        },
        "profile": {
          "type": "string",
          "minLength": 1,
          "maxLength": 256
        }
      }
    }
  ]
}
```

### `ImportCounts`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "agents",
    "skills",
    "memories",
    "stores",
    "channels",
    "extensions",
    "secrets"
  ],
  "properties": {
    "agents": {
      "type": "integer",
      "minimum": 0
    },
    "skills": {
      "type": "integer",
      "minimum": 0
    },
    "memories": {
      "type": "integer",
      "minimum": 0
    },
    "stores": {
      "type": "integer",
      "minimum": 0
    },
    "channels": {
      "type": "integer",
      "minimum": 0
    },
    "extensions": {
      "type": "integer",
      "minimum": 0
    },
    "secrets": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

### `ImportIssue`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "code",
    "reason"
  ],
  "properties": {
    "code": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "reason": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "entity": {
      "type": "string",
      "enum": [
        "agent",
        "skill",
        "memory",
        "store",
        "config",
        "secret",
        "extension"
      ]
    },
    "itemId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    }
  }
}
```

### `ImportConflict`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "entity",
    "itemId",
    "choices"
  ],
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "entity": {
      "type": "string",
      "enum": [
        "agent",
        "skill",
        "memory",
        "store",
        "config",
        "secret",
        "extension"
      ]
    },
    "itemId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "choices": {
      "type": "array",
      "maxItems": 3,
      "items": {
        "type": "string",
        "enum": [
          "skip",
          "rename",
          "replace"
        ]
      },
      "minItems": 1,
      "uniqueItems": true
    }
  }
}
```

### `ImportRunState`

```json
{
  "type": "string",
  "enum": [
    "queued",
    "stopping-core",
    "snapshotting",
    "applying",
    "rolling-back",
    "restarting-core",
    "completed",
    "aborted",
    "failed"
  ]
}
```

### `ImportProgress`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "phase",
    "completed"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "phase": {
      "type": "string",
      "enum": [
        "detect",
        "plan",
        "preflight",
        "snapshot",
        "apply",
        "rollback",
        "verify",
        "complete"
      ]
    },
    "completed": {
      "type": "integer",
      "minimum": 0
    },
    "total": {
      "type": "integer",
      "minimum": 0
    },
    "entity": {
      "type": "string",
      "enum": [
        "agent",
        "skill",
        "memory",
        "store",
        "config",
        "secret",
        "extension"
      ]
    }
  }
}
```

### `ImportRun`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "runId",
    "planId",
    "sourceType",
    "state",
    "attempt",
    "createdAt",
    "updatedAt",
    "restored",
    "resumable",
    "rollbackAvailable"
  ],
  "properties": {
    "runId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "planId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "sourceType": {
      "$ref": "#/$defs/ImportFamily"
    },
    "state": {
      "$ref": "#/$defs/ImportRunState"
    },
    "attempt": {
      "type": "integer",
      "minimum": 1
    },
    "createdAt": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "format": "date-time"
    },
    "updatedAt": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "format": "date-time"
    },
    "progress": {
      "$ref": "#/$defs/ImportProgress"
    },
    "restored": {
      "type": "boolean"
    },
    "resumable": {
      "type": "boolean"
    },
    "rollbackAvailable": {
      "type": "boolean"
    },
    "error": {
      "$ref": "#/$defs/ImportIssue"
    },
    "report": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "schema",
        "sha256",
        "bytes"
      ],
      "properties": {
        "schema": {
          "type": "string",
          "minLength": 1,
          "maxLength": 256
        },
        "sha256": {
          "type": "string",
          "minLength": 1,
          "maxLength": 64,
          "pattern": "^[0-9a-f]{64}$"
        },
        "bytes": {
          "type": "integer",
          "minimum": 0
        }
      }
    }
  }
}
```

### `SshKeyStatus`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "configured"
  ],
  "properties": {
    "configured": {
      "type": "boolean"
    },
    "publicKey": {
      "type": "string",
      "maxLength": 512
    },
    "fingerprint": {
      "type": "string",
      "pattern": "^SHA256:[A-Za-z0-9+/]{43}$"
    },
    "instructions": {
      "type": "string",
      "maxLength": 2048
    }
  }
}
```

### `SshConnectionInput`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "host",
    "user",
    "roots"
  ],
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "host": {
      "type": "string",
      "minLength": 1,
      "maxLength": 253
    },
    "port": {
      "type": "integer",
      "minimum": 1,
      "maximum": 65535,
      "description": "SSH port. The server uses 22 when this field is omitted."
    },
    "user": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "roots": {
      "type": "array",
      "minItems": 1,
      "maxItems": 32,
      "uniqueItems": true,
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 4096
      }
    },
    "allowPrivate": {
      "type": "boolean",
      "description": "Explicit private-address consent for this connection. The server uses false when omitted."
    }
  }
}
```

### `SshConnection`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "host",
    "user",
    "roots",
    "port",
    "allowPrivate"
  ],
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "host": {
      "type": "string",
      "minLength": 1,
      "maxLength": 253
    },
    "port": {
      "type": "integer",
      "minimum": 1,
      "maximum": 65535,
      "default": 22
    },
    "user": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "roots": {
      "type": "array",
      "minItems": 1,
      "maxItems": 32,
      "uniqueItems": true,
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 4096
      }
    },
    "allowPrivate": {
      "type": "boolean",
      "default": false
    },
    "hostKey": {
      "type": "object",
      "additionalProperties": false,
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
      }
    }
  }
}
```

### `ExtBundleMemberInspection`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "kind",
    "version",
    "sha256",
    "optional",
    "manifest",
    "trust",
    "checks",
    "capabilities",
    "scripts",
    "requires"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "kind": {
      "type": "string",
      "enum": [
        "skill",
        "module",
        "channel",
        "mcp-server"
      ]
    },
    "version": {
      "type": "string"
    },
    "sha256": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "optional": {
      "type": "boolean"
    },
    "manifest": {
      "type": "object"
    },
    "trust": {
      "$ref": "#/$defs/ExtTrust"
    },
    "checks": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "status",
          "detail"
        ],
        "properties": {
          "id": {
            "type": "string"
          },
          "status": {
            "enum": [
              "pass",
              "warn",
              "fail"
            ]
          },
          "detail": {
            "type": "string"
          }
        }
      }
    },
    "capabilities": {
      "type": "object"
    },
    "scripts": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ExtScript"
      }
    },
    "requires": {
      "type": "object"
    },
    "replaces": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "version",
        "capabilityDiff"
      ],
      "properties": {
        "version": {
          "type": "string"
        },
        "capabilityDiff": {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "changed"
          ],
          "properties": {
            "changed": {
              "type": "array",
              "items": {
                "type": "string"
              }
            }
          }
        }
      }
    }
  }
}
```

### `ExtBundleMember`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "kind",
    "version",
    "sha256",
    "optional",
    "enabled",
    "agents"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9._-]{0,63}$"
    },
    "kind": {
      "type": "string",
      "enum": [
        "skill",
        "module",
        "channel",
        "mcp-server"
      ]
    },
    "version": {
      "type": "string"
    },
    "sha256": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "optional": {
      "type": "boolean"
    },
    "enabled": {
      "type": "boolean"
    },
    "agents": {
      "$ref": "#/$defs/ExtAgents"
    }
  }
}
```

### `ImportDetection`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sourceId",
    "sourceType",
    "sourceSha256",
    "expiresAt",
    "counts",
    "agents",
    "plugins",
    "mcpServers",
    "unsupported",
    "warnings"
  ],
  "properties": {
    "sourceId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 36,
      "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    },
    "sourceType": {
      "$ref": "#/$defs/ImportFamily"
    },
    "sourceSha256": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "pattern": "^[0-9a-f]{64}$"
    },
    "expiresAt": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64,
      "format": "date-time"
    },
    "counts": {
      "$ref": "#/$defs/ImportCounts"
    },
    "agents": {
      "type": "array",
      "maxItems": 10000,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "displayName",
          "hasPersona",
          "files",
          "skills",
          "plugins",
          "mcpServers",
          "stores",
          "channels"
        ],
        "properties": {
          "id": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          },
          "displayName": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          },
          "hasPersona": {
            "type": "boolean"
          },
          "files": {
            "type": "integer",
            "minimum": 0
          },
          "skills": {
            "type": "integer",
            "minimum": 0
          },
          "plugins": {
            "type": "integer",
            "minimum": 0
          },
          "mcpServers": {
            "type": "integer",
            "minimum": 0
          },
          "stores": {
            "type": "integer",
            "minimum": 0
          },
          "channels": {
            "type": "integer",
            "minimum": 0
          }
        }
      }
    },
    "plugins": {
      "type": "array",
      "maxItems": 10000,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "name",
          "classification",
          "reason"
        ],
        "properties": {
          "id": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          },
          "name": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          },
          "classification": {
            "type": "string",
            "enum": [
              "bridge-possible",
              "nonportable",
              "unknown"
            ]
          },
          "reason": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          }
        }
      }
    },
    "mcpServers": {
      "type": "array",
      "maxItems": 10000,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "name",
          "transport",
          "enabled",
          "needsSetup"
        ],
        "properties": {
          "id": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          },
          "name": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          },
          "transport": {
            "type": "string",
            "enum": [
              "stdio",
              "http"
            ]
          },
          "enabled": {
            "const": false
          },
          "needsSetup": {
            "type": "boolean"
          }
        }
      }
    },
    "stores": {
      "type": "array",
      "maxItems": 10000,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "displayName",
          "kind"
        ],
        "properties": {
          "id": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          },
          "displayName": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          },
          "kind": {
            "enum": [
              "agent",
              "shared"
            ]
          },
          "agentId": {
            "type": "string",
            "pattern": "^[a-f0-9]{64}$"
          },
          "rows": {
            "type": "integer",
            "minimum": 0
          },
          "sourceModelCandidate": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "model",
              "dimensions",
              "revision",
              "licence",
              "nonCommercial"
            ],
            "properties": {
              "model": {
                "type": "string",
                "minLength": 1,
                "maxLength": 256
              },
              "dimensions": {
                "type": "integer",
                "minimum": 1,
                "maximum": 16384
              },
              "revision": {
                "type": "string",
                "pattern": "^[a-f0-9]{40}$"
              },
              "licence": {
                "type": "string",
                "minLength": 1,
                "maxLength": 64
              },
              "nonCommercial": {
                "type": "boolean"
              }
            }
          }
        }
      }
    },
    "portability": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "unmapped"
      ],
      "properties": {
        "unmapped": {
          "type": "array",
          "maxItems": 256,
          "items": {
            "type": "object",
            "additionalProperties": false,
            "required": [
              "path",
              "kind",
              "reason"
            ],
            "properties": {
              "path": {
                "type": "string",
                "minLength": 1,
                "maxLength": 4096
              },
              "kind": {
                "enum": [
                  "workspace",
                  "store",
                  "skills"
                ]
              },
              "reason": {
                "enum": [
                  "env-var",
                  "foreign-path",
                  "drive-relative",
                  "home-unknown",
                  "outside-source-root"
                ]
              },
              "agentId": {
                "type": "string",
                "pattern": "^[a-f0-9]{64}$"
              }
            }
          }
        }
      }
    },
    "unsupported": {
      "type": "array",
      "maxItems": 2,
      "items": {
        "type": "string",
        "enum": [
          "cron",
          "sessions"
        ]
      },
      "uniqueItems": true
    },
    "warnings": {
      "type": "array",
      "maxItems": 10000,
      "items": {
        "$ref": "#/$defs/ImportIssue"
      }
    }
  }
}
```

### `ImportDiscovery`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "discovery",
    "candidates",
    "warnings"
  ],
  "properties": {
    "discovery": {
      "const": true
    },
    "candidates": {
      "type": "array",
      "maxItems": 256,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "source",
          "displayName"
        ],
        "properties": {
          "id": {
            "type": "string",
            "format": "uuid",
            "pattern": "^[0-9a-f-]{36}$"
          },
          "source": {
            "$ref": "#/$defs/ImportSource"
          },
          "displayName": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          }
        }
      }
    },
    "stores": {
      "type": "array",
      "maxItems": 256,
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "id",
          "displayName",
          "path"
        ],
        "properties": {
          "id": {
            "type": "string",
            "format": "uuid",
            "pattern": "^[0-9a-f-]{36}$"
          },
          "displayName": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          },
          "path": {
            "type": "string",
            "minLength": 1,
            "maxLength": 4096
          },
          "candidateId": {
            "type": "string",
            "format": "uuid",
            "pattern": "^[0-9a-f-]{36}$"
          }
        }
      }
    },
    "warnings": {
      "type": "array",
      "maxItems": 10000,
      "items": {
        "$ref": "#/$defs/ImportIssue"
      }
    }
  }
}
```

### `BudgetLimit`

```json
{
  "description": "Experimental (1.5.0). A budget limit. Bounds count the metric: input + output tokens (output includes reported reasoning tokens), generated images, or seconds of generated video.",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "scope",
    "period",
    "metric",
    "soft",
    "hard"
  ],
  "properties": {
    "scope": {
      "enum": [
        "global",
        "agent"
      ]
    },
    "agentId": {
      "type": "string"
    },
    "period": {
      "enum": [
        "day",
        "month"
      ]
    },
    "metric": {
      "enum": [
        "tokens",
        "images",
        "videoSeconds"
      ]
    },
    "soft": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    },
    "hard": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    }
  }
}
```

### `BudgetLimitState`

```json
{
  "description": "Experimental (1.5.0). A budget limit with its use in the current period and where that stands.",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "scope",
    "period",
    "metric",
    "soft",
    "hard",
    "used",
    "state"
  ],
  "properties": {
    "scope": {
      "enum": [
        "global",
        "agent"
      ]
    },
    "agentId": {
      "type": "string"
    },
    "period": {
      "enum": [
        "day",
        "month"
      ]
    },
    "metric": {
      "enum": [
        "tokens",
        "images",
        "videoSeconds"
      ]
    },
    "soft": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    },
    "hard": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    },
    "used": {
      "type": "integer",
      "minimum": 0
    },
    "state": {
      "enum": [
        "ok",
        "soft",
        "hard"
      ]
    }
  }
}
```

### `IdentityHandle`

```json
{
  "description": "Experimental (1.5.0). A channel handle. displayName is a label for people and is never matched on.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "channel",
    "accountId",
    "userId"
  ],
  "properties": {
    "channel": {
      "type": "string",
      "pattern": "^[a-z][a-z0-9._-]{0,31}$"
    },
    "accountId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "userId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "displayName": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

### `IdentityHuman`

```json
{
  "description": "Experimental (1.5.0). A human principal: an opaque UUIDv7 id, never reused.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "displayName",
    "createdAt"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "displayName": {
      "type": "string"
    },
    "createdAt": {
      "type": "integer",
      "description": "ms since the epoch"
    }
  }
}
```

### `IdentityLink`

```json
{
  "description": "Experimental (1.5.0). A channel identity linked to a human, with how it was proved and whether it was revoked. v1Principal is the engine's v1 principal of the handle (the read side of the union recall).",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "humanId",
    "channel",
    "accountId",
    "userId",
    "v1Principal",
    "proofMethod",
    "linkedAt",
    "linkedBy",
    "revokedAt",
    "revokedBy"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "humanId": {
      "type": "string"
    },
    "channel": {
      "type": "string"
    },
    "accountId": {
      "type": "string"
    },
    "userId": {
      "type": "string"
    },
    "displayName": {
      "type": "string"
    },
    "v1Principal": {
      "type": "string",
      "pattern": "^user:v1:[a-f0-9]{64}$"
    },
    "proofMethod": {
      "type": "string",
      "enum": [
        "pairing_code",
        "owner_manual",
        "signed_challenge"
      ]
    },
    "linkedAt": {
      "type": "integer"
    },
    "linkedBy": {
      "type": "string"
    },
    "revokedAt": {
      "type": [
        "integer",
        "null"
      ]
    },
    "revokedBy": {
      "type": [
        "string",
        "null"
      ]
    }
  }
}
```

### `IdentityHumanEntry`

```json
{
  "description": "Experimental (1.5.0). A human with its linked identities.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "displayName",
    "createdAt",
    "identities"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "displayName": {
      "type": "string"
    },
    "createdAt": {
      "type": "integer"
    },
    "identities": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/IdentityLink"
      }
    }
  }
}
```

### `IdentityPairingState`

```json
{
  "type": "string",
  "enum": [
    "pending",
    "claimed",
    "confirmed",
    "declined",
    "expired"
  ]
}
```

### `LogLevel`

```json
{
  "type": "string",
  "enum": [
    "trace",
    "debug",
    "info",
    "warn",
    "error",
    "fatal"
  ]
}
```

### `LogSourceKey`

```json
{
  "type": "string",
  "pattern": "^(harness|extension|provider|model|cli|channel|host|desktop|os)(:[a-z0-9][a-z0-9._@/-]{0,127})?$",
  "description": "`<kind>` or `<kind>:<id>` for logs.levels and filters."
}
```

### `LogStream`

```json
{
  "type": "string",
  "enum": [
    "diagnostic",
    "audit"
  ],
  "description": "diagnostic: logs/<role>.log (+ rotated copies); audit: logs/audit.log. payload.log is never served."
}
```

### `LogRecord`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "ts",
    "level",
    "component",
    "stream",
    "record"
  ],
  "properties": {
    "ts": {
      "type": "string",
      "description": "Normalised RFC 3339 UTC, millisecond precision (a legacy `at` field is normalised the same way)."
    },
    "level": {
      "oneOf": [
        {
          "$ref": "#/$defs/LogLevel"
        },
        {
          "type": "null"
        }
      ],
      "description": "null on the audit stream."
    },
    "component": {
      "type": "string",
      "description": "The file's role (core, supervisor, ...; audit for the audit stream)."
    },
    "stream": {
      "$ref": "#/$defs/LogStream"
    },
    "record": {
      "type": "object",
      "description": "The line as written, after reader-side redaction (D111 section 4): secret-looking keys and credential shapes are replaced by [REDACTED:<rule>]."
    }
  }
}
```

### `LogPage`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "records",
    "nextCursor",
    "corrupt",
    "scanned",
    "truncated"
  ],
  "properties": {
    "records": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/LogRecord"
      }
    },
    "nextCursor": {
      "type": [
        "string",
        "null"
      ],
      "description": "Opaque; send it back with the same filters. logs.query: null when nothing more lies in that direction. logs.tail: always set after the first call."
    },
    "corrupt": {
      "type": "integer",
      "minimum": 0,
      "description": "Lines looked at that were not a valid record (not JSON, no timestamp, bad level, over-long). Counted, never fatal; an unterminated last line is not counted, it is the writer's line in flight."
    },
    "scanned": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "files",
        "bytes"
      ],
      "properties": {
        "files": {
          "type": "integer",
          "minimum": 0
        },
        "bytes": {
          "type": "integer",
          "minimum": 0
        }
      }
    },
    "truncated": {
      "type": "boolean",
      "description": "The per-call scan budget ran out before the page was full; nextCursor continues from the last line looked at."
    }
  }
}
```

### `IdentityPairing`

```json
{
  "description": "Experimental (1.5.0). A pairing that still waits (a pending code, or a claim waiting for the owner). Never carries the code.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "humanId",
    "channel",
    "state",
    "createdAt",
    "expiresAt"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "humanId": {
      "type": "string"
    },
    "channel": {
      "type": "string"
    },
    "state": {
      "$ref": "#/$defs/IdentityPairingState"
    },
    "createdAt": {
      "type": "integer"
    },
    "expiresAt": {
      "type": "integer"
    },
    "claimedBy": {
      "$ref": "#/$defs/IdentityHandle"
    },
    "confirmBy": {
      "type": "integer"
    }
  }
}
```

### `SessionId`

```json
{
  "type": "string",
  "minLength": 1,
  "maxLength": 128
}
```

### `SessionKind`

```json
{
  "enum": [
    "direct",
    "card",
    "project",
    "channel",
    "acp"
  ]
}
```

### `MemoryMode`

```json
{
  "enum": [
    "remember",
    "incognito"
  ]
}
```

### `ChatReasoningChoice`

```json
{
  "description": "A chat's reasoning / thinking intensity on the harness scale (cheapest first), or default: send nothing and let the provider decide. Each attempt maps it onto the model's own levels (nearest supported) and wire parameter.",
  "x-stability": "experimental",
  "x-since": "1.7.0",
  "enum": [
    "default",
    "off",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh"
  ]
}
```

### `ChatModelOption`

```json
{
  "description": "One configured model profile a chat may pick, described by its primary model. A locked profile stays listed with selectable false and the reason (local-only: “Only local models” is on and a candidate is not local; unavailable: the catalog no longer lists the model).",
  "x-stability": "experimental",
  "x-since": "1.7.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "displayName",
    "provider",
    "model",
    "local",
    "selectable",
    "reasoning"
  ],
  "properties": {
    "name": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "displayName": {
      "type": "string",
      "maxLength": 512
    },
    "provider": {
      "type": "string",
      "maxLength": 128
    },
    "model": {
      "type": "string",
      "maxLength": 256
    },
    "local": {
      "type": "boolean"
    },
    "selectable": {
      "type": "boolean"
    },
    "disabledReason": {
      "enum": [
        "local-only",
        "unavailable",
        "context-too-small"
      ]
    },
    "reasoning": {
      "description": "What the primary model offers. kind none: no setting (the model reasons on its own or not at all). source: the provider's own model list (api), the curated table (table) or nothing known (unknown).",
      "type": "object",
      "additionalProperties": false,
      "required": [
        "kind",
        "levels",
        "source"
      ],
      "properties": {
        "kind": {
          "enum": [
            "none",
            "effort",
            "budget",
            "toggle"
          ]
        },
        "levels": {
          "type": "array",
          "maxItems": 6,
          "items": {
            "enum": [
              "off",
              "minimal",
              "low",
              "medium",
              "high",
              "xhigh"
            ]
          }
        },
        "default": {
          "enum": [
            "off",
            "minimal",
            "low",
            "medium",
            "high",
            "xhigh"
          ]
        },
        "source": {
          "enum": [
            "api",
            "table",
            "unknown"
          ]
        },
        "note": {
          "type": "string",
          "pattern": "^[a-z][a-z0-9-]{0,63}$"
        },
        "budgetTokens": {
          "type": "object",
          "additionalProperties": false,
          "properties": {
            "off": {
              "type": "integer",
              "minimum": 0
            },
            "minimal": {
              "type": "integer",
              "minimum": 0
            },
            "low": {
              "type": "integer",
              "minimum": 0
            },
            "medium": {
              "type": "integer",
              "minimum": 0
            },
            "high": {
              "type": "integer",
              "minimum": 0
            },
            "xhigh": {
              "type": "integer",
              "minimum": 0
            }
          }
        }
      }
    },
    "contextWindow": {
      "type": "integer",
      "minimum": 1,
      "description": "Smallest known context window among the profile candidates."
    }
  }
}
```

### `SessionRecord`

```json
{
  "description": "One session (M1b-2c, D92 §2.1). kind, agentId, owner scope and chatKey are immutable (I1). The overview adds owner, model/provider and usage metadata. Transcript access stays owner-scoped or explicitly audited through break-glass.",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "kind",
    "agentId",
    "scope",
    "chatKey",
    "title",
    "pinned",
    "memoryMode",
    "createdAt",
    "updatedAt",
    "lastTurnAt",
    "archivedAt",
    "turnCount"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/SessionId"
    },
    "kind": {
      "$ref": "#/$defs/SessionKind"
    },
    "agentId": {
      "$ref": "#/$defs/AgentId"
    },
    "scope": {
      "type": "string"
    },
    "chatKey": {
      "type": [
        "string",
        "null"
      ]
    },
    "title": {
      "type": "string"
    },
    "pinned": {
      "type": "boolean"
    },
    "memoryMode": {
      "$ref": "#/$defs/MemoryMode"
    },
    "createdAt": {
      "type": "integer"
    },
    "updatedAt": {
      "type": "integer"
    },
    "lastTurnAt": {
      "type": [
        "integer",
        "null"
      ]
    },
    "archivedAt": {
      "type": [
        "integer",
        "null"
      ]
    },
    "turnCount": {
      "type": "integer",
      "minimum": 0
    },
    "owner": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "model": {
      "type": [
        "string",
        "null"
      ]
    },
    "usage": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "inputTokens",
        "outputTokens"
      ],
      "properties": {
        "inputTokens": {
          "type": "integer",
          "minimum": 0
        },
        "outputTokens": {
          "type": "integer",
          "minimum": 0
        },
        "pendingCalls": {
          "type": "integer",
          "minimum": 0
        }
      }
    }
  }
}
```

### `SessionMessage`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "seq",
    "role",
    "text",
    "createdAt"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "seq": {
      "type": "integer"
    },
    "turnId": {
      "type": [
        "string",
        "null"
      ]
    },
    "role": {
      "enum": [
        "system",
        "user",
        "assistant",
        "tool"
      ]
    },
    "text": {
      "type": "string"
    },
    "createdAt": {
      "type": "integer"
    },
    "rewound": {
      "type": "boolean",
      "description": "Retained transcript message excluded from the active context by a rewind or an undone lesson."
    },
    "command": {
      "type": "boolean",
      "description": "Core-marked harness-command turn; retained for people but not an active rewind target."
    }
  }
}
```

### `SessionEventType`

```json
{
  "enum": [
    "turn.started",
    "delta",
    "tool.call",
    "tool.result",
    "turn.completed",
    "turn.failed",
    "session.model.changed",
    "decision.completed",
    "model.selected",
    "compaction.prune",
    "skills.selected",
    "session.rewind",
    "session.rewind.undone",
    "session.rewind.proposed"
  ]
}
```

### `SessionEvent`

```json
{
  "description": "One event of a session's ordered stream. seq is per session, starts at 1 and has no gaps; data's shape depends on type.",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "sessionId",
    "seq",
    "turnId",
    "type",
    "data",
    "at"
  ],
  "properties": {
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "seq": {
      "type": "integer",
      "minimum": 1
    },
    "turnId": {
      "type": [
        "string",
        "null"
      ]
    },
    "type": {
      "$ref": "#/$defs/SessionEventType"
    },
    "data": {
      "type": "object"
    },
    "at": {
      "type": "integer"
    }
  }
}
```

### `RestartPlan`

```json
{
  "description": "Experimental (1.3.0). A restart plan (ADR-013 §3): the changed live keys, whether the core restarts, and the modules that restart.",
  "x-stability": "experimental",
  "x-since": "1.3.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "live",
    "core",
    "modules"
  ],
  "properties": {
    "live": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "core": {
      "type": "boolean"
    },
    "modules": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  }
}
```

### `MemoryId`

```json
{
  "type": "string",
  "minLength": 1,
  "maxLength": 256
}
```

### `IpcAddress`

```json
{
  "description": "An IPC endpoint (engine IpcAddress): a Linux abstract socket name, an absolute unix-socket path or a Windows named pipe.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "kind",
    "address"
  ],
  "properties": {
    "kind": {
      "enum": [
        "abstract-socket",
        "unix-socket",
        "named-pipe"
      ]
    },
    "address": {
      "type": "string",
      "minLength": 1,
      "maxLength": 1024
    }
  }
}
```

### `EmbeddingIdentity`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "fingerprintId",
    "provider",
    "model",
    "dimensions"
  ],
  "properties": {
    "fingerprintId": {
      "type": "string"
    },
    "provider": {
      "type": "string"
    },
    "model": {
      "type": "string"
    },
    "dimensions": {
      "type": "integer",
      "minimum": 1
    }
  }
}
```

### `ReembedProbe`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "verdict",
    "reasons",
    "changed",
    "storedId",
    "targetId",
    "message"
  ],
  "properties": {
    "verdict": {
      "enum": [
        "compatible",
        "migration-needed",
        "incompatible"
      ]
    },
    "reasons": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "changed": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "storedId": {
      "type": [
        "string",
        "null"
      ]
    },
    "targetId": {
      "type": [
        "string",
        "null"
      ]
    },
    "message": {
      "type": "string"
    }
  }
}
```

### `ReembedPlanSummary`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "sourceGeneration",
    "targetGeneration",
    "rows",
    "tables",
    "batches",
    "batchSize",
    "providerCalls",
    "sourceBytes",
    "targetBytes",
    "requiredFreeBytes",
    "freeBytes",
    "throttleMs",
    "minDurationMs",
    "probeStatus"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "sourceGeneration": {
      "type": "string"
    },
    "targetGeneration": {
      "type": "string"
    },
    "rows": {
      "type": "integer",
      "minimum": 0
    },
    "tables": {
      "type": "integer",
      "minimum": 0
    },
    "batches": {
      "type": "integer",
      "minimum": 0
    },
    "batchSize": {
      "type": "integer",
      "minimum": 1
    },
    "providerCalls": {
      "type": "integer",
      "minimum": 0
    },
    "sourceBytes": {
      "type": "integer",
      "minimum": 0
    },
    "targetBytes": {
      "type": "integer",
      "minimum": 0
    },
    "requiredFreeBytes": {
      "type": "integer",
      "minimum": 0
    },
    "freeBytes": {
      "type": "integer",
      "minimum": 0
    },
    "throttleMs": {
      "type": "integer",
      "minimum": 0
    },
    "minDurationMs": {
      "type": "integer",
      "minimum": 0
    },
    "probeStatus": {
      "type": "string"
    },
    "cloud": {
      "description": "Present for a cloud or self-hosted target: every card text goes to this provider. estimatedTokens is an upper bound from the source size without its vectors (the budget counts tokens; there is no cost estimate).",
      "type": "object",
      "additionalProperties": false,
      "required": [
        "provider",
        "model",
        "endpoint",
        "cards",
        "estimatedTokens",
        "sendsText"
      ],
      "properties": {
        "provider": {
          "type": "string"
        },
        "model": {
          "type": "string"
        },
        "endpoint": {
          "type": "string"
        },
        "cards": {
          "type": "integer",
          "minimum": 0
        },
        "estimatedTokens": {
          "type": "integer",
          "minimum": 0
        },
        "sendsText": {
          "const": true
        }
      }
    }
  }
}
```

### `ReembedCheckpoint`

```json
{
  "description": "The migration's Harness checkpoint without the engine's confirmation token. `aborted` is stopped and resumable (by request or after an engine error: see error); `validating` with error engine-validate-unavailable waits for an engine that can validate (one before contract 1.17.0); `switched` and `failed` are final.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "v",
    "id",
    "planDigest",
    "createdAt",
    "updatedAt",
    "phase",
    "sourceGeneration",
    "targetGeneration",
    "target",
    "counts",
    "throttleMs",
    "abortRequested",
    "error"
  ],
  "properties": {
    "v": {
      "const": 1
    },
    "id": {
      "type": "string"
    },
    "planDigest": {
      "type": "string"
    },
    "createdAt": {
      "type": "integer",
      "minimum": 0
    },
    "updatedAt": {
      "type": "integer",
      "minimum": 0
    },
    "phase": {
      "enum": [
        "planned",
        "running",
        "aborted",
        "validating",
        "ready-to-switch",
        "switched",
        "failed"
      ]
    },
    "sourceGeneration": {
      "type": "string"
    },
    "targetGeneration": {
      "type": "string"
    },
    "target": {
      "type": "object",
      "additionalProperties": true,
      "required": [
        "provider",
        "model",
        "dimensions"
      ],
      "properties": {
        "provider": {
          "type": "string"
        },
        "model": {
          "type": "string"
        },
        "dimensions": {
          "type": "integer",
          "minimum": 1
        }
      }
    },
    "counts": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "rows",
        "tables",
        "batches",
        "rowsDone",
        "batchesDone"
      ],
      "properties": {
        "rows": {
          "type": "integer",
          "minimum": 0
        },
        "tables": {
          "type": "integer",
          "minimum": 0
        },
        "batches": {
          "type": "integer",
          "minimum": 0
        },
        "rowsDone": {
          "type": "integer",
          "minimum": 0
        },
        "batchesDone": {
          "type": "integer",
          "minimum": 0
        }
      }
    },
    "throttleMs": {
      "type": "integer",
      "minimum": 0
    },
    "abortRequested": {
      "type": "boolean"
    },
    "error": {
      "oneOf": [
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "code",
            "message"
          ],
          "properties": {
            "code": {
              "type": "string"
            },
            "message": {
              "type": "string"
            }
          }
        },
        {
          "type": "null"
        }
      ]
    },
    "remote": {
      "description": "A cloud or self-hosted target: the name of the environment variable holding its key (never the key), the endpoint as configured, and the per-card token estimate the call budget reserves before each batch. A budget refusal pauses the run (phase aborted, error budget-exceeded).",
      "type": "object",
      "additionalProperties": false,
      "required": [
        "apiKeyEnv",
        "tokensPerRow"
      ],
      "properties": {
        "apiKeyEnv": {
          "type": "string"
        },
        "baseUrl": {
          "type": "string"
        },
        "tokensPerRow": {
          "type": "integer",
          "minimum": 0
        },
        "privacyAck": {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "provider",
            "acknowledgedAt",
            "by"
          ],
          "properties": {
            "provider": {
              "type": "string"
            },
            "acknowledgedAt": {
              "type": "string"
            },
            "by": {
              "type": "string"
            },
            "endpoint": {
              "type": "string"
            }
          }
        }
      }
    }
  }
}
```

### `MemoryCard`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "scope",
    "text",
    "summary",
    "createdAt",
    "origin",
    "epistemicStatus"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "scope": {
      "enum": [
        "agent-private",
        "workspace",
        "user"
      ]
    },
    "text": {
      "type": "string"
    },
    "summary": {
      "type": "string"
    },
    "createdAt": {
      "type": [
        "integer",
        "null"
      ]
    },
    "origin": {
      "type": [
        "string",
        "null"
      ]
    },
    "epistemicStatus": {
      "type": [
        "string",
        "null"
      ]
    },
    "score": {
      "type": "number",
      "description": "present on a topic listing, absent on show"
    },
    "sharedBy": {
      "type": "string",
      "description": "workspace/user copies only: the sharing agent, possibly another host's (never constrained to AgentId)"
    },
    "sourceId": {
      "type": "string",
      "description": "workspace/user copies only: the sharer's original card"
    }
  }
}
```

### `MemoryProposalStatus`

```json
{
  "enum": [
    "pending",
    "accepted",
    "rejected",
    "stale"
  ]
}
```

### `MemoryProposal`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "sharedId",
    "sourceId",
    "target",
    "sharerAgentId",
    "proposerAgentId",
    "oldText",
    "newText",
    "note",
    "createdAt",
    "status",
    "resolvedAt",
    "resultId",
    "resolutionNote"
  ],
  "properties": {
    "id": {
      "type": "string"
    },
    "sharedId": {
      "type": "string"
    },
    "sourceId": {
      "type": "string"
    },
    "target": {
      "enum": [
        "workspace",
        "user"
      ]
    },
    "sharerAgentId": {
      "type": "string"
    },
    "proposerAgentId": {
      "type": "string"
    },
    "oldText": {
      "type": "string"
    },
    "newText": {
      "type": "string"
    },
    "note": {
      "type": [
        "string",
        "null"
      ]
    },
    "createdAt": {
      "type": "integer"
    },
    "status": {
      "$ref": "#/$defs/MemoryProposalStatus"
    },
    "resolvedAt": {
      "type": [
        "integer",
        "null"
      ]
    },
    "resultId": {
      "type": [
        "string",
        "null"
      ],
      "description": "accepted: the id of the refreshed shared copy"
    },
    "resolutionNote": {
      "type": [
        "string",
        "null"
      ]
    }
  }
}
```

### `ModelKind`

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "string",
  "enum": [
    "chat",
    "embedding",
    "tts",
    "asr",
    "image",
    "moderation",
    "rerank",
    "realtime",
    "unknown"
  ]
}
```

### `ModelCapability`

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "string",
  "enum": [
    "tools",
    "vision",
    "reasoning",
    "audio_in",
    "audio_out",
    "structured_output",
    "prompt_caching"
  ]
}
```

### `CatalogModelStatus`

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "string",
  "enum": [
    "available",
    "unavailable",
    "manual"
  ]
}
```

### `ModelOverrides`

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "displayName": {
      "type": "string"
    },
    "kind": {
      "$ref": "#/$defs/ModelKind"
    },
    "contextWindow": {
      "type": "integer",
      "minimum": 1
    },
    "capabilities": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ModelCapability"
      }
    },
    "aliases": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  }
}
```

### `ModelEntry`

```json
{
  "description": "One model in the harness catalog (D112).",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "provider",
    "id",
    "displayName",
    "kind",
    "capabilities",
    "aliases",
    "status",
    "firstSeen",
    "lastSeen",
    "source",
    "overrides"
  ],
  "properties": {
    "toolUse": {
      "enum": [
        "supported",
        "limited tool use",
        "unknown"
      ],
      "description": "D97 host-eval status; missing, stale, fake or incomplete evidence is unknown."
    },
    "provider": {
      "type": "string"
    },
    "id": {
      "type": "string"
    },
    "displayName": {
      "type": "string"
    },
    "new": {
      "type": "boolean",
      "description": "true until the person acknowledges the model via models.acknowledge"
    },
    "locked": {
      "enum": [
        "local-only"
      ],
      "description": "Present when the model may not be used now: local-only means privacy.localOnly is on and the model's provider endpoint is not loopback or listed in privacy.localEndpoints. Locked models are listed, not hidden."
    },
    "kind": {
      "$ref": "#/$defs/ModelKind"
    },
    "contextWindow": {
      "type": "integer",
      "minimum": 1
    },
    "capabilities": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ModelCapability"
      }
    },
    "aliases": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "status": {
      "$ref": "#/$defs/CatalogModelStatus"
    },
    "firstSeen": {
      "type": "string"
    },
    "lastSeen": {
      "type": "string"
    },
    "source": {
      "enum": [
        "scan",
        "table",
        "manual"
      ]
    },
    "overrides": {
      "$ref": "#/$defs/ModelOverrides"
    }
  }
}
```

### `ModelScanResultCode`

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "string",
  "enum": [
    "ok",
    "failed:auth",
    "failed:network",
    "failed:server",
    "failed:invalid",
    "failed:empty"
  ]
}
```

### `ModelProviderState`

```json
{
  "description": "Scan state of one model provider (D112).",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "provider"
  ],
  "properties": {
    "provider": {
      "type": "string"
    },
    "lastScanAt": {
      "type": "string"
    },
    "lastResult": {
      "$ref": "#/$defs/ModelScanResultCode"
    },
    "nextScanAt": {
      "type": "string"
    },
    "consecutiveFailures": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

### `ModelScanWarning`

```json
{
  "description": "Warning from a model scan or catalog state (D112).",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "code"
  ],
  "properties": {
    "code": {
      "enum": [
        "role_unavailable",
        "shadowed_by_manual",
        "empty_list",
        "filtered_by_policy"
      ]
    },
    "role": {
      "type": "string"
    },
    "provider": {
      "type": "string"
    },
    "id": {
      "type": "string"
    },
    "count": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

### `ModelScanOutcomeCode`

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "string",
  "enum": [
    "ok",
    "failed:auth",
    "failed:network",
    "failed:server",
    "failed:invalid",
    "failed:empty",
    "already_running",
    "disabled",
    "no-scanner"
  ]
}
```

### `ModelScanErrorInfo`

```json
{
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "code",
    "reason",
    "retryable",
    "hint"
  ],
  "properties": {
    "code": {
      "enum": [
        "auth",
        "network",
        "timeout",
        "server",
        "rate-limited",
        "invalid-request"
      ]
    },
    "reason": {
      "type": "string"
    },
    "retryable": {
      "type": "boolean"
    },
    "hint": {
      "type": "string"
    },
    "httpStatus": {
      "type": "integer"
    },
    "retryAfterS": {
      "type": "integer"
    }
  }
}
```

### `ModelScanProviderResult`

```json
{
  "description": "Outcome of scanning one provider (D112).",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "provider",
    "result",
    "new",
    "reappeared",
    "unavailable",
    "unchanged",
    "duplicates",
    "warnings",
    "nextScanAt"
  ],
  "properties": {
    "provider": {
      "type": "string"
    },
    "result": {
      "$ref": "#/$defs/ModelScanOutcomeCode"
    },
    "runningRunId": {
      "type": "string"
    },
    "new": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "reappeared": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "unavailable": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "unchanged": {
      "type": "integer",
      "minimum": 0
    },
    "duplicates": {
      "type": "integer",
      "minimum": 0
    },
    "warnings": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/ModelScanWarning"
      }
    },
    "nextScanAt": {
      "type": [
        "string",
        "null"
      ]
    },
    "error": {
      "$ref": "#/$defs/ModelScanErrorInfo"
    }
  }
}
```

### `ChannelId`

```json
{
  "type": "string",
  "pattern": "^[a-z][a-z0-9-]{1,31}$"
}
```

### `ChannelHealth`

```json
{
  "type": "string",
  "enum": [
    "ok",
    "failing",
    "unknown"
  ]
}
```

### `ChannelRestart`

```json
{
  "description": "Experimental (1.5.0). The restart plan of a config change: live keys, whether the core restarts and which modules restart.",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "live",
    "core",
    "modules"
  ],
  "properties": {
    "live": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "core": {
      "type": "boolean"
    },
    "modules": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  }
}
```

### `ChannelSummary`

```json
{
  "description": "Experimental (1.5.0). One channel in a listing. `configured` is true when the channel has a configuration here and every secret it references is stored.",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "displayName",
    "enabled",
    "configured",
    "state",
    "health"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/ChannelId"
    },
    "displayName": {
      "type": "string"
    },
    "enabled": {
      "type": "boolean"
    },
    "configured": {
      "type": "boolean"
    },
    "state": {
      "type": "string",
      "enum": [
        "not-registered",
        "stopped",
        "waiting",
        "starting",
        "running",
        "backoff",
        "failed",
        "misconfigured"
      ]
    },
    "health": {
      "$ref": "#/$defs/ChannelHealth"
    }
  }
}
```

### `ResolvedChannelBehaviour`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "profile",
    "origins"
  ],
  "properties": {
    "profile": {
      "type": "object",
      "description": "Effective restrictive behaviour, keyed by section and field."
    },
    "origins": {
      "type": "object",
      "additionalProperties": {
        "type": "array",
        "items": {
          "type": "string"
        }
      }
    }
  }
}
```

### `ChannelDetail`

```json
{
  "description": "Experimental (1.5.0). One channel: summary plus effective configuration (secrets as names), missing secrets, status, probe and pairing help. Never a secret value.",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "displayName",
    "enabled",
    "configured",
    "state",
    "health",
    "configurable",
    "restart",
    "missing",
    "secrets",
    "config",
    "attempts",
    "linkHelp"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/ChannelId"
    },
    "displayName": {
      "type": "string"
    },
    "enabled": {
      "type": "boolean"
    },
    "configured": {
      "type": "boolean"
    },
    "state": {
      "type": "string",
      "enum": [
        "not-registered",
        "stopped",
        "waiting",
        "starting",
        "running",
        "backoff",
        "failed",
        "misconfigured"
      ]
    },
    "health": {
      "$ref": "#/$defs/ChannelHealth"
    },
    "configurable": {
      "type": "boolean"
    },
    "description": {
      "type": "string"
    },
    "version": {
      "type": "string"
    },
    "chatKinds": {
      "type": "array",
      "items": {
        "type": "string",
        "enum": [
          "direct",
          "group",
          "broadcast"
        ]
      }
    },
    "restart": {
      "type": "string"
    },
    "missing": {
      "type": "array",
      "items": {
        "type": "string"
      }
    },
    "secrets": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "key",
          "name",
          "present"
        ],
        "properties": {
          "key": {
            "type": "string"
          },
          "name": {
            "type": "string"
          },
          "present": {
            "type": "boolean"
          }
        }
      }
    },
    "config": {
      "type": "object"
    },
    "behaviour": {
      "description": "ADR-003 effective direct/group policy with per-field source paths and the channel-kind layer editable by owner/admin. Null if no unambiguous default agent exists.",
      "type": [
        "object",
        "null"
      ],
      "additionalProperties": false,
      "required": [
        "agentId",
        "editableKey",
        "layer",
        "direct",
        "group"
      ],
      "properties": {
        "agentId": {
          "type": "string"
        },
        "editableKey": {
          "type": "string"
        },
        "layer": {
          "type": "object"
        },
        "direct": {
          "$ref": "#/$defs/ResolvedChannelBehaviour"
        },
        "group": {
          "$ref": "#/$defs/ResolvedChannelBehaviour"
        }
      }
    },
    "attempts": {
      "type": "integer",
      "minimum": 0
    },
    "lastError": {
      "type": "string"
    },
    "startedAt": {
      "type": "integer",
      "minimum": 0
    },
    "probe": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "ok"
      ],
      "properties": {
        "ok": {
          "type": "boolean"
        },
        "detail": {
          "type": "string"
        }
      }
    },
    "linkHelp": {
      "type": "string"
    }
  }
}
```

### `ChannelToggle`

```json
{
  "description": "Experimental (1.5.0). The outcome of `channel.enable` / `channel.disable`.",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "enabled",
    "changed",
    "restart",
    "missing"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/ChannelId"
    },
    "enabled": {
      "type": "boolean"
    },
    "changed": {
      "type": "boolean"
    },
    "restart": {
      "$ref": "#/$defs/ChannelRestart"
    },
    "missing": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  }
}
```

### `MediaIndexKind`

```json
{
  "type": "string",
  "enum": [
    "image",
    "video",
    "audio"
  ]
}
```

### `MediaSearchHit`

```json
{
  "description": "Experimental (1.5.0). One hit of `media.search`; `segment` locates the match inside a video or audio, `caption` is the caption text when the caller may read it, `thumbnailUrl` is a URL the web UI can load.",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "mediaId",
    "kind",
    "score"
  ],
  "properties": {
    "mediaId": {
      "type": "string"
    },
    "kind": {
      "$ref": "#/$defs/MediaIndexKind"
    },
    "score": {
      "type": "number"
    },
    "segment": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "idx",
        "startMs",
        "endMs"
      ],
      "properties": {
        "idx": {
          "type": "integer",
          "minimum": 0
        },
        "startMs": {
          "type": "integer",
          "minimum": 0
        },
        "endMs": {
          "type": "integer",
          "minimum": 0
        }
      }
    },
    "caption": {
      "type": "string"
    },
    "thumbnailUrl": {
      "type": "string"
    }
  }
}
```

### `MediaIndexStatus`

```json
{
  "description": "Experimental (1.5.0). The state of the media index and its backfill.",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "enabled",
    "provider",
    "model",
    "dim",
    "fingerprint",
    "counts",
    "backfill"
  ],
  "properties": {
    "capabilities": {
      "description": "Selected-model support, independent of installed encoders or ffmpeg.",
      "x-since": "1.20.0",
      "$ref": "#/$defs/MediaCapabilities"
    },
    "encoders": {
      "description": "Verified encoder metadata only. An empty array reports no verified encoder installation; it does not imply the selected model lacks media support. No private paths.",
      "x-since": "1.20.0",
      "type": "array",
      "maxItems": 3,
      "items": {
        "$ref": "#/$defs/MediaEncoderStatus"
      }
    },
    "enabled": {
      "type": "boolean"
    },
    "provider": {
      "type": "string"
    },
    "model": {
      "type": "string"
    },
    "variant": {
      "type": "string"
    },
    "dim": {
      "type": "integer",
      "minimum": 0
    },
    "fingerprint": {
      "type": "string"
    },
    "counts": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "indexed",
        "pending",
        "failed",
        "unsupported"
      ],
      "properties": {
        "indexed": {
          "type": "integer",
          "minimum": 0
        },
        "pending": {
          "type": "integer",
          "minimum": 0
        },
        "failed": {
          "type": "integer",
          "minimum": 0
        },
        "unsupported": {
          "type": "integer",
          "minimum": 0
        }
      }
    },
    "backfill": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "state",
        "done",
        "total"
      ],
      "properties": {
        "state": {
          "type": "string",
          "enum": [
            "idle",
            "running",
            "paused",
            "cancelled",
            "done"
          ]
        },
        "done": {
          "type": "integer",
          "minimum": 0
        },
        "total": {
          "type": "integer",
          "minimum": 0
        },
        "startedAt": {
          "type": "string"
        },
        "pausedReason": {
          "type": "string",
          "enum": [
            "budget",
            "user",
            "error"
          ]
        }
      }
    }
  }
}
```

### `SecretBackend`

```json
{
  "type": "string",
  "enum": [
    "keyring",
    "file",
    "memory"
  ]
}
```

### `AuthCredential`

```json
{
  "description": "Experimental (1.5.0). A saved provider login (D110): opaque id, owner, workspace, expiry. Never a token, refresh token or issued client id.",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "person",
    "workspace",
    "kind",
    "billingPath",
    "expiresAt",
    "needsLogin"
  ],
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "person": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "workspace": {
      "type": "string"
    },
    "kind": {
      "type": "string",
      "enum": [
        "oauth_pkce"
      ]
    },
    "billingPath": {
      "type": "string",
      "enum": [
        "plan"
      ]
    },
    "expiresAt": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    },
    "needsLogin": {
      "type": "boolean"
    }
  }
}
```

### `BridgeSecretPrincipal`

```json
{
  "description": "Phase 4 bridge (P4-20 flip B1): who asks the store, as the legacy core derived it from its own connection or as an in-process caller of the legacy core names itself (`SecretPrincipal` of the store). It travels as data because only the legacy core can open the bridge. An `owner` without `surface` is an in-process caller and is not asked for a surface.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "kind"
  ],
  "properties": {
    "kind": {
      "type": "string",
      "enum": [
        "owner",
        "core",
        "agent"
      ]
    },
    "id": {
      "type": "string"
    },
    "surface": {
      "type": "integer",
      "minimum": 0,
      "maximum": 3
    },
    "agentId": {
      "type": "string"
    }
  }
}
```

### `BridgeSecretStartup`

```json
{
  "description": "Phase 4 bridge (P4-20 flip B1): `startupStatus()` of the store.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "state",
    "safeToFlush"
  ],
  "properties": {
    "state": {
      "type": "string",
      "enum": [
        "idle",
        "loading",
        "ready",
        "unavailable",
        "closed"
      ]
    },
    "reason": {
      "type": "string",
      "enum": [
        "startup-timeout",
        "backend-unavailable",
        "no-backend"
      ]
    },
    "safeToFlush": {
      "type": "boolean"
    }
  }
}
```

### `BridgeSecretEffects`

```json
{
  "description": "Phase 4 bridge (P4-20 flip B1): what the legacy core has not been told yet about things it holds: the leases it was handed and its copy of the start-up snapshot. Part of every answer of `bridge.secret.*`. An error carries none: they stay collected, and the legacy core asks for them with `bridge.secret.preload`. `revoked.all`: every lease is void (the store went unavailable or was closed). `revoked.names`: the leases of these names are void (a change of the name was run, whether it succeeded or not). `preloaded`: a preload finished; the whole snapshot, every value of it.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "startup",
    "revoked"
  ],
  "properties": {
    "startup": {
      "$ref": "#/$defs/BridgeSecretStartup"
    },
    "revoked": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "all",
        "names"
      ],
      "properties": {
        "all": {
          "type": "boolean"
        },
        "names": {
          "type": "array",
          "items": {
            "type": "string"
          }
        }
      }
    },
    "preloaded": {
      "type": "array",
      "items": {
        "type": "string"
      }
    }
  }
}
```

### `BridgeSecretLease`

```json
{
  "description": "Phase 4 bridge (P4-20 flip B1): a lease as the store issues it (`Lease`).",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "leaseId",
    "name",
    "value",
    "expiresAt",
    "purpose",
    "profileId"
  ],
  "properties": {
    "leaseId": {
      "type": "string"
    },
    "name": {
      "type": "string"
    },
    "value": {
      "type": "string"
    },
    "expiresAt": {
      "type": "integer"
    },
    "purpose": {
      "type": "string"
    },
    "profileId": {
      "type": "string"
    }
  }
}
```

### `SecretMeta`

```json
{
  "description": "Experimental (1.5.0). A secret's name, timestamps and optional description; never its value (M2, ADR-005).",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "backend",
    "createdAt",
    "updatedAt"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^(?:[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}|ext:[a-z0-9][a-z0-9._-]{0,63}:[A-Za-z][A-Za-z0-9_]{0,63})$"
    },
    "backend": {
      "$ref": "#/$defs/SecretBackend"
    },
    "createdAt": {
      "type": "string"
    },
    "updatedAt": {
      "type": "string"
    },
    "updatedBy": {
      "type": "string",
      "description": "Person ID of the last writer, when known; never a secret value."
    },
    "description": {
      "type": "string",
      "maxLength": 200,
      "description": "What the secret is for, as the owner wrote it; absent when none was given. Never a secret value."
    }
  }
}
```

### `SecretSetOutcome`

```json
{
  "description": "Experimental (1.5.0). What `secret.set` returns: the same fields as SecretMeta, plus a `warning` when the value is too short for the log redactor to mask. Never the value.",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "name",
    "backend",
    "createdAt",
    "updatedAt"
  ],
  "properties": {
    "name": {
      "type": "string",
      "pattern": "^(?:[A-Za-z0-9][A-Za-z0-9._:/@-]{0,127}|ext:[a-z0-9][a-z0-9._-]{0,63}:[A-Za-z][A-Za-z0-9_]{0,63})$"
    },
    "backend": {
      "$ref": "#/$defs/SecretBackend"
    },
    "createdAt": {
      "type": "string"
    },
    "updatedAt": {
      "type": "string"
    },
    "updatedBy": {
      "type": "string",
      "description": "Person ID of the last writer, when known; never a secret value."
    },
    "description": {
      "type": "string",
      "maxLength": 200,
      "description": "What the secret is for, as the owner wrote it; absent when none was given. Never a secret value."
    },
    "warning": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "code",
        "minMaskedChars",
        "message"
      ],
      "description": "Present when the stored value has fewer characters than the redactor masks: the value was stored, but it could appear unmasked in a log line.",
      "properties": {
        "code": {
          "const": "short-value-unmasked"
        },
        "minMaskedChars": {
          "type": "integer",
          "minimum": 1,
          "description": "The shortest value the log redactor masks (8)."
        },
        "message": {
          "type": "string",
          "description": "English text for clients without a message catalogue; the code is the stable part."
        }
      }
    }
  }
}
```

### `SecretStatus`

```json
{
  "description": "Experimental (1.5.0). The secret store's state: `backend` is where values go now (`none` when neither the OS keyring nor the enabled encrypted file can serve), `degraded` is true whenever it is not the keyring (M2, ADR-005).",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "backend",
    "degraded",
    "keyring",
    "file",
    "count",
    "activeLeases"
  ],
  "properties": {
    "backend": {
      "type": "string",
      "enum": [
        "keyring",
        "file",
        "memory",
        "none"
      ]
    },
    "degraded": {
      "type": "boolean"
    },
    "keyring": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "available"
      ],
      "properties": {
        "available": {
          "type": "boolean"
        },
        "reason": {
          "type": "string"
        }
      }
    },
    "file": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "enabled",
        "available"
      ],
      "properties": {
        "enabled": {
          "type": "boolean"
        },
        "available": {
          "type": [
            "boolean",
            "null"
          ]
        },
        "reason": {
          "type": "string"
        }
      }
    },
    "count": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    },
    "activeLeases": {
      "type": "integer",
      "minimum": 0
    },
    "remedy": {
      "type": "string"
    },
    "secrets": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "name",
          "backend"
        ],
        "properties": {
          "name": {
            "type": "string"
          },
          "backend": {
            "$ref": "#/$defs/SecretBackend"
          },
          "createdAt": {
            "type": "string"
          },
          "updatedAt": {
            "type": "string"
          },
          "updatedBy": {
            "type": "string"
          },
          "description": {
            "type": "string",
            "maxLength": 200
          }
        }
      },
      "description": "Persisted metadata only. Unknown legacy timestamps and writer are omitted."
    }
  }
}
```

### `ApprovalId`

```json
{
  "type": "string",
  "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,63}$",
  "description": "Experimental (1.5.0, D109). The store id of an approval request (apr_<hex>)."
}
```

### `GrantId`

```json
{
  "type": "string",
  "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,63}$",
  "description": "Experimental (1.5.0, D109). The store id of a grant (grt_<hex>)."
}
```

### `ApprovalStatus`

```json
{
  "enum": [
    "pending",
    "approved",
    "denied",
    "used",
    "expired",
    "cancelled"
  ],
  "description": "Experimental (1.5.0, D109 §5/§6). pending: waiting for a person; approved/denied: decided; used: an approved once-decision was consumed by its call; expired: nobody answered within 24 h (= denied, E_DENIED reason=approval-expired); cancelled: withdrawn through approval.cancel."
}
```

### `GrantState`

```json
{
  "enum": [
    "active",
    "revoked",
    "consumed",
    "suspended"
  ],
  "description": "Experimental (1.5.0, D109 §4/§6). suspended: set aside by a broken approval chain (fail closed) or the §8 taint rule; ends by time (expiresAt, scope bound) are derived by the reader."
}
```

### `GrantScopeName`

```json
{
  "enum": [
    "once",
    "task",
    "session",
    "always"
  ],
  "description": "Experimental (1.5.0, D109 §4). How long a grant lasts: one call (action hash), the task, the session, or until revoked (auto-expires after 90 days unused)."
}
```

### `ApprovalRisk`

```json
{
  "enum": [
    "low",
    "medium",
    "high",
    "critical"
  ]
}
```

### `SurfaceTrustLevel`

```json
{
  "type": "integer",
  "minimum": 0,
  "maximum": 3,
  "description": "Experimental (1.5.0, D109 §5). T0 nothing, T1 inbound ACP editor (low only), T2 web session without step-up or a private linked channel chat, T3 desktop app, CLI on a TTY of the owning OS user, web with step-up. Derived by the core from the connection, never supplied by a client."
}
```

### `ApprovalSubject`

```json
{
  "description": "Experimental (1.5.0, D109 §6). Who the call runs for: the agent (or helper, peer, client) and its id.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "kind",
    "id"
  ],
  "properties": {
    "kind": {
      "enum": [
        "agent",
        "subagent",
        "acp-agent",
        "mcp-client",
        "acp-editor",
        "a2a-peer",
        "remote-harness"
      ]
    },
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  }
}
```

### `GrantOption`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "scope",
    "requiredSurface"
  ],
  "properties": {
    "scope": {
      "$ref": "#/$defs/GrantScopeName"
    },
    "requiredSurface": {
      "$ref": "#/$defs/SurfaceTrustLevel"
    }
  }
}
```

### `GrantMatch`

```json
{
  "description": "Experimental (1.5.0, D109 §3/§4). action: one call (the action hash); capability: the whole capability inside roots; path: a canonical path, read or write (write implies read), recursive or the direct children only.",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "kind"
  ],
  "properties": {
    "kind": {
      "enum": [
        "action",
        "capability",
        "path"
      ]
    },
    "path": {
      "type": "string",
      "minLength": 1,
      "maxLength": 4096
    },
    "access": {
      "enum": [
        "read",
        "write"
      ]
    },
    "recursive": {
      "type": "boolean"
    }
  }
}
```

### `BackgroundWork`

```json
{
  "x-since": "1.27.0",
  "type": "array",
  "items": {
    "type": "object",
    "additionalProperties": false,
    "required": [
      "agentId",
      "state"
    ],
    "properties": {
      "agentId": {
        "$ref": "#/$defs/AgentId"
      },
      "state": {
        "enum": [
          "active",
          "expired",
          "revoked",
          "never-issued"
        ]
      },
      "lastRenewedAt": {
        "type": "string",
        "format": "date-time"
      }
    }
  }
}
```

### `GrantRecord`

```json
{
  "description": "Experimental (1.5.0, D109 §4/§6). A grant as the store holds it. Timestamps are RFC 3339 UTC.",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "capability",
    "person",
    "agent",
    "scope",
    "match",
    "state",
    "createdBy",
    "createdAt",
    "delegable",
    "surface"
  ],
  "properties": {
    "id": {
      "$ref": "#/$defs/GrantId"
    },
    "capability": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64
    },
    "person": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "agent": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "scope": {
      "$ref": "#/$defs/GrantScopeName"
    },
    "match": {
      "$ref": "#/$defs/GrantMatch"
    },
    "state": {
      "$ref": "#/$defs/GrantState"
    },
    "effect": {
      "type": "string"
    },
    "createdBy": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "createdAt": {
      "type": "string"
    },
    "lastUsedAt": {
      "type": "string"
    },
    "expiresAt": {
      "type": "string"
    },
    "revokedAt": {
      "type": "string"
    },
    "endReason": {
      "type": "string"
    },
    "actionHash": {
      "type": "string",
      "pattern": "^[0-9a-f]{64}$"
    },
    "taskId": {
      "type": "string"
    },
    "sessionId": {
      "type": "string"
    },
    "projectId": {
      "type": "string"
    },
    "jobId": {
      "type": "string"
    },
    "delegable": {
      "type": "boolean"
    },
    "surface": {
      "$ref": "#/$defs/SurfaceTrustLevel",
      "description": "The surface level the grant was given on."
    },
    "origin": {
      "const": "auto-agent-owner",
      "description": "Core-issued background job grant for the active agent owner (since 1.27.0)."
    },
    "attestedVia": {
      "type": "string",
      "pattern": "^attested:[a-z0-9][a-z0-9-]{0,31}$",
      "description": "Present when an OS confirmation (attested:touch-id, attested:windows-hello, attested:polkit ...) lifted the approval that created this grant to T2."
    }
  }
}
```

### `ApprovalRecord`

```json
{
  "description": "Experimental (1.5.0, D109 §5/§6). An approval request as the store holds it. The one-time nonce is never part of it. Timestamps are RFC 3339 UTC.",
  "x-stability": "experimental",
  "x-since": "1.5.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "status",
    "capability",
    "principal",
    "subject",
    "actionHash",
    "createdAt",
    "expiresAt",
    "delegable"
  ],
  "properties": {
    "osConfirmation": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "required",
        "status"
      ],
      "properties": {
        "required": {
          "type": "boolean"
        },
        "status": {
          "type": "string",
          "enum": [
            "pending",
            "confirmed",
            "denied",
            "failed",
            "not_required"
          ]
        },
        "platform": {
          "type": "string",
          "enum": [
            "touchid",
            "windows_hello",
            "uac",
            "polkit",
            "other"
          ]
        },
        "updatedAt": {
          "type": "string",
          "format": "date-time"
        }
      },
      "description": "Connection-relative OS confirmation state. A status is informational; approval still verifies a fresh, action-bound attestation."
    },
    "id": {
      "$ref": "#/$defs/ApprovalId"
    },
    "status": {
      "$ref": "#/$defs/ApprovalStatus"
    },
    "capability": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64
    },
    "tool": {
      "type": "string"
    },
    "risk": {
      "$ref": "#/$defs/ApprovalRisk"
    },
    "reversible": {
      "type": "boolean"
    },
    "principal": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128,
      "description": "The person on whose behalf the call runs, and the only one who may decide it."
    },
    "subject": {
      "$ref": "#/$defs/ApprovalSubject"
    },
    "actionHash": {
      "type": "string",
      "pattern": "^[0-9a-f]{64}$"
    },
    "turnId": {
      "type": "string"
    },
    "taskId": {
      "type": "string"
    },
    "sessionId": {
      "type": "string"
    },
    "requiredSurface": {
      "$ref": "#/$defs/SurfaceTrustLevel"
    },
    "originSurface": {
      "$ref": "#/$defs/SurfaceTrustLevel"
    },
    "grantOptions": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/GrantOption"
      },
      "description": "Narrowest first; the first entry is the pre-selected one."
    },
    "tainted": {
      "type": "boolean"
    },
    "targets": {
      "type": "array",
      "maxItems": 200,
      "items": {
        "type": "string"
      },
      "description": "The exact, redacted targets (paths, URLs, package list) the call touches."
    },
    "summary": {
      "type": "string",
      "maxLength": 8192,
      "description": "The exact, redacted command line or diff summary; shown before anything the model wrote."
    },
    "agentReason": {
      "type": "string",
      "maxLength": 2048,
      "description": "The model's own `why`. Unverified; clients label it so."
    },
    "diff": {
      "type": "string",
      "maxLength": 8192,
      "description": "A redacted unified-diff or patch the model supplied with the request. Unverified; clients label it so."
    },
    "createdAt": {
      "type": "string"
    },
    "expiresAt": {
      "type": "string"
    },
    "decidedAt": {
      "type": "string"
    },
    "decidedBy": {
      "type": "string"
    },
    "decisionSurface": {
      "$ref": "#/$defs/SurfaceTrustLevel"
    },
    "delegable": {
      "type": "boolean"
    },
    "usedAt": {
      "type": "string"
    }
  }
}
```

### `InboxKind`

```json
{
  "type": "string",
  "enum": [
    "breakglass",
    "approval",
    "job-failed",
    "update",
    "media-index",
    "pairing",
    "channel",
    "system"
  ],
  "description": "Closed set of inbox entry kinds; also the only metric label of the inbox."
}
```

### `InboxEntry`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "kind",
    "severity",
    "titleKey",
    "params",
    "ref",
    "createdAt",
    "readAt",
    "dismissedAt"
  ],
  "description": "Metadata only: the client translates `titleKey` and fills it with `params`; `ref` names the route and object to open. No secrets, no content.",
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 64
    },
    "kind": {
      "$ref": "#/$defs/InboxKind"
    },
    "severity": {
      "type": "string",
      "enum": [
        "info",
        "warning",
        "critical"
      ]
    },
    "titleKey": {
      "type": "string",
      "pattern": "^[a-z][A-Za-z0-9._-]{0,95}$"
    },
    "params": {
      "type": "object",
      "maxProperties": 16,
      "additionalProperties": {
        "type": [
          "string",
          "number",
          "boolean"
        ]
      }
    },
    "ref": {
      "type": [
        "object",
        "null"
      ],
      "additionalProperties": false,
      "properties": {
        "route": {
          "type": "string",
          "pattern": "^/",
          "maxLength": 200
        },
        "objectId": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      }
    },
    "createdAt": {
      "type": "integer",
      "minimum": 0
    },
    "readAt": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    },
    "dismissedAt": {
      "type": [
        "integer",
        "null"
      ],
      "minimum": 0
    }
  }
}
```

### `MediaCapabilities`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "text",
    "image",
    "audio",
    "video"
  ],
  "properties": {
    "text": {
      "type": "boolean"
    },
    "image": {
      "type": "boolean"
    },
    "audio": {
      "type": "boolean"
    },
    "video": {
      "type": "boolean"
    }
  },
  "x-since": "1.20.0"
}
```

### `MediaEncoderStatus`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "role",
    "dtype",
    "state"
  ],
  "properties": {
    "role": {
      "enum": [
        "text",
        "vision",
        "audio"
      ]
    },
    "dtype": {
      "const": "q8"
    },
    "state": {
      "enum": [
        "unavailable",
        "not-installed",
        "ready"
      ]
    },
    "downloadBytes": {
      "type": "integer",
      "minimum": 0
    },
    "revision": {
      "type": "string",
      "pattern": "^[a-f0-9]{40}$"
    }
  },
  "x-since": "1.20.0"
}
```

### `RewindRecord`

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "id",
    "sessionId",
    "parentSeq",
    "hiddenFromSeq",
    "hiddenToSeq",
    "lessonMessageId",
    "hiddenDigest",
    "trigger",
    "actor",
    "createdAt",
    "undoneAt"
  ],
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "sessionId": {
      "$ref": "#/$defs/SessionId"
    },
    "parentSeq": {
      "type": "integer",
      "minimum": 0
    },
    "hiddenFromSeq": {
      "type": "integer",
      "minimum": 1
    },
    "hiddenToSeq": {
      "type": "integer",
      "minimum": 1
    },
    "lessonMessageId": {
      "type": [
        "string",
        "null"
      ]
    },
    "hiddenDigest": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "trigger": {
      "enum": [
        "user",
        "agent"
      ]
    },
    "actor": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "createdAt": {
      "type": "integer"
    },
    "undoneAt": {
      "type": [
        "integer",
        "null"
      ]
    }
  }
}
```

### `RewindProposal`

```json
{
  "type": [
    "object",
    "null"
  ],
  "additionalProperties": false,
  "properties": {
    "parentSeq": {
      "type": "integer",
      "minimum": 0
    },
    "failedCycles": {
      "type": "integer",
      "minimum": 3
    },
    "lastCheckSeq": {
      "type": "integer",
      "minimum": 1
    },
    "agentId": {
      "type": "string"
    }
  },
  "required": [
    "parentSeq",
    "failedCycles",
    "lastCheckSeq",
    "agentId"
  ]
}
```

### `EngineProcessStatus`

```json
{
  "title": "EngineProcessStatus",
  "type": "object",
  "properties": {
    "ready": {
      "type": "boolean"
    },
    "degraded": {
      "anyOf": [
        {
          "$ref": "#/$defs/EngineContractDegradedData"
        },
        {
          "type": "null"
        }
      ],
      "description": "Process status reports composition-pending/recall while memory and journal composition is incomplete, and closed/engine after close. While open, embedding and reranker readiness can report model-failed or models-warming as described by EngineStatus; null means no degradation."
    },
    "agents": {
      "type": "number"
    },
    "contract": {
      "$ref": "#/$defs/EngineContractContractVersionData"
    },
    "storeSchema": {
      "type": "object",
      "properties": {
        "current": {
          "anyOf": [
            {
              "$ref": "#/$defs/EngineContractSchemaVersionData"
            },
            {
              "type": "null"
            }
          ]
        },
        "expected": {
          "$ref": "#/$defs/EngineContractSchemaVersionData"
        }
      },
      "required": [
        "current",
        "expected"
      ],
      "additionalProperties": false
    },
    "jobs": {
      "$ref": "#/$defs/EngineContractJobsHealthData",
      "description": "1.8.0"
    },
    "models": {
      "$ref": "#/$defs/EngineContractModelsStatusData",
      "description": "1.8.0"
    },
    "journal": {
      "anyOf": [
        {
          "$ref": "#/$defs/EngineContractJournalBacklogData"
        },
        {
          "type": "null"
        }
      ],
      "description": "1.8.0: null when the host reports none."
    },
    "sharedMemory": {
      "$ref": "#/$defs/EngineContractSharedMemorySupportData",
      "description": "1.8.0"
    },
    "rpc": {
      "type": "string",
      "x-since": "1.17.0"
    },
    "instanceId": {
      "type": "string",
      "x-since": "1.17.0"
    },
    "pid": {
      "type": "integer",
      "x-since": "1.17.0"
    },
    "process": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "state",
        "orphanedSince"
      ],
      "properties": {
        "state": {
          "type": "string",
          "enum": [
            "ready",
            "orphaned",
            "stopping"
          ],
          "x-since": "1.17.0"
        },
        "orphanedSince": {
          "type": [
            "number",
            "null"
          ],
          "x-since": "1.17.0"
        }
      },
      "x-since": "1.17.0"
    },
    "counters": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "requests",
        "authFailures",
        "activeConnections",
        "capturesPending",
        "capturesCompleted"
      ],
      "properties": {
        "requests": {
          "type": "integer",
          "minimum": 0,
          "x-since": "1.17.0"
        },
        "authFailures": {
          "type": "integer",
          "minimum": 0,
          "x-since": "1.17.0"
        },
        "activeConnections": {
          "type": "integer",
          "minimum": 0,
          "x-since": "1.17.0"
        },
        "capturesPending": {
          "type": "integer",
          "minimum": 0,
          "x-since": "1.17.0"
        },
        "capturesCompleted": {
          "type": "integer",
          "minimum": 0,
          "x-since": "1.17.0"
        },
        "acceptErrors": {
          "type": "integer",
          "minimum": 0,
          "x-since": "1.17.0"
        }
      },
      "x-since": "1.17.0"
    },
    "schedulerLagMs": {
      "type": "number",
      "minimum": 0,
      "x-since": "1.17.0"
    }
  },
  "required": [
    "ready",
    "degraded",
    "agents",
    "contract",
    "storeSchema",
    "jobs",
    "models",
    "journal",
    "sharedMemory"
  ],
  "additionalProperties": false,
  "description": "Engine status with optional process, lifeline and transport health metadata.",
  "x-since": "1.17.0"
}
```

### `A2APeerId`

```json
{
  "type": "string",
  "pattern": "^[a-z][a-z0-9._-]{0,63}$",
  "maxLength": 64
}
```

### `A2AFingerprint`

```json
{
  "type": "string",
  "pattern": "^sha256:[A-Za-z0-9_-]{43}$",
  "maxLength": 50
}
```

### `A2APublicKey`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "kty": {
      "const": "OKP"
    },
    "crv": {
      "const": "Ed25519"
    },
    "x": {
      "type": "string",
      "pattern": "^[A-Za-z0-9_-]{43}$",
      "maxLength": 43
    }
  },
  "required": [
    "kty",
    "crv",
    "x"
  ]
}
```

### `DelegationTargetId`

```json
{
  "description": "Local agent id or an explicitly pinned outbound A2A target. Foreign ids never open local agent stores.",
  "type": "string",
  "pattern": "^(?:[a-z0-9][a-z0-9_-]{0,63}|a2a:[a-z][a-z0-9._-]{0,63})$",
  "maxLength": 68
}
```

### `A2APeer`

```json
{
  "type": "object",
  "additionalProperties": true,
  "properties": {
    "id": {
      "$ref": "#/$defs/A2APeerId"
    },
    "agentId": {
      "$ref": "#/$defs/DelegationTargetId"
    },
    "cardUrl": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2048
    },
    "kid": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "fingerprint": {
      "$ref": "#/$defs/A2AFingerprint"
    },
    "state": {
      "enum": [
        "pending",
        "trusted"
      ]
    },
    "revision": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "targetKind": {
      "const": "external"
    },
    "origin": {
      "const": "a2a"
    },
    "authenticated": {
      "type": "boolean"
    },
    "createdAt": {
      "type": "integer",
      "minimum": 0
    },
    "updatedAt": {
      "type": "integer",
      "minimum": 0
    },
    "endpoint": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2048
    }
  },
  "required": [
    "id",
    "agentId",
    "cardUrl",
    "kid",
    "fingerprint",
    "state",
    "revision",
    "targetKind",
    "origin",
    "authenticated",
    "createdAt",
    "updatedAt"
  ]
}
```

### `ToolsHealth`

```json
{
  "type": "object",
  "additionalProperties": true,
  "required": [
    "process",
    "rpc",
    "instanceId",
    "pid",
    "uptimeMs"
  ],
  "properties": {
    "process": {
      "$ref": "#/$defs/ProcessState"
    },
    "rpc": {
      "type": "string"
    },
    "instanceId": {
      "type": "string"
    },
    "pid": {
      "type": "integer",
      "minimum": 1
    },
    "uptimeMs": {
      "type": "integer",
      "minimum": 0
    }
  }
}
```

### `ToolsServiceStatus`

```json
{
  "type": "object",
  "additionalProperties": true,
  "required": [
    "ready",
    "pid",
    "checkedAt"
  ],
  "properties": {
    "ready": {
      "type": "boolean"
    },
    "pid": {
      "type": [
        "integer",
        "null"
      ]
    },
    "checkedAt": {
      "type": [
        "integer",
        "null"
      ]
    }
  }
}
```

### `ParsedMemoryEntry`

```json
{
  "description": "1.22.0: A parsed memory entry from a portable export.",
  "x-stability": "experimental",
  "x-since": "1.22.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "category",
    "sourceType",
    "text",
    "warnings",
    "idempotencyKey"
  ],
  "properties": {
    "category": {
      "type": "string",
      "enum": [
        "Instructions",
        "Identity",
        "Career",
        "Projects",
        "Preferences",
        "Other"
      ]
    },
    "sourceType": {
      "type": "string",
      "enum": [
        "memory",
        "chat",
        "unknown"
      ]
    },
    "recordedAt": {
      "type": "string",
      "maxLength": 50
    },
    "text": {
      "type": "string",
      "maxLength": 4000
    },
    "warnings": {
      "type": "array",
      "maxItems": 50,
      "items": {
        "type": "string",
        "maxLength": 100
      }
    },
    "idempotencyKey": {
      "type": "string",
      "maxLength": 64
    }
  }
}
```

### `MemoryEntryTarget`

```json
{
  "description": "1.22.0: Target scope assignment for a memory entry.",
  "x-stability": "experimental",
  "x-since": "1.22.0",
  "type": "object",
  "additionalProperties": false,
  "required": [
    "target"
  ],
  "properties": {
    "target": {
      "type": "string",
      "enum": [
        "skip",
        "user",
        "agent",
        "propose-rule"
      ]
    },
    "agentIds": {
      "type": "array",
      "maxItems": 50,
      "items": {
        "type": "string",
        "maxLength": 128
      }
    },
    "reason": {
      "type": "string",
      "maxLength": 500
    }
  }
}
```

### `TeamGlob`

```json
{
  "type": "string",
  "minLength": 1,
  "maxLength": 256,
  "pattern": "^(?:[A-Za-z0-9_.@+\\-]+|\\*|\\*\\*)(?:/(?:[A-Za-z0-9_.@+\\-]+|\\*|\\*\\*))*$"
}
```

### `TeamScope`

```json
{
  "oneOf": [
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "kind": {
          "type": "string",
          "enum": [
            "package"
          ]
        },
        "package": {
          "type": "string",
          "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
        }
      },
      "required": [
        "kind",
        "package"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "kind": {
          "type": "string",
          "enum": [
            "section"
          ]
        },
        "through": {
          "type": "string",
          "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
        }
      },
      "required": [
        "kind",
        "through"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "kind": {
          "type": "string",
          "enum": [
            "plan",
            "auto"
          ]
        }
      },
      "required": [
        "kind"
      ]
    }
  ]
}
```

### `TeamBudget`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "tokens": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "wallTimeMs": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    }
  },
  "required": [
    "tokens",
    "wallTimeMs"
  ]
}
```

### `TeamCheck`

```json
{
  "oneOf": [
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "kind": {
          "type": "string",
          "enum": [
            "command"
          ]
        },
        "criterion": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "argv": {
          "type": "array",
          "items": {
            "type": "string",
            "minLength": 1,
            "maxLength": 1024
          },
          "maxItems": 32,
          "minItems": 1
        },
        "timeoutMs": {
          "type": "integer",
          "minimum": 1,
          "maximum": 120000
        }
      },
      "required": [
        "kind",
        "criterion",
        "argv",
        "timeoutMs"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "kind": {
          "type": "string",
          "enum": [
            "tests"
          ]
        },
        "criterion": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "tests": {
          "type": "array",
          "items": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          },
          "maxItems": 64,
          "minItems": 1
        }
      },
      "required": [
        "kind",
        "criterion",
        "tests"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "kind": {
          "type": "string",
          "enum": [
            "paths"
          ]
        },
        "criterion": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "paths": {
          "type": "array",
          "items": {
            "$ref": "#/$defs/TeamGlob"
          },
          "maxItems": 64,
          "minItems": 1
        }
      },
      "required": [
        "kind",
        "criterion",
        "paths"
      ]
    }
  ]
}
```

### `TeamOwnership`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "glob": {
      "$ref": "#/$defs/TeamGlob"
    },
    "mode": {
      "type": "string",
      "enum": [
        "own",
        "interface",
        "shared"
      ]
    },
    "personReview": {
      "type": "boolean"
    }
  },
  "required": [
    "glob",
    "mode"
  ]
}
```

### `TeamDependency`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "package": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "kind": {
      "type": "string",
      "enum": [
        "code",
        "order"
      ]
    },
    "carries": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "properties": {
          "kind": {
            "type": "string",
            "enum": [
              "file",
              "symbol"
            ]
          },
          "value": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          }
        },
        "required": [
          "kind",
          "value"
        ]
      },
      "maxItems": 32,
      "minItems": 0
    },
    "reason": {
      "type": "string",
      "minLength": 1,
      "maxLength": 512
    }
  },
  "required": [
    "package",
    "kind"
  ]
}
```

### `TeamMember`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "kind": {
      "type": "string",
      "enum": [
        "native",
        "acp",
        "a2a"
      ]
    },
    "role": {
      "type": "string",
      "enum": [
        "writer",
        "reviewer",
        "helper",
        "judge",
        "lead"
      ]
    },
    "model": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "agentId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "peerId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "disclosure": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 512
      },
      "maxItems": 16,
      "minItems": 0
    }
  },
  "required": [
    "id",
    "kind",
    "role",
    "model",
    "disclosure"
  ]
}
```

### `TeamPackagePlan`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "key": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "section": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "title": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "objective": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2000
    },
    "doneWhen": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 1024
      },
      "maxItems": 32,
      "minItems": 1
    },
    "taskClass": {
      "type": "string",
      "enum": [
        "consult",
        "research",
        "review",
        "code-small",
        "code-large"
      ]
    },
    "owns": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamOwnership"
      },
      "maxItems": 64,
      "minItems": 1
    },
    "interfaces": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "provides": {
          "type": "array",
          "items": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          },
          "maxItems": 64,
          "minItems": 0
        },
        "consumes": {
          "type": "array",
          "items": {
            "type": "string",
            "minLength": 1,
            "maxLength": 256
          },
          "maxItems": 64,
          "minItems": 0
        }
      },
      "required": [
        "provides",
        "consumes"
      ]
    },
    "dependsOn": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamDependency"
      },
      "maxItems": 32,
      "minItems": 0
    },
    "worker": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "kind": {
          "type": "string",
          "enum": [
            "native",
            "acp",
            "a2a"
          ]
        },
        "member": {
          "type": "string",
          "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
        }
      },
      "required": [
        "kind",
        "member"
      ]
    },
    "sync": {
      "type": "string",
      "enum": [
        "auto",
        "notify-only",
        "at-review"
      ]
    },
    "estimate": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "changedLines": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "tokens": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "wallTimeMs": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "changedLines",
        "tokens",
        "wallTimeMs"
      ]
    },
    "checks": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamCheck"
      },
      "maxItems": 64,
      "minItems": 0
    },
    "dataDeletion": {
      "type": "boolean"
    }
  },
  "required": [
    "key",
    "section",
    "title",
    "objective",
    "doneWhen",
    "taskClass",
    "owns",
    "interfaces",
    "dependsOn",
    "worker",
    "sync",
    "estimate",
    "checks",
    "dataDeletion"
  ]
}
```

### `TeamSectionPlan`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "key": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "title": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "goals": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 1024
      },
      "maxItems": 32,
      "minItems": 1
    },
    "budget": {
      "$ref": "#/$defs/TeamBudget"
    },
    "mergeOrder": {
      "type": "array",
      "items": {
        "type": "string",
        "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
      },
      "maxItems": 32,
      "minItems": 1
    }
  },
  "required": [
    "key",
    "title",
    "goals",
    "budget",
    "mergeOrder"
  ]
}
```

### `TeamPlan`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "schema": {
      "type": "string",
      "enum": [
        "plur1bus.teamplan/1"
      ]
    },
    "goals": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 1024
      },
      "maxItems": 32,
      "minItems": 1
    },
    "targetBranch": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "sections": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamSectionPlan"
      },
      "maxItems": 8,
      "minItems": 1
    },
    "packages": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamPackagePlan"
      },
      "maxItems": 32,
      "minItems": 1
    }
  },
  "required": [
    "schema",
    "goals",
    "targetBranch",
    "sections",
    "packages"
  ]
}
```

### `TeamLane`

```json
{
  "type": "string",
  "enum": [
    "contained",
    "wide",
    "closed"
  ]
}
```

### `TeamFinding`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "kind": {
      "type": "string",
      "enum": [
        "cycle",
        "later-section",
        "own-overlap",
        "merge-order",
        "missing-check",
        "false-edge",
        "invalid-plan"
      ]
    },
    "package": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "other": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "detail": {
      "type": "string",
      "minLength": 1,
      "maxLength": 512
    },
    "blocking": {
      "type": "boolean"
    },
    "savedWallTimeMs": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    }
  },
  "required": [
    "kind",
    "package",
    "detail",
    "blocking"
  ]
}
```

### `TeamLaneResult`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "package": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "lane": {
      "$ref": "#/$defs/TeamLane"
    },
    "reasons": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 256
      },
      "maxItems": 64,
      "minItems": 0
    }
  },
  "required": [
    "package",
    "lane",
    "reasons"
  ]
}
```

### `TeamPlanReport`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "planHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "findings": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamFinding"
      },
      "maxItems": 2048,
      "minItems": 0
    },
    "lanes": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamLaneResult"
      },
      "maxItems": 32,
      "minItems": 0
    },
    "overlapScore": {
      "type": "number",
      "minimum": 0,
      "maximum": 1
    },
    "criticalPathMs": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "policyHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "targetDeploys": {
      "type": "boolean"
    },
    "targetDeployReasons": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 1152
      },
      "maxItems": 384
    }
  },
  "required": [
    "planHash",
    "findings",
    "lanes",
    "overlapScore",
    "criticalPathMs",
    "policyHash",
    "targetDeploys",
    "targetDeployReasons"
  ]
}
```

### `TeamPolicy`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "approval": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "auto": {
          "type": "boolean"
        }
      },
      "required": [
        "auto"
      ]
    },
    "closedPaths": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamGlob"
      },
      "maxItems": 128,
      "minItems": 0
    },
    "deployBranches": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 256
      },
      "maxItems": 128,
      "minItems": 0
    }
  },
  "required": [
    "approval",
    "closedPaths",
    "deployBranches"
  ]
}
```

### `TeamApproval`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "planHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "checkHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "compositionHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "policyHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "scope": {
      "$ref": "#/$defs/TeamScope"
    },
    "approvedBy": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "at": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    }
  },
  "required": [
    "planHash",
    "checkHash",
    "compositionHash",
    "policyHash",
    "scope",
    "approvedBy",
    "at"
  ]
}
```

### `TeamRun`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "projectId": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "leadAgent": {
      "type": "string",
      "pattern": "^[A-Za-z0-9][A-Za-z0-9_.:-]{0,127}$"
    },
    "objective": {
      "type": "string",
      "minLength": 1,
      "maxLength": 2000
    },
    "mode": {
      "type": "string",
      "enum": [
        "team",
        "best-of-n"
      ]
    },
    "cardId": {
      "anyOf": [
        {
          "type": "string",
          "minLength": 1,
          "maxLength": 256
        },
        {
          "type": "null"
        }
      ]
    },
    "state": {
      "type": "string",
      "enum": [
        "proposing",
        "awaiting-team",
        "planning",
        "awaiting-approval",
        "running",
        "paused",
        "done",
        "cancelled",
        "failed"
      ]
    },
    "stateVersion": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "plan": {
      "anyOf": [
        {
          "$ref": "#/$defs/TeamPlan"
        },
        {
          "type": "null"
        }
      ]
    },
    "planHash": {
      "anyOf": [
        {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        {
          "type": "null"
        }
      ]
    },
    "compositionHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "members": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamMember"
      },
      "maxItems": 64,
      "minItems": 0
    },
    "checkHash": {
      "anyOf": [
        {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        {
          "type": "null"
        }
      ]
    },
    "report": {
      "anyOf": [
        {
          "$ref": "#/$defs/TeamPlanReport"
        },
        {
          "type": "null"
        }
      ]
    },
    "policy": {
      "$ref": "#/$defs/TeamPolicy"
    },
    "approval": {
      "anyOf": [
        {
          "$ref": "#/$defs/TeamApproval"
        },
        {
          "type": "null"
        }
      ]
    },
    "targetBranch": {
      "type": "string",
      "minLength": 1,
      "maxLength": 256
    },
    "budget": {
      "$ref": "#/$defs/TeamBudget"
    },
    "writersMax": {
      "type": "integer",
      "minimum": 1,
      "maximum": 128
    },
    "createdAt": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "updatedAt": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    }
  },
  "required": [
    "id",
    "projectId",
    "leadAgent",
    "objective",
    "mode",
    "cardId",
    "state",
    "stateVersion",
    "plan",
    "planHash",
    "compositionHash",
    "members",
    "checkHash",
    "report",
    "policy",
    "approval",
    "targetBranch",
    "budget",
    "writersMax",
    "createdAt",
    "updatedAt"
  ]
}
```

### `TeamFile`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "path": {
      "type": "string",
      "minLength": 1,
      "maxLength": 1024
    },
    "section": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    }
  },
  "required": [
    "path"
  ]
}
```

### `TeamWorkflow`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "path": {
      "type": "string",
      "minLength": 1,
      "maxLength": 1024
    },
    "content": {
      "type": [
        "string",
        "null"
      ],
      "maxLength": 262144
    }
  },
  "required": [
    "path",
    "content"
  ]
}
```

### `TeamDiffEntry`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "path": {
      "type": "string",
      "minLength": 1,
      "maxLength": 1024
    },
    "classification": {
      "type": "string",
      "enum": [
        "owned",
        "interface",
        "shared",
        "foreign"
      ]
    }
  },
  "required": [
    "path",
    "classification"
  ]
}
```

### `TeamImpactPackage`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "key": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "section": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "owns": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamOwnership"
      },
      "maxItems": 64
    },
    "consumes": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 256
      },
      "maxItems": 64
    },
    "dependsOn": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 128
      },
      "maxItems": 32
    },
    "lane": {
      "$ref": "#/$defs/TeamLane"
    },
    "changedFiles": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 1024
      },
      "maxItems": 4096
    }
  },
  "required": [
    "key",
    "section",
    "owns",
    "consumes",
    "dependsOn",
    "lane"
  ]
}
```

### `TeamMerged`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "key": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "section": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "files": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 1024
      },
      "maxItems": 4096
    },
    "provides": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 256
      },
      "maxItems": 64
    }
  },
  "required": [
    "key",
    "section",
    "files",
    "provides"
  ]
}
```

### `TeamImpactResult`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "package": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "reasons": {
      "type": "array",
      "items": {
        "type": "string",
        "enum": [
          "dependency",
          "interface",
          "overlap"
        ]
      },
      "maxItems": 3
    },
    "interfaceFiles": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 1024
      },
      "maxItems": 4096
    },
    "lane": {
      "$ref": "#/$defs/TeamLane"
    }
  },
  "required": [
    "package",
    "reasons",
    "interfaceFiles",
    "lane"
  ]
}
```

### `TeamPackageStatus`

```json
{
  "type": "string",
  "enum": [
    "planned",
    "ready",
    "writing",
    "checking",
    "reviewing",
    "fixing",
    "queued",
    "merging",
    "merged-to-section",
    "syncing",
    "holding",
    "handover",
    "needs-decision",
    "blocked",
    "interrupted",
    "cancelled",
    "failed",
    "decided"
  ]
}
```

### `TeamCheckOutcome`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "checkIndex": {
      "type": "integer",
      "minimum": 0,
      "maximum": 63
    },
    "criterion": {
      "type": "integer",
      "minimum": 0,
      "maximum": 31
    },
    "status": {
      "type": "string",
      "enum": [
        "passed",
        "failed",
        "unavailable"
      ]
    }
  },
  "required": [
    "checkIndex",
    "criterion",
    "status"
  ]
}
```

### `TeamHold`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "since": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "nextPollAt": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "handoverAt": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "resetAt": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "veto": {
      "type": "boolean"
    },
    "keepUntil": {
      "anyOf": [
        {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        {
          "type": "null"
        }
      ]
    },
    "allowHandover": {
      "type": "boolean"
    },
    "pollPending": {
      "type": "boolean"
    }
  },
  "required": [
    "since",
    "nextPollAt",
    "handoverAt",
    "resetAt",
    "veto",
    "keepUntil",
    "allowHandover",
    "pollPending"
  ]
}
```

### `TeamMergeConfirmation`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "treeHash": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "sectionHead": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    }
  },
  "required": [
    "treeHash",
    "sectionHead"
  ]
}
```

### `TeamPackageState`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "key": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "status": {
      "$ref": "#/$defs/TeamPackageStatus"
    },
    "writer": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "reviewer": {
      "anyOf": [
        {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        {
          "type": "null"
        }
      ]
    },
    "activeRole": {
      "type": "string",
      "enum": [
        "writer",
        "reviewer"
      ]
    },
    "acceptedFindings": {
      "type": "array",
      "items": {
        "type": "string",
        "pattern": "^[a-f0-9]{64}$"
      },
      "maxItems": 32
    },
    "writerEpoch": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "lane": {
      "$ref": "#/$defs/TeamLane"
    },
    "budgetAvailable": {
      "type": "boolean"
    },
    "worktreeReady": {
      "type": "boolean"
    },
    "stopPending": {
      "type": "boolean"
    },
    "retryAt": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "resumeAfterChecks": {
      "type": "boolean"
    },
    "treeHash": {
      "anyOf": [
        {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        {
          "type": "null"
        }
      ]
    },
    "checksTree": {
      "anyOf": [
        {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        {
          "type": "null"
        }
      ]
    },
    "checksHead": {
      "anyOf": [
        {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        {
          "type": "null"
        }
      ]
    },
    "reviewTree": {
      "anyOf": [
        {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        {
          "type": "null"
        }
      ]
    },
    "checks": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamCheckOutcome"
      },
      "maxItems": 64
    },
    "workerMet": {
      "type": "array",
      "items": {
        "type": "boolean"
      },
      "maxItems": 32
    },
    "fixRounds": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "reviewRounds": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "disputes": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "lastFinding": {
      "anyOf": [
        {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        {
          "type": "null"
        }
      ]
    },
    "sameFindingRounds": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "hadNeedsDecision": {
      "type": "boolean"
    },
    "hasDispute": {
      "type": "boolean"
    },
    "personPending": {
      "type": "boolean"
    },
    "mergeConfirmation": {
      "anyOf": [
        {
          "$ref": "#/$defs/TeamMergeConfirmation"
        },
        {
          "type": "null"
        }
      ]
    },
    "syncMode": {
      "type": "string",
      "enum": [
        "auto",
        "notify-only",
        "at-review"
      ]
    },
    "syncPending": {
      "type": "boolean"
    },
    "syncReturnStatus": {
      "type": "string",
      "enum": [
        "writing",
        "fixing",
        "checking"
      ]
    },
    "syncConflicts": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "retries": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "rateLimitExhaustions": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "crashRetries": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "hold": {
      "anyOf": [
        {
          "$ref": "#/$defs/TeamHold"
        },
        {
          "type": "null"
        }
      ]
    },
    "handoverTo": {
      "anyOf": [
        {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        {
          "type": "null"
        }
      ]
    },
    "handoverPhase": {
      "type": "string",
      "enum": [
        "none",
        "stopping",
        "committing"
      ]
    },
    "revertRate": {
      "anyOf": [
        {
          "type": "number",
          "minimum": 0,
          "maximum": 1
        },
        {
          "type": "null"
        }
      ]
    }
  },
  "required": [
    "key",
    "status",
    "writer",
    "reviewer",
    "activeRole",
    "acceptedFindings",
    "writerEpoch",
    "lane",
    "budgetAvailable",
    "worktreeReady",
    "stopPending",
    "retryAt",
    "resumeAfterChecks",
    "treeHash",
    "checksTree",
    "checksHead",
    "reviewTree",
    "checks",
    "workerMet",
    "fixRounds",
    "reviewRounds",
    "disputes",
    "lastFinding",
    "sameFindingRounds",
    "hadNeedsDecision",
    "hasDispute",
    "personPending",
    "mergeConfirmation",
    "syncMode",
    "syncPending",
    "syncReturnStatus",
    "syncConflicts",
    "retries",
    "rateLimitExhaustions",
    "crashRetries",
    "hold",
    "handoverTo",
    "handoverPhase",
    "revertRate"
  ]
}
```

### `TeamSectionState`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "key": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "status": {
      "type": "string",
      "enum": [
        "open",
        "paused",
        "summarizing",
        "awaiting-merge",
        "merging",
        "merged"
      ]
    },
    "head": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "targetHead": {
      "type": "string",
      "pattern": "^[a-f0-9]{64}$"
    },
    "summaryTree": {
      "anyOf": [
        {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        {
          "type": "null"
        }
      ]
    },
    "confirmation": {
      "anyOf": [
        {
          "type": "object",
          "additionalProperties": false,
          "properties": {
            "treeHash": {
              "type": "string",
              "pattern": "^[a-f0-9]{64}$"
            },
            "targetHead": {
              "type": "string",
              "pattern": "^[a-f0-9]{64}$"
            }
          },
          "required": [
            "treeHash",
            "targetHead"
          ]
        },
        {
          "type": "null"
        }
      ]
    },
    "budgetAvailable": {
      "type": "boolean"
    },
    "personPending": {
      "type": "boolean"
    }
  },
  "required": [
    "key",
    "status",
    "head",
    "targetHead",
    "summaryTree",
    "confirmation",
    "budgetAvailable",
    "personPending"
  ]
}
```

### `TeamRuntimeMember`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "roles": {
      "type": "array",
      "items": {
        "type": "string",
        "enum": [
          "writer",
          "reviewer",
          "lead"
        ]
      },
      "maxItems": 3
    },
    "available": {
      "type": "boolean"
    },
    "eligiblePackages": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 128
      },
      "maxItems": 32
    }
  },
  "required": [
    "id",
    "roles",
    "available",
    "eligiblePackages"
  ]
}
```

### `TeamState`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "schema": {
      "const": "plur1bus.teamstate/1",
      "type": "string"
    },
    "lead": {
      "$ref": "#/$defs/TeamLeadState"
    },
    "run": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "status": {
          "type": "string",
          "enum": [
            "awaiting-approval",
            "running",
            "paused",
            "done",
            "cancelled",
            "failed"
          ]
        },
        "planHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "checkHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "compositionHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "policyHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "approved": {
          "type": "boolean"
        },
        "manualPaused": {
          "type": "boolean"
        },
        "autoAllowed": {
          "type": "boolean"
        },
        "budgetAvailable": {
          "type": "boolean"
        },
        "scope": {
          "anyOf": [
            {
              "$ref": "#/$defs/TeamScope"
            },
            {
              "type": "null"
            }
          ]
        },
        "lastEventSeq": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "now": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "targetDeploys": {
          "type": "boolean"
        }
      },
      "required": [
        "id",
        "status",
        "planHash",
        "checkHash",
        "compositionHash",
        "policyHash",
        "approved",
        "manualPaused",
        "autoAllowed",
        "budgetAvailable",
        "scope",
        "lastEventSeq",
        "now",
        "targetDeploys"
      ]
    },
    "plan": {
      "$ref": "#/$defs/TeamPlan"
    },
    "members": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamRuntimeMember"
      },
      "maxItems": 64
    },
    "sections": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamSectionState"
      },
      "maxItems": 8
    },
    "packages": {
      "type": "array",
      "items": {
        "$ref": "#/$defs/TeamPackageState"
      },
      "maxItems": 32
    },
    "mergeQueue": {
      "type": "array",
      "items": {
        "type": "string",
        "minLength": 1,
        "maxLength": 128
      },
      "maxItems": 32
    },
    "capacity": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "maxWriters": {
          "type": "integer",
          "minimum": 0,
          "maximum": 64
        },
        "computedWriters": {
          "type": "integer",
          "minimum": 0,
          "maximum": 64
        }
      },
      "required": [
        "maxWriters",
        "computedWriters"
      ]
    },
    "disk": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "freeBytes": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "minFreeBytes": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "freeBytes",
        "minFreeBytes"
      ]
    },
    "timers": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "pollIntervalMs": {
          "type": "integer",
          "minimum": 60000,
          "maximum": 86400000
        },
        "handoverAfterMs": {
          "type": "integer",
          "minimum": 60000,
          "maximum": 604800000
        },
        "retryLimit": {
          "type": "integer",
          "minimum": 0,
          "maximum": 16
        }
      },
      "required": [
        "pollIntervalMs",
        "handoverAfterMs",
        "retryLimit"
      ]
    },
    "counters": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "actions": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "transitions": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "personPending": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "actions",
        "transitions",
        "personPending"
      ]
    }
  },
  "required": [
    "schema",
    "lead",
    "run",
    "plan",
    "members",
    "sections",
    "packages",
    "mergeQueue",
    "capacity",
    "disk",
    "timers",
    "counters"
  ]
}
```

### `TeamEvent`

```json
{
  "oneOf": [
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "plan.approved",
          "type": "string"
        },
        "actor": {
          "const": "person",
          "type": "string"
        },
        "by": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "planHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "checkHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "compositionHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "policyHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "scope": {
          "$ref": "#/$defs/TeamScope"
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "actor",
        "by",
        "planHash",
        "checkHash",
        "compositionHash",
        "policyHash",
        "scope"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "scope.extended",
          "type": "string"
        },
        "actor": {
          "const": "person",
          "type": "string"
        },
        "by": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "planHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "checkHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "compositionHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "policyHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "scope": {
          "$ref": "#/$defs/TeamScope"
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "actor",
        "by",
        "planHash",
        "checkHash",
        "compositionHash",
        "policyHash",
        "scope"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "team.pause",
          "type": "string"
        },
        "actor": {
          "const": "person",
          "type": "string"
        },
        "by": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "actor",
        "by"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "team.resume",
          "type": "string"
        },
        "actor": {
          "const": "person",
          "type": "string"
        },
        "by": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "actor",
        "by"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "team.cancel",
          "type": "string"
        },
        "actor": {
          "const": "person",
          "type": "string"
        },
        "by": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "actor",
        "by"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "worktree.ready",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "package",
        "writerEpoch"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "worktree.unavailable",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "package",
        "writerEpoch"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "worker.returned",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "treeHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "met": {
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "maxItems": 32
        },
        "committedClean": {
          "type": "boolean"
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "package",
        "writerEpoch",
        "treeHash",
        "met",
        "committedClean"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "checks.finished",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "sectionHead": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "treeHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "checks": {
          "type": "array",
          "items": {
            "$ref": "#/$defs/TeamCheckOutcome"
          },
          "maxItems": 64
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "package",
        "writerEpoch",
        "sectionHead",
        "treeHash",
        "checks"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "review.verdict",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "treeHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "verdict": {
          "type": "string",
          "enum": [
            "pass",
            "changes-requested"
          ]
        },
        "findingHash": {
          "anyOf": [
            {
              "type": "string",
              "pattern": "^[a-f0-9]{64}$"
            },
            {
              "type": "null"
            }
          ]
        },
        "disputed": {
          "type": "boolean"
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "package",
        "writerEpoch",
        "treeHash",
        "verdict",
        "findingHash",
        "disputed"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "package.merge.done",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "treeHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "sectionHead": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "affected": {
          "type": "array",
          "items": {
            "type": "string",
            "minLength": 1,
            "maxLength": 128
          },
          "maxItems": 32
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "package",
        "writerEpoch",
        "treeHash",
        "sectionHead",
        "affected"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "package.merge.conflict",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "package",
        "writerEpoch"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "safe-point",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "committedClean": {
          "type": "boolean"
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "package",
        "writerEpoch",
        "committedClean"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "sync.finished",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "treeHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "changed": {
          "type": "boolean"
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "package",
        "writerEpoch",
        "treeHash",
        "changed"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "sync.conflict",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "outsideOwns": {
          "type": "boolean"
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "package",
        "writerEpoch",
        "outsideOwns"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "person.decided",
          "type": "string"
        },
        "actor": {
          "const": "person",
          "type": "string"
        },
        "by": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "decision": {
          "type": "string",
          "enum": [
            "retry",
            "cancel",
            "accept-residual",
            "resume"
          ]
        },
        "note": {
          "type": "string",
          "minLength": 1,
          "maxLength": 2000
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "actor",
        "by",
        "package",
        "writerEpoch",
        "decision",
        "note"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "team.merge.confirm",
          "type": "string"
        },
        "actor": {
          "const": "person",
          "type": "string"
        },
        "by": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "treeHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "sectionHead": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "actor",
        "by",
        "package",
        "writerEpoch",
        "treeHash",
        "sectionHead"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "section.summary",
          "type": "string"
        },
        "section": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "treeHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "section",
        "treeHash"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "team.section.merge",
          "type": "string"
        },
        "actor": {
          "const": "person",
          "type": "string"
        },
        "by": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "section": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "treeHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "targetHead": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "actor",
        "by",
        "section",
        "treeHash",
        "targetHead"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "section.merge.done",
          "type": "string"
        },
        "section": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "treeHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "targetHead": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "section",
        "treeHash",
        "targetHead"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "section.merge.conflict",
          "type": "string"
        },
        "section": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "section"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "budget.refused",
          "type": "string"
        },
        "scope": {
          "type": "string",
          "enum": [
            "run",
            "section",
            "package",
            "agent",
            "user",
            "global",
            "project"
          ]
        },
        "target": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "resetAt": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "scope",
        "target",
        "resetAt"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "budget.changed",
          "type": "string"
        },
        "actor": {
          "const": "person",
          "type": "string"
        },
        "by": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "scope": {
          "type": "string",
          "enum": [
            "run",
            "section",
            "package"
          ]
        },
        "target": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "available": {
          "type": "boolean"
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "actor",
        "by",
        "scope",
        "target",
        "available"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "disk.measured",
          "type": "string"
        },
        "freeBytes": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "freeBytes"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "capacity.changed",
          "type": "string"
        },
        "maxWriters": {
          "type": "integer",
          "minimum": 0,
          "maximum": 64
        },
        "computedWriters": {
          "type": "integer",
          "minimum": 0,
          "maximum": 64
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "maxWriters",
        "computedWriters"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "failure",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "class": {
          "type": "string",
          "enum": [
            "quota",
            "transient",
            "deterministic",
            "permission",
            "auth",
            "crash",
            "rate-limit"
          ]
        },
        "retryAfterMs": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "retryBudgetExhausted": {
          "type": "boolean"
        },
        "canContinue": {
          "type": "boolean"
        },
        "role": {
          "type": "string",
          "enum": [
            "writer",
            "reviewer"
          ]
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "package",
        "writerEpoch",
        "class",
        "retryAfterMs",
        "retryBudgetExhausted",
        "canContinue",
        "role"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "lead.failure",
          "type": "string"
        },
        "leadEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "class": {
          "type": "string",
          "enum": [
            "quota",
            "transient",
            "deterministic",
            "permission",
            "auth",
            "crash"
          ]
        },
        "retryAfterMs": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "leadEpoch",
        "class",
        "retryAfterMs"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "lead.stopped",
          "type": "string"
        },
        "leadEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "leadEpoch"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "lead.quota.result",
          "type": "string"
        },
        "leadEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "available": {
          "type": "boolean"
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "leadEpoch",
        "available"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "lead.handover.committed",
          "type": "string"
        },
        "leadEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "leadEpoch"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "lead.hold",
          "type": "string"
        },
        "actor": {
          "const": "person",
          "type": "string"
        },
        "by": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "leadEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "until": {
          "anyOf": [
            {
              "type": "integer",
              "minimum": 0,
              "maximum": 9007199254740991
            },
            {
              "type": "null"
            }
          ]
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "actor",
        "by",
        "leadEpoch",
        "until"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "lead.reassign",
          "type": "string"
        },
        "actor": {
          "const": "person",
          "type": "string"
        },
        "by": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "leadEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "member": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "actor",
        "by",
        "leadEpoch",
        "member"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "timer",
          "type": "string"
        }
      },
      "required": [
        "seq",
        "at",
        "kind"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "quota.result",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "available": {
          "type": "boolean"
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "package",
        "writerEpoch",
        "available"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "person.hold",
          "type": "string"
        },
        "actor": {
          "const": "person",
          "type": "string"
        },
        "by": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "until": {
          "anyOf": [
            {
              "type": "integer",
              "minimum": 0,
              "maximum": 9007199254740991
            },
            {
              "type": "null"
            }
          ]
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "actor",
        "by",
        "package",
        "writerEpoch",
        "until"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "person.reassign",
          "type": "string"
        },
        "actor": {
          "const": "person",
          "type": "string"
        },
        "by": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "member": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "actor",
        "by",
        "package",
        "writerEpoch",
        "member"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "writer.stopped",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "package",
        "writerEpoch"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "handover.committed",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "package",
        "writerEpoch"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "restart",
          "type": "string"
        },
        "livePackages": {
          "type": "array",
          "items": {
            "type": "string",
            "minLength": 1,
            "maxLength": 128
          },
          "maxItems": 32
        },
        "reconciled": {
          "type": "boolean"
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "livePackages",
        "reconciled"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "seq": {
          "type": "integer",
          "minimum": 1,
          "maximum": 9007199254740991
        },
        "at": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "kind": {
          "const": "package.sync.set",
          "type": "string"
        },
        "actor": {
          "const": "person",
          "type": "string"
        },
        "by": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "mode": {
          "type": "string",
          "enum": [
            "auto",
            "notify-only",
            "at-review"
          ]
        }
      },
      "required": [
        "seq",
        "at",
        "kind",
        "actor",
        "by",
        "package",
        "writerEpoch",
        "mode"
      ]
    }
  ]
}
```

### `TeamAction`

```json
{
  "oneOf": [
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "create-worktree",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "id",
        "kind",
        "package",
        "writerEpoch"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "remove-worktree",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "id",
        "kind",
        "package",
        "writerEpoch"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "run-checks",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "id",
        "kind",
        "package",
        "writerEpoch"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "sync-worktree",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "id",
        "kind",
        "package",
        "writerEpoch"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "commit-handover",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "id",
        "kind",
        "package",
        "writerEpoch"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "poll-quota",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        }
      },
      "required": [
        "id",
        "kind",
        "package",
        "writerEpoch"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "stop-worker",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "stopEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "member": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "role": {
          "type": "string",
          "enum": [
            "writer",
            "reviewer"
          ]
        }
      },
      "required": [
        "id",
        "kind",
        "package",
        "writerEpoch",
        "stopEpoch",
        "member",
        "role"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "start-review",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "member": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "id",
        "kind",
        "package",
        "writerEpoch",
        "member"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "start-worker",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "member": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "resume": {
          "type": "boolean"
        }
      },
      "required": [
        "id",
        "kind",
        "package",
        "writerEpoch",
        "member",
        "resume"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "merge-into-section",
          "type": "string"
        },
        "package": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "writerEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "treeHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "sectionHead": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        }
      },
      "required": [
        "id",
        "kind",
        "package",
        "writerEpoch",
        "treeHash",
        "sectionHead"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "merge-section",
          "type": "string"
        },
        "section": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "treeHash": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        },
        "targetHead": {
          "type": "string",
          "pattern": "^[a-f0-9]{64}$"
        }
      },
      "required": [
        "id",
        "kind",
        "section",
        "treeHash",
        "targetHead"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "ask-person",
          "type": "string"
        },
        "target": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "reason": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "id",
        "kind",
        "target",
        "reason"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "notify",
          "type": "string"
        },
        "target": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "reason": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "id",
        "kind",
        "target",
        "reason"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "post-message",
          "type": "string"
        },
        "target": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "reason": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "id",
        "kind",
        "target",
        "reason"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "lead-turn",
          "type": "string"
        },
        "target": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "reason": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "id",
        "kind",
        "target",
        "reason"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "stop-lead",
          "type": "string"
        },
        "leadEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "member": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "id",
        "kind",
        "leadEpoch",
        "member"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "poll-lead",
          "type": "string"
        },
        "leadEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "member": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "id",
        "kind",
        "leadEpoch",
        "member"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "commit-lead-handover",
          "type": "string"
        },
        "leadEpoch": {
          "type": "integer",
          "minimum": 0,
          "maximum": 9007199254740991
        },
        "member": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "id",
        "kind",
        "leadEpoch",
        "member"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "pause",
          "type": "string"
        },
        "target": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "id",
        "kind",
        "target"
      ]
    },
    {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "id": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        "kind": {
          "const": "cancel",
          "type": "string"
        },
        "target": {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        }
      },
      "required": [
        "id",
        "kind",
        "target"
      ]
    }
  ]
}
```

### `TeamLeadState`

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "member": {
      "type": "string",
      "minLength": 1,
      "maxLength": 128
    },
    "epoch": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "status": {
      "type": "string",
      "enum": [
        "active",
        "holding",
        "handover",
        "needs-decision"
      ]
    },
    "stopPending": {
      "type": "boolean"
    },
    "handoverTo": {
      "anyOf": [
        {
          "type": "string",
          "minLength": 1,
          "maxLength": 128
        },
        {
          "type": "null"
        }
      ]
    },
    "handoverPhase": {
      "type": "string",
      "enum": [
        "none",
        "stopping",
        "committing"
      ]
    },
    "hold": {
      "anyOf": [
        {
          "$ref": "#/$defs/TeamHold"
        },
        {
          "type": "null"
        }
      ]
    },
    "retryAt": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "retrying": {
      "type": "boolean"
    },
    "retries": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "crashRetries": {
      "type": "integer",
      "minimum": 0,
      "maximum": 9007199254740991
    },
    "personPending": {
      "type": "boolean"
    }
  },
  "required": [
    "member",
    "epoch",
    "status",
    "stopPending",
    "handoverTo",
    "handoverPhase",
    "hold",
    "retryAt",
    "retrying",
    "retries",
    "crashRetries",
    "personPending"
  ]
}
```
