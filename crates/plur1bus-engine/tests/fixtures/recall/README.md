# Recall parity recordings

Run under Node 24.21.0 and `LC_ALL=C.UTF-8`. Engine source directories are read-only inputs.
Recordings contain synthetic fixtures, deterministic providers and real native Lance tables;
no remote provider, model weights or network requests are used.

```sh
PLUR1BUS_ENGINE_SRC=/path/to/engine-at-9f34008c \
  node crates/plur1bus-engine/tests/fixtures/recall/record.mjs \
  --namespaces /path/to/plugin-at-v7.18.31
```

`record-namespaces.mjs` verifies every SHA-256 in `namespace-sources.json` **before importing**
reference code. Those expected hashes come from immutable git objects at the commits below;
a modified or incomplete source tree aborts recording. The regression test also proves refusal
before an untrusted module can execute. Both complete recording passes must produce identical
outputs before the twenty-seven files in `golden/namespaces/` are written.

| Reference | Responsibilities |
|---|---|
| Harness `9f34008c143c5da87b2194b5a28442b407ff8ba7` | Namespace configuration, pools, actual memory storage, identity routing/query coalescing, RRF, merged tier budget, failure propagation, child traces and retrieval-ledger creation. |
| Plugin `v7.18.31`, commit `6419a60e79975d0b5244798c1fdbbd7997a712ce` | CP-5.1 reranked tier-order preservation, CP-5.2 cross-table rerank-score ordering, and the actual runtime rerank case. |

The plugin wrapper predates the harness pin's query coalescing and identity routing. For the
plugin runtime rerank case the recorder therefore executes the **same inputs at both sources**:
result/trace/ledger and `rerankCalls` come from plugin `index.js`; `embeddingCalls` comes from
the harness runtime. Both actual call recordings are retained (`embeddingCallsAtResultSource`
and `embeddingCallSource`), so the composite oracle does not invent an expected call count.
The original pin cannot provide CP-5.2 ordering. Pure merge scenarios use the plugin pipeline.

Each file records the commits, full participating source hashes, Node/Unicode/ICU versions,
inputs and actual outputs. The hash manifest includes namespace config, both pools, MemoryDB,
identity helpers, budget, pipeline, graph, both trace implementations and production glue.
The recorder's missing-table omission and `sourceKind: "private"` match the pin's
`engine/recall/assemble-prompt-context.js:342–346`; they are explicit production setup, not
behavior manufactured inside the pipeline under test.

Runtime coverage includes:

- Two tables, missing legacy tables and a genuine second native table read failure.
- Thirteen candidates with no `adaptiveBudget` object (default budget twelve), and tier
  allocation both with an enabled object and without that object. An explicit disabled-budget case separately proves the skip branch;
  the recorder applies no blanket budget override. Ledger ids/count come from the post-budget selection.
- Same-width and different-width foreign identities with no provider; available per-identity
  providers with RRF; one global rerank after fusion and its reported failure fallback.
- Actual child reranking, canonical knowledge, emotional re-scoring, graph hydration, duplicate
  text and graph-endpoint ACL rejection. Full scalar entries and stage-local trace arrays are
  checked, including rows later removed by merge/budget. File mtimes and request clocks are
  genuinely frozen inputs, so canonical `mtimeMs` remains part of the comparison.

`createRetrievalLedgerEntry` hashes the query. Its actual JSONL is saved as `ledgerLines`;
Rust compares persisted text byte for byte after replacing only the valid generated UUID with
`__UUID__`. Object field order, nulls, number spelling and selected-id order are therefore
checked. In-memory objects compare numeric values and key sets; array ordering remains exact.
Only Node trace `addedAt`/`recordedAt` wall-clock fields are omitted from the runtime snapshots.
T6 still owns timers, complete text/secret normalization and a `JsString`-capable trace type
for canonical ids cut through a UTF-16 surrogate pair.

Pure merge scenarios additionally cover canonical normalization, origin/id/Jaccard dedupe,
disjoint validity, provenance wrappers, child replay, bounded decisions and equal rerank-score
ties across tables. Rust independently enumerates all 24 **score assignments to fixed rows in
fixed tables**, with a higher raw-score unreranked distractor. This changes reranked order in
every permutation and asserts that the distractor stays after all reranked rows.

T4's physical routes are private. Shared-store provenance columns, optional source policy and
strict single-source timeout semantics remain with T6/RE-07. The frozen RE-02 private row has
no shared-source columns; projected defaults match the private tables recorded here.

The post-review fused-reranker regression additionally applies the existing actual Node
`G-RERANK-5` valid-empty oracle to the two-identity fixture. It checks both fallback policies,
zero ledger count/ids and no degradation. An undeclared empty response still falls back or
fails. This carries the required CP-5.5 opt-in into the older identity wrapper; it changes no
recorded golden and does not invent a Node run of that feature combination.

