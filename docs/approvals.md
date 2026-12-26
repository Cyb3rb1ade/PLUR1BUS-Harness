# Permissions and approvals (D109)

Status: D109 D1-D9 implemented on branch `feat/d109-approvals-grants` (2026-10-07). §9 follow-ups 1, 3, 4, 7, 9 and the listed
items of 10 closed on `grok/d109-followups` with named tests (chapter 9). Hand-written. Authority: D109 in
`docs/superpowers/specs/2026-09-28-basics-quality-bar-design.md` (from "D109 - Permission and approval model"). Code:
`packages/core/src/policy/` (decision), `packages/core/src/approvals/` and `packages/core/src/grants/` (store, service, RPC),
`packages/core/src/rbac/{surface,connection-surface}.ts` (surface trust), `crates/plur1bus/src/commands/{grant,approval}.rs`
(CLI). Reference pages: `docs/policy-evaluator.md` (the pure evaluator), `docs/rbac.md` (RBAC and human-only actions),
`docs/cli.md` (generated), `docs/rpc.md` (generated).

This page is in two parts, **English** (complete) and **Deutsch** (the same chapters, same numbering, shorter). Tables and
commands are given once, in the English part. Where the code and the spec differ, this page describes the code and says so
(chapter 9 and the notes marked "Deviation").

# English

## 1. The model in one paragraph

Every tool call an agent makes goes through one function, `decide()` in `packages/core/src/policy/decide.ts`, called by the
tool dispatcher after argument validation and before execution. It returns exactly one of `allow`, `ask` (a person must
decide) or `deny` (class `never`). Precedence, first match wins: credential deny-list, then `never` capabilities, then the
behaviour-layer `tools.deny`, then grants, then roots and defaults. Outside the agent's roots the default is approval.
**Nothing is ever approved automatically**: not on a timeout, not by an absent answer, not by a headless run, not by a model
claiming that the user agreed, not by a broken store. Only a person, acting on a surface that is trusted for the risk of the
request, can approve or grant, and that decision is a record in a tamper-evident store (chapter 5).

The two layers are separate and both must pass. `authorize()` (`docs/rbac.md`) decides what a human principal may ask of the
harness; `decide()` decides what an agent may do for that person.

### 1.1 Precedence in the code

| Step | Rule | Result |
|---|---|---|
| 1 | `flags.denyListHit` (computed by the path layer, never by the evaluator) | `deny` reason `deny-list` |
| 2 | capability class `never` (`harness.admin`, `credential.entry`, `captcha.solve`, `input.monitor`, `policy.bypass`), an unknown capability id, a `secrets.use` without a declared slot | `deny` reason `policy-never` |
| 3 | `tools.deny` of the behaviour layer: exact names or `*` globs, case-folded; an entry that is not a non-empty string denies everything | `deny` reason `policy-never` |
| 4 | subject limits: an A2A peer reaches no tool; token scopes only narrow; a sub-agent needs the capability in its hand-off scope | `deny` |
| 5 | class from roots and defaults, the per-agent move between `allowed` and `approval`, then the floors below | `allow` (default or override), or continue |
| 6 | a grant that applies (chapter 2) | `allow` via `grant` |
| 7 | fatigue guards: the same action hash already denied in this task, or 10 prompts in the last hour for this task | `deny` reason `repeat-denied` or `prompt-cap` |
| 8 | otherwise | `ask` |

Floors nobody lowers (the class becomes at least `approval`): a privileged or irreversible call, a batch (more than 20 targets,
or flagged), effect `money`, `external` or `local-destructive`, and any write outside the roots. A per-agent `allowed` override
never lifts the approval that applies outside the roots, and a capability that is not lowerable (grant ceiling `once`, minimum
surface T3, or class `never`) ignores overrides. An effect string outside the vocabulary counts as `money`.

## 2. Grants

A grant lets an agent use a capability without a prompt each time. It belongs to a *(person, agent)* pair: a grant one person
gives an agent never applies when that agent acts for another user. Only a person creates one: either as the answer to an
approval request (`once`, or a wider scope chosen while approving) or with `plur1bus grant add` / `grant.create` (`task`,
`session`, `always`).

### 2.1 Scopes and lifetimes

The numbers live in `DEFAULTS` in `packages/core/src/policy/capabilities.ts` and nowhere else.

| Scope | Bound to | Ends |
|---|---|---|
| `once` | one action: the SHA-256 of capability, tool, canonical arguments and resolved targets | on use (consumed atomically with the start of execution), or 10 minutes after creation unused |
| `task` | the task id | when the task ends (`GrantStore.endTask`), or 24 hours after creation |
| `session` | the session id | when the session ends (`GrantStore.endSession`), or after 7 days without use |
| `always` | the *(person, agent)* pair, optionally a project; a headless job's standing grant also carries a `jobId` | revocation, or 90 days without use (restarts at every recorded use); `--expires` can only shorten it |

A decision that uses an `always` grant at least 90 days old carries `reviewDue` (`grantReviewDue`). Uses are chained at most
once per hour per grant (`USE_RECORD_GRANULARITY_MS`), which is all the 90-day clock needs. A use is recorded only on a grant that is still
within its lifetime: a lapsed grant is never revived by `markUsed`. `--expires` must lie in the future, and a path grant must name a
canonical absolute path with at least one segment (no `/`, trailing or doubled separator, or `.` segment); identifier fields are
capped at 256 characters.

*Deviation (action hash):* the spec binds `once` to capability, tool, arguments, targets, `cwd` and environment names. The
dispatcher hashes capability, tool, canonical arguments and targets (`ToolDispatcher.#buildCall`); `cwd` and environment names
are not part of the hash today.

### 2.2 Limits per capability

Columns: default class inside / outside the roots ("ask" is the class `approval`), highest grant scope (the ceiling; "-" means
no standing grant exists), lowest surface that may decide (chapter 3), base risk.

| Capability | Inside / outside roots | Ceiling | Min surface | Base risk |
|---|---|---|---|---|
| `fs.read` | allowed / ask | always | T1 | low |
| `fs.write` | allowed / ask | always | T1 | low |
| `fs.delete` | ask / ask | task | T2 | high |
| `shell.exec` | ask / ask (allowed for an allowlisted command inside the roots) | always | T2 | medium |
| `proc.signal` | ask | session | T2 | medium |
| `pkg.change` | ask | once | T2 | high |
| `sys.read`, `net.fetch`, `secrets.use` (declared slot only), `agent.delegate` | allowed | - | - | low |
| `clipboard.read` | ask | session | T1 | low |
| `net.submit` | ask | session | T2 | medium |
| `comm.send` | ask | session | T2 | high |
| `net.publish` | ask | always (public: once) | T2 (always: T3) | high |
| `money.spend` | ask | once | T3 | critical |
| `os.privilege` | ask | once | T3 | critical |
| `os.grant` | ask | always | T3 | high |
| `os.script` | ask | session | T2 | medium |
| `screen.capture` | ask | session | T2 | medium |
| `ui.control` | ask | session | T2 | high |
| `remote.control` | ask | always | T3 | critical |
| `harness.admin`, `credential.entry`, `captcha.solve`, `input.monitor`, `policy.bypass` | **never** | - | - | critical |

Further ceilings are computed per call (`maxScopeFor`): a batch is `once` only, a target in a home, drive-root or system tree
is at most `task`, a public publication is `once`. `grant.create` refuses a `never` capability (`E_DENIED` reason
`policy-never`), a scope above the ceiling (`E_INVALID_PARAMS` reason `ceiling-exceeded`) and a scope the connection's surface
is too low for (`E_DENIED` reason `surface-untrusted`). A `once` grant cannot be created directly; it exists only as the answer
to a request. For a capability with no ceiling that a floor still forces to ask, approving is a single use of the request
itself and creates no grant.

A grant matches by `action` (`once`), by `capability` (the whole capability inside the roots, never outside them), or by `path`
with `read` or `write` access (write implies read) and a `recursive` flag; a non-recursive path grant covers the directory's
direct children only. No standing grant applies to a batch, a privileged call or effect `money`. A `shell.exec` capability grant
without an OS sandbox applies only if the person acknowledged "not sandboxed" when creating it. When a person approves a request
with a scope wider than `once`, the grant is narrowed to the call's own targets (the parent directory of each target,
non-recursive, with the call's access) and is never built from a masked or truncated target list.

A grant also stops applying when it is revoked, consumed, past its lifetime or `--expires`; when it was created on a surface
below what the call now needs; when it is bound to another task, session or project; and, for standing grants, when the turn is
tainted and has read private data (3.5).

### 2.3 Revocation

