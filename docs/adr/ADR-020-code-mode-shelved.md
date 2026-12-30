# ADR-020: Code Mode for third-party tools is shelved; the frozen offer with `tool.invoke` comes first

**Status:** Proposed · **Date:** 2026-12-30 · **Deciders:** Christian (owner) · **Inputs:** owner decision D141-2 of 2026-12-23 (measure first, the result decides); the CM0 measurement of 2026-12-30, summarised below; [D120 design](../superpowers/specs/2026-10-30-harness-hygiene-coding-aci-design.md) §6.5; [Phase 4 plan](../superpowers/plans/2026-11-07-phase4-ts-core-to-rust.md), packages P4-42, P4-43 and P4-70. Code references are `file:line @ f50f727fa`.

## Context

In Code Mode the model does not see every third-party tool. It gets two fixed tools: one searches the catalogue, the other runs a short script that calls tools and returns one value. Cloudflare reports about 1,000 fixed tokens for an API with more than 2,500 endpoints ([Cloudflare](https://blog.cloudflare.com/code-mode-mcp/), checked 2026-12-30). Package CM adapts the idea to the harness in eight steps (CM0 to CM7) and eight rulings (R-CM-1 to R-CM-8). CM0 had to show whether it pays off here.

Three facts frame the answer.

- The harness already limits the offer. The router admits twelve tools per task (`packages/core/src/composition/provider.ts:361`). The session offer grows from turn to turn, up to a cap per model family: 128, 64 or 16 tools (`packages/core/src/toolcall/quirks.ts:20`).
- A better offer is already decided. On 2026-10-31 the owner chose an offer that is frozen at session start, plus one meta tool `tool.invoke` for every tool outside it (D120 §6.5, Q8). This is package H2-4, 2.5 agent days. It is not built. Coding sessions already pre-admit their tool names (`packages/core/src/composition/index.ts:453`), but their offer still grows. The Phase 4 plan moves "the TypeScript parts of H2" to P4-42 and P4-43, but neither package names it in its scope.
- The dispatcher moves to Rust in P4-43. Code Mode cannot be built before that, because D129 allows no new TypeScript in the core.

### What CM0 measured

The runs used the real core over RPC, up to the provider adapter. The request bodies were captured there, and no request left the machine. The tool catalogues are synthetic: five invented servers with 100 tools, once with long and once with short descriptions. A session has 24 user messages, and 15 of them need third-party tools. The model's behaviour was scripted, so the runs measure tokens and rounds, not how well a model writes scripts. `tool.invoke` and the two Code Mode tools do not exist; stand-ins with full descriptions went through the same prompt builder. Every third-party tool was declared `read`; otherwise each call would have waited for an approval.

| Five servers, long / short descriptions | Today | H2-4 | H2-4 with H1 and signatures | Code Mode as planned | Code Mode on top of H2-4 |
|---|---|---|---|---|---|
| Tool descriptions per request, tokens | 22,260 / 6,676 | 1,339 | 1,339 | 5,818 | 1,446 |
| Third-party tasks finished, of 15 | 8 | 15 | 15 | 15 | 15 |
| Changes of the tool block in 24 messages | 13 | 0 | 0 | 15 | 0 |
| Model rounds per third-party task | 5.5 | 4.3 / 4.1 | 4.1 | 4.1 | 4.1 |
| Weighted input of the session, thousand tokens | 1,262 / 953 | 763 / 655 | 634 / 599 | 791 / 714 | 438 / 397 |
| The same, cache expired between two messages | 2,182 / 1,543 | 1,214 / 1,093 | 1,070 / 995 | 1,063 / 1,018 | 912 / 867 |

- Tokens come from the harness counter (`crates/plur1bus-tokens`, o200k).
- "Weighted input" counts new tokens with 1.25 and tokens read from the prompt cache with 0.1 (`packages/providers/schema/cache-profiles.json`). The cache lives for five minutes by default. The last row is the case of a person who answers later than that.
- "Today" is the Anthropic family with its cap of 64 tools.
- "H1 and signatures" means that results above 8 KB are cut and stored, and that the search returns a short signature instead of the JSON schema.
- Code Mode assumes one test call for new tools and one failed run before a longer script. H2-4 gets one failed call in the same tasks.

What the numbers say:

- The frozen offer brings most of the gain. H2-4 cuts the weighted input by 29 to 44 %, together with H1 and signatures by 35 to 51 %, and every third-party task finishes. Today a full session offer admits no tool that is found later, because earlier offers come first (`packages/core/src/toolcall/stable-tools.ts:32`). With the cap of 16 tools for local models, no third-party task finished at all.
- Code Mode as planned does not beat the best form without scripts. With a warm cache it costs 19 to 25 % more: R-CM-1 leaves the harness's own tools in the growing offer, so the cached prefix keeps changing. With an expired cache both cost about the same.
- On top of H2-4, scripts save another 31 to 34 % against the best form without scripts, and 13 to 15 % with an expired cache. Nearly all of it comes from chains of three or more steps (about 36 %) and from tasks with many similar calls (about 65 %). A single lookup costs 9 % more.
- The saving depends on the mix. With a warm cache it reaches 30 % when about three in ten third-party tasks are long chains or have many similar calls. If models call tools one after another instead of in parallel, one in ten is enough. The evaluation corpora of the harness contain no third-party task, so the real share is unknown.
- Public numbers show the same pattern. On a benchmark with 75 tools, Anthropic measured 38 % fewer billed input tokens. Where each turn needs one or two calls in sequence, the cost rose by about 8 % ([Anthropic](https://platform.claude.com/docs/en/agents-and-tools/tool-use/programmatic-tool-calling), checked 2026-12-30).

## Decision

Shelve package CM. CM2 to CM7 are not built. The harness gets the decided offer first:

1. H2-4 (frozen offer plus `tool.invoke`) becomes a named part of P4-42 and P4-43.
2. `capabilities.search` returns a short signature for each match. The full JSON schema follows only where a parameter has nested objects. D120 §6.5 (b) returns the schema in every case.
3. Large results go to the artifact store of D120 H1-4, which the Phase 4 plan already assigns to P4-43.

Code Mode stays documented here. It is reopened only when the conditions under "Revisit when" are met.

## Options considered

| | A: H2-4 first, Code Mode shelved (recommended) | B: Code Mode as planned | C: H2-4, then Code Mode on top | D: scripts run by the provider ([Anthropic](https://platform.claude.com/docs/en/agents-and-tools/tool-use/programmatic-tool-calling)) |
|---|---|---|---|---|
| Work | 2.5 agent days; H1 is planned separately | 13 more agent days | 15.5 agent days | not estimated; an adapter change after H2-4 |
| New dependency | none | script interpreter | script interpreter | none |
| New attack surface | none: `tool.invoke` is rewritten into a normal call before dispatch | interpreter and script entry point | as B | third-party results stay in the provider's container for up to 30 days |
| Weighted input against today | −29 to −44 %; with H1 and signatures −35 to −51 % | −25 to −51 % | −44 to −65 % | not measured |
| Limits | tasks with many calls stay expensive | the cached prefix still changes | the gain depends on tasks nobody has counted | a pending call times out after about four minutes, so waiting for an approval fails; checked for Anthropic only |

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
| R-CM-1: an addition, core tools stay direct | Partly right | A2A peers bring no tool descriptions; they are targets of the harness's own tools (`packages/core/src/composition/index.ts:518`). Only MCP and extension tools are left. The stable core lacks `exec.run` and `file.write` (`packages/core/src/toolcall/stable-tools.ts:3`), and the growing offer breaks the prefix. Needs the frozen offer first |
| R-CM-2: one gate per call | Right, outdated in detail | The ticket is now a type, `ApprovedAction`, for `exec` and `fs` only, and nothing is wired (`crates/plur1bus-tools/src/gate/mod.rs:31`). The audit fields have no parent (`packages/core/src/policy/audit.ts:25`). The egress gate covers MCP over HTTP (`packages/core/src/mcp/http.ts:17`); a stdio server is a normal process with its own network access (`packages/core/src/mcp/stdio.ts:73`) |
| R-CM-3: runtime in the tools process, no JIT | Right, one piece missing | Only the core calls `plur1bus-tools`; there is no call back (`docs/tools-service.md`). Needs the start, call request, resume protocol |
| R-CM-4: search shows only what may be called | Right, wrong lists | `FORBIDDEN_EXACT` and `humanOnly` protect RPC methods and WebMCP, not agent tools. The names `tools.search` and `tools.run` cannot be registered, because `tools.` belongs to the RPC contract (`packages/core/src/tools/reserved-names.ts:33`) |
| R-CM-5: read-only first | Right, but nearly empty | Imported MCPB packages declare every tool as `write` (`crates/plur1bus-ext/src/mcpb.rs:258`), undeclared tools count as `external`, and a server that sets `openWorldHint` raises even a declared `read` tool to `external` (`packages/core/src/policy/effects.ts:47`). Stage 1 would exclude all three. More than ten approval requests per task and hour are refused (`packages/core/src/policy/capabilities.ts:38`) |
| R-CM-6: origin and confidentiality are inherited | Right, incomplete | A third-party result taints the turn (`packages/core/src/tools/dispatcher.ts:311`), but a `read` call still runs without asking and sends its arguments out. MCP results carry origin and trust, no confidentiality level |
| R-CM-7: limits per run | Right, nothing exists | Budgets count model calls and tokens, not tool calls (`packages/core/src/budget/calls.ts:2`). A large result is stored as `tool-result:<id>`, and no tool can read it (`packages/core/src/composition/index.ts:498`). Depends on H1-4 |
| R-CM-8: `off`, `shadow`, `on` | `shadow` does not work | A comparison needs a second full model run per turn. Use an arm in the coding benchmark and in `turn-eval` instead. The switch per model stays |

## What depends on P4-43

- CM3, the search, builds on the search that H2-4 changes.
- CM4 to CM6 need the dispatcher, the turn loop and taint in Rust. `crates/plur1bus-core/src` has none of them yet.
- MCP calls stay behind `legacy.tool.execute` until P4-70, so scripts would call back into TypeScript before that.
- Approvals inside a run (CM5) need P4-22 in charge, not only ported.
- CM2, the runtime probe, depends on no package. It needs the owner's consent to a new dependency.
- P4-43 needs no change for Code Mode. A parent field in the audit record and a call counter can be added later without breaking stored data.

## Consequences

- **Easier:** one offer mechanism for all tools, a stable prefix, and third-party tools that also work with local models. No new dependency.
- **Harder:** tasks with many calls stay expensive, because every result enters the context. Arguments inside `tool.invoke` lose the provider's strict schema check; the harness validates them itself.
- **Revisit when** all three hold: H2-4 and H1-4 run in the Rust core; at least half of the installed third-party tools are declared `read` by a source the harness trusts; and in a paired test on at least 30 recorded third-party tasks, real models need at least 30 % less weighted input per finished task with scripts than with H2-4, with no lower success rate.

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