Two inherited pin edges remain explicit. Global identity reranking does not add `rerankScore`,
so mixed tiers can reorder that result under the plugin's finite-score preserve-order predicate.
When global reranking raises the intermediate cap to 100, only memories are sliced afterwards;
with canonicalMaxItems greater than topN, canonical alone can exceed topN when budgeting is
explicitly disabled, or when the enabled budget satisfies `budget >= canonical.len() > topN`.
Ordinary merge retains its combined cap. Altering these concrete Node behaviors needs a separate
compatibility decision. A mismatched expected identity remains an error on every route, including read-only legacy.
The production composition and its per-agent/per-route expectation policy are exercised below. Existing T2 fractional-mtime/cache-identity/atomic-write limitations
are unchanged; the frozen mtime fixtures do not establish complete cache interoperability.

## Production identity composition and re-review coverage

Every runtime pool now uses `AgentDbPool.withOptions({ identityForStore })`, matching the
immutable `create-engine.js:1305–1313` (also hash-checked). The fallback expected identity is the
active identity on **every** route. Foreign-space cases carry explicit `identityRoutes` for the
legacy namespace; they no longer rely on a pool with no expectation. The resolver supports
per-agent expectations as well, covered by the Rust lease regression.

`namespaces-model-upgrade-unconfigured-legacy-rejects` models an A→B embedder change with old
A rows retained as legacy and no `embedding.routes`. Real Node pool initialization throws
`EMBEDDING_IDENTITY_MISMATCH`; a second execution through the actual pinned prompt assembler
records `degraded:error` and no blocks. The provider-present variant proves that an available foreign provider cannot bypass the expectation.
No query or ledger entry is emitted. Rust rejects the
required lease before child providers start. The unbound-legacy case additionally proves that
missing persisted metadata inherits the declared expectation and still participates in identity
counting/coalescing/fusion; neither implementation writes a read-only identity stamp.

The mixed-tier child-rerank cases record both the plugin and pin on the same inputs: core,
project, episodic and graph rows, budget six for seven candidates, and reverse tier order from
the child reranker. The plugin result preserves CP-5.1 selected order; the older pin concatenates
tiers. Rust matches the plugin, including raw ledger id order. The plugin file retains its
actual `resultAtRoutingPin` and `ledgerLinesAtRoutingPin` as an explicit contrast oracle.

Other runtime cases now cover `adaptiveBudget.enabled:false`, the canonical-only topN edge
with both disabled and enabled budgets, `rerankerFallbackOnError:false`, and a nonempty
`workspaceKey`. The exact exported `normalizeBoundedRecallInteger` outputs are recorded too;
T4 reuses that port for merged-budget normalization. `resolveRuntimeRecallBudget` is not called
by `runMergedNamespaceRecall`; automatic prompt/project-based resolution is owned by RE-04/T6
(work package G3), explicitly defined in the T6 brief and listed in MODULE-MAP.

The separate `namespaces-canonical-budget-below-max-items-enabled`/`-disabled` pair uses
`topN:2`, `budget:1` and `canonicalMaxItems:2`. The actual pin returns one canonical item with
the budget enabled and two with it disabled. Removing `canonical.truncate` makes the enabled
Rust oracle fail while its disabled control still passes. The original canonical-over-topN
pair remains intact; all twenty-five previous recordings are byte-identical after recapture.

Source integrity is checked before the exact recording Node-version guard. The negative source
regression therefore rejects an untrusted file for the correct reason on other installed Node
versions too, before importing reference code; successful recording still requires Node24.21.0.

## RX1: C1 source exception

RX1 re-records `knowledge-section-failed-not-cached` and the seven fused-rerank
namespace cases selected by `record-c1.mjs` from engine #257, immutable commit
`432313664242fc6c29c0b9bf3bcea8b9e5ad93c0`. This is the controller-authorized C1
source exception; all other goldens retain their existing sources. The C1 files
carry their own provenance and `c1-sources.json` hashes. Reproduction of the
complete fixture set runs the original recorder first, then this C1 recorder.

```sh
PLUR1BUS_ENGINE_SRC=/path/to/engine-at-4323136642 \
  node crates/plur1bus-engine/tests/fixtures/recall/record-c1.mjs
```

Use Linux and Node 24.21.0: the unmodified Node named-namespace pool requires
Linux directory capabilities and deliberately refuses macOS. The RX1 capture
used `@lancedb/lancedb` 0.26.2, `apache-arrow` 18.1.0 and `openai` 6.42.0, matching
the installed oracle dependencies. No optional transformer dependency is needed.
An isolated Linux container installs these dependencies separately, mounts the
oracle and dependencies read-only, and runs the recorder with networking disabled.
It checks the source hashes before imports and compares two real executions.