`plur1bus grant revoke <id>` / `grant.revoke` is immediate: the next `list` no longer yields the grant and `get` returns it flagged `revoked` (the evaluator never applies a revoked grant); a call that is
already running finishes, the next call is decided again. Revoking an ended grant changes nothing. Revocation only narrows, so a
broken chain or a failing audit line never blocks it.

## 3. The approval flow

When `decide()` answers `ask`, the dispatcher hands an `ApprovalAsk` to the approval service (`approvals/service.ts`). The
service stores a request, announces it, and the call waits for a person.

### 3.1 What a request contains

The harness computes everything a person sees; the model writes none of it. A request (`ApprovalRecord` on the wire) carries:
the capability, tool, effect, risk (`low`, `medium`, `high`, `critical`) and `reversible`; the computed flags; the targets
(redacted; at most 50 are stored, 200 are sent); a summary that is the canonical JSON of the arguments, redacted and cut to
2048 characters, plus the size and SHA-256 of the full arguments; the subject (kind and agent id), the principal and the
turn, task and session ids; the action hash; the grant options (narrowest first, each with the surface it needs) and the
`requiredSurface` for the narrowest one; `tainted` and `taintSuspended`; the surface the call came from. A request binds
*(request id, action hash, principal, subject, turn, task, session)* and a one-time nonce. The nonce stays inside the core: it
is not in any RPC record or notification; a session decides without it, and only a channel relay that holds one passes it back
for comparison.

