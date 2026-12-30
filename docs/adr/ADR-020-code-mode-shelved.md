# ADR-020: Code Mode for third-party tools is shelved; the frozen offer with `tool.invoke` comes first

**Status:** Proposed · **Date:** 2026-12-30 · **Deciders:** Christian (owner) · **Inputs:** owner decision D141-2 of 2026-12-23 (measure first, the result decides); the CM0 measurement of 2026-12-30, summarised below; [D120 design](../superpowers/specs/2026-10-30-harness-hygiene-coding-aci-design.md) §6.5; [Phase 4 plan](../superpowers/plans/2026-11-07-phase4-ts-core-to-rust.md), packages P4-42, P4-43 and P4-70. Code references are `file:line @ f50f727fa`.

## Context

In Code Mode the model does not see every third-party tool. It gets two fixed tools: one searches the catalogue, the other runs a short script that calls tools and returns one value. Cloudflare reports about 1,000 fixed tokens for an API with more than 2,500 endpoints ([Cloudflare](https://blog.cloudflare.com/code-mode-mcp/), checked 2026-12-30). Package CM adapts the idea to the harness in eight steps (CM0 to CM7) and eight rulings (R-CM-1 to R-CM-8). CM0 had to show whether it pays off here.

Three facts frame the answer.

- The harness never sends all tools. The router admits twelve per task (`packages/core/src/composition/provider.ts:361`). The session offer grows from turn to turn, up to a cap per model family: 128, 64 or 16 tools (`packages/core/src/toolcall/quirks.ts:20`).
- A better offer is already decided. On 2026-10-31 the owner chose an offer that is frozen at session start, plus one meta tool `tool.invoke` for every tool outside it (D120 §6.5, Q8). This is package H2-4, 2.5 agent days. It is not built, and the scopes of P4-42 and P4-43 do not name it.
- The dispatcher moves to Rust in P4-43. Code Mode cannot be built before that, because D129 allows no new TypeScript in the core.

### What CM0 measured

The runs used the real core over RPC, up to the provider adapter. The request bodies were captured there, and no request left the machine. The tool catalogues are synthetic: five invented servers with 100 tools, once with long and once with short descriptions. The model's behaviour was scripted. The runs therefore measure tokens and rounds, not how well a model writes scripts. A session has 24 turns, and 15 of them need third-party tools.

| Five servers, long / short descriptions | Today | H2-4 | Code Mode as planned | Code Mode on a frozen offer |
|---|---|---|---|---|
| Tool descriptions per request, tokens | 25,774 / 7,480 | 1,462 / 1,462 | 6,164 / 6,164 | 1,566 / 1,566 |
| Changes of the cached prefix in 24 turns | 13 / 13 | 0 / 0 | 15 / 15 | 0 / 0 |
| Third-party tasks finished, of 15 | 8 / 8 | 15 / 15 | 15 / 15 | 15 / 15 |
| Model requests in the session | 94 / 94 | 67 / 65 | 73 / 73 | 73 / 73 |
| Weighted input, thousand tokens | 1,142 / 821 | 575 / 467 | 676 / 594 | 364 / 302 |

Provisional: tokens are estimated as characters / 4. "Weighted input" counts new tokens with 1.25 and tokens read from the prompt cache with 0.1 (`packages/providers/schema/cache-profiles.json`).

What the numbers say:

- The frozen offer brings most of the gain. H2-4 halves the weighted input, and every third-party task finishes. Today a full session offer admits no tool that is found later, because earlier offers come first (`packages/core/src/toolcall/stable-tools.ts:32`). With the cap of 16 tools for local models, no third-party task finished at all.
- Code Mode as planned costs more than H2-4. R-CM-1 leaves the harness's own tools in the growing offer, so the cached prefix keeps changing.
- On top of a frozen offer, scripts save about a third more. The realistic flow assumed one test call per new tool and one failed run before a longer script. Nearly all of the saving comes from tasks with many similar calls and from large results that the model does not need to read. A single lookup gains nothing.
- Public numbers show the same pattern. On a benchmark with 75 tools, Anthropic measured 38 % fewer billed input tokens. Where each turn needs one or two calls in sequence, the cost rose by about 8 % ([Anthropic](https://platform.claude.com/docs/en/agents-and-tools/tool-use/programmatic-tool-calling), checked 2026-12-30).

## Decision

Shelve package CM. CM2 to CM7 are not built. The harness gets the decided offer first:

1. H2-4 (frozen offer plus `tool.invoke`) becomes a named part of P4-42 and P4-43.
2. `capabilities.search` returns a short signature for each match instead of the full JSON schema.
3. Large results go to the artifact store of D120 H1-4, which P4-43 already plans.

Code Mode stays documented here. It is reopened only when the conditions under "Revisit when" are met.

## Options considered

| | A: H2-4 first, Code Mode shelved (recommended) | B: Code Mode as planned | C: H2-4, then Code Mode on top | D: scripts run by the provider |
|---|---|---|---|---|
| Work | 2.5 agent days | 13 more agent days | 15.5 agent days | not estimated; an adapter change after H2-4 |
| New dependency | none | script interpreter | script interpreter | none |
| New attack surface | none: `tool.invoke` is rewritten into a normal call before dispatch | interpreter and script entry point | as B | third-party results stay in the provider's container for up to 30 days |
| Token effect | about half of today | less than A | about a third below A | as C, for one provider |
| Limits | tasks with many similar calls stay expensive | the prefix still changes | the gain depends on tasks nobody has counted | a pending call times out after about four minutes, so waiting for an approval fails; checked for Anthropic only |

**Trade-off.** C saves the most tokens. It pays for that with an interpreter, a second way into the dispatcher, and a place where injected text can chain calls without a model round in between. How much it saves depends on how often people ask for tasks with many calls, and nobody has counted that. A brings the larger and certain part now. It also keeps C open: a search that returns signatures is the first half of `tools.search`.

## Threat model for a reopened package

| Threat | Today | With scripts | Control needed before release |
|---|---|---|---|
| Text from server A makes the model send data to server B | External effects always ask. A call declared `read` runs without asking, and its arguments leave the machine | The same chain runs inside one call | One server per run in stage 1, or an approval when a run changes the server |
| A script reaches a tool without a decision | One dispatcher path | A second entry point | The core drives the script: start, call request, resume. The runtime returns requests and never holds a callable tool |
| The interpreter is attacked through the script | No interpreter | New surface in `plur1bus-tools` | One child process per run, sandboxed, without network and files; limits for time, steps and memory |
| The person approves code instead of an action | Each approval shows one call with its arguments | The card could show a script | Every inner call asks for itself. Approving the run covers nothing |
| A tool declared `read` writes anyway | Server hints never lower an effect (`packages/core/src/policy/effects.ts:42`) | The read-only stage relies on the declaration | Same rule; only declarations of installed extensions count |
| The search shows blocked tools | `capabilities.search` filters by policy | A second search could differ | Use the same filter, no second index |
| Loops cause cost or hit rate limits | 25 model rounds per turn, no limit on tool calls | Many calls in one round | Count inner calls per run and per turn |
| Nobody can tell which script made a call | One audit line per call | The link is missing | Parent field with the script hash |

## The eight rulings against today's code

| Ruling | Result | Evidence and change if reopened |
|---|---|---|
| R-CM-1: an addition, core tools stay direct | Partly right | A2A peers bring no tool descriptions; they are targets of the harness's own tools (`packages/core/src/composition/index.ts:518`). So only MCP and extension tools are left. The stable core lacks `exec.run` and `file.write` (`packages/core/src/toolcall/stable-tools.ts:3`), and the growing offer breaks the prefix. Needs the frozen offer first |
| R-CM-2: one gate per call | Right, outdated in detail | The ticket is now a type, `ApprovedAction`, for `exec` and `fs` only, and nothing is wired (`crates/plur1bus-tools/src/gate/mod.rs:31`). The audit fields have no parent (`packages/core/src/policy/audit.ts:22`). The egress gate covers MCP over HTTP (`packages/core/src/mcp/http.ts:17`); a stdio server is a normal process with its own network access |
| R-CM-3: runtime in the tools process, no JIT | Right, one piece missing | Only the core calls `plur1bus-tools`; there is no call back (`docs/tools-service.md`). Needs the start, call request, resume protocol |
| R-CM-4: search shows only what may be called | Right, wrong lists | `FORBIDDEN_EXACT` and `humanOnly` protect RPC methods and WebMCP, not agent tools. The names `tools.search` and `tools.run` cannot be registered, because `tools.` belongs to the RPC contract (`packages/core/src/tools/reserved-names.ts:33`) |
| R-CM-5: read-only first | Right, but thin | Imported MCPB packages declare every tool as `write` (`crates/plur1bus-ext/src/mcpb.rs:258`), and undeclared tools count as `external`. Stage 1 would exclude both. More than ten approval requests per task and hour are refused (`packages/core/src/policy/capabilities.ts:38`) |
| R-CM-6: origin and confidentiality are inherited | Right, incomplete | A third-party result taints the turn (`packages/core/src/tools/dispatcher.ts:311`), but a `read` call still runs without asking and sends its arguments out. MCP results carry origin and trust, no confidentiality level |
| R-CM-7: limits per run | Right, nothing exists | No turn budget counts tool calls. A large result is stored as `tool-result:<id>`, and no tool can read it (`packages/core/src/composition/index.ts:498`). Depends on H1-4 |
| R-CM-8: `off`, `shadow`, `on` | `shadow` does not work | A comparison needs a second full model run per turn. Use an arm in the coding benchmark and in `turn-eval` instead. The switch per model stays |

## What depends on P4-43

- CM4 to CM6 need the dispatcher, the turn loop and taint in Rust. `crates/plur1bus-core/src` has none of them yet.
- MCP calls stay behind `legacy.tool.execute` until P4-70, so scripts would call back into TypeScript before that.
- Approvals inside a run (CM5) need P4-22 in charge, not only ported.
- CM2, the runtime probe, depends on no package. It needs the owner's consent to a new dependency.
- P4-43 needs no change for Code Mode. A parent field in the audit record and a call counter can be added later without breaking stored data.

## Consequences

- **Easier:** one offer mechanism for all tools, a stable prefix, and third-party tools that also work with local models. No new dependency.
- **Harder:** tasks with many similar calls stay expensive, because every result enters the context. Arguments inside `tool.invoke` lose the provider's strict schema check; the harness validates them itself.
- **Revisit when** all three hold: H2-4 and H1-4 run in the Rust core; at least one in four third-party tasks needs five or more calls, counted over at least 200 real tasks; and a configured model solves such tasks with scripts at least as reliably as with direct calls, in a paired test.

## Open questions for the owner

1. Shelve package CM as described? Recommendation: yes.
2. Name H2-4 in the scopes of P4-42 and P4-43? Recommendation: yes. Otherwise the decision of 2026-10-31 has no package that builds it.
3. The open questions of the CM plan (script language, scope of stage 1, write calls from scripts, the harness as an MCP server in Code Mode form) need no answer while the package is shelved. Recommendation for a reopening: choose the language after the runtime probe; limit stage 1 to MCP and extension tools; allow write calls only after the read-only stage has been in use; keep the MCP server form deferred.
4. May a later test use scripts run by the provider (option D)? Recommendation: only with synthetic data, to find out whether the configured models write working scripts.

## Action items

1. [ ] Owner answers questions 1 and 2.
2. [ ] Phase 4 plan: add H2-4 to P4-42 (offer library) and P4-43 (rewriting `tool.invoke`).
3. [ ] Add one long session to `turn-eval`. Only 4 of its 24 turns follow another turn in the same session, so it can hardly show prefix changes.
4. [ ] Count third-party calls and result tokens per task in the H2-3 report, so that the reopening test has data.