Each stage capture starts with a fresh workspace; its retry passes deliberately
share that workspace. This prevents a completed first capture from leaving a
knowledge cache in the second capture. C1's first failed embed therefore records
no cache, while its successful retry records a complete cache. Namespace results
now retain the fused reranker score and order through the final budget and ledger.

## RX2: runtime budget and trace oracles

`record-runtime-budget.mjs` calls the pinned `resolveRuntimeRecallBudget` export 3,120 times and
compares two captures. `record-trace.mjs` records 64 `textPreview` cases as UTF-16 units (including
split surrogate pairs), plus the actual capped candidate/decision/guard/store streams and their
recomputed counters. Trace IDs and clock stamps are the only normalized fields in the trace comparison.
It imports the harness system-redaction markers and encodings from their owning fixture.

Both recorders verify immutable source hashes before imports, require Node 24.21.0 and write new
`golden/runtime-item-budget.json` and `golden/runtime-trace.json`; existing T2–T5 goldens are unchanged.
Use `PLUR1BUS_ENGINE_SRC` at `9f34008c143c5da87b2194b5a28442b407ff8ba7`. The budget export's
imports require the Linux oracle environment described above. The trace helper is pure and runs
locally with `node --experimental-strip-types .../record-trace.mjs`.

Secret normalization is an intentional security layer over Node's preview helper: registered values
and their standard encodings are removed before cuts, credential patterns use the shared schema, and
nested textual metadata follows the configured preview cap. The trace itself stays separate from
memory text. Lossless internal JSON tests expose the frozen generated `String` result mismatch; they
do not claim process/CLI acceptance before controller ruling F3 and RE-08 wiring.

## Query refiner (RE-D151)

`record-query-refiner.mjs --source <lib/query-refiner.js at 9f34008c> --out <file>` checks the
source SHA-256 before importing a temporary copy with one appended export of the two tables.
`query-refiner.json` holds the tables and 49 inputs with `removeStopwords`, `expandQuery` and
`refineQuery` under nine top-result shapes. Two recordings were byte-identical.

`record-query-refiner-exceptions.mjs` (same arguments) records the RE-D151 native exception in
`query-refiner-native-exceptions.json`: for four `constructor` inputs, Node's output (inherited
`Object.prototype` lookup) next to the native expectation, computed from the same pinned code
with only that lookup restricted to own keys. Two recordings were byte-identical.

## Recall locale (RE-D152)

`record-locale.mjs --source <directory holding lib/i18n.js and lib/i18n-dictionary.js at 9f34008c>
--out <file>` checks both source hashes before importing a temporary copy with one appended
export of `GERMAN_WORDS`. `locale.json` holds the word list, 34 `detectLanguage` and ten
`resolveLocale` cases. Two recordings were byte-identical.

## Chat origin vectors (RS2-1)

`chat-origin.json` holds recorded decisions of plugin `lib/recall-context.js` (`pin` and `sourceHashes`
name the installed plugin sources; the SHA-256 of `lib/recall-context.js`, `lib/sensitivity.js` and
`lib/group-speaker-context.js` at plugin commit `242261c17b`, 7.29.3, equals the recorded hash). The
engine tests use it as data only: `src/recall/origin/tests.rs` reads the `keys` (19), `singles` (168) and
`boundaries` (33) sections for chat keys and relations. No recorder ships in this repository and nothing
in the build or the tests needs an installed plugin engine. The Harness answers `unknown` where the
recording trusts a card whose `sessionKey` and `origin` disagree (`direct-direct`, `direct-group`); the
test names both cases. The `rankings` and `attribution` sections are not read yet.

## Confidentiality rule vectors (RS2-2)

`sensitivity-rules.json` holds the rule tables of plugin `lib/sensitivity.js` (seven confidential
categories, four personal patterns, each with its flags) and 600 recorded decisions of that
classifier as `[text, level, categories, harnessScannerCategories]`. `sourceHashes` records the
SHA-256 of `lib/sensitivity.js` (`00f0bc2a...`), which equals the file at plugin commit `242261c17b`
(7.29.3). The engine reads the file as data only: `src/recall/origin/sensitivity/tests.rs` compares the
tables in `sensitivity/tables.rs` with the recorded ones and replays every sample. No recorder ships in
this repository and nothing in the build or the tests needs an installed plugin engine. The last
element of a sample (`harnessScannerCategories`) is not read.

`alternatives` holds one recorded decision for every alternative of every top-level alternation group of
those patterns (295 rows `[category, patternIndex, alternative, text, level, categories]`), and
`wholePatterns` one for each pattern without such a group (5 rows; the sample for the
private key header is put together in `tests.rs`). `level` and `categories` are what
`classifySensitivityByRules` of that file returned for `text` under Node v24.21.0; they were not computed
by the Rust code. `alternativesHeader` names the source file, its SHA-256, the method and the alternatives
that no sample can tell apart because another pattern of the same category matches the same words
(`shadowed`): removing one of those changes no decision.