The record also carries additive `agentReason` (at most 2048 characters) and `diff` (at most 8192) when the call site
supplied them; both pass the same redactor as the argument summary (#464) and are labelled unverified. Turn provenance is
still not on the record.

### 3.2 Surface trust, T0 to T3

An approval scope must appear in the persisted request's `grantOptions`, even when
the capability ceiling or the deciding surface would allow more. An unoffered scope
is refused with `scope-unavailable` before deciding the request or creating a grant;
the request and nonce remain usable for an offered choice. An empty list permits
no approval scope. Denial remains available without granting a scope.

A decision is accepted only from a surface that is trusted for the request (`surfaceMayDecide`): the surface must be at least
`requiredSurface` for the chosen scope, the scope must be within the ceiling, and a T1 surface may decide only a `low` risk
`fs.read`, `fs.write` or `clipboard.read`. The required surface is the larger of the capability's minimum and the level of its
risk (low T1, medium and high T2, critical T3); `always` for `fs.write` or `shell.exec` outside the roots, `always` for
`net.publish` or `remote.control`, a public publication and a home, drive-root or system-tree target all need T3.

| Level | Surfaces (`rbac/surface.ts`, a pure function of facts the core established) | May decide |
|---|---|---|
| T3 | desktop app; CLI on a TTY of the owning OS user; web with a step-up (WebAuthn or TOTP) within the last 5 minutes | everything decidable |
| T2 | web session without a current step-up; a private chat with a linked identity, a valid one-time nonce and a first-party channel module (a third-party module only when the person opted it in) | low to high risk; not `money.spend`, `os.privilege`, `remote.control`, `always` grants that need T3 |
| T1 | the inbound ACP editor that started the session | low risk `fs.read`, `fs.write`, `clipboard.read` only |
| T0 | group chats, unlinked identities, MCP clients, A2A peers, agents, model output, tool results, a CLI without a TTY, anything malformed or unknown | nothing |

**What the core actually derives today** (`rbac/connection-surface.ts`, used by every `grant.*` and `approval.*` handler):

- A connection that passed `core.auth` proved one thing: its peer could read `run/core.token`, a file of the owning OS user. The
  core cannot tell from the socket whether a human sits at a terminal, whether the peer is the desktop app, or whether it is a
  process an agent started as the same OS user. So a **person principal on a token connection without attestation is T1**
  (`UNATTESTED_LOCAL_SURFACE`; owner decision 2026-10-08, #192): only low-risk requests (`fs.read`, `fs.write` within roots,
  `clipboard.read`) are decidable, and no standing grant above T1 – in particular no long-lived blanket grant – can be created
  without attestation. One OS-backed confirmation can lift a single approval to T2 (3.2.1).
- **T3 needs a server-side attestation**: `CoreOptions.rbac.attest` returns `desktop-app`, `cli` with TTY and owner, or
  `web-step-up`, and runs inside the core process; no request field reaches it. An attestation can only raise a person above T1.
  Nothing in this repository supplies one yet (the OS confirmation of 3.2.1 lifts to T2 only), so **no T3 decision is possible over RPC today**: `money.spend`, `os.privilege`,
  `remote.control`, a public `net.publish`, `os.grant`, and `always` for outside-roots `fs.write` or `shell.exec` cannot be
  approved or granted yet. The CLI's own TTY check (chapter 6) is a client-side guard against accidents, not a trust level the
  core sees.
- An agent principal, an absent principal and a principal that is not `kind: "person"` are T0, with or without attestation.
- The T1 (ACP editor) and channel (T2 by nonce) paths exist as pure functions and as `ApprovalService.decide` with a nonce; no
  editor or channel module is connected to them yet.

**Known limit.** An agent that can run shell commands as the same OS user can read `run/core.token` and connect as the local
owner. Since #192 that connection is only T1, so it can decide low-risk requests but not medium or high ones, and cannot mint
a standing grant above T1 on its own: for a T2 decision it would need the person at the machine to answer an OS dialog
(3.2.1), which the token does not give it. The remaining exposure is the low-risk set itself, a dialog the person confirms
without reading it (the text names agent, capability and scope), and a replaced helper binary (see the threat model); the exec
sandbox should still deny `run/` and `state/` to agent processes, and no tool may ever hand out the token.

#### 3.2.1 OS-backed attestation: one confirmation lifts one approval to T2

Owner decision (#192, option C): the promise "a person can approve anything for up to 90 days" stays, and it costs one
confirmation by the operating system. A person on an unattested local connection (T1) who decides a request that needs T2
(`requiredSurface` 2 for the chosen scope, for example `shell.exec`, `pkg.change`, an outside-roots `fs.write`) triggers this:

1. `approval.decide` without `attest`: the core answers `E_APPROVAL_REQUIRED reason=attestation-required` with the method it
   will ask for in `detail` (`touch-id`, `macos-password`, `windows-hello`, `uac`, `polkit`). Nothing is shown and nothing is
   decided, so a surface can say "Confirmation by Touch ID needed" first.
2. `approval.decide` with `attest: true`: **the core** starts the native helper `plur1bus-attest` (a child process, JSON over
   stdin/stdout, one line each way) and the operating system shows its own dialog on this machine: Touch ID with the account
   password as fallback (macOS, LocalAuthentication `deviceOwnerAuthentication`), Windows Hello or, without it, the UAC consent
   prompt (Windows), polkit `org.plur1bus.approve` with the user's own password (Linux, policy file shipped in
   `crates/plur1bus-attest/policy/`). The dialog text says which agent, which capability and which scope.
3. On success the core decides this one request at surface 2 and records `decisionSurface 2`, the audit line carries
   `attestedVia: "attested:<method>"`, and the grant (every scope, including `once`) stores the same origin (`attestedVia` on
   `GrantRecord`, part of the chained grant definition, so it cannot be edited out of the row unnoticed). A `session` or
   `always` grant created this way is a normal T2 grant, up to 90 days unused for `always`.

What an attestation is bound to (all checked by the core, none of it taken from the helper's say-so alone):

- **The concrete approval.** The hash sent to the helper covers the request id, its action hash, the capability, the scope (so the
  duration), the delegable flag, the agent and the person. A confirmation for `session` is not one for `always`, and not one for
  another request.
- **A nonce, once.** A fresh random nonce per attempt; the helper must echo it with the action hash. A reply with a nonce the
  core did not issue is `mismatch`; one the core already consumed is `replay`. A nonce is spent whatever the reply says.
- **At most 60 s** (`MAX_ATTEST_TTL_MS`): the core kills a helper that is still waiting, and a confirmation time outside the
  attempt's window is `mismatch`.
- **Fresh.** Every request opens a new OS dialog; there is no cached `sudo`-style timestamp and no remembered authorization
  (the polkit action has no `_keep`).

When it does not apply or does not work, the approval simply stays where it was:

| Situation | Answer |
|---|---|
| A request T1 may decide (low risk) | decided at T1; `attest` is ignored |
| The request needs T3 (`critical` risk, `always` outside-roots `fs.write` or `shell.exec`, `net.publish`, `remote.control`, ...) | `E_DENIED surface-untrusted`, no dialog: the OS confirmation lifts to T2 only |
| An agent principal | `E_DENIED agent-principal`, the helper is never started |
| A decision relayed with a nonce (a chat channel) | never opens a dialog on the host; `surface-untrusted` |
| No helper (not installed, container mode `PLUR1BUS_CONTAINER=1`, no graphical session, no polkit agent) | `E_NOT_AVAILABLE reason=attestation-unavailable`; the request stays pending at its T1 limits and nothing else breaks |
| Cancelled, timed out, failed, replayed or mismatched confirmation | `E_DENIED reason=attestation-failed`, `detail` = `cancelled` \| `timeout` \| `failed` \| `replay` \| `mismatch`; the request stays pending |
| A second decision of the same request while its dialog is open | `E_CONFLICT reason=attestation-in-progress` |

A connection the embedder attests through `CoreOptions.rbac.attest` (T3) never reaches the helper. `grant.create` is **not**
part of this flow: creating a standing grant directly (without an approval request) from a T1 connection is still
`surface-untrusted`; the person approves a request and picks the scope there.

Audit: `attestation.requested` (before the dialog; if it cannot be written, no dialog opens) and `attestation.result`
(`attestationOutcome` `confirmed` \| `cancelled` \| `timeout` \| `unavailable` \| `failed` \| `replay` \| `mismatch`, `method`), both
keyed to the request and the action hash, never the nonce. The core finds the helper through `PLUR1BUS_ATTEST_BIN` (set by the
CLI and the supervisor to the `plur1bus-attest` beside their own executable) or `CoreOptions.attestation.helper`; it must be an
absolute path to a regular file that is not group- or world-writable, owned by root or the core's user, in a directory with the same properties. A release build also pins the helper's content: the core passes `PLUR1BUS_ATTEST_SHA256`
(and `PLUR1BUS_ATTEST_TEAM_ID` on macOS, `PLUR1BUS_ATTEST_WIN_THUMBPRINT` on Windows) from the build constants, verifies the file
before every start and after the reply, and on a deviation answers `attestation-unavailable` with the reason in the audit
(`reason`: `helper-hash-mismatch`, `helper-signature-invalid`, ...), never a dialog. Threat model and limits: `docs/rbac.md` ("OS-backed
attestation") and `docs/security/os-attestation-2026-10.md`.

### Delivery of the helper / Auslieferung des Helpers

Portable release archives include `bin/plur1bus-attest[.exe]` beside `bin/plur1bus[.exe]`; the CLI locates the
helper beside its own real executable and supplies the SHA-256 baked at build time to the Core. Signing happens
before hashing; optional team ID/Authenticode thumbprint pins come from repository variables. If these variables
are absent, the build logs a warning and uses the hash plus ownership/permissions checks. The helper and its
parent directory must be root-owned or owned by the Core's user and must not be group/world-writable (`0755`).
Linux archives include the polkit policy; nfpm installs it, while portable/Homebrew users install it explicitly.
A graphical session and polkit agent are still required. The separate legacy native installer/update feed is
not covered. Build order, public variables and packaging instructions: [release.md](release.md#attestation-helper-delivery).

### 3.3 Timeouts and the absent person

- A foreground call waits **10 minutes** (`DEFAULT_FOREGROUND_WAIT_MS`). Then it returns "not approved, parked" to the agent
  (a typed `tool-not-approved` result naming the request id), which continues with work that needs no approval. The request
  stays open and decidable.
- The request lives **24 hours** from creation (`DEFAULT_REQUEST_TTL_MS`). After that its status is `expired`, which is a denial:
  a decision, a cancel or a use is refused with reason `approval-expired`. An approved request that was never used expires the
  same way.
- If a person approves a parked `once` request later, the grant that results is valid for 10 minutes; the agent has to repeat
  the identical call (same action hash) in that window.
- Nothing is approved by timeout, by closing a surface, by an abort (the request is cancelled), by a service shutdown or by a
  store error. All of these end as "not approved".

*Deviation (parking):* the spec has the whole task park as "waiting for approval" and repeats the notification once. The
implementation returns the parked answer to the single call; there is no task-level state and no repeated notification.

### 3.4 Approval fatigue

Implemented: a request identical (same action hash) to one denied in the same task is refused without asking (`repeat-denied`);
more than 10 requests for one task within an hour are refused, not queued (`prompt-cap`). The "task" is the task id, or the
session id when the call has no task. Not implemented from the spec: one open prompt per agent and surface, grouping several
requests on one card, the offer of a narrow standing grant after the third similar request, and a count on every surface.

### 3.5 Untrusted content (taint)

`decide()` honours a `taint` context: in a tainted turn that has read private data, standing grants and per-agent overrides for
`net.submit`, `comm.send`, `net.publish` and any `external` effect are suspended, and the call asks (a `once` grant still
applies). No producer of this context exists in the core yet; the field comes from the dispatcher's `policyContext` hook.

### 3.6 Hand-offs

A sub-agent never inherits the caller's grants. It may use a referenced grant only if the person marked it **delegable** when
deciding (`--delegable`, "including helpers"), the grant belongs to the same person and the hand-off's task, and the capability
is inside the hand-off's `constraints.scope`. `ApprovalService.policyContext` verifies each id in `approvalsHeld`; a forged,
foreign, revoked or non-delegable id is dropped and audited as `approvals.held-rejected` (reasons `unknown`, `revoked`,
`not-delegable`, `task-mismatch`, `foreign-person`).

## 4. Headless runs

A cron job, background job or other unattended run executes with `ctx.headless = { jobId }` and may use **only standing grants
created for that job** (scope `always` with that `jobId`, set through the `jobId` parameter of `grant.create`). Session and task grants of the person who created the job never carry over, and a job grant never applies
to an interactive call. When no such grant covers an approval-class call, `headlessGate` (`policy/headless.ts`) turns the
`ask` into `deny` reason `policy-never`, rule `headless:no-job-grant`, **at once**: nothing is asked, nothing parks, nothing
waits, and the approval service refuses a headless ask in the same way. Silence is never approval.

*Deviation from the spec:* section 9 of the D109 spec says such a job "parks and notifies". The implementation follows the
owner's ruling for D5: refuse immediately as `never`. Parking can be added later by letting the gate pass an `ask` through.
The CLI has no `--job-id` flag on `grant add`; job grants are created through `grant.create` (RPC).

## 5. The store and `verify`

State lives in `<home>/state/approvals.sqlite` (never in `config.json`), opened on first use so that starting the core does not
touch the keychain. Tables: `approvals` and `grants` (projections for listing), `approval_chain` (the append-only event log)
and `chain_head`. **The chain is the authority**; the tables are never decided from.

**The chain.** Every entry stores the MAC of its predecessor and its own MAC, HMAC-SHA256 over `(prev, seq, ts, kind, refId,
nonce, payload)`. A keyed head row `(seq, mac, tag)` pins the newest entry. The per-installation key is 32 random bytes in the
secret store (`approvals.chain-key.v1`), created on first use; a stored value that is not a valid key is `corrupt` and is never
silently replaced, because replacing it would orphan every entry. Entries: `approval.requested`, `approval.decided`,
`approval.cancelled`, `approval.used`, `grant.created`, `grant.used`, `grant.consumed`, `grant.revoked`, `grant.ended`. A grant's
definition is chained when it is created; on every read the table row is compared with it.

**Ed25519 on decisions.** Each `approval.decided` entry also carries an additive Ed25519 signature over its HMAC (`node:crypto`,
same pattern as `packages/core/src/agents/signing.ts`). Signatures live in the side table `approval_signatures`; the HMAC
fields are untouched. Unsigned legacy entries remain valid. The signing identity is PKCS8 DER in the secret store
(`approvals.signing-key.v1`), created on first use. A stored value that is not an Ed25519 PKCS8 key is `corrupt` and is never
replaced (`packages/core/test/approvals/signing.test.ts`: "a corrupt signing key fails closed and is never replaced").

**Signing-key rotation.** Each signed decision stores the public key used to produce it. `verify()` reports `unsigned (legacy)`,
`signed-ok` or `signed-bad`. When a signer is loaded, `signed-ok` also requires that stored public key to equal the current
signer, so overwriting `approvals.signing-key.v1` with a new identity would mark every existing signed decision `signed-bad`.
Rotation is additive: keep v1, introduce a new name (`approvals.signing-key.v2`) in a release that accepts previously stored
public keys as well as the new one. There is no command that rewrites signatures. The HMAC chain key is independent and is
likewise never silently replaced.

**What `verify()` detects** (`approval.verify`, `plur1bus approval verify`; read-only):

| Finding (`reason`) | Meaning |
|---|---|
| `seq-gap` | an entry was deleted or inserted in the middle |
| `prev-mismatch` | entries were reordered or spliced |
| `mac-mismatch` | an entry was modified |
| `truncated`, `head-mismatch` | the tail was cut, entries exist beyond the pinned head, or the head was altered or removed |
| `nonce-reuse`, `duplicate`, `binding-mismatch` | replay and rebinding: a nonce used twice, a request decided or used twice, a decision, cancel or use that does not match its request |
| `malformed` | a payload that cannot be read |
| `signature-mismatch` | a stored Ed25519 signature on `approval.decided` does not verify (`signed-bad`); HMAC may still hold |

A result is `{ ok, entries, head, signatures }` or `{ ok: false, entries, head: null, brokenAt, reason, signatures }`.
`signatures` counts `{ unsignedLegacy, signedOk, signedBad }` and a `report` of `unsigned (legacy)`, `signed-ok` or
`signed-bad`. A broken chain is a finding, not an RPC error. Unsigned legacy entries do not fail integrity; a manipulated
signed decision does (`packages/core/test/approvals/signing.test.ts`).

**When the chain breaks** the core fails closed. Store operations that need the chain (request, decide, consume, cancel, list,
get) throw an integrity error, the approval service ends every waiting call as "not approved", and an `approvals.integrity-failure`
audit line is written. **Every grant at or after the first broken position is suspended**: `GrantStore` stops returning it to
`decide()`, and a grant whose row no longer matches its chained definition is suspended as well; `grant.list` shows the state
`suspended`. Grants chained before the break stay valid, but no new grant, request or decision can be recorded while the chain is
broken, and there is no repair command for this store. Revocation still works, because it only narrows. A revocation or an end that the chain records wins over a
table row that says otherwise.

**Not protected.**

- Code that runs as the person's OS user and can read the secret store holds the key and can forge a valid chain.
- Rolling the whole file back to an older, fully consistent copy is not detected.
- Deleting the database file removes every grant and request; the fresh empty chain verifies. Nothing becomes approved by it.
- A backup has this file and not the two keys. Restored on another computer the chain is broken (`mac-mismatch`) until both keys
  are passed on or the file is moved away: `docs/ops/backup-restore.md`, „Auf einem anderen Rechner“.
- The store detects tampering by anything weaker than these; it does not stop malware with the person's rights.
- `verify()` runs when asked (CLI or RPC), at core start (skipped if the store file is absent, so first use still opens the
  keychain) and daily as the system job `approvals.integrity` (`packages/core/src/approvals/integrity-job.ts`).
  `1staid check approvals.integrity` calls the same `approval.verify`; it skips when the core is down
  (`crates/plur1bus/src/commands/firstaid.rs` `approvals_integrity_skips_when_core_is_down`).

## 6. CLI and RPC

All commands are `[experimental]` and need a running core (`plur1bus daemon start`). Every command accepts `--json` and
`--home`; `--json` documents carry `schema`: `grant.list/1`, `grant.get/1`, `grant.add/1`, `grant.revoke/1`, `approval.list/1`,
`approval.pending/1`, `approval.decide/1`, `approval.verify/1`, `approval.audit/1` (failures: `error/1`). The full flag lists are in `docs/cli.md`
(generated; do not copy them here). Ids: grants `grt_...`, requests `apr_...`.

```text
# Standing permissions (scope task, session or always; once exists only as the answer to a request)
plur1bus grant list --agent bernd --state active
plur1bus grant show grt_0123456789abcdef01234567
plur1bus grant add fs.read --agent bernd --scope always --path /srv/shared/notes --access read --recursive --expires 30d
plur1bus grant add fs.write --agent bernd --scope task --task-id t_42 --path /srv/shared/out --access write
plur1bus grant revoke grt_0123456789abcdef01234567 --reason "project finished"

# Requests
plur1bus approval pending
plur1bus approval list --status pending --agent bernd --limit 20
plur1bus approval show apr_0123456789abcdef01234567
plur1bus approval approve apr_0123456789abcdef01234567 --scope session
plur1bus approval approve apr_0123456789abcdef01234567 --yes --json
plur1bus approval deny apr_0123456789abcdef01234567

# Integrity
plur1bus approval verify
plur1bus approval audit --limit 50
```

Behaviour worth knowing:

- `approval approve` prints the request first (on stderr, so `--json` stays one document), then asks `[y/N]` on a terminal.
  Without a terminal, or with `--json`, it refuses unless `--yes` is given, and it refuses before connecting to the core
  (exit 2, reason `confirmation-required`). With no `--scope` it uses the narrowest option the request offers; a scope the
  request does not offer is refused (reason `scope-not-offered`). There is no password path and no nonce argument.
- `grant revoke --reason` is echoed in the output only; `grant.revoke` takes just an id.
- The CLI sends no connection attestation, so the core sees it as T1 (3.2). For a request that needs T2, `approval approve`
  prints what the core asks for ("This decision needs one confirmation by the operating system: Touch ID ..."), repeats the
  decision with `attest: true` and the OS dialog appears on this machine; the result shows "confirmed by the operating system
  (attested:touch-id)". Without a helper it exits 2 with `attestation-unavailable`. Requests that need T3 cannot be approved from the CLI yet.
- Exit codes: **0** success. **1** the core refused or reported an error (`E_DENIED`, `E_NOT_FOUND`, `E_CONFLICT` for a request
  that is no longer pending, and so on), and `approval verify` when the chain is broken (it prints the first broken position and
  the reason). **2** a usage error found before any call (a missing `--task-id` or `--session-id`, `--limit` out of 1-500, `approve`
  without confirmation, a declined prompt) and `E_NOT_AVAILABLE` or `E_APPROVAL_REQUIRED` from the core. **3** `E_LOCKED`.

### RPC methods

Ten methods, all `x-server: core`, experimental, **for person principals only** (the surface level and the person come from the
authenticated connection, never from params). RBAC roles per method are in `docs/rbac.md`.

| Method | Purpose | RBAC action (roles) |
|---|---|---|
| `grant.list` | grants of the caller, filter `agent`, `capability`, `state` (`active`, `revoked`, `consumed`, `suspended`), paged | `grant.read` (Owner, Admin) |
| `grant.get` | one grant of the caller; another person's grant is `E_NOT_FOUND` | `grant.read` |
| `grant.create` | a task, session or always grant; `match` is `capability` or `path` | `grant.write` (Owner, Admin) |
| `grant.revoke` | immediate; idempotent | `grant.write` (Owner, Admin) |
| `approval.list` | requests of the caller, filter `status`, `agent`, paged; `status=pending` is the pending queue | `approval.read` (Owner, Admin, Operator) |
| `approval.get` | one request | `approval.read` |
| `approval.verify` | verify the chain and Ed25519 decision signatures (read-only) | `approval.read` |
| `approval.audit` | redacted view of existing HMAC-chain entries (`approval.*`, `grant.*`); not a second log | `approval.read` |
| `approval.decide` | `approve` or `deny`, with `scope` and `delegable` | `approval.decide` (Owner, Admin) |
| `approval.cancel` | withdraw a pending request | `approval.decide` |

Errors: a request or grant of another person is `E_NOT_FOUND`, exactly like an unknown id. `E_DENIED` carries a `reason`:
`agent-principal`, `policy-never`, `surface-untrusted`, `approval-mismatch`, `approval-used`, `approval-expired`.
`E_INVALID_PARAMS` carries `scope-unavailable`, `ceiling-exceeded`, `invalid-grant`, `duplicate-id` or `bad-cursor`; `E_CONFLICT`
carries `not-pending`; a broken chain is `E_STORAGE` with reason `approval-chain-broken`.

### Notifications

`approval.requested`, `approval.resolved`, `approval.parked` and `grant.changed` are opt-in: a subscription must name them in
`events.subscribe`. They carry the wire record without the nonce. The RPC server cannot address one connection, so the rule is
applied to the whole audience: if **any** subscribed connection is not the person the request or grant belongs to, or lacks
`approval.read` / `grant.read`, the notification is withheld from all of them (and logged). An agent that subscribes therefore
silences the notification instead of reading it. `approval.resolved` is sent with the outcome `approved`, `denied`, `expired` or
`cancelled`; `grant.changed` is sent for `created`, `used`, `revoked`, `expired` and `suspended`. `approval.parked` is a wire
notification with the same shape as `approval.requested`. Used, expired, suspended and parked events reach only the affected
person when the audience is that person (`packages/core/test/approvals/notify.test.ts`).

## 7. Agents cannot touch this

`grant.read`, `grant.write`, `approval.read` and `approval.decide` are `humanOnly` actions in the RBAC table
(`packages/core/src/rbac/policy.ts`, `docs/rbac.md`). `authorize()` checks that flag first: a principal that is not explicitly
`kind: "person"` is refused with `E_DENIED` reason `agent-principal`, whatever its role, object rights, token scopes or
break-glass grant. Every handler repeats the check before any store is opened, so a handler registered without the RBAC guard
is still human-only, and an agent call never even opens the permission store. No role entry can open these actions to an
agent, and no RPC method takes a password, so there is no password or login route for an agent. The capability `harness.admin`
(class `never`) and `policy.bypass` cover the same ground on the tool side: no grant can exist for them. A model's claim that
a person approved something has no effect, because an approval exists only as a record in the store.

## 8. Audit

Every policy line goes through the core's audit sink (`logs/audit.log`, teed into the hash-chained `logs/audit-chain.jsonl`,
`docs/audit-chain.md`); the policy audit adds no second log. A decision that cannot be recorded refuses the call, and a grant
change is written inside the same database transaction as the change, so an unrecordable change rolls back. The outcome line
after execution is best effort, and so are lines about something already refused.

Actions: `policy.decision` and `policy.outcome` (every dispatcher decision and its result code), `approval.requested`,
`approval.decided`, `approval.parked`, `approval.expired`, `approval.cancelled`, `approval.consumed`, `approval.refused`,
`grant.created`, `grant.used`, `grant.consumed`, `grant.revoked`, `grant.ended`, `approvals.integrity-failure`,
`approvals.held-rejected`. A line carries who (person, agent, subject kind), session, task and job ids, tool, capability, effect,
risk, outcome, the rule or reason, grant id and scope, request id, action hash, the surface level of the call and of the
decision, the targets (at most 20, redacted), the boolean flags, and sizes and durations.

Redaction is an allowlist, not a filter: a key that is not listed is dropped, so file contents, tool results, arguments,
environment values and diffs cannot get in by accident. Every string passes the shared redactor (secret-shaped values, URL
credentials, `Authorization` credentials, credential-store paths) and is cut to 256 characters. Arguments are recorded as size
and SHA-256 only. The approval record keeps a redacted, length-bounded argument summary for the person who decides; the raw
arguments are not stored.

`plur1bus approval audit` / `approval.audit` is a redacted page of the existing HMAC chain (`approval.*` and `grant.*` kinds),
not a second log: no nonce, no payload, no MAC. Retention is that of the audit files (`docs/audit-chain.md`); the spec's
400-day setting is not a D109 store option.

## 9. Known gaps and follow-ups

Closed items name the test that covers them. Remaining items stay open.

1. **Tool dispatcher in the core.** Done since #293: the per-turn composition constructs a `ToolDispatcher`
   (`packages/core/src/composition/tools.ts`, `packages/core/src/provider.ts`). Agent tool calls reach `decide()` in a running
   core; `tests/system/turn-pipeline.test.ts` asserts a `policy.decision` audit line. D106 host-tool remaining names and the
   OS sandbox are tracked in `docs/milestones.md`, not here.
2. **WebMCP does not forbid the new methods by name.** `FORBIDDEN_PREFIX` in `packages/webmcp/src/provider.ts` lists `admin.`,
   `secret.` and others but not `grant.` or `approval.`. RBAC still refuses an agent principal, but the spec's "refused as WebMCP
   tools" is not enforced at the WebMCP layer.
3. **Registry name protection.** Done: `ToolRegistry` refuses a name that collides with a harness RPC method
   (`packages/core/test/tools/registry-reserved.test.ts` "refuses a name that collides with a harness RPC method (grant.create)",
   "refuses approval.decide"). First-party overlap (`exec.run`, `media.*`, `web.search`, host tools) stays registerable.
4. **`exec.run` once-grants.** Done: a `once` grant allows exactly one call (`packages/core/test/tools/exec/replay.test.ts`
   "a once grant allows exactly one call: consumeOnce at execution start; a stale list cannot reuse it"). `begin()` is on the
   exec `ApprovalPort` when the service supplies it. The exec types remain a separate `ApprovalPort` shape; moving exec fully
   onto the dispatcher is leftover host-tool work, not a grant-replay hole.
5. **Notification delivery needs an all-person audience** (6): one non-person subscriber withholds a notification from everyone.
   A per-connection address in the notify API would make it selective. Used, expired, suspended and parked events already reach
   only the affected person when the audience is that person (`packages/core/test/approvals/notify.test.ts`).
6. **No T3 attestation** (3.2): `CoreOptions.rbac.attest` has no supplier, so T3-only requests cannot be decided; the CLI TTY
   and the desktop app are not yet attested. The residual same-user-token risk stays until the exec sandbox denies `run/` and
   `state/` to agent processes. The OS confirmation of 3.2.1 lifts to T2 only. The portable release archives now ship the hash-pinned helper beside
   `plur1bus`, including a Linux polkit policy; nfpm, Homebrew and Scoop retain it. The separate legacy native
   installer/`update` feed still needs helper integration (see [release.md](release.md#attestation-helper-delivery)). The web
   approvals page is still a placeholder, so only the CLI drives the flow; the web texts (`approvals.attest.*`, de/en) and
   `attestationText()` are ready for it. The interactive macOS and Windows dialogs are verified by hand, not in CI.
7. **Ed25519 signatures and `approvals.integrity`.** Done: `approval.decided` entries are Ed25519-signed; HMAC is unchanged;
   unsigned legacy stays valid. Named tests: `packages/core/test/approvals/signing.test.ts` ("unsigned legacy entries remain
   valid and are reported as unsigned (legacy)", "a manipulated signed decision fails integrity as signed-bad; HMAC still holds",
   "a corrupt signing key fails closed and is never replaced"); `packages/core/test/approvals/integrity-job.test.ts`
   ("is a daily singleton system job named approvals.integrity", "fails when a signed decision was manipulated");
   `crates/plur1bus/src/commands/firstaid.rs` `approvals_integrity_skips_when_core_is_down`,
   `approvals_integrity_unsigned_legacy_is_ok_and_tampered_signed_fails`. Remote-control approvals on both ends (D108) are not
   built. Signing-key rotation is documented in chapter 5.
8. **Taint producer (2026-10-15 Draft):** the central ToolDispatcher result path records web.*, foreign MCP/peer and outside-root file provenance for the rest of the turn (`tools/sandbox/wiring.test.ts`). The existing evaluator suspends standing taint-sensitive/external grants; unrelated local grants are not broadened into this rule. Peer outputs outside this path remain open. Roots, deny flags, cwd/env still require a trusted classify() hook; no hook remains outside-roots.
9. **Task and session end.** Done: composition `openSessionService({ onSessionEnd })` also calls `grants.endSession(id)` (hostctl
   cleanup stays); collab task-end calls `grants.endTask(taskId)`. Named tests: `packages/core/test/grants/lifetime-core.test.ts`
   "a task-scoped grant ends when the collab task ends, not after 24h", "a session-scoped grant ends on session archive via
   composition onSessionEnd".
10. **Smaller spec items.** Done on this branch, with named tests: the model's reason and the diff on the request
    (`packages/core/test/approvals/rpc-approvals.test.ts` "puts the model's reason and diff on the request, masked like the
    argument summary"); `grant show` / `grant.get` (`rpc-grants.test.ts` "returns the caller's grant; another person's grant is
    E_NOT_FOUND like an unknown id", `crates/plur1bus/src/commands/grant.rs` `show_parses_an_id`); `approval show` and
    `approval audit` (`rpc-approvals.test.ts` "approval.audit lists redacted approval-related chain entries; another person's
    grant of the same store is invisible", `crates/plur1bus/src/commands/approval.rs` `parses_the_commands_and_their_flags`);
    the `approval.parked` wire notification and `grant.changed` for `used`, `expired` and `suspended`
    (`packages/core/test/approvals/notify.test.ts` "grant.changed used, expired and suspended, and approval.parked, reach only
    the affected person", `rpc-grants.test.ts` "using, expiring and suspending a grant emit grant.changed used, expired and
    suspended"); the inbox review nudge for 90-day-old `always` grants (`packages/core/test/inbox/producers.test.ts`
    "always-grants older than 90 days: one inbox item for that person, never audience all; a second run is deduped").
    Still open: parking of the whole task and the repeated notification (3.3), the fatigue features listed in 3.4, privilege
    escalation handling (`os.privilege` is a capability, the shell-layer rules for passwords are part of the host tools),
    Settings and `V2Approvals` screens.

# Deutsch

Dieselben Kapitel in derselben Nummerierung, kürzer. Tabellen, Befehle und Zahlen stehen einmal im englischen Teil; hier
stehen die Regeln. Wo Code und Spezifikation abweichen, gilt der Code.

## 1. Das Modell in einem Absatz

Jeder Tool-Aufruf eines Agenten läuft durch eine einzige Funktion, `decide()`, nach der Argumentprüfung und vor der Ausführung.
Das Ergebnis ist genau eines von `allowed`, `approval` (eine Person entscheidet) oder `never`. Vorrang, der erste Treffer
gewinnt: Credential-Deny-List, dann `never`-Fähigkeiten, dann `tools.deny`, dann Grants, dann Roots und Standardwerte. Außerhalb
der Roots ist der Standard eine Freigabe. **Nichts wird je automatisch genehmigt**: nicht bei Zeitüberschreitung, nicht durch
fehlende Antwort, nicht in einem Headless-Lauf, nicht durch eine Behauptung des Modells, nicht bei defektem Store. Genehmigen
oder einen Grant erteilen kann nur eine Person auf einer Oberfläche, der das Risiko der Anfrage zugetraut wird; die Entscheidung
ist ein Eintrag in einem manipulationssicheren Store. `authorize()` (RBAC) und `decide()` sind getrennte Schichten, beide müssen
bestehen.

## 2. Grants

Ein Grant erlaubt einem Agenten eine Fähigkeit ohne Rückfrage. Er gehört zu einem Paar *(Person, Agent)*; handelt der Agent für
einen anderen Nutzer, gilt er nicht. Erteilt wird er nur von einer Person: als Antwort auf eine Anfrage (`once` oder ein weiterer
Scope) oder mit `plur1bus grant add` (`task`, `session`, `always`).

- **Scopes und Lebensdauer** (Zahlen aus `DEFAULTS`): `once` gilt für genau eine Aktion (Hash über Fähigkeit, Tool, Argumente,
  Ziele), endet mit der Nutzung oder 10 Minuten nach Erstellung; `task` endet mit dem Task oder nach 24 Stunden; `session`
  endet mit der Sitzung oder nach 7 Tagen ohne Nutzung; `always` endet durch Widerruf oder nach 90 Tagen ohne Nutzung, mit einem
  Prüfhinweis (`reviewDue`) ab 90 Tagen Alter. `--expires` kann nur verkürzen.
- **Grenzen je Fähigkeit:** die Obergrenze steht in Tabelle 2.2 (z. B. `money.spend`, `os.privilege`, `pkg.change` nur `once`;
  `fs.delete` höchstens `task`; `net.submit`, `comm.send`, `proc.signal` höchstens `session`). Ein Batch (mehr als 20 Ziele)
  ist nur `once`, ein Ziel in Home, Laufwerkswurzel oder Systembaum höchstens `task`, eine öffentliche Veröffentlichung nur
  `once`. `never`-Fähigkeiten (`harness.admin`, `credential.entry`, `captcha.solve`, `input.monitor`, `policy.bypass`) kennen
  keinen Grant. Ein Pfad-Grant deckt bei `--recursive` alles darunter, sonst nur die direkten Kinder; er trifft nie einen Batch,
  einen privilegierten Aufruf oder Effekt `money`. Bei einer Freigabe mit weiterem Scope wird der Grant auf die Ziele des
  Aufrufs verengt (Elternverzeichnis, nicht rekursiv).
- **Widerruf wirkt sofort:** der nächste Aufruf wird neu entschieden, ein laufender Aufruf endet normal. Widerruf blockiert
  weder eine gebrochene Kette noch eine fehlschlagende Audit-Zeile; ein Widerruf verengt ja nur.

## 3. Der Freigabe-Fluss

- **Inhalt einer Anfrage** (vom Harness berechnet, nie vom Modell): Fähigkeit, Tool, Effekt, Risiko, Umkehrbarkeit, Flags,
  Ziele und eine geschwärzte Zusammenfassung der Argumente (Größe und SHA-256 der vollständigen Argumente), Subjekt, Person,
  Turn-, Task- und Sitzungs-ID, Aktions-Hash, die angebotenen Grant-Optionen (engste zuerst, jeweils mit der nötigen
  Oberfläche), `tainted`. Die Nonce verlässt den Core nie. `agentReason` (höchstens 2048 Zeichen) und `diff` (höchstens 8192)
  stehen additiv auf dem Record, wenn die Aufrufstelle sie liefert; beide laufen durch denselben Redaktor wie die
  Argumentzusammenfassung (#464) und gelten als ungeprüft. Die Herkunft des Turns steht nicht auf dem Record.
- **Oberflächen-Vertrauen T0 bis T3:** T3 Desktop-App, CLI an einem TTY des OS-Nutzers, Web mit Step-up (5 min); T2 Web ohne
  Step-up, privater Chat mit verknüpfter Identität und einmaliger Nonce auf einem Erstanbieter-Kanal; T1 der ACP-Editor, der
  die Sitzung gestartet hat (nur `low`: `fs.read`, `fs.write`, `clipboard.read`); T0 Gruppenchats, MCP-Clients, A2A-Peers,
  Agenten, Modellausgabe, Tool-Ergebnisse: darf nichts entscheiden. Die nötige Stufe ist das Maximum aus dem Minimum der
  Fähigkeit und der Stufe des Risikos (low T1, medium und high T2, critical T3).
- **Was der Core tatsächlich ableitet:** eine tokenauthentifizierte lokale Verbindung einer Person ohne Attestation ist **T1** (Owner-Entscheidung 2026-10-08, #192): nur `low` ist entscheidbar, und ohne Attestation entsteht keine Dauerfreigabe oberhalb T1.
  Eine einzelne Freigabe lässt sich mit EINER Bestätigung des Betriebssystems auf T2 heben (3.2.1).
  Der Core kann am Socket nicht erkennen, ob ein Mensch am Terminal sitzt, ob es die Desktop-App ist oder ein Prozess, den ein
  Agent als derselbe OS-Nutzer gestartet hat. **T3 gibt es nur mit serverseitiger Attestation** (`CoreOptions.rbac.attest`, läuft
  im Core, kein Request-Feld erreicht sie). Heute liefert nichts eine solche Attestation; deshalb sind T2- und T3-Anfragen (mittleres und hohes Risiko, `money.spend`,
  `os.privilege`, `remote.control`, öffentliches `net.publish`, `always` für `fs.write` oder `shell.exec` außerhalb der Roots)
  über RPC noch nicht entscheidbar, auch nicht per CLI. Agent-Principals und fehlende Principals sind immer T0.
- **Bekannte Grenze:** Ein Agent mit Shell als derselbe OS-Nutzer kann `run/core.token` lesen und sich als lokaler Besitzer
  verbinden. Seit #192 ist diese Verbindung nur T1: er kann Anfragen niedrigen Risikos entscheiden, aber weder mittleres oder
  hohes Risiko noch eine Dauerfreigabe oberhalb T1 erzeugen. Für eine T2-Entscheidung bräuchte er den Menschen am Gerät, der einen
  OS-Dialog beantwortet (3.2.1); das Token liefert das nicht. Die Exec-Sandbox sollte `run/` und `state/` weiterhin für
  Agent-Prozesse sperren, und kein Tool darf das Token herausgeben.
**OS-gestützte Attestation (#192, Option C).** Eine Freigabe, die T2 verlangt (etwa `shell.exec`, `pkg.change`, `fs.write`
außerhalb der Roots), kann eine Person auf einer unattestierten lokalen Verbindung (T1) mit EINER Bestätigung des
Betriebssystems erteilen: Touch ID (Passwort als Rückfall) auf macOS, Windows Hello oder die UAC-Abfrage auf Windows, polkit
(`org.plur1bus.approve`, eigenes Passwort) auf Linux. Ablauf: `approval.decide` ohne `attest` antwortet
`E_APPROVAL_REQUIRED reason=attestation-required` (`detail` = Methode, damit eine Oberfläche "Bestätigung durch Touch ID nötig"
anzeigen kann); mit `attest: true` startet **der Core** den Helfer `plur1bus-attest` (Kindprozess, JSON über stdin/stdout), das OS
zeigt seinen eigenen Dialog (Agent, Fähigkeit und Scope stehen im Text), und bei Erfolg wird genau diese Freigabe als T2 gebucht
(`decisionSurface 2`, Audit `attestedVia: "attested:<methode>"`, der Grant trägt dieselbe Herkunft, auch bei `once`; bis zu 90
Tage bei `always`). Die Bestätigung gilt nur für diese Freigabe: gebunden an Anfrage, Aktion, Scope (also Dauer), Agent und Person,
Nonce nur einmal, höchstens 60 s, jedes Mal ein frischer Dialog ohne Zwischenspeicher. Nicht möglich bleibt: Agent-Principals
(Helfer startet nie), per Nonce weitergereichte Kanal-Entscheidungen, Anfragen, die T3 brauchen (kein Dialog), und `grant.create`
ohne Freigabe-Anfrage. Ohne Helfer (nicht installiert, Container-Modus, keine grafische Sitzung, kein polkit-Agent) antwortet der
Core `E_NOT_AVAILABLE attestation-unavailable`, die Anfrage bleibt auf ihren T1-Grenzen und nichts bricht. Abbruch, Zeitüberschreitung,
Fehler, Replay oder falsche Bindung: `E_DENIED attestation-failed` (`detail` nennt den Grund), die Anfrage bleibt offen. Siehe
`docs/rbac.md` und `docs/security/os-attestation-2026-10.md` für Bedrohungsmodell und Grenzen.

- **Zeitlimits:** Der Vordergrund wartet 10 Minuten, dann bekommt der Aufruf "nicht genehmigt, geparkt" und der Agent arbeitet
  an anderem weiter; die Anfrage bleibt entscheidbar. Nach 24 Stunden (ab Erstellung) ist sie `expired`, und das gilt als
  Ablehnung (`approval-expired`). Wird eine geparkte `once`-Anfrage später genehmigt, gilt der Grant 10 Minuten; der Agent muss
  den identischen Aufruf wiederholen. Abweichung: Die Spezifikation parkt den ganzen Task und wiederholt die Benachrichtigung
  einmal; umgesetzt ist nur die geparkte Antwort für den einzelnen Aufruf.
- **Ermüdungsschutz:** Eine Anfrage mit demselben Aktions-Hash wie eine im selben Task abgelehnte wird ohne Rückfrage
  verweigert (`repeat-denied`); mehr als 10 Anfragen je Task und Stunde werden verweigert, nicht eingereiht (`prompt-cap`).
  Nicht umgesetzt: ein offener Prompt je Agent und Oberfläche, Gruppierung, der Vorschlag eines engen Standing-Grants nach der
  dritten ähnlichen Anfrage.
- **Taint und Hand-offs:** In einem verunreinigten Turn, der private Daten gelesen hat, ruhen Standing-Grants und Overrides für
  `net.submit`, `comm.send`, `net.publish` und `external`-Effekte (es gibt noch keinen Lieferanten für diesen Kontext). Ein
  Sub-Agent erbt nie Grants des Aufrufers; er darf nur Grants nutzen, die die Person als `--delegable` markiert hat und die zu
  Person, Task und Hand-off-Scope passen; Fälschungen werden verworfen und als `approvals.held-rejected` protokolliert.

## 4. Headless-Regel

Ein unbeaufsichtigter Lauf (Cron, Hintergrundjob) darf **nur jobgebundene Standing-Grants** nutzen (Scope `always` mit `jobId`).
Sitzungs- und Task-Grants der Person gelten nie. Fehlt ein Grant für einen freigabepflichtigen Aufruf, wird er **sofort** als
`never` abgelehnt (`policy-never`, Regel `headless:no-job-grant`): nichts wird gefragt, nichts parkt, nichts wartet. Schweigen
ist nie Zustimmung. **Abweichung:** §9 der Spezifikation sagt "parkt und benachrichtigt"; die Umsetzung folgt der Owner-Vorgabe
D5 (sofort ablehnen). Parken ließe sich später ergänzen. `grant add` hat kein `--job-id`; Job-Grants entstehen über
`grant.create` (RPC).

## 5. Store und Verify

Der Zustand liegt in `<home>/state/approvals.sqlite`, nie in `config.json`, und wird beim ersten Gebrauch geöffnet. **Die Kette
ist die Autorität**, die Tabellen nur Projektionen. Jeder Eintrag trägt den MAC seines Vorgängers und einen eigenen
HMAC-SHA256-Wert; eine geschlüsselte Head-Zeile fixiert den neuesten Eintrag. Der Schlüssel (32 Zufallsbytes,
`approvals.chain-key.v1`) liegt im Secret-Store und wird nie stillschweigend ersetzt. `approval.decided` trägt zusätzlich eine
Ed25519-Signatur in der Seitentabelle `approval_signatures`; die HMAC-Felder bleiben unangetastet. Die Identität liegt unter
`approvals.signing-key.v1` und wird bei Beschädigung nie still ersetzt.

- **Was `verify()` erkennt:** Manipulation (`mac-mismatch`), Löschung oder Einfügen in der Mitte (`seq-gap`), Umordnung
  (`prev-mismatch`), abgeschnittenes Ende oder verändertes Head (`truncated`, `head-mismatch`), Replay und Umbindung
  (`nonce-reuse`, `duplicate`, `binding-mismatch`), unlesbare Payloads (`malformed`), eine gebrochene Ed25519-Signatur auf
  `approval.decided` (`signature-mismatch`, Report `signed-bad`). Unsignierte Alteinträge bleiben gültig (`unsigned (legacy)`).
  Der Report ist `unsigned (legacy)`, `signed-ok` oder `signed-bad`.
- **Bei Bruch** schlägt der Core fehlgeschlossen zu: Store-Operationen werfen einen Integritätsfehler, wartende Aufrufe enden
  als "nicht genehmigt", eine Zeile `approvals.integrity-failure` wird geschrieben, und **alle Grants ab der ersten gebrochenen
  Position sind suspendiert** (`grant list` zeigt `suspended`). Grants vor dem Bruch bleiben gültig; neue Anfragen, Entscheidungen
  und Grants sind unmöglich, solange die Kette gebrochen ist. Widerruf funktioniert weiter. Einen Reparaturbefehl gibt es nicht.
- **Prüfen:** `approval.verify` (RPC) und `plur1bus approval verify` (Exit 1 und erste gebrochene Position bei Bruch). Zusätzlich
  der Systemjob `approvals.integrity` täglich und beim Core-Start (übersprungen, wenn die Store-Datei fehlt) und
  `1staid check approvals.integrity` (Skip, wenn der Core nicht erreichbar ist).
- **Signaturschlüssel drehen:** Die Identität liegt unter `approvals.signing-key.v1`. Ein beschädigter Wert wird nie still
  ersetzt. Jede Signatur speichert den öffentlichen Schlüssel. `signed-ok` verlangt bei geladenem Signer, dass dieser Schlüssel
  dem aktuellen Signer entspricht; `v1` einfach zu überschreiben würde jede bestehende Signatur als `signed-bad` werten.
  Drehung ist additiv: `v1` behalten, einen neuen Namen (`approvals.signing-key.v2`) in einer Version einführen, die alte und
  neue Schlüssel akzeptiert. Es gibt keinen Befehl, der Signaturen umschreibt.
- **Nicht geschützt:** Code, der als OS-Nutzer läuft und den Secret-Store lesen kann, besitzt den Schlüssel und kann eine gültige
  Kette fälschen. Ein Zurückspielen einer älteren, in sich konsistenten Kopie wird nicht erkannt. Das Löschen der Datei entfernt
  alle Grants und Anfragen (nichts wird dadurch genehmigt). Der Store erkennt Manipulation durch alles Schwächere, er hält
  keine Schadsoftware mit den Rechten der Person auf.

## 6. CLI und RPC

Befehle: `grant list|show|add|revoke`, `approval list|pending|show|approve|deny|verify|audit`, jeweils mit `--json` (Schemas `grant.list/1` usw.)
und `--home`; Beispiele im englischen Teil. `approval approve` zeigt die Anfrage zuerst (stderr) und fragt am Terminal `[y/N]`;
ohne Terminal oder mit `--json` ist `--yes` Pflicht, sonst Abbruch vor dem Verbindungsaufbau (Exit 2). Exit-Codes: 0 Erfolg;
1 Ablehnung oder Fehler des Core und gebrochene Kette bei `verify`; 2 Aufruffehler vor jedem Call, `E_NOT_AVAILABLE`,
`E_APPROVAL_REQUIRED`; 3 `E_LOCKED`. Die CLI sendet keine Verbindungs-Attestation, der Core sieht sie als T1; verlangt eine Freigabe T2, zeigt `approval approve`, was
das OS fragen wird, wiederholt die Entscheidung mit `attest: true` und das OS-Fenster erscheint auf diesem Rechner.

RPC: `grant.list`, `grant.get`, `grant.create`, `grant.revoke`, `approval.list`, `approval.get`, `approval.verify`,
`approval.audit`, `approval.decide`, `approval.cancel`; nur für Personen, Person und Oberfläche stammen aus der Verbindung, nie
aus Parametern; eine fremde Anfrage oder ein fremder Grant ist `E_NOT_FOUND`. Notifications `approval.requested`,
`approval.resolved`, `approval.parked`, `grant.changed` (`created`, `used`, `revoked`, `expired`, `suspended`) sind Opt-in und
enthalten keine Nonce. Weil der Server keine einzelne Verbindung adressieren kann, wird eine Benachrichtigung **zurückgehalten,
wenn irgendein Abonnent keine berechtigte Person ist**; ein Agent, der abonniert, bringt sie also zum Schweigen, statt sie zu
lesen. `used`/`expired`/`suspended`/`parked` erreichen nur die betroffene Person, wenn die Audience genau diese Person ist.

## 7. Agenten

`grant.*` und `approval.*` sind für Agent-Principals gesperrt: Die Aktionen `grant.read`, `grant.write`, `approval.read` und
`approval.decide` sind `humanOnly`, `authorize()` prüft das zuerst und verweigert mit `agent-principal`, gleichgültig welche
Rolle, Objektrechte, Token-Scopes oder Break-Glass-Grants vorliegen. Jeder Handler wiederholt die Prüfung, bevor ein Store
geöffnet wird. Es gibt keinen Passwortweg: keine RPC-Methode nimmt ein Passwort, und für `harness.admin`, `policy.bypass` und
`credential.entry` kann kein Grant existieren.

## 8. Audit

Alle Policy-Zeilen laufen über den Audit-Sink des Core (`logs/audit.log`, zusätzlich in die Hash-Kette
`logs/audit-chain.jsonl`). Entscheidungen werden vor der Ausführung geschrieben; was nicht protokolliert werden kann, wird nicht
ausgeführt. Grant-Änderungen stehen in derselben Transaktion wie die Änderung. Protokolliert werden Entscheidung und Ergebnis,
Anfrage, Entscheidung, Parken, Ablauf, Abbruch, Verbrauch, Verweigerung, Grant-Anlage, -Nutzung, -Verbrauch, -Widerruf, -Ende,
Integritätsbruch und verworfene Hand-off-Verweise. Die Felder sind eine Allowlist; jede Zeichenkette läuft durch den
Redaktor und ist auf 256 Zeichen begrenzt; Argumente und Diffs erscheinen nur als Größe und Hash, Dateiinhalte und
Tool-Ergebnisse nie. `plur1bus approval audit` / `approval.audit` ist eine geschwärzte Sicht auf die HMAC-Kette, kein zweites
Log. Die 400-Tage-Aufbewahrung der Spezifikation ist keine Store-Option; es gelten die Audit-Dateien.

## 9. Bekannte Lücken und Folgearbeiten

Erledigte Punkte nennen den Test. Die übrigen bleiben offen.

1. ToolDispatcher im Core seit #293 (`packages/core/src/composition/tools.ts`, `tests/system/turn-pipeline.test.ts`
   `policy.decision`). Offene D106-Namen und die OS-Sandbox stehen in `docs/milestones.md`.
2. WebMCP-`FORBIDDEN_PREFIX` kennt `grant.` und `approval.` nicht (RBAC verweigert Agenten trotzdem).
3. Registry-Namensschutz: `packages/core/test/tools/registry-reserved.test.ts` ("refuses a name that collides with a harness
   RPC method (grant.create)", "refuses approval.decide").
4. `exec.run` verbraucht einen `once`-Grant: `packages/core/test/tools/exec/replay.test.ts` ("a once grant allows exactly one
   call: consumeOnce at execution start; a stale list cannot reuse it"). Der Exec-Port bleibt ein eigener Typ; `begin()` und
   `consumeOnce` sind angeschlossen.
5. Benachrichtigungen werden nur zugestellt, wenn alle Abonnenten berechtigte Personen sind. `used`/`expired`/`suspended`/
   `parked` erreichen die betroffene Person, wenn die Audience genau diese Person ist
   (`packages/core/test/approvals/notify.test.ts`).
6. Keine T3-Attestation; die OS-Bestätigung hebt nur auf T2. Die portablen Release-Archive enthalten den
   Hash-gepinnten Helfer `plur1bus-attest` und unter Linux die polkit-Policy. Der separate native Installer/`update`-Feed
   braucht weiterhin die Helper-Integration. Die Web-Freigabeseite ist
   noch ein Platzhalter. Die Same-User-Token-Grenze (Kapitel 3) bleibt, bis die Sandbox `run/` und `state/` sperrt.
7. Ed25519-Signaturen und `approvals.integrity`: `packages/core/test/approvals/signing.test.ts`, `integrity-job.test.ts`,
   `crates/plur1bus/src/commands/firstaid.rs` (`approvals_integrity_skips_when_core_is_down`,
   `approvals_integrity_unsigned_legacy_is_ok_and_tampered_signed_fails`). D108 (Freigaben auf beiden Seiten) ist nicht gebaut.
   Schlüsselrotation steht in Kapitel 5.
8. Taint hat im Draft vom 15.10. einen zentralen Lieferanten im ToolDispatcher (`tools/sandbox/wiring.test.ts`); Peer-Ausgaben außerhalb dieses Pfades bleiben offen. Die bestehende Regel suspendiert Standing-Grants für externe/taint-sensitive Aktionen. Roots, Deny-List-Flag, `cwd` und Umgebungsnamen hängen weiterhin an `classify()`.
9. Task- und Session-Ende: `packages/core/test/grants/lifetime-core.test.ts` ("a task-scoped grant ends when the collab task
   ends, not after 24h", "a session-scoped grant ends on session archive via composition onSessionEnd").
10. Erledigt auf diesem Branch: Modellbegründung und Diff
    (`packages/core/test/approvals/rpc-approvals.test.ts` "puts the model's reason and diff on the request, masked like the
    argument summary"); `grant show`/`grant.get`, `approval show`, `approval audit`; `approval.parked` und `grant.changed`
    `used`/`expired`/`suspended`; Inbox-Hinweis nach 90 Tagen für `always`-Grants
    (`packages/core/test/inbox/producers.test.ts` "always-grants older than 90 days: one inbox item for that person, never
    audience all; a second run is deduped"). Offen: Task-Parken und wiederholte Benachrichtigung, Ermüdungsschutz-Details in
    3.4, Rechteerweiterung (`os.privilege`, Passwortregeln der Host-Tools), Einstellungen und `V2Approvals`.

## OS confirmation status

`approval.get` and `approval.list` optionally include `osConfirmation`: required, pending/confirmed/denied/failed/not_required, platform and update time. It describes the current process's attempts; old resolved requests can omit it after restart. Pending T1 requests show whether OS confirmation is needed. The existing action-, person-, scope- and request-bound attestation remains mandatory for a T1 → T2 lift; a displayed confirmed state never authorizes another decision. Changes reuse `approval.requested`, through the existing permission-filtered notifier. The web queue shows pending device confirmation, success and failure.


### D106 sandbox follow-up (2026-10-15 Draft)

Production exec/host subprocesses now require sandbox ports. run/, state/, secrets, configuration and runtime binaries are denied. Owner-only tools.sandbox.required=false is audited before launch and warned in Doctor. This does **not** close §9.6 as a cross-platform acceptance claim: Windows isolation, Linux writable policies, hostctl/stdin/service adapters, hard containment and installer delivery remain open. See docs/handoffs/2026-10-15-d106-p1.md and p2.md for per-backend evidence. No T3 attestation supplier is added.


## Code-session worktree permission (D120 Q25)

`code.session.open` is a human-only method. When an interactive native CLI lacks access, the Core creates a D109
request for the **canonical worktree root**, with write access and a recursive match. The signed request has the
Core-owned `code-session-root` origin. Neither a tool name nor model-supplied arguments can select this origin.
The CLI shows the folder and asks once, then calls `approval.decide` with `scope: "session"` and `attest: true`.
The existing OS confirmation lifts that one T1 decision to T2; `grant.create` and the connection's trust stay unchanged.

This origin has one narrowly defined exception to the ordinary tool-request path rule: an approved decision creates
an exact recursive write grant and its read companion for this agent, person and Code session. It never grants the
parent directory. The only offered scope is `session`; `always`, `once`, task-wide permission and helper delegation
are refused for this request, including from a trusted T3 surface. Archive/replacement ends the grants through the
existing session lifecycle; closing a volatile Incognito session ends its grants too. Another session cannot use them.
Home roots, drive roots, system trees and the Harness's protected state/run tree remain denied.

Ordinary tool approvals still narrow each target to its **parent directory and direct children**, with
`recursive: false`. Spoofing `code.session.open` as a tool name or putting `origin`/`recursive` in model arguments does
not change that rule. A T1 connection without OS confirmation, an agent, ACP or a noninteractive run cannot bind an
ungranted root. A cancelled or disconnected request creates no binding. A pending code-root decision also requires
its live host session; after a Core restart it needs a fresh request. Request, decision, grant creation and session-end
revocation retain their normal D109 audit/chain records. No message or session event is rewritten.
