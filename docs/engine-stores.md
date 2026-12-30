# Engine stores

RE-02 preserves the files written by the Node engine pinned at `9f34008c143c5da87b2194b5a28442b407ff8ba7`.
The persisted representation, including legacy column names and JavaScript string escapes, is the compatibility
contract. Store operations do not run a migration or change `STORE_SCHEMA_VERSION` (`"1"`), with one exception: an open
for writing gives the engine's own tables their origin columns (RS2-7b, "Where a new card comes from"). A missing `_schema.json`
reports legacy version `"0"`; an unreadable or unsupported marker is an error.

| File or table | Rust owner | Persisted representation and compatibility rule |
|---|---|---|
| `memories` | `store::lance`, `store::row` | 69 ordered nullable Arrow columns; numbers are Float64, `confirmed` is Boolean, `vector` is FixedSizeList of Float32. Names, types and child nullability come from the recorded Node store. Existing Node-promoted LargeUtf8 string columns remain readable and retain their type on writes. |
| `_embedding_identity` | `store::lance` | One row with `identity` (canonical Node JSON) and its SHA-256 `identityId`. A writable open refuses a different identity; a read-only open reports the mismatch. |
| `_schema.json` | `store::schema_version` | Node JSON schema marker; no implicit migration on open. |
| `embeddings` | `store::sqlite` | Verbatim Node SQLite DDL; NUL-separated v2 key material and JSON vector BLOBs. Text normalization uses JavaScript trim/lowercase. |
| `llm_results` | `store::sqlite` | Verbatim Node SQLite DDL, absolute expiry, nullable usage fields and byte counts. |
| `speaker_mappings` | `store::sqlite` | Verbatim Node DDL including its legacy camelCase columns. |
| `vectors.<gen>.f32`, `vector-index.json` | `store::neo_files` | Little-endian Float32 vectors; the index names the generation and records byte offsets, lengths and dimensions. The index is the commit point. |
| `turn-journal.jsonl`, `record-index.json` | `store::neo_files`, `store::ledger_types` | Actual Node turn records retain `content`; the reader does not invent a `statement` field. |
| `candidate-index.jsonl` | `neo::index`, `neo::candidate_index` | Vector-free latest-candidate metadata. Native projection preserves every D130 binding/contradiction field (RE-D61), including canonical origin bindings and root workspace aliases/aclBindings, and `captureContext`. Duplicate fields and malformed origins cannot be projected into access grants. Projection alone neither authorizes sources nor publishes an index. |
| `conflict-log.jsonl`, `conflict-resolved.jsonl`, `memory-candidates.jsonl`, `destructive-ops.jsonl` | `store::ledger`, `store::ledger_types` | Typed records through tolerant JSON; a lone UTF-16 surrogate stays an escaped surrogate when serialized. |
| `behavior-cards.jsonl`, `retrieval-ledger.jsonl`, `reply-outcomes.jsonl`, `reconsolidation-events.jsonl`, `reaction-ledger.jsonl` | `store::ledger`, `store::ledger_types` | Node JSONL record shapes. |
| `run-state.json`, `snapshot.json`, `.emotional-state.json`, `semantic-lens-index.json`, `hook-state.json`, re-embedding state | `store::state_file` | Tolerant JSON load and atomic replace. Invalid state remains a distinct failure; only an absent file returns no state. |
| `workspaces/<canonical>/native-hook-state-<binding-sha256>.json` | `neo::session_store` | Native S2 checkpoint extension (RE-D60): exact ownership proof plus `agentEnd` session state. Bound to agent, person, workspace key and the ID of the root ("A root is known by its ID"); a checkpoint of another root or key is refused, never begun anew. 4 MiB maximum, atomic fsync/replace. Never adopts ownerless Node `hook-state.json` implicitly. |
| `workspaces/<canonical>/native-capture-pending-<binding-sha256>.json` | `neo::capture_journal` | Native frozen capture plan (RE-D62): proof of agent, person, workspace key and root ID, plus the exact five journal batches. Atomic fsync before record writes; empty settled plan after journals and both indices are durable; it keeps only the caller, for queue entries that no drain came for. Recovery reauthorizes the original principal; the copy of a whole root goes on ("A root is known by its ID"). 64 MiB and 50,000 planned records maximum. |
| `workspaces/<canonical>/native-episode-pending-<binding-sha256>.json` | `neo::episode_store` | RE-D64 frozen episode rows, source/predecessor digests, session key and exact previous/next checkpoint. Same ownership proof as capture. Empty settlement only after durable episode publication and checkpoint commit; pending work is never evicted. |
| `workspaces/<canonical>/native-embedding-pending-<binding-sha256>.json` | `neo::embedding_drain` | RE-D66 original caller, exact old/new queue and source revisions, vector manifest and binary prefix SHA256/suffix. Retained until durable publication and index refresh; recovered without provider inference. |
| `workspaces/<canonical>/native-vector-space.json` | `neo::embedding_drain` | Which workspace key, root ID and model the shared Node Float32 sidecar belongs to. Nonempty unbound legacy files require explicit migration; dimension alone does not establish model compatibility. |
| `_neo/root-id.json`, `_capture-admissions/root-id.json` | `store::root_id` | `{version, id, adopting}`: the random ID (UUID v4) of the root, private (`0600`), written with a full sync before any file names it. `.root-id.lock` beside it is held while a root gets its ID. |
| `workspaces/<canonical>/.native-waiting-plans/<binding-sha256>.<earlier-sha256>.json` | `neo::root_adoption` | Open capture plans, and as `….episode.json` episode plans, from before the ID that wait for the place of the one before them. Gone after the first replay; the seven-day bound applies. |
| `workspaces/<canonical>/.native-capture-leases/workspace.lock` | shared native kernel lease | Persistent kernel-held workspace lease plus the actual Node `.neo-write.lock`. Caller cancellation and a 300-second ceiling bound a call; every mutation rechecks both leases, physical identity, current host mapping and capture policy. |
| `workspaces/<canonical>/.native-capture-leases/embedding-drain.lock` | `neo::embedding_drain` | Persistent kernel-held lease of the one embedding drain that works on the workspace, held while its provider works and always taken before `workspace.lock`. Only drains take it; a capture's drain that finds it held ends without waiting, the job waits up to the Neo budget (20 s by default). The file holds nothing, and the lease ends with its process. |
| `workspaces/<canonical>/.native-hook-leases/<state-file>.lock` | shared native kernel lease | Persistent inode; kernel-held exclusive lock, cancellation while waiting, no TTL takeover or unlink on release. Process death releases ownership. |
| `.neo-write.lock/owner.json` | `store::lock` (private `neo_lock` implementation) | The existing Node directory-lock layout, with its own orphan grace and liveness rules below. |
| Registry and job `.lock` files | `store::lock`, `plur1bus_rpc::process` | Exclusive creation and the Node nonce/process-incarnation ownership protocol described below. |

Lance queries keep the backend's default L2 metric. Its `_distance` is **squared** Euclidean distance: orthogonal
unit vectors return 2 and opposite unit vectors return 4. Phase 1 retains the Node score `1 / (1 + distance)`.
The store does not build a lexical index; RE-10 owns the derived `_lexical` table and its index. A round trip checks
that an additional derived table does not alter the Node reader's `memories` or identity view.

`store::routes::StoreRoutes` supplies an ordered read plan without fetching memory rows.
Each `StoreRoute` retains its namespace label, shared `Arc<StorePool>`, missing-table policy
and trusted directory pins. `lease(agent_id)` returns `Option<Arc<Store>>`: a missing read-only
legacy table returns `None` without creating files; path replacements and other failures remain
errors. Holding the `Arc` prevents pool eviction while a child runs. `recall::namespaces::NamespaceStores`
builds these private routes from the namespace configuration and exposes the active writer
separately through `write_store`. Read ordering is configuration ordering, never worker completion
ordering; fan-out uses at most eight workers per request and settles all children before selecting
its first required error. Shared/optional sources and strict single-source timeout policy remain
T6/RE-07 work; with T4's private routes the first route is the first private canonical source.

`StoreRoute::lease_existing` and `NamespaceStores::existing_write_store` preserve the
configured route mode and identity while refusing implicit table creation. The native
`ops::private_routes::PrivateMemoryStores` adapter reuses those same pools for private reads,
mutation previews, import and rebinding; only explicit writable acquisition can create a table.
It supplies neither shared routes nor row authority. Missing sources are skipped only after
physical root validation; corruption, root replacement and identity mismatch remain errors.

Pools pin their base when present, or immediately before the first explicit creation. Leased
stores retain the base and all configured namespace ancestor pins even after the pool drops.
Every data operation rechecks these pins, so moving the original agent/namespace directory
back beneath a replacement root cannot silently adopt the replacement. This adds directory
handles and metadata checks; it does not provide atomic exclusion against an unrelated writer
changing paths during a backend operation.

`store::shared_pool::SharedPool` routes authenticated workspace and user identities to
`.plur1bus-shared/workspaces/<w-key>` and `.plur1bus-shared/users/<u-key>` under the configured
base. Keys use the existing context helpers; user pools are shared only across that user's
agents/workspaces. Read leases neither create stores nor migrate schemas. Explicit writable
leases add only missing provenance columns, retaining old target identities for provider
selection. A partial shared schema requires the explicit `Store::open_shared_write` recovery
path; ordinary readers reject it. Remaining columns and row values survive that migration. Missing origin values remain unknown:
Unimport refuses a live unknown origin ID or a matching ID without its source agent; it never
treats migration defaults as proof that no shared copy exists. Deleted copies and unrelated known
origin IDs do not block that check.

`ops::routes::MemoryStores` combines private routes followed by workspace/user sources and
supplies the same physical pools to sharing and Unimport's readonly reference check. Acquisition
errors propagate instead of silently returning empty shared sources. Row ACL and authenticated
operation context remain mandatory; construction does not activate ProcessEngine capabilities.

Each writable shared lease checks base ownership and owner-only shared-root permissions
(including cached leases). Existing loose permissions are refused, never repaired. Unix uses
UID/mode checks; Windows uses owner SID and strict DACL inspection, permitting the current user,
SYSTEM and Administrators on the private root. RE-D240 sets the process user's SID and a
protected DACL in the creation call for each new private directory. Windows can otherwise use
the Administrators group as the default owner of a directory created by an elevated token.
Root replacement taints the router until restart. The native Windows tests also cover the OS
refusing to rename a held root and verify that the original store remains usable in that case.
Leased stores retain all directory pins, and idle-only cache eviction never invalidates an outstanding handle. RE-D127's SHA-bound
fixture marker documents stricter partial-schema reads, tainted reads and repeated permission
checks against the actual Node observations. The cost is held directory handles and additional
metadata/ACL checks; no atomic exclusion of an unrelated process during a backend call is claimed.

Every T4 route resolves an expected identity for its namespace and agent through
`store::routes::StoreIdentityResolver`. `NamespaceStores::open` uses the active identity as the
production fallback for **all** routes, including read-only legacy routes;
`open_with_identity_resolver` accepts configured per-route/per-agent expectations. A stored
mismatch refuses the complete recall before any provider call, merge or ledger write. This is
the pin's `identityForStore`/`MemoryDB.init` policy, not a writer-only rule. The later facade
reports `degraded:error` without a memories block; it does not fuse the remaining active hits.
The low-level RE-02 read-only inspection API still exposes mismatch metadata; T4 applies the
stricter production policy at its lease boundary.

Tables without persisted identity metadata inherit their route expectation in the request's
identity accounting and provider selection, without stamping a read-only table. When explicit
routes correctly declare different spaces, T4 selects each matching provider, coalesces each
original query, merges/fuses the results and optionally reranks globally. Only a declared,
matching space whose provider is unavailable or returns an invalid query vector degrades with
`embedding-unavailable`. The existing RE-03 provider API is unchanged; RE-08 connects configuration
to the resolver port for all routes, while T4 already enforces its policy.

After multi-identity fusion, the existing CP-5.5 provider opt-in also applies: a successful
response with no valid indices and `empty_result_is_valid() == true` selects no memories and
writes an empty selection without degradation, whether fallback is enabled or disabled. The
older identity wrapper lacks that check; this deliberately carries the required CP-5 contract
into the fused path. Provider errors and undeclared empty responses retain fallback/error behavior.

RE-04/T4 namespace recalls apply the global tier budget after merge/rerank and append a single
retrieval record from the final selection, through
`store::ledger::JsonlLedger<RetrievalLedgerLine>`. The persisted shape matches Node's
`lib/memory-dynamics.js::createRetrievalLedgerEntry`: `id` (UUID), `agentId` and `workspaceKey`
(nullable strings), `queryHash` (SHA-256 of the UTF-8 query, or null for an empty query),
`resultsCount`, ordered `selectedIds` (null for an absent id), and `timestamp` (epoch milliseconds).
The typed record serializes those fields in Node order; tests compare the persisted JSONL text
with actual Node output after replacing only its generated UUID. Neither the query
text nor memory text enters this line. Canonical sections do not count toward `resultsCount`.
Child pipelines do not write ledger entries; a required table failure writes none. An absent
read-only legacy table is skipped without creating its directory. As in Node, a failed ledger
delivery does not replace successful recall results; `NamespaceOutput.ledger_error` retains
the bounded delivery diagnostic for the runtime caller.

RE-04/T6's foreground `recall::runtime::run` suppresses the child-wrapper ledger callback and
appends the same typed final-selection record only after rendering while the request token is live.
A hard timeout or caller cancellation preserves authorized partial blocks but clears maintenance
intents and appends no retrieval line. A soft-budget fast path may append its completed selection.
The separate T5 warm-only path has no ledger writer and performs no persistent recall maintenance.

All store paths reject symlinks, including Windows junctions. `TrustedDirectory` holds the namespace directory
handle for the lifetime of the Lance connection. Unix namespace children use descriptor-relative `openat` with
`O_NOFOLLOW`; Lance receives a verified `/proc/self/fd` or `/dev/fd` alias where available. On hosts without a working
descriptor alias, including the pin's Darwin/Windows fallback, the held identity is checked against the physical
path before use. Replacing a pathname refuses later operations. Newly created private directories receive POSIX mode
0700 or the existing RPC helper's inheritable user-and-SYSTEM Windows DACL. The path checks reuse the RPC trust
rules where their directory-owner policy applies. Named namespace identifiers follow the existing engine pattern
`^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$`.

An atomic replacement uses a unique sibling temporary file, flushes its bytes, renames it, and flushes the parent
directory on Unix. Windows has no corresponding directory fsync; transient sharing/access failures receive the
same bounded retry policy as the pinned Node writers. The existing token-calibration writer keeps its stricter
rollback contract: its tests require a fixed staging name and rename as the final fallible operation. Moving it to
the shared writer needs a separate, explicit behavior decision; RE-02 leaves those tests and that writer unchanged.

Rust reads Node JSON files through `text::json`, preserving lone UTF-16 surrogates. Ordinary serde records implement the `JsonRecord`
codec directly; records containing `JsString` implement the codec explicitly. The parser accepts at most 128 nested
containers and returns a distinct depth-limit error before descending into level 129. This is a deliberate bounded
parser deviation: Node has no fixed JSON depth limit, while these engine files are only a few levels deep.

## Local model artifacts and runtime (RE-03)

The artifact catalogue in `embedding::artifacts` reproduces the Node pin's model, revision, dtype, source-file
mapping, byte length and SHA-256. The cache uses the Node layout:

```text
<model-cache>/<logical-model-repository>/<revision>/<artifact-path>
<model-cache>/intfloat/multilingual-e5-small/614241f622f53c4eeff9890bdc4f31cfecc418b3/tokenizer.json
```

The logical model name remains the directory name when an ONNX conversion comes from another repository.
`artifactRepository`, `artifactRevision` and `sourcePath` identify its download source; they do not change this
cache layout. Gemma q8, q4 and fp32 select separate pinned files and vector-space identities. Both the Node-filled
cache and a host-prepared cache can be read by Rust. `resolve`/`resolve_dtype` only read and verify regular files;
they do not fetch, repair or write model artifacts. Missing or non-regular files, wrong sizes and wrong digests fail
explicitly. The host owns downloads, durable preparation state, licence confirmation and selecting a trusted cache
root. The Rust factory supplies `<HostServices.state_dir()>/models` only when the host omitted a local cache path;
it does not reproduce legacy plugin-home discovery or environment-based credential fallback.

The lazy local providers validate the profile, revision, width, prefixes and noncommercial consent at construction.
The first inference verifies the files and loads the runtime. e5 uses the tokenizer's 512-token cap; Gemma and jina
use their configured cap, default 512. Tokenization adds special tokens first and then cuts the completed IDs and
attention mask, so an over-cap input loses its closing special token. Gemma uses its profile prompts and bounded
sub-batches; jina v3 supplies the purpose's `task_id`, and jina v5 selects the last attended token independently of
padding side. The process has one active CPU inference session, serialized behind a mutex, with thread limits
derived from the CPUs available to the process. These implementations and synthetic-runtime tests do not establish
real-model parity by themselves.

`embedding::service::Service` implements the RE-01 embedding and model-readiness ports. Successful probes are
memoized; concurrent probes coalesce, refresh queues one new probe, and cancellation ends one caller's wait.
`ServiceOptions::from_config` carries top-level `embeddingBatchSize` (default 8), cache entry/TTL policy and scope
into the facade. Its bounded memory cache uses RE-02 `EmbeddingCache` for optional SQLite persistence. Concurrent
misses coalesce per key in an owned shared worker, independently of the initiating caller's cancellation or deadline.
Every caller waits with its own cancellation budget; an expired initiator cannot poison an active waiter. Provider
computation releases the memory lock, so an unrelated warm hit can return within its own budget. Overlapping batches
publish their owned keys before waiting on another caller's keys, and completed
errors are observed across the batch. SQLite cache read/write failures are best effort and do not reject otherwise
valid provider results. Keys retain
the complete Node v2 tuple and JS trim/lowercase text hash. Local model keys include `:query`/`:passage`; Gemma
includes `@dtype` before the purpose. A missing envelope space still uses the provider's canonical default identity.
New entries start their TTL at compute completion; a hit preserves the original expiry. Serving returns the identity envelope;
the RE-08 host owns RPC listeners and transport tokens. `FlatEmbedder::new(width, cold)` and explicit
`bind_identity` support the configured-width test seam; RE-08 remains responsible for its environment guard.

For RE-08 production integration, construct remote providers with `build_embedding_owned` and
`build_reranker_owned`, passing `Arc<dyn HostServices>`. These retain live host ports and honor cancellation while
waiting for policy, DNS, credentials, TLS, headers and response bodies. Cancellation/deadline shuts down the active
socket. All hops and retries keep the same absolute deadline.

The original `build_embedding(&EngineConfig, &dyn HostServices) -> Result<Box<dyn EmbeddingProvider>, EngineError>`
and corresponding `build_reranker` signature remain available for lazy local providers and disabled rerankers.
They return a structured invalid-configuration error naming the owned factory for an active remote configuration,
including a remote primary with a local fallback. The current contract allows only disabled/local fallbacks;
unsupported remote fallbacks fail configuration deserialization.

This is an explicit ownership correction to the brief's host-borrowing remote mapping, not a claim that the
borrowed path satisfies f.6. Arbitrary blocking synchronous borrowed gate/secret callbacks cannot safely be
preempted without owning their lifetime. Direct borrowed client/provider constructors remain cooperative
compatibility and test interfaces; their docs state that restriction. No unsafe lifetime widening or leaked
borrowed worker is used. Current K and L sources have no production call to migrate; the RE-08 service wiring
must select the owned factories.

Remote providers share `transport::guarded` and named host secret ports. The host forwards `egress.changed` through
`Service::invalidate_egress` to discard decisions in every embedding/reranker client. The Cargo `log` facade has
the compile-time `max_level_debug` feature because `ureq-proto` 0.6.4's TRACE writer can serialize complete HTTP
bytes, including Authorization; marking header values sensitive protects Debug formatting but does not protect
that TRACE writer. A real diagnostic-leak regression test covers this boundary. The tradeoff is global to the
co-built users of the `log` facade: their TRACE macros are disabled too. This feature does not itself disable events
from the separate `tracing` facade.

### Dynamic ONNX Runtime

The crate pins `ort =2.0.0-rc.14` with only `load-dynamic`. A Cargo build neither downloads the CPU runtime nor
statically links it. The supervisor and `core run` pass an absolute existing regular file from `ORT_DYLIB_PATH` if
set and valid; otherwise they look beside `plur1bus-engine` for `libonnxruntime.so.1` on Linux,
`libonnxruntime.dylib` on macOS, or `onnxruntime.dll` on Windows. A direct embedding host may still pass a verified
path to `embedding::local_ort::initialize_runtime`.

The [runtime pins](../scripts/release/onnx-runtime-pins.json) give the archive and file hashes for ONNX Runtime
**1.30.0**, matching `onnxruntime-node` in the Node pin. Both the distribution packer and the
[Rust test helper](../crates/plur1bus-engine/tests/common/onnx_runtime.rs) read those pins. The
[preparation script](../scripts/release/onnx-runtime.mjs) verifies archive size, SHA-256 and npm SHA-512 integrity
and verifies the selected library before use. Its cache is `<target-directory>/ort/1.30.0/<target>/<archive filename>`.
Release archives, container images and desktop bundles stage the verified library next to the engine binary.
The macOS universal archive carries the Apple Silicon library. The Intel-only archive ships no library because
the pinned upstream package has no Intel Mac CPU build. The x86_64 engine never loads the arm64 library, even when
its name is provided in the environment. Local providers report unavailable without opening the model files:
the same `model-failed` status and `embedding-unavailable` recall degradation as the Node engine. Remote providers
are unaffected.

Prompt tokenizers for `engine.tokens.*` are fetched and pinned separately under RE-D25; they are not bundled with
the runtime. The engine reads `PLUR1BUS_TOKENIZER_DIR` when set or `<home>/state/tokenizers` otherwise. It keeps the
configured estimator for a tokenizer that is absent.

For example, prepare the Linux x64 test library with Node 24.21:

```sh
node --use-env-proxy scripts/release/onnx-runtime.mjs --target-directory target --target linux-x64
cargo test -p plur1bus-engine --features real-models --lib embedding::local_ort::session::tests
```

The Rust helper passes the verified path directly to initialization and does not mutate process environment
variables. The tiny graphs in these tests exercise real CPU inference, shapes, mutex waiting and native-run
cancellation without any Hugging Face model files.

### Tokenizers, recordings and the outstanding parity gate

Normal `cargo test -p plur1bus-engine` includes `embedding_tokens`, which requires the genuine recorded
`tests/fixtures/vectors/token-ids.json` and the pinned e5/Gemma tokenizer files. Missing inputs fail; they are not
skipped. The existing RE-14 downloader also reads the embedding tokenizer manifest. It writes
`<PLUR1BUS_TOKENIZER_DIR>/embedding-e5-small/tokenizer.json` and
`<PLUR1BUS_TOKENIZER_DIR>/embeddinggemma-2/tokenizer.json`, with SHA-256 verification and no ONNX download:

```sh
export PLUR1BUS_TOKENIZER_DIR=/absolute/external/tokenizer-cache
node --use-env-proxy scripts/tokens/setup-tokenizers.mjs --directory "$PLUR1BUS_TOKENIZER_DIR"
cargo test -p plur1bus-engine --test misc embedding_tokens::
```

The Node recorder resolves the exact engine package from `packages/core` with `createRequire`, checks commit
`9f34008c143c5da87b2194b5a28442b407ff8ba7`, and resolves its Transformers.js **4.3.1**. `--sentences` writes only
the 25 German, 25 English and three additional inputs. Vector modes run one input at a time, disable the provider
cache, and explicitly set Gemma's `maxBatchSize` to 1. `--token-ids` prepares only pinned tokenizer metadata and
encodes with special tokens before cutting IDs and masks. Model downloads reuse the Node artifact verifier in
the external cache:

```sh
export PLUR1BUS_MODELS_CACHE=/absolute/external/model-cache
node --experimental-strip-types --conditions=source crates/plur1bus-engine/tests/fixtures/vectors/record.mjs --sentences
node --use-env-proxy --experimental-strip-types --conditions=source crates/plur1bus-engine/tests/fixtures/vectors/record.mjs --e5
node --use-env-proxy --experimental-strip-types --conditions=source crates/plur1bus-engine/tests/fixtures/vectors/record.mjs --gemma
node --use-env-proxy --experimental-strip-types --conditions=source crates/plur1bus-engine/tests/fixtures/vectors/record.mjs --token-ids
node --test crates/plur1bus-engine/tests/fixtures/vectors/model-recording.test.mjs
```

Embedding recordings reference sentence IDs and store query/passage Float32 vectors using short decimals that
round trip to the same Float32. Each file stays below 1 MB; large recordings use `*-extra-N.json` parts and a
`*.index.json` manifest. Recordings are generated by the pinned provider, never filled in or edited by hand.
`--gemma` preserves T1's identity cases and writes a separate runtime identity/token record.

Vector and reranker parity are isolated in the **required-feature** test target `embedding_parity`; the feature is
`real-models`. They require the pinned ONNX files in `PLUR1BUS_MODELS_CACHE`, the verified runtime, and genuine Node
recordings. For example:

```sh
cargo test -p plur1bus-engine --features real-models --test embedding_parity e5_vectors_match_the_node_engine -- --nocapture
cargo test -p plur1bus-engine --features real-models --test embedding_parity gemma_vectors_match_the_node_engine -- --nocapture
cargo test -p plur1bus-engine --features real-models --test embedding_parity bge_scores_order_matches_the_node_engine -- --nocapture
```

e5 and EmbeddingGemma 2 vectors, the Gemma runtime identity and token IDs (`e5-small.json`,
`embeddinggemma-2*.json`, `identity-embeddinggemma-2-runtime.json`, `token-ids.json`, `token-ids-gemma.json`) are
genuine recordings of the pinned Node engine; e5 is MIT, EmbeddingGemma 2 Apache-2.0 at their pinned model cards.
The BGE conversion `woxpas-ai/bge-reranker-v2-m3-onnx@c44ebc43de724ae8816668bb44d2e728e17faa18` ships no LICENSE
file of its own; by the owner's decision of 2026-10-29 the licence of the original `BAAI/bge-reranker-v2-m3`
(Apache-2.0 at `953dc6f6f85a1b2dbfca4c34a2796e7dde08d41e`) applies. `record.mjs --bge` writes `bge-scores-<platform>-<arch>.json` and
`token-ids-bge.json` only against the exact receipt `tests/fixtures/vectors/licences/bge-reranker-v2-m3.json` (the
conversion pin, the original's model card by size and SHA-256, the byte-exact licence text); `NOTICE-bge.md` carries
the attribution. The BGE tokenizer is part of the pinned tokenizer manifest that `setup-tokenizers.mjs` fetches.
Score parity selects a native recording for Darwin/arm64 or Linux/x64, checks the recorded runtime and model digests,
and compares scores and ranking order at the existing 0.001 tolerance. See the [Phase 1 parity report](evidence/engine-parity-phase1.md).

jina v3, v5-nano and the jina reranker are CC-BY-NC-4.0. By the owner's decision of 2026-10-29 nothing derived from
them (vectors, token IDs, scores, goldens) enters the repository, CI artefacts, logs or pull request texts; only the
model name, revision and summary figures do. Their parity test therefore records jina vectors, token IDs, task IDs,
prefix checks, padding cases, identities, reranker scores and Node's own batched vectors live into a system-temporary
directory outside the repository and compares against them there. The quantized jina conversions are not
padding-invariant in Node either, so the batched check compares a Rust batch with Node's batch, while e5 and
EmbeddingGemma 2 batches must match their one-by-one goldens. Both `PLUR1BUS_ALLOW_TEST_INTERNALS=1` and
`PLUR1BUS_TEST_ACCEPT_NC_MODELS=1` must be deliberately set before `record.mjs --jina --output-dir <temp-dir>` or the
jina parity test runs; the recorder refuses before any NC model access when either is absent. These are explicit test
consent gates, not production licence records: production still requires the host's persisted model/revision
confirmation and explicit `modelPreparation.acceptNonCommercialLicense`, and possession of model files grants no
consent. The full `embedding_parity` target includes jina and therefore also requires these gates.

### Release build measurement

The [2026-10-28 release measurement](handoffs/2026-10-28-re03-release-measurement.md) compares fresh Cargo targets
for baseline `f56f1bcf` and reviewed RE-03 `c2b2dd21`, with identical release flags and toolchain. Cargo reported
29m 49s / 1,391,488 executable bytes versus 29m 26s / 1,391,120 bytes: observed differences of -23 s and -368 bytes.
This single sample does not establish a speedup; source/OS caches were shared and compile-time variance remains.
The unchanged placeholder entry point also allows unused inference code to be discarded. The report records
binary digests, process evidence, monitoring limitations and why RE-00 dev timings cannot be used as release
comparators. No binary or model payload is committed.

### Hop budget (RE-D174)

The ignored test `crates/plur1bus-engine/tests/hop_budget.rs` times blocking round trips of the Rust `Client` against the
real engine binary over its socket: 10,000 `engine.status` calls after 500 uncounted ones, and 1,000 `engine.recall`
calls after 50. The engine runs with the `flat-embedder` seam and a minimal Core peer (workspace directory, event sink);
its store holds eight cards seeded in the configured vector space before the measured process starts. A recall that is
degraded, or an engine that still answers `composition-pending`, voids the run (the test fails). Percentiles are
nearest-rank as in `scripts/bench/metrics.mjs`; outliers are kept. The recall hop estimate is the round trip minus the
engine's own `timing.totalMs` per call (clamped at zero).

```text
cargo test --release -p plur1bus-engine --test hop_budget -- --ignored --nocapture
```

The binding limit (ruling E8) is **p99 <= 5 ms for `engine.status`**, the bare hop; the test fails above it, and a miss
reopens RE-D1 rather than being optimised or re-measured away. Recall figures are recorded only, and the recall time
(about 20 ms with the flat embedder and eight cards) does not carry over to real embedding and reranker models.

Measured 2026-11-11 on macOS 27.2, Apple M5 Pro (18 cores), release profile, three consecutive runs on one build, a CI
VM running alongside (1-minute load average 10 to 18 at the start of each run; no `cargo` or `rustc` process of another
build was running). Milliseconds:

| Run | `engine.status` p50 / p99 / max | `engine.recall` p50 / p99 / max | recall hop estimate p50 / p99 |
| --- | --- | --- | --- |
| 1 | 0.158 / 0.313 / 0.515 | 20.428 / 26.754 / 30.022 | 0.244 / 0.402 |
| 2 | 0.154 / 0.226 / 1.066 | 20.612 / 27.322 / 31.257 | 0.246 / 0.389 |
| 3 | 0.156 / 0.310 / 0.614 | 20.146 / 26.155 / 31.767 | 0.241 / 0.376 |

The `engine.status` p99 is at most 0.313 ms, about 6% of the limit. The recall time is dominated by the recall work
itself (`timing.totalMs`, p50 about 20 ms in this fixture), not by the hop.

| Platform | Status |
| --- | --- |
| macOS (arm64) | measured, above |
| Linux | not yet measured |
| Windows | not yet measured |

The measurement uses the Rust client without Node; the Node `EngineClient` adds its own overhead and is not covered here.
`engine.status` reports `degraded: models-warming` under the flat-embedder seam in every run; that does not affect the
hop and is not a recall degradation.

## Native Neo append bounds (RX6 N1 / RE-D125)

RE-D169: `engine.neo.maxRecords`, `engine.neo.appendDedupeTailRecords` and `engine.neo.retention.*` take effect only
with the Rust engine. The Node engine does not receive them (its pinned schema rejects unknown `neo` keys; the
projection in `buildEngineConfig` follows the installed engine schema) and keeps its fixed limits. Other unknown
`neo` keys are still passed on and refused by the engine.

The native writer resolves `neo.maxRecords` (40,000) and the independent
`neo.appendDedupeTailRecords` (5,000) from configuration, never process environment.
`neo.retention.days` (90) and `neo.retention.softMaxRecords` (5,000) describe future
RY-A maintenance; append performs no age/value retention. These keys carry
`x-restart: core` and `x-tier: advanced`. The existing 64 MiB acquisition and
50,000-entry index budgets remain separate limits; reaching them refuses work.

Under the existing workspace leases, a completed append bounds the eleven Neo
journals: to `neo.maxRecords` rows, and once a journal fills three quarters of the 64 MiB,
to the rows that fit into half of them. Active capture, episode, embedding and operation receipts must settle
before their source evidence can be removed; until then the journal grows on. A caller
only ever archives rows of its own. In a journal that several persons share each one caps
the own oldest rows with the own next turn: what is above the bound, down to an equal part
of it, or to what the others leave below the 50,000 rows (1,000 are kept free), and never
below 100. The rows of the others stay as they are and in their order, and the evidence
names none of them. Two identities of one person count as two, because no rule tells which
belong together. A cap that is not possible is reported (`journal-not-capped`) and never
refuses the turn. A held source descriptor,
modification time and SHA-256 bind the exact bytes checked for ownership to the
archive publication. Read-side correction idempotency checks do not compact files.

Removed rows are first published as private, synced gzip chunks at
`workspaces/<canonical>/archives/<journal>.cap-<source-revision-sha256>.gz`.
Only then is the live file replaced through the held directory. The key distinguishes
later physical source revisions even when their prefixes contain identical bytes;
retrying one interrupted publication reuses its verified chunk. An archive that cannot be
written preserves the live journal, which grows on up to its hard limits; that is a cap that is
not possible (`journal-not-capped`), and it refuses no turn. Native emergency chunks deliberately differ from the release's monthly
archive append; RY-A's value-based monthly archive remains separate work.

`native-append-history.json` retains bounded ownership/deduplication evidence after
live truncation. It is not a data grant. Without that native evidence, content dedupe
uses the configured tail while complete live ID collisions are still checked. Native
plans never derive permission from the ownerless Node compatibility index. It names only rows
that were removed, and none of the embedding queue. When a cap or the retention adds to it, entries
older than 30 days go, the oldest first, where a journal has more than 20,000 of them or the file more
than 32 MiB. Younger ones go only above 45,000 entries or 48 MiB; the log then says
`dedupe-history-shortened`. A message whose entry is gone counts as a new one if it is delivered
again. The IDs of the same words in one session are looked up in their order, so there this also
holds for a younger repetition behind an entry that is gone. Private
`.native-neo-cap-<uuid>.tmp` files may survive a killed process; 128 such remnants
or 50,000 directory entries refuse further staging rather than deleting unknown work.

Canonical workspace names with a matching `<key>--<hash>` resolve to themselves.
Injected recall/system context yields no derived reaction or Behavior-Card. The
release timestamp helper interprets numeric values below 1e12 as seconds; existing
C4 recall ordering remains unchanged. The original Node golden and the SHA-bound
`neo-n1-native-exceptions.json` record the stricter native behavior, including the
strict cap instead of Node's hysteresis and private 0600 archives.

## Locks

The public `Lock` type supports both existing Node layouts; callers select the appropriate acquisition API.
The registry layout creates the file with exclusive-create semantics (`wx` in Node) and writes
`{nonce,pid,host,procStart:{mono,boot},acquiredAt}`. Acquisition age comes from the file mtime. A lock is eligible for
recovery only after `staleMs`; then invalid metadata, a dead holder, a demonstrably earlier incarnation of this same
process, or the 10× hard ceiling can make it stale. A different host uses the configured ceiling clamped between
1× and 10×. `JobLock` additionally prevents reacquisition of a path already held by this process.

Recovery moves the candidate aside, verifies its file identity and content again, and either removes that exact
candidate or puts it back without replacing a new holder. Release follows the same move/check/put-back protocol and
only removes the releasing owner's nonce. Windows transient sharing failures have bounded acquisition and release
retries. There is no heartbeat: rewriting the lock would move the mtime and change how Node judges its acquisition
age.

`Lock::try_acquire_neo` uses the actual Neo directory lock: creating `.neo-write.lock`, then writing its
`owner.json`. An ownerless directory has a 15-second orphan grace. A dead same-host owner or a demonstrably earlier
incarnation of this process can be recovered immediately; a live or foreign holder remains protected until the
10× Neo stale ceiling. Recovery and release rename the directory, reverify its identity and the exact owner bytes,
and put it back if ownership changed. Owner JSON is decoded with Node's lossy UTF-8 semantics and its PID number
coercion; raw bytes remain authoritative for reverification. Short protocol mutations are serialized between Rust
threads, matching synchronous Node mutations within one isolate. The mutex is released before retries and waits;
this does not change the inherited protocol between separate processes. Tests hold the real Node writer's critical
section and exercise both acquisition directions, dead holders and competing recoverers.

`LockGuard::is_neo_owned()` is the additive mutation check: the retained directory identity and exact own
owner-record bytes must still match. It reads at most the known owner-record length plus one byte and refuses links,
changed paths or released guards. It does not renew the Node stale ceiling. Registry `is_owned()` remains separate.

`TrustedDirectory::append_jsonl_durable` gives new Neo writers a bounded ordered-JSON append through a held
directory, with ordinary single-link file identity checked before and after the write. Unix uses no-follow openat,
0600 creation and file/directory fsync. Windows rejects reparse leaves and syncs the file under the existing private
parent policy; native Windows durability acceptance remains required. The caller supplies authorization, a writer
lease and WAL recovery. An append error after writing does not promise rollback. Existing JsonlLedger behavior is
unchanged.

The pin already fixes host-contract f.5: `job-lock.js` explicitly records that mtime alone used to be sufficient,
while the current registry protocol also checks holder liveness/incarnation. Rust deliberately treats EPERM /
Windows access denied as another user's process, hence no valid holder of this owner's private home (f.4). The
supervisor retains its existing behavior, where another user's existing process counts as present. Both use the
shared RPC process module for liveness and zombie detection; the supervisor keeps its pidfd/Windows handle pinning.
The shared location avoids a new crate or dependency line and keeps process identity available to both consumers.

## APIs and scope

`MemoryRow`, `RowPatch` and `RowFilter` preserve the persisted column names and the Node filter grammar. A NULL
column reads as the default of the pin's `normalizeEntryForTable`, or for `text`, `importance` and `category`, which
have none there, as Node's common read fallbacks (`""`, `0.5`, `""`); `createdAt` reads as 0, Node's "unknown". Only a
row without `id` or `vector` is corrupt. Like Node's scans, the filters `status = active` and `memoryKind = memory`
also match NULL and empty values. `Store::delete` refuses an ID that is not a UUID before deleting anything, as Node's
`MemoryDB.delete` throws for one, and deletes every ID, in lists of at most 100. Updates use
native partial Lance updates, so concurrent changes to different columns do not overwrite each other. Content writes
and content patches consult the actual tombstone registries (RE-D242); legacy rows with blank agent metadata use the physical
namespace solely for this guard. Stored fields remain unchanged. Registry repair only quarantines and truncates an
incomplete final record under the shared lock; complete corrupt records fail closed. Table compaction runs only
through the capture compactor (`Store::optimize_fragments` under its per-table busy claim, RE-D161); expiry purge preserves `neverForget` and core rows, with the existing
five-minute per-database throttle. `StorePool` (the Node agent-pool counterpart) retains leased handles and
evicts only idle least-recently-used entries after its soft bound.

The eleven ledger types expose fixture-derived known fields and nested shapes, including `JsString` for fields that
can retain lone surrogates. Their tolerant codec preserves unknown fields, historical optional shapes, object order
and unedited numeric lexemes. `JsonlLedger::append` is one `O_APPEND` write, like Node's `appendFileSync`, and never
replaces the file: Node appends to several of these files without any lock, so Rust and Node appenders must keep each
other's lines. Like Node's, the append is not fsynced. State and ledger IO primitives do not implement the downstream
knowledge-curation, rebind, recall or capture workflows; the concrete fold boundaries are recorded in
[`MODULE-MAP.md`](superpowers/plans/rust-engine/MODULE-MAP.md).

Several assumptions in the brief/audit differ from the pinned writer. There is no `generation.json`: `generation()` and
`write_generation()` operate on `vector-index.json`, and the filename `vectors.<n>.f32` supplies the generation.
No extra generation file is introduced. The journal field is `content`; the genuine lone-surrogate example belongs
to `memory-candidates.jsonl`'s `normalizedStatement`. The audit's claim that Neo used the registry-file lock was also
incorrect: both existing lock layouts are implemented without replacement or migration. Finally, the pinned
`checkpoint-store.js` is an in-memory checkpoint map. `store::checkpoint` preserves its timestamp and digest behavior;
it introduces no persisted checkpoint file. Existing file-based hook/re-embedding states use `StateFile` as above.

## Engine keys without effect in the harness

The Rust engine does not read these keys, and they are not ported on purpose. The harness builds the engine without the
OpenClaw adapter, offers no engine model tools and passes no engine commands through to a Rust engine.

| `engine.` key | Why it has no effect |
|---|---|
| `runtime.recallCacheTtlMs`, `runtime.recallCacheMaxEntries` | Not ported: every recall reads current data, which also honours a deletion at once. |
| `recallMinScore` | Sets the threshold of the `memory_recall` model tool, which the harness does not offer. |
| `criticalPush.maxPerDay`, `.buttons`, `.hideTypes` | Shape push messages that the harness neither schedules nor delivers. |
| `replyOutcomeTracking` | Only the OpenClaw adapter evaluates the replies that recall notes down. |
| `security.allow*` | Guards engine commands and model tools; the core's own access rules apply instead. |
| `groupReasoningFilter` | An OpenClaw dispatch hook; filtering bot reasoning in groups belongs to the harness channels. |
| `recall.eventLoopLagSnapshot` | A diagnostic of the Node event loop. |
| `reactionNudge` | The default `"auto"` needs a host capability that the harness does not provide; an explicit `true` is not ported. |

## The voice file in the agent's workspace

Recall renders the managed block of `persona-voice.md` in the agent's workspace as the pinned plugin does, under the
same `personaVoice.enabled`, `maxDirectiveChars` and `maxBullets` settings, and puts it before the learned profile of
the private chat. A block describes how the agent speaks, so every chat gets its seed lines. The lines after the seed
marker (without a marker: after the third bullet) are learned from replies and are rendered only in a proved private
chat, and not at all where recall applies the origin check (`active`), because nobody knows which chats the plugin
learned them from. A file that is missing, a link, larger than 128 KiB or otherwise unreadable is left out; recall goes on. The Rust
engine never writes or seeds this file.

## Recall rendering and maintenance (RE-04/T5)

T5 receives already selected rows through `SelectedRecallPipeline`; it does not depend on the
separate T4 branch. `assemble_context` forwards `recall.maxPromptMemories` (default 12, bounded
1–100) and numeric `summaryMaxWords` (default 150, including decimal/exponent encodings). Rendering returns the original `neo`, `start`,
`memories`, `time`, `temporal` and `reminder` blocks with UTF-16 `chars`. The inner memories cap
runs before the aggregate host plan; callers join using `inject_budget::plan` so the original
block array is not capped twice. `tokensEstimate` is absent, matching Node.

The renderer writes no store, session, reminder, Neo or ledger files. `RenderEffects` carries
caller-owned presentation intents; CA5 supplies `NeoPrelude`, and RE-08 supplies the selected
pipeline and maintenance composition. `maintenance::record_retrieval` checks the canonical
request and patches only `retrievalCount` and `lastRetrievedAt`. Its warm mode returns before
opening a row. `WarmRecall` exposes only existing read-only leases and forwards memory-only
embedding/no-ledger/no-summary/no-emotion flags. Tests also run a native read-only vector query
and compare every database file, row and existing ledger byte. RE-08 must honor these flags for
every embedding identity; T5 does not wire the persistent provider service itself.

Semantic Lens hydration checks each raw row with the same T1 `check_access` as CRR hydration,
before quotas or projection. Rejected rows generate no prompt text, ledger data, log or counter.
This is the sole controller-authorized exception to the Node pin, documented in the
[stop report](superpowers/plans/rust-engine/RE-04-T5-semantic-lens-acl-stop.md) and marked only
on the four affected runtime cases in the [T5 fixture README](../crates/plur1bus-engine/tests/fixtures/recall/golden/render/README.md).
Node itself is unchanged. Full trace normalization, timing, deadlines and degraded orchestration
remain RE-04/T6; durable reminder/session workflows remain with their owning RE-05/RE-06/RE-07 tasks.

The [T5 review rulings](superpowers/plans/rust-engine/RE-04-T5-review-rulings.md) record
the single fix pass, remaining owning-task boundaries and the protected T0 zero-word follow-up.

## Fixtures and upgrades

Run from the repository root with Node 24.21, pnpm 10 and Rust 1.96.1 available:

```sh
pnpm test:prep
node crates/plur1bus-engine/tests/fixtures/store-v1/make.mjs
node crates/plur1bus-engine/tests/fixtures/store-v1/make.mjs --surrogate
node crates/plur1bus-engine/tests/fixtures/store-v1/make.mjs --dump
node crates/plur1bus-engine/tests/fixtures/sqlite/make.mjs
node crates/plur1bus-engine/tests/fixtures/neo-v1/make.mjs
cargo test -p plur1bus-engine
```

Each recorder resolves the pinned package through `createRequire` from `packages/core`, verifies the exact manifest
and frozen lockfile, and refuses a linked override. Lance's UUID filenames and manifests make binary directories
nondeterministic. Regeneration equality therefore compares the ordered JSON row dump without vectors and the neutral
schema text; it does not compare binary file diffs. Do not regenerate Lance fixtures without a semantic change.
The composite 12-row fixture contains real captures from two agents, two workspace rows, two user rows, a row passed
through `memory.forget` (Node persists `deleted`/`invalidated`) and a reminder. The separate surrogate fixture records
Node's U+FFFD replacement at the Arrow UTF-8 boundary. Each fixture directory stays below 1 MB.

The committed fixture directories, including their recorder sources, contain:

| Fixture | Bytes |
|---|---:|
| `store-v1` | 404,991 |
| `store-surrogate` | 60,567 |
| `sqlite` | 77,026 |
| `neo-v1` | 37,550 |

Every change to the exact `lancedb`/Lance pin must repeat both directions of the Lance, SQLite, neo and lock round
trips against the Node package still in use. Compare storage-version, manifest-path and index options as well as
rows and `identityStatus`. A difference stops the upgrade: it needs an owner-approved migration and an explicit
`STORE_SCHEMA_VERSION` decision, never an implicit compatibility repair. Keep Arrow, Lance, Tokio and SQLite on one
dependency line. The Linux proof is local; macOS and Windows run the same tests in the labeled CI legs.

## Native maintenance authority and explicit marker migration (RX / F7)

The productive Core calls `engine.admin.migrate` and reembedding `plan`, `apply`, `resume`, `status`, and `validate` after its system-scope Owner/Admin RBAC check. Their native replacement uses `MaintenanceOps` with a `MaintenanceGrant` issued only after authenticating that Core connection. The grant is neither a person nor a Principal; disconnect revokes it. The wire schema and RPC version do not change. The legacy Principal-bearing administrative migration traits remain unavailable. Native service composition is completed in RX8; the grant alone does not enable a maintenance method.

`ops::migrate::SchemaMigrator` records a durable maintenance audit before mutation, with the wire method, Core-link instance, schema target and `actor: core-maintenance`. It never records an operation payload or derives an owner from a fallback name. Audit failure rejects the operation. A nonce-owned `_schema-migrate.lock` fences competing Rust migrations, and cancellation/ownership are checked again before atomic marker replacement.

The pinned Node `0 -> 1` migration only writes `_schema.json`; Rust preserves that behavior and the marker bytes. It does **not** add legacy Lance columns, upgrade shared-memory metadata, migrate identity tables, rewrite vectors or remove existing rows. These transformations are separate work: a marker must not be treated as proof that they ran. Unknown versions and downgrades are rejected. After a successful `migrate("0", "1")`, another call with the stale source `"0"` returns conflict; `migrate("1", "1")` returns `applied: false` without rewriting the marker. Leading-zero version strings retain the Node comparison and persistence semantics.

## Committed tombstones after restore (RX4 / S5b)

`ops::tombstone_reapply::reapply` reads the original store's sibling `_tombstones` registry and operates on an explicitly selected physical generation. It applies only committed entries, sets `status=deleted` and `epistemicStatus=invalidated`, and leaves text, vectors and timestamps intact. It then independently checks every addressed row, including rows whose update failed. Storage errors, corrupt registry lines and rows still active make `ReapplyReport::failed()` true; callers must retain the restore marker and refuse to treat recovery as complete.

`GenerationReapplyTarget` uses a bounded existing-table pool. Neither inspection nor applying to a missing table creates a replacement table. A missing agent is reported as not found; an existing agent with an unreadable or missing table fails verification. Dry-run opens readonly, does not repair registry tails and reports active rows without changing them. Applying may repair a torn tail. Repetition leaves already deleted rows untouched and creates no new Lance version. The original generation and opaque registry metadata remain unchanged.

The 24 S5 Node/Lance fixtures in `tests/fixtures/ops/golden/reapply.json` cover apply/preview, missing stores/rows, duplicate commits, torn/corrupt registries and injected write/verification failures. They were recorded twice from the immutable S5 source identified in `s5-sources.json`, with network disabled. Native tests additionally cover selected-generation routing, unchanged lossless registry bytes, cancellation and non-creation of missing tables. This is the internal generation service: startup-marker consumption, full configured-route composition, snapshot/restore journals, process-crash recovery and deferred pre-restore retention remain RX4/RX8 integration work. The Node Core fallback is unchanged.

## Engine snapshot verification (RX4)

`ops::snapshot::verify_snapshot` reads `plur1bus.snapshot/1` directories and returns Node's `id`, `files` and `bytes` fields. Every regular payload must be listed and match its recorded byte length and SHA-256. The verifier does not modify files or repair malformed input. Unknown metadata, duplicate JSON members and duplicate file paths retain Node's last-value semantics; non-path entries count toward the reported manifest length but are ignored as in Node. The total `bytes` field retains Node's numeric coercion and is diagnostic metadata, not a substitute for the individual size checks.

RE-D40 keeps the existing Rust filesystem boundary: manifest traversal and nonportable paths are refused before any payload read, and manifests cannot be symlinks. Reads are relative to held directory capabilities with no-follow ordinary-file opens; special files cannot block hashing. Manifests are limited to 64 MiB and parse errors contain no input text. The actual Node acceptance of a `../outside` synthetic sibling and a colon-bearing filename remains in the recorded vectors, with precisely those two native exceptions. Twenty-eight verifier cases were recorded twice from the frozen C7 source; separate native tests cover links, FIFOs, oversized manifests and unchanged input bytes. Snapshot creation and the cross-language create/verify round trips are the RE-D170 facade below; restore-journal integration is still pending.


The internal snapshot payload copier now handles plain trees and consistent Lance table copies: data/index/deletion/transaction entries precede `_versions`; the newest source manifest must remain byte-identical and match the copied head; every protobuf data/transaction reference found by the Node scanner must exist. Inconsistent or vanished table files retry up to three times, discarding the earlier table tree and file index. Decimal version ordering preserves arbitrary-width v1 and inverted 20-digit v2 filenames without a new dependency. The final file index follows JavaScript UTF-16 ordering.

Capability-relative `mkdirat`/exclusive file creation on Unix protects private staging files; the verified-path Windows fallback never overwrites a leaf. Cancellation is checked between entries and every 64 KiB, and overlapping source/staging roots are refused. Child links and special files are skipped as in Node. The exact `store/llm-result-cache-v1` subtree is omitted per C8/GP5; similarly named ordinary paths remain. RE-D41 records this explicit correction to C7, with the original Node result retained. Twenty-one actual C7 copier cases were recorded twice, including two real synthetic Node/Lance tables. Five native tests cover that matrix plus cancellation, cleanup, path overlap, links and private file modes. This internal module does not publish snapshots itself: host authority, manifest publication and retention are the RE-D170 facade below; restore recovery remains pending.

## Engine snapshot facade over the Core grant (RX4 / RE-D170)

RE-D170 (Controller F9): the engine process serves the three existing wire methods `engine.snapshot.create {out}`, `engine.snapshot.verify {dir}` and `engine.tombstones.reapply {}` (`since 1.7.0`, schema, RPC version and engine contract unchanged). Additive and native: `StoreRoutes`, the `Engine` trait, `MaintenanceGrant`/`MaintenanceMethod`, the TypeScript `EngineClient`, `backup-ops.ts`, `core.ts` and `restore-reapply.ts` are unchanged.

**Authority.** `contract::SnapshotGrant` is a separate capability: no serde, no `Default`, no `Principal` conversion, built only by the server from its private authenticated-link proof; `check` rejects a closed connection and a cancelled request. `SnapshotMethod` lists exactly the three methods; `MaintenanceMethod::from_wire` does not know them and `SnapshotMethod::from_wire` knows no maintenance method. `Server::call` binds every call to the socket's kernel peer PID through `run/core.pid`, as for maintenance (RE-D143); otherwise `E_UNAUTHORIZED`/`core-link-required`. The ordinary dispatch never serves them (it answers `core-link-required`). Without a configured store base the port answers `composition-pending`.

**Roots.** `out` must be exactly `<state>/backup-staging` (the Core's staging root) or `<state>/memory/.snapshots` (the engine's own root): absolute, without `..`, and no component may be a symlink or junction (`assert_trusted_path`). Anything else is `unsafe-path` before anything is created. The root is created privately on demand. `dir` for verify must be a direct `plur1bus-…` child of one of the two roots and not a `.tmp-<pid>` staging directory. Sources (store base, state directory) come from the host composition, never from the call; the pin's `assertSafeBase` is applied against both roots.

**References (E1).** Create and verify follow the pin `9f34008c` (`lib/snapshot/store-snapshot.js`: `createSnapshot`, `verifySnapshot`, `pruneInternal`) with the pin's sources: `store/` (required), and when present `<state>/memory/_archive`, `<state>/memory/run-state.json`, `<state>/memory/merge-proposals.jsonl` as `memory/…` (not the later C7 workspace sources). The copier mechanics are the existing `ops/snapshot_copy.rs` (C7 `ad85a5b88a` fixtures) including the RE-D41 cache exclusion. Reapply and recovery follow S5 `1878af0b6b` (`lib/tombstone-reapply.js`, `golden/reapply.json`); the pin has reapply only as a script.

**Create.** Name `plur1bus-<UTC yyyymmddTHHMMSSZ>-snapshot` (no label on the wire: the pin's slug fallback; manifest `label: null`, `pluginVersion: null`), collisions `-2`, `-3`. The name is chosen read-only and audited first; then: stale `plur1bus-*.tmp-<pid>` directories of gone processes are swept; free space must be at least 1.1 × the source size (`insufficient-disk`; Unix `statvfs`, Windows `GetDiskFreeSpaceExW`, no new dependency); staging `<final>.tmp-<pid>`; copy; `snapshot.json` in the pin's shape and key order (`schema, id, createdAt, label, pluginVersion, baseDbPath, contents, bytes, fileCount, files[{path,bytes,sha256}]`, files in UTF-16 order, two-space JSON plus newline) written to a temporary file, fsynced and renamed; the staging directory fsynced; renamed to the final name; the root fsynced; prune to five (`MAX_SNAPSHOTS`, the new snapshot protected; legacy tarballs, links, staging and unfinished directories are never candidates). A failure or cancellation before the rename removes the staging directory: never a partial snapshot under the final name. Root fsync and prune failures are only `warnings`. Result `{id, dir, bytes, files, pruned, warnings}`.

**Verify.** Read-only, not audited, no gate; the existing verifier with cancellation between files and per 64 KiB read (`verify_snapshot_cancellable`). Result `{id, files, bytes}` with an integral `bytes` written as an integer, as Node writes it.

**Reapply.** The wire call means `apply = true`; the report is the unchanged `ReapplyReport`. `NamespaceReapplyTarget` uses the process's own namespace routes after S5 recovery (the same pools as recall and `forget`), so the active generation of every agent is hit, in namespace mode and after a re-embedding switch; without a store root every committed tombstone is `notFound` and nothing is created. The engine neither reads nor removes the CLI marker `state/.restore-reapply-tombstones` (it belongs to Core and CLI). A reapply changes source versions, so a running re-embedding then stops with drift, as after any `forget`.

**Gate decision.** `forget` patches its row under the engine-wide mutation gate (`ops/write.rs`: `let _mutation = self.context.mutation()?` before `store.patch`). Reapply therefore takes the same gate for each row patch only (same `MUTATION_WAIT` budget, same `MAX_MUTATION_WAITERS` limit, released after the one write). A gate still held after its wait becomes an `errors` entry with the fixed category `"busy"` for that id; the run continues, `failed()` is true and a repeat is idempotent. The target is built per run and latches the first `busy`: every further id of the same run is `"busy"` at once, without another gate attempt, so a run waits for the gate at most once (one `MUTATION_WAIT`), whatever the registry size, and holds at most one waiter place for that long. After close the verification loop reads no further row (`"verify: storage"`). A store lock `Busy` from the existing generation target is reported `"busy"` as well (previously `"storage"`). After `close` the gate refuses, which is a `"storage"` entry, never a write.

**Composition and wait graph.** Create takes no mutation gate, excludes no writer and pauses no compaction; consistency comes only from the copier's manifest retry (three tries per table, then `source-busy`; the caller retries). At most one create and one reapply per engine process: a second concurrent call does not wait, it answers `engine-busy` at once. Connection close, request cancellation and the engine's own close (also a direct `ProcessEngine::close` without a connection cancel) are checked before every step of a create, per copied file, per entry of the staging sweep and of the prune, before the rename and before the root fsync and prune; after them no further step starts (no rename, no prune). A close after the rename leaves the published snapshot valid and only skips the root fsync and the prune, with a warning. After close a refused call writes no audit line (`closed`), and a reapply opens no store and repairs no torn registry tail (it reads the registry without repair and reports `registryErrors`, fail closed). Create, verify and reapply wait on nothing; reapply's only wait is the gate's own bounded wait, at most once per run. On Windows the publishing rename retries sharing and access refusals for at most 10 s (the pin's `withWinRetry`), sleeping in slices of at most 100 ms and checking cancellation and close between them; deleting (staging cleanup, prune) is not retried, a prune failure stays a warning.

**Audit.** Before every create and reapply one line in `state/engine-maintenance.jsonl`: `{"kind":"engine-snapshot","method":<wire name>,"actor":"core-snapshot","coreLink":<grant origin>,"target":…,"at":<ms>}` with `target` `{"id":<snapshot name>}` (create), `{}` (reapply) or `{"invalid":true}` (a refused create, and a create or reapply of the Core link with missing or invalid parameters; a peer that is not the Core link is refused with `core-link-required` before any audit). No path, no manifest content, no card id. A failed audit prevents the operation.

**Wire errors.** `not-found` (`E_NOT_FOUND`), `unsafe-path` (`E_DENIED`), `digest-mismatch`, `source-busy`, `insufficient-disk`, `storage` (`E_STORAGE`, as the Core's `admin.backup.snapshot`), `engine-busy`, `composition-pending`, `closed` (`E_NOT_AVAILABLE`), cancellation `aborted`. Messages are fixed texts.

**Deviations from the pin.** Every source symlink is refused (`unsafe-path`); the pin follows one that stays inside its parent. The disk check counts only bytes that are copied (the RE-D41 cache is neither copied nor counted). The copier's overlap rule for a single file is narrower than for a tree: the file must not be read from staging nor be the staging tree itself, so `<state>/memory/run-state.json` can be copied into `<state>/memory/.snapshots`. Warnings are fixed texts without paths or backend messages. The base safety check applies to both roots, lexically and on the physical spelling (`realpath` of the existing prefix), so another letter case of the same directory on a case-insensitive file system is refused. The engine does not resolve the configured base as the pin's `resolve()` does (the stores of the process use the configured value as it is): the manifest's `baseDbPath` is the configured value, and a relative or `..` value is refused with `unsafe-path`. Only the publishing rename is retried on Windows (see the wait graph), not deletions. Verify's existing RE-D40 path rules apply.

**Tests.** `tests/rpc_snapshot.rs` (process): peer binding, manifest shape and hashes, cache exclusion, `memory/_archive`, no staging residue, prune to five, `engine-busy` for a second create, a revoked grant leaving nothing, `insufficient-disk` through a seam, SIGKILL during the copy (no final directory; the next create sweeps the staging), reapply over the wire with audit, and the cross-check: the pin's `createSnapshot` (installed package) verified by the engine and the engine's create verified by the pin's `verifySnapshot` (`tests/node/snapshot-check.mjs`). Library tests cover the active generation and namespace routes, the gate's `busy` entries, root binding, sweep, prune and cancellation. `tests/ops_tombstone_crash.rs` kills a child inside `reconcile` (before the first status; after the first committed append) and inside `reapply` (after the second applied row; in the verification loop): the next run completes, a third is empty, no registry line is duplicated. The same kill with the product target `NamespaceReapplyTarget`, while it holds the gate before its third patch, converges likewise (`ops/tombstone_reapply_tests.rs`), as do the one-wait-per-run bound, the verification after close, a direct engine close during a create, the single-file copier refusals and the audited invalid calls.

**Registry lock after a crash (E9).** A registry lock left by a killed process stays valid for `LOCK_STALE` (10 s). Recovery within that time waits `LOCK_TIMEOUT` (5 s) and then reports `startup-recovery-incomplete` (fail closed); after the lock is older and its holder gone, the same call recovers. This is recorded behavior (`rpc/engine_snapshot_tests.rs`), not changed.

KNOWN-GAP: the productive backup and start path stays Node-based (P4-51/RY-C): the Core still creates and verifies snapshots and reapplies tombstones through the Node module; nothing in `backup-ops.ts` or `restore-reapply.ts` calls these methods yet. The wire carries no label and no `maxKeep` (always the slug `snapshot` and five). Reapply is not on the engine's start path (the CLI marker is consumed by Core). The registry lock blocks recovery for up to 10 s after a crash (E9).

## Native model requirements (RX3 / Controller F8)

`ops::models::inventory` and the additive `ModelInventory` trait report the actual constructed embedding provider, primary reranker and enabled fallback in runtime order. `Service` and `ProcessEngine` implement the trait in-process; `Engine::models()` still returns the unchanged readiness/warm service. Provider metadata comes from the same instances that perform inference, including inferred remote model defaults and host-selected local caches, instead of reimplementing configuration resolution. Custom providers without metadata are explicitly unresolved.

Each requirement includes role, provider, model, selected local revision/dtype, catalogue licence (when declared), expected artifact count/bytes and read-only artifact status. Missing files/caches report `missing`; absent cache selection, unknown catalogue identity and unsafe paths report `unresolved`; mismatched lengths/digests report `invalid`; other read failures report `unavailable`. `verified` means every pinned local file matched its size/SHA-256, not that ONNX Runtime or a provider is ready. Remote models report `remote`, without an inferred local licence. No cache paths, URLs or credential references are serialized.

Inspection neither prepares nor downloads models and does not warm/probe the readiness service. File reads use trusted directory capabilities; cancellation is checked between files and every 64 KiB. Full artifact hashing can take time and is intentionally explicit. A closed service refuses the native operation. RE-D42 corrects the old plan's conflicting `Engine::models()` list signature; no protected RPC, EngineClient, schema or TS changes are part of this operation.

## Reembedding confirmation primitive (RX5)

`ops::reembedding::confirmation` implements the C2 confirmation encoding, domain-separated SHA-256 proof/plan binding, closed persisted envelope and strict expiry. Production creation uses 32 bytes from OS entropy; only tests can supply deterministic entropy. The operator proof has explicit exposure and redacted Debug, but no Serialize implementation. The separately serializable persisted envelope contains schema version, proof hash, plan digest and expiry, matching Node exactly. Verification accepts the same JavaScript-safe integer semantics, rejects unknown fields and uses constant-time digest equality. Binding verification intentionally omits TTL for the coordinator's explicit-resume flow; normal verification requires `now < expiresAt`.

Twelve creation and 31 binding/expiry vectors were recorded twice from the frozen #266 C2 source. Goldens store proof digests, persisted metadata and synthetic entropy inputs, never literal operator proofs. This primitive does not consume a confirmation or grant maintenance authority: F7 audit/authorization, atomic one-time state transitions, batch copying, validation, switch and rollback remain coordinator work.

### Native Neo capture publication (RX6 / RE-D62)

`CaptureJournal` consumes the existing role/content TurnRecord and explicit expected RequestContext.
It creates no files for incognito, cancelled or policy-denied capture. Newly captured turns, candidates,
reactions, behavior and embedding-queue entries carry canonical ownership and agent-private visibility;
a workspace association does not authorize sharing. Candidate-content deduplication is restricted to
the proved owner/agent/workspace.

The ID of a turn does not contain the person, as in the Node plugin. Two people who say the same in one
session therefore meet at one ID. The row of the first one is neither reused nor changed. The second
person's turn gets an ID with the person in it (`turns::own_turn_id`), and so does everything whose ID
comes from the turn's: candidates, reactions, behavior cards and queue entries. The same holds beside a
row without an owner. The choice is made in one place (`turn_batch::PersonIds`), for the capture and for
the episodes that look the turns up later:

1. A row of this person under their own ID: that ID, also when the other row is gone by now.
2. A row of somebody else under the shared ID: the person's own ID.
3. Otherwise the shared ID, the same as in the Node plugin.

If somebody else's turn is gone and a row derived from it is left, the turns that are new get the
person's own IDs. A collision that remains after that is still refused.

A frozen plan retains original timestamps across interruption. Complete JSONL records are individually
fsynced; only an incomplete final line may be truncated during recovery under both writer leases.
Malformed complete lines fail closed. The candidate index preserves older global history and chooses
the newer revision before projection; the Node-compatible record index retains historical deduplication
keys. Only after both indices are published is the pending plan settled. This is recoverable publication,
not atomic multi-file visibility to concurrent readers. Reads/preflight refuse journals above 64 MiB or
50,000 complete lines; no automatic retention or eviction of pending work is implied.

The macOS tests include a killed process after one durable row, concurrent writers, revoked policy,
physical replacement, corrupted plans, links and exact recorded Node file projections with declared
D130 stamps. Native Windows durability acceptance remains pending. Runtime capture-hook activation,
open-time enumeration of other pending principals, retention, embedding drain and episode/checkpoint
coupling are separate remaining composition work.

`neo::episodes` provides the deterministic C4 ordinary-capture builder and stable chronological
grouping. IDs and time are explicit, topic/voice classification uses recorded Node Unicode17
algorithm data, and speaker labels are display metadata only. No model, workspace file or journal
is accessed. This constructor does not itself grant authority, continue an open episode, publish
episodes or advance a checkpoint. Its timestamp boundary accepts ISO/RFC3339 strings and numeric
epochs; nonstandard V8 date strings are not silently interpreted.

Episodes are told of the messages that a run brought: those whose journal row this run wrote
(`captureContext.runId`) and that are in no episode of the session yet. How many messages the
host sent the last time does not matter, because the Harness sends one run at a time and other
hosts the whole conversation, or what is left of it. IDs are formed over everything the host
sends (RE-D63), which keeps repeated-content ordinals, assistant reply links and display
positions of a whole conversation. Persistence looks up the actual source row of each ID.

The same words said again in a session are another message (`turn_batch::ordinal`). The journal
tells by the source time that the host sends with each message: the time of a row it has is that
message once more, as after a crash or a second delivery; a time later than all rows with these
words, from a run that has none of them, is a new one. Without a time, or in any doubt, no row is
written. The Harness sends the times of its session store with every chat turn; it sends none for
`memory add`, the memory journal and answers from other agents or tools, so there the same words
still count once per session. Rows that the cap of the journal has taken keep their time in
`native-append-history.json`; one written before this rule has none, which is a doubt too.

A repeated wish or correction is another reaction and another behavior card. The prelude shows
the same sentence once, the newest.

### Native episode/checkpoint publication (RX6 / RE-D64)

`EpisodeStore` composes the actual capture journal, shared EmotionalPool and principal-bound
SessionStore. Selected RE-D63 IDs resolve to real durable turn rows and timestamps. Every source
(including open-episode snapshots) must still belong to the actual owner/agent/workspace and
remain private and visible. Source changes, missing history and unexpected predecessor revisions
fail closed before a new publication plan is recorded. Participant labels currently use the
deterministic fallback; USER.md/IDENTITY.md resolution and narrative enrichment remain separate.

Lock order is native capture kernel lease, interoperable Neo writer lock, then principal hook
checkpoint lease. The pending plan freezes episode UUIDs/content, mood, source/predecessor
fingerprints and both checkpoint states. Each episode revision is fsynced before the complete
checkpoint is atomically replaced. Replay accepts only the exact previous or already-committed
next checkpoint and exact matching episode revisions; it cannot rebase over unrelated progress.
A killed partial JSONL tail is truncated under the writer leases and replayed from the frozen plan.
The checkpoint is not advanced by retry exhaustion. Once committed, absent episode rows are
corruption, not permission to regenerate an acknowledged episode. Readers can observe individual
rows during publication; this does not promise atomic batch visibility.

An open episode goes on in the group of messages that holds its own. A turn that comes late, more
than 30 minutes older than the open episode, gets an episode of its own and leaves the open one as
it is. This differs from the Node plugin on purpose (ruling of 25 December 2026): there the late
turn gets the ID of the open episode, and one of the two is lost. The recorded Node case `gap--100` in
`tests/neo_episode_state.rs` checks both results.
The open episode does not go on if the limit of 50 messages would part it, or if it ends more than
30 minutes after the present time and the new turn does not belong to it: then the clock was set
back, and the new episode is the open one.

Before this rule a late turn could leave a session whose state is behind its episode:
the newest line has only the late messages. If the stored lines are whole and the line that the
state was written with is there, the session goes on with a new episode, and the engine reports
`episode-state-behind`. The stored lines are not repaired: the messages missing
in the newest one are in the journal and in the cards, and no reader of the Rust engine needs them
from an episode. A damaged line, a missing one and a state
that is ahead of the file stay errors. Turns from the time when the session stood still are in the
journal and in no episode.

If a message of an open plan was forgotten meanwhile, the plan is made again from the messages that
are left, without a provider. It is given up (`episode-plan-given-up`) only if it does not fit the
files any more.

Open episodes and remembered turn IDs live in `agentEnd.episodeSessions`, keyed by the same
opaque prefixed session key as `sessionWatermarks`. Eviction follows the existing 500-session
map, the ID suffix remains 2,000, and the full private checkpoint retains its 4 MiB limit. The
episode journal and pending file retain 64 MiB / 50,000-row bounds with preflight refusal. No
implicit history retention or pending-plan deletion is introduced. The frozen Node role/content
digest shortcut is not an acknowledgement: native replay uses durable turn IDs and the exact
checkpoint, allowing distinct repeated turns without reusing an earlier ordinal.

Recovery here is on the next explicitly authorized operation for the bound owner/agent/workspace.
Host-wide startup enumeration/original-principal restoration, the full engine checkpoint digest,
embedding drain/generations, vault publication and process activation remain later composition.
`neo_episode_store` and `neo_episode_store_edges` exercise real files, concurrent writers, both
SIGKILL boundaries, revocation, source/checkpoint changes, links and torn tails. Existing session,
journal and Node episode parity tests remain unchanged. Native Windows execution is not claimed.

`NativeNeoCaptureHook` now implements the existing CapturePipeline trait with this actual
EpisodeStore. It freezes the same effective host config as the capture pipeline. Enabled Neo
records sources at the pre-store boundary; post-store foreground work publishes deterministic
episodes, while disabled Neo/background capture uses the same pending-safe transaction to
advance only session state. No new episode source files are created by disabled Neo. Incognito
remains side-effect free. CaptureRuntime retains its explicit unscheduled inline diagnostic for
`deferPostTurnLlm`; this hook creates neither a model job nor a scheduler. The integration test
`neo_capture_hook` runs CaptureRuntime, NativeCaptureClassifier, shared mood and actual Lance
writes in four offline modes, including the deferred request. ProcessEngine activation and
startup replay remain separate RX8/T6 gates.

### Original caller during Neo recovery (RX6 / S2a / RE-D65)

Private capture envelopes carry `caller: { principal, agent }`; episode plans carry the same
metadata inside `plan`. These are the original typed Principal/AgentContext, not a reconstruction
from ownerUserId. Caller JSON is bounded to 64 KiB, remains in the private fsynced plan and is
cleared on successful settlement. No transport credential or extra host metadata is added.

Recovery validates the original caller against current HostServices workspace resolution, the
plan's canonical/physical ownership proof and CapturePolicy. Every mutation rechecks both the
triggering request and original caller; a later allowed chat cannot revive a revoked original
chat's work. Episode checkpoint leasing also uses that original identity. Missing, malformed,
foreign and oversized original identity fail closed with the pending file preserved; there is
no inferred owner or broader fallback. Older settled capture envelopes need no caller, while
older active envelopes without one require explicit repair. Global startup enumeration remains
separate from this per-plan identity restoration.

### Opening the native capture hook

`NativeNeoCaptureHook::open` runs `EpisodeStore::recover_pending` before exposing the hook.
EpisodeStore's low-level `open` itself remains read-only. Recovery inventories only committed
`native-capture-pending-<sha256>.json` and `native-episode-pending-<sha256>.json` files. Each
active file must match the original caller's canonical workspace directory, logical filename,
ownership proof and current policy. The full read-only inventory precedes replay;
links, corrupt/unrestorable identities and misplaced active plans fail closed. Uncommitted
atomic-write temporary siblings are neither read as plans nor deleted.

The inventory is bounded to 50,000 directory/file entries and 512 distinct ownership bindings;
caller and file byte limits remain unchanged. Exceeding a bound refuses rather than truncates
or evicts. A pass shares one five-minute deadline and the existing writer/checkpoint leases,
reauthorizing the original caller at each mutation. No new TurnRecord, message, session count
or episode is synthesized. Captured rows replay from prepared journal plans; an already durable
episode can finish its prepared checkpoint with zero newly appended revisions. Repeated clean
opening writes nothing. Aggregate local counters contain no caller IDs or content.

This recovery covers prepared **Neo** publications. It does not replay the independent Lance
capture WAL, recreate an episode whose plan was never persisted, or activate ProcessEngine.
Whole-turn recovery and composition of engine checkpoint/drain remain explicit T6/RX8 work.
Eight real-file startup tests cover empty/read-only opening, prepared episodes, partial capture,
two original principals, denied policy, misplaced filenames, orphan temporary files and waiting
behind a held writer with a cancellation deadline. Existing real SIGKILL suites remain green.


### Native embedding publication (RX6 / RE-D66)

`EmbeddingDrain` performs synchronous, bounded Neo queue work through the existing
`EmbeddingProvider`, `EpisodeStore`, original principal, actual Host and CapturePolicy.
Both native kernel and actual Node Neo writer leases remain held through selection,
inference and publication. Current exact queue/source revision and private authority are
rechecked before each provider disclosure and before freezing the plan. Semantic revision
ordering prevents a later physical row with an older timestamp from replacing a current
source. Foreign queue entries are excluded before counts; inaccessible/deleted targets are
reported as missing without sending their content to the provider.

The caller chooses low/medium/high/critical/all impact. The default is low and 100 attempts;
zero also selects 100, and more than 1000 refuses. Failed attempts consume the bound, unlike
Node's success-only cap. Cancellation before plan persistence publishes no partial batch.
Provider error text is replaced by fixed reasons. Inputs with non-UTF8 text/IDs refuse rather
than silently embedding a lossy conversion. No LLM job or detached scheduler is created.

A private frozen plan saves original caller/proof, old/new target and queue revisions,
old/new model-space marker and manifest, complete binary prefix hash and exact appended
Float32 bytes. Replay first reauthorizes the original caller and validates every source,
metadata and binary precondition. It then resumes only an identical missing byte suffix,
fsyncs the file/directory, publishes model binding and Node manifest, appends target revisions,
then queue statuses, refreshes both indices, and clears the plan. Previously present complete
bytes/rows are fsynced again before acknowledgement because the previous process might have
died between write and sync. Vectors remain in Node's memory/behavior/turn grouping; existing
manifest entries retain insertion order and unchanged offsets. Repeated targets keep all
vector appends and only their final metadata revision. Old-manifest readers retain their
unchanged vector prefix; atomic batch visibility across journals is not promised.

The sidecar is workspace-wide. Another binding's open embedding plan blocks a new drain
until that publication settles, preserving its frozen prefix; the drain has that plan finished
for the person who made it, under the rules of recovery, and then does its own work. A capture
never waits for an embedding plan, neither its own person's nor another's: it only adds rows of
its own, and the plan names the rows it is about. Only the cap (`neo.maxRecords`), which takes
rows out, waits until no plan is open. Once the rows with vectors are written, the rest of a
publication (queue, seal, indices, clearing the plan) needs no answer from the host any more. A
plan that is given up after its vectors were begun writes the space marker first, so that later
drains can use the vector file. `EpisodeStore::recover_pending` now inventories and
replays embedding plans after prepared episode work; `NativeNeoCaptureHook::open` and
`EmbeddingDrain::new` finish that prepared work before admission without new inference.
The low-level EpisodeStore constructor remains read-only. This does not replay the Lance WAL,
recover unprepared capture work, activate ProcessEngine or perform legacy model-space
migration/compaction. The actual capture-hook scheduling boundary is described below.

Actual C4 Node recordings cover 32 scenarios twice. Native comparison checks 30 matching
rounds plus explicitly SHA-bound exceptions. Real SIGKILL tests interrupt before binary write,
after binary sync, after manifest, after target metadata and after queue append. Recovery is
checked for no new provider calls and no duplicate vectors/rows; separate tests cover partial
binary tails, source/plan corruption, model changes, revoked original chats, foreign principals,
links, cancellation and competing pending publications. These are process-death tests, not
physical power-loss or native Windows acceptance.


### Capture-hook automatic embedding drain

`NativeNeoCaptureHook::with_embedder` binds the composition's existing provider. It does not
construct a model or create a scheduler. Effective `neo.embeddingDrain` controls enabled,
impact and maximum attempts (Node auto-drain default: enabled/low/250; native maximum: 1000).
The internal optional `NeoCaptureHook::after_capture` runs only after successful Neo recording,
after primary capture has returned, including empty-turn/early-return paths. A failure is
reported through the existing content-free Neo diagnostic sink and cannot replace the
primary capture result. Main row/episode work therefore precedes maintenance.

The pipeline narrows the existing cancellation deadline to the configured capture budget
measured from worker start; it never grants a new budget after primary capture. The hook
then preserves Node's ten-second margin and requires at least three usable seconds. When the
usable time ends, no further text goes out; what is embedded by then is published within the
margin and the rest stays pending, so a backlog shrinks with every drain. Other drains keep a
quarter of their time for that, at most ten seconds. A drain embeds and publishes in parts of
at most 50 entries, and of what it has done after ten seconds. To publish a part it waits for
the workspace until its own time ends, not only for the Neo budget, so a writer that does not
let go costs it one part at most; the parts before it are published. Missing
budget, exhausted time, incognito, disabled configuration or cancellation does not invoke
inference. Background episodes stay disabled as before; configured background Neo drain
still processes the authenticated queue. Direct hook calls without a deadline do not invent
one. No detached/LLM job is introduced, and ProcessEngine activation remains separate.

Real Runtime → classifier → Lance → Neo tests cover eight configurations, two normal turns,
empty following turns, provider failures retaining deferred work, and assertions that every
Neo embedding follows a real Lance commit and receives only the reduced remaining budget.

What is on record as deleted is not embedded. `forget` writes `_tombstones/<agent>.jsonl` and
leaves the Neo journals alone, so every drain asks that record: whether the entry belongs to a
forgotten message ("Who reads the messages of forgotten cards"), and, by the fingerprint and scope
rule, whether a capture would refuse to store the text again (a media marker before the text,
which the card leaves out and the Neo turn keeps, does not count). It asks right before a text goes to the
provider, and once more before the drain publishes. The first settles the queue entry as
`skipped` with the reason `deleted_target`; the second publishes neither a vector nor a word
about the entry, and the next drain settles it. An unreadable record stops the drain.

A drain holds the workspace lease while it chooses the entries and again while it publishes,
not while the provider works, so a capture, a correction or a deletion does not wait for it. A
result counts only if its queue entry and its target are still exactly what was chosen and the
binding still proves the same workspace; everything else keeps its present state for a later
drain. A drain of the Node plugin on the same root holds the Node lock and does not know the
drain lease: both can then embed the same text, and only one result is published. If Node is
the first to embed in a new workspace meanwhile, `native-vector-space.json` is missing beside
its vectors: the publication ends with `vector-space identity mismatch`, the texts the drain
handed out were embedded for nothing, and every later Rust drain of that workspace refuses in
the same way.

Only one drain works in a workspace at a time. A capture's drain that finds another one at work
leaves at once, so a capture never waits for it; after its last publication the one at work
looks once more for entries of its own person that came meanwhile, within the same maximum and
as long as it may still embed. Entries that come during that look, and those of another person,
wait for that person's next capture, for the job, or for the drain that left: it comes back
(RE-D162). So does a capture's drain that has left entries `deferred` because the provider did not
embed them, after one second and then after twice as long each time. The `embedding-drain` job waits for the
other drain up to the Neo budget and is otherwise recorded as `skipped/already_running`.

### Whole-capture admission recovery (RX6 / RE-D67)

`CapturePipeline` retains each admitted original TurnRecord, Principal, AgentContext and
CaptureOptions in a private `_capture-admissions/<sha256>.json` envelope before Neo or Lance
work. The plan binds the effective config, vector-space identity, original caller, canonical
workspace and the ID of the admission root ("A root is known by its ID"). Its batch clock does not move on retry.
The Node-compatible `_capture-turns` row-ID WAL remains unchanged; its turn lease is always
acquired before the admission lease. Another authorized chat with the same Node replay key
cannot borrow the original capture's pending input or rollback rows.

`CaptureRuntime::new` first validates the bounded inventory and resumes original admissions
before accepting new turns. Primary recovery preflights every surviving planned row, including
its full fingerprint, before deleting any row. The final Lance delete compares every persisted
column and the whole Float32 vector against that exact row; a later edit prevents deletion.
The predicate is balanced to bound expression depth. Legacy ID-only WAL state has no original
messages or principal and is not autonomously replayed; explicit host redelivery retains its
existing narrower provenance checks.

Before WAL settlement the admission switches durably to post-store, retaining original row
order, fingerprints, counts and post-store reference time. A settled WAL therefore cannot
hide unfinished classifier/Neo work, and post-store recovery cannot create primary rows again.
Unknown effect implementations refuse crash reentry. The actual native classifier supplies
recoverable reminder effects; NativeNeoCaptureHook uses its source-bound journal/episode CAS.
Known partial primary outcomes retain their Node result/keep-partial behavior; recovery does
not silently turn `capture-incomplete` into a successful full capture.

Each selected-message reminder receipt freezes the chosen row, ID and deadline before its
upsert. On replay the original time and source are checked again. Existing original lifecycle
updates, including acknowledgement/cancellation, are retained without another insert. Changed
body/vector/authority/time, a missing previously existing target or a tombstone refuses replay.
The outer admission owns these receipts until classifier and Neo completion; there is no TTL
that drops receipts while their capture is still pending. Completion atomically clears private
payloads. An ordinary invocation that observes caller abort or timeout also clears its private
recovery payload without new effect work; existing committed rows and legacy WAL retry semantics
remain (rows with an owner: "A turn cut off after its rows" below RE-D162). The startup recovery budget is distinct: its expiry retains the original plan for retry. Pending work is never evicted. Limits are 512 active records, 64 MiB total inventory,
10,000 primary row fingerprints, eight reminder receipts per capture, JSON depth 128 and
50,000 directory entries. A shared capacity lease serializes admission growth.

Typed Lance reads and capture records now parse numeric lexemes with correctly rounded Rust
number conversion. The prior default JSON parser could turn `0.41733280085163044` into the
adjacent Float64 value, defeating an exact before-write fingerprint. The unchanged classifier
golden is read through the same exact numeric parser; no expected output bytes or tolerance
were changed. Duplicate typed JSON fields, non-finite numbers and unpaired UTF-16 are refused;
existing tolerant Node/Neo UTF-16 handling remains separate.

Real SIGKILL tests cover row planning, a committed first row, row settlement and both sides of
reminder publication. Reopening does not call `accept(turn)`. Tests also cover no run ID,
changed clock, acknowledged/cancelled reminders, different authorized chats, policy revocation,
changed config/model/physical workspace, edited rows, malformed/oversized records and links.
This composes the native CaptureRuntime, not ProcessEngine/Core startup. It does not establish
physical power-loss or native Windows acceptance, implement deferred dynamics/remaining T4
side effects, or complete RX6 checkpoint/ProcessEngine composition.


### Deferred reply-outcome dynamics (RX6 / RE-D68)

`capture::deferred_dynamics` provides the frozen Node queue's per-agent FIFO,
oldest-waiting eviction, first-options process singleton, fallback timer and explicit
kick/drain lifecycle. It is an in-memory queue of reinforcement callbacks, not a
capture WAL, persistent job queue or deferred LLM runner. The six existing actual
Node queue vectors remain unchanged. No database effect is authorized by its agent
key: productive callbacks must retain and revalidate their original caller, physical
store binding and policy at the effect boundary. ProcessEngine/RecallDeps composition
and the actual reply-outcome writer remain separate work.

Timers carry their lane generation. Automatic delivery is rejected after close or
a later timer registration. Spawn/handle registration and close share the queue
mutex; close cancels and joins timers, while queued and running callbacks remain
available to an explicit drain. An already active lane may continue queued callbacks,
as in Node. `kick_background` starts without waiting; `kick`/`drain` await completion;
`drain_with_cancel` stops waiting without releasing ownership of an unfinished callback.
An unwinding callback panic is counted and later callbacks continue. Queue diagnostics
omit callback contents; the process panic hook remains host-owned.

Native bounds deliberately replace Node's unbounded distinct agent lanes/Infinity:
twice available logical CPUs, clamped to 4–64 retained lanes; at most 1,024 waiting
callbacks per lane, 4,096 total, 128 bytes per agent key, and twice the lane limit for
each retained worker/timer handle collection. These count entries, not the opaque
callback capture bytes. Excess admission is refused without evicting another agent;
a full lane can still replace its own oldest callback. Finished handles are reaped.
Worker resource/spawn failure restores the original callback and explicit drain
reports unavailable for retry. Lanes retain insertion order and cumulative counters
until queue disposal, so exhausting the distinct-agent cap requires a new independent
queue; the process singleton remains closed once closed, matching Node.


### Contradiction detection boundary (RX6 / RE-D69)

`capture::contradiction::Detector` ports actual frozen Node meaning-overlay and
memory-text pair selection through the existing `LlmPort`. It retains input order,
same-target eligibility, the distinct pair-budget rules, summary-before-text selection,
exact two-message prompts and the trimmed/lowercased `yes` prefix decision. Ordinary
provider failures produce no conflict and a fixed content-free diagnostic; caller
cancellation remains an error before and after the provider call. No provider is
constructed, and the detector grants no source access or mutation authority.

The actual Node recorder verifies all seven imported module hashes at pin
`9f34008c143c5da87b2194b5a28442b407ff8ba7`, fixes only time and normalizes generated
record UUIDs. Fifty cases were recorded twice byte-identically; Rust compares all
results, call order, full messages and SHA-256 prompt bytes. New golden:
`crates/plur1bus-engine/tests/fixtures/capture/golden/contradictions.json`.

Native bounds are 512 input records, 1,000 model pairs and 65,536 UTF-16 units per
selected description. Inputs exceeding the record/description bounds refuse before
model egress; excessive configured pair counts are capped. An unpaired source UTF-16
unit refuses because the frozen LLM contract accepts UTF-8: source content is not
silently changed. This stage requires already authorized source snapshots from its
native caller. Contradiction-ledger persistence, current-authority rechecks around
productive effect composition, conflict resolution and complete T4 activation remain
separate work; a positive model result does not resolve or discard either memory.


### Native reconsolidation effects (RX6 / RE-D70)

`neo::correction_effects::NativeCorrectionEffects` implements the existing
`CorrectionEffects` port used by real `MemoryWriter::safe_update` and `correct`.
It captures the original Principal/AgentContext/Cancel, physical workspace and
registry directory. The supplied CaptureJournal owns the existing kernel workspace
lease, interoperable Neo lock and current policy adapter. Runtime composition must
supply the policy appropriate to the original operation; this does not activate Core
or turn an automatic-capture decision into a manual-operation grant.

Every operation rebuilds the original current context, compares the trait caller and
physical handles, and revalidates policy through the shared journal transaction.
Source and successor must actually exist in the private table, have matching private
owner/agent/workspace, satisfy the real predecessor/supersededBy linkage, and remain
untombstoned. Graph peers are independently checked in the actual table and registry;
a visible edge is never authority to access its other endpoint. Foreign, ownerless,
deleted or forgotten peers cannot be rewritten. Backend/read errors propagate rather
than masquerading as an ineligible peer.

The graph reader retains current revision/ACL-before-tail semantics and a 10,000-row
limit, including safe read-only legacy overlay. Writes stay canonical. Existing
identical full rewritten records are detected by SHA-256, so retrying a partially
completed effect does not duplicate anonymous edges. Event lookup is canonical-only,
filters current private authority before the last-1,000 bound, and never borrows a
legacy event receipt. Newly appended Node-shaped events additionally carry explicit
private owner/agent/workspace binding; conflicting nested authority is refused.

Appends are fsynced and bounded to 64 MiB / 50,000 rows per ledger and 1 MiB per new
record. Torn, malformed, symlinked or hardlinked files refuse without rewriting their
contents. The shared operation writer refuses unfinished automatic capture/episode/vector
plans; it never replays them under a manual correction policy (RE-D72). There is no new graph-effect WAL or
automatic repair of damaged effect journals. Lance commits and optional Neo effects
remain separate, best effort steps, as the existing Node safeUpdate port specifies.
Actual C4 reviseRecord/curation, conflict resolution and full process composition are
not supplied by this increment.


### C4 revision publication (RX6 / RE-D71)

`neo::revisions::RevisionStore` implements actual keep/drop and memory
promote/demote/prune/tombstone publication. It uses CaptureJournal's native
workspace lease and interoperable Neo lock, with the policy appropriate to the
human operation supplied by runtime composition. Its native request contains a
stable UUID and complete expected source revision. That snapshot is compared
against the actual latest row under lock; it never grants access or creates a
missing source. Behavior takes precedence over candidates before ACL checking.
A newer inaccessible behavior row cannot be hidden by falling back to a candidate.
Safe legacy metadata is read only; revisions stay in the canonical file of the
original record type.

Source authority must be explicit, consistent, currently accessible and bound to
the actual workspace. The transition preserves all source fields, including opaque
UTF-16 values, and does not broaden scope. `global_user` permits another agent of
exactly the same owner; source agent/scope/owner survive into its derived queue.
This adapter does not add cross-workspace discovery or broaden the existing
private-only embedding drain. Stale snapshots, backwards host clocks, workspaces
replaced under the process and revoked original callers fail closed. A changed revision
requires a fresh decision, unlike Node's permissive stale-hint fallback.

One private `native-revision-state.json` per workspace retains the pending or last
completed operation, original serialized caller and ownership proof ("A root is
known by its ID"), action/time, and exact pre-append lengths/SHA-256 values. The source revision is
fsynced first, the mandatory private audit is fsynced next, and only then is the
embedding queue published. Keep/drop creates no queue entry, matching Node.
Audit fields follow the actual command source, plus operation ID and explicit
private actor authority. A preexisting pending queue entry is retained as Node
specifies, after authorization; the ownerless compatibility index grants nothing.
Both compatible indices are refreshed before the receipt is marked complete.

An identical retry or explicit same-caller `recover` uses the frozen operation
without another confidence/salience increase or a new timestamp. A retained last
receipt makes the immediate retry idempotent; older requests after a later
operation fail their exact source CAS. There is no unbounded receipt history.
Only a partial line matching the exact planned bytes after the matching frozen
prefix may be truncated and replayed. Unrelated appends before the planned one,
changed sources, corrupt plans, symlinks and hardlinks refuse without overwrite.
An audit failure leaves the private plan and blocks queue publication. The actual
EmbeddingDrain also refuses while a revision is pending, including startup replay
of prepared vector publication; it cannot bypass the audit through an older queue.

**A decision that was cut off** keeps every Neo writer of its workspace waiting: nobody
may see a revision without its audit. The engine finishes it at the start, before the
next message of that workspace is recorded, and before the next decision there; without
an open one a capture does not look twice and syncs nothing more. Person, decision, time and
audit entry are those of the plan, whoever finds it.

One that can never be finished is given up, and nobody was told that it was done: the
entry is gone or says something else by now, its message was forgotten, the agent has
another workspace or none, capture is switched off there, or the plan cannot be read.
Rows already written stay. If the decision was entered in the audit and never carried
out, a second entry with `outcome: "withdrawn"` says so; if it was carried out, its
entry stays or is written now. `withdrawn-revisions.jsonl` beside the journals notes the
operation, because the audit lies in the workspace of the caller, which cannot always be
reached. The log says `neo-revision`, `given-up`.

Everything else waits: a key file, a policy or a configuration that cannot be read,
maintenance, a lost root ID, a busy store.

Limits: 8 MiB private receipt, 1 MiB new record, 64 MiB / 50,000 rows per journal,
1,024 UTF-16 units per source ID. No external provider or new dependency is needed.
Publication spans files and is not atomically visible to readers; no cross-store
transaction, OS power-loss test or Windows execution is claimed. Explicit recovery and native component Open-recovery are implemented (RE-D72);
ProcessEngine/Core activation and A1 confirmation/nonce composition remain separate
RX gates. Actual Node store/curation/audit primitives
from #274 produce the 24 twice-recorded `neo-revisions.json` scenarios; these
fixtures do not claim to execute the entire Node command runner.


### Original-caller C4 Open-recovery (RX6 / RE-D72)

`RevisionStore::open` calls `recover_pending` before returning the human-operation
component. The inventory is read only and checks every active original caller,
current policy, physical root/workspace proof, canonical location, actual source
and planned append prefixes before the first replay. Saved owner/agent strings do
not invent a Principal: the exact serialized caller must still be proved by the
current HostServices. Completed receipts need no recovery grant. The inventory
bounds directory entries at 50,000, active callers at 512 and actual
receipt bytes read in a pass, including JSON whitespace at 64 MiB; each receipt retains its 8 MiB limit. A
300-second recovery deadline does not rewrite original operation times. Corrupt,
wrongly placed, linked, physically rebound or currently revoked plans refuse.

Each resumed operation revalidates the original caller under its workspace locks,
so a later caller, a later chat or a changed policy cannot lend authority. Source
and audit/queue publication remain the same frozen RE-D71 operation. Five real
SIGKILL boundaries now reopen the component without a new request or explicitly
supplying the pending caller; two distinct workspace/owner/agent plans are also
recovered in one pass. This is not a global atomic transaction across workspaces.

Human revision/correction writers and automatic capture/episode/vector writers
hold the same kernel/Node Neo leases but have different recovery authority. The
operation writer refuses active automatic plans instead of replaying capture with
a human-operation policy. Automatic writers refuse a pending human revision and
cannot append behind its prepared publication. The appropriate original component
must settle the outstanding work first. Invalid mixed pending states require
explicit repair; neither policy is silently reused for the other operation type.
No new wire/brief interface is introduced. Runtime composition must still construct
the appropriate policy adapters and order component startup; ProcessEngine/Core
activation and A1 confirmation remain outstanding RX work.


### Authorized episode participant names (RX6 / RE-D73)

EpisodeStore now resolves descriptive participant names from the actual authorized
workspace's closed `USER.md` and `IDENTITY.md` paths. Original current policy is
checked before and after the read. Missing files retain the Node defaults; links,
hardlinks, changed physical identity and other I/O failures refuse publication.
Names never supply owner, workspace, agent or scope authority. Completed session
watermarks skip the read; prepared recovery retains the frozen participant names.

The exact case-sensitive Name marker, markdown removal, JavaScript whitespace,
first 4,000 UTF-16 units and 60-unit name limit follow the pinned Node function.
Each file read is capped at 16 KiB, enough to cover the entire relevant prefix,
including malformed UTF-8 replacement and a complete final code point. There is
no mtime-only cache: an in-place edit with preserved mtime is visible on the next
new episode. F3/RE-D17 drops a split trailing high surrogate; if this leaves no
name at the 4,000-unit input boundary, the normal role fallback is used.

`capture/golden/neo-names.json` contains 24 actual Node observations from verified
b097045b6f115275baa8b15016321c3ba080c812 sources, each recorded twice. A second
complete recording is byte-identical. The three native expectations in
`capture/neo-names-exceptions.json` bind to golden SHA-256
`ddbfe6f695f846b486f70a1c181e2d6c0b32b661536c796580d42225a0de37cc`:
two safe display cuts and the deliberately uncached same-mtime edit. The original
Node bytes, including isolated UTF-16 units and stale cache result, remain intact.

This is ordinary episode participant composition. Narrative-model enrichment,
vault publication and final ProcessEngine composition remain separate work.


### Offline-verified narrative enrichment primitive (RX6 / RE-D74)

The request-local `neo::narrative::enrich` preserves C4's newest-turn prompt budget
(600 UTF-16 units per turn, 6,000 for selected lines), exact German prompt,
500-token/temperature-zero call, tolerant fenced/prefixed JSON parsing and closed
narrative-arc set. Topic and mentioned-person cleanup, speaker exclusion, emotion
coercion, neutral cap and preservation of original source fields follow actual
Node. An LLM result cannot change episode ID, owner, scope, source IDs or opaque
source metadata. Provider errors return the original episode; cancellation propagates.

Fifty-nine actual pinned Node cases run twice, with a separate complete rerun
byte-identical. New `capture/golden/neo-narrative.json` has SHA-256
`840a2da4beac886c926254d3f1be34ca0fa12aab703f6064bbec6d9925ba4d93`.
`capture/neo-narrative-exceptions.json` retains four explicit native differences:
F3 safe display/prompt-budget cuts, refusal of malformed original UTF-16 at the
frozen UTF-8 LlmPort, and fallback for malformed model display text. Node originals
remain unchanged, including isolated UTF-16 units. Removing a half-pair from a
prompt cut does not reclaim budget or select another older turn.

Native resource bounds are 512 turns, 50,000 JSON nodes, depth 128, 1,048,576 input
UTF-16 units, 4,096 bytes per resolved role label, 65,536 final prompt UTF-16 units
and 64 KiB of response. Excessive source/prompt input refuses before provider
calls; malformed/oversized responses preserve the original episode. The shared
existing topic cleaner remains covered by the unchanged episode fixtures. No new
model, dependency, background job or consumed interface is introduced.

This primitive accepts already-authorized snapshots and an existing host-bound
provider. EpisodeStore and the actual capture hook now compose it as described
below (RE-D75); provider routing and ProcessEngine activation remain host work.
The primitive itself grants no source authority.


### Durable narrative capture composition (RX6 / RE-D75)

`EpisodeStore::with_narrative` and `NativeNeoCaptureHook::open_with_narrative` take
an existing composition-authorized LlmPort. Default construction remains
provider-free. The real CaptureRuntime/CapturePipeline path first writes primary
Lance rows, then enriches eligible ordinary episodes inline. Existing deferred
fallback diagnostics remain; no detached job, credential or model is constructed.
Disabled Neo, background captures, incognito and single-turn groups make no calls.

Every model group is selected from actual source IDs under the existing writer
and session leases. Original current policy and exact latest source revisions
are checked immediately before and after inference. Foreign/tombstoned/changed
sources refuse; provider-time revocation cannot publish its output. A continued
episode uses the original checkpoint's 600-unit snapshots after comparison with
the full authorized source. Only a proven cut-induced final half-pair is removed
at the external model boundary; the saved snapshot stays unchanged. Vividness
is recomputed from the enriched episode, matching Node's ordering.

The complete enriched episode enters the existing original-caller pending plan
before any episode append; source/predecessor preflight, durable append and
checkpoint-last publication remain unchanged. Prepared component-open recovery
needs neither a new provider nor new name-file reads. Concurrent duplicate
captures serialize and the completed watermark prevents repeated calls.

The inference itself is not exactly-once: interruption before durable preparation
may repeat a provider call. Recovery after preparation uses the frozen result.
Host-specific provider routing/authorization and ProcessEngine activation remain
open; this supplies the genuine capture hook path, not final RX activation.


## Actual-source conflict ledger (RX6 / RE-D76)

`ops::conflicts::ConflictLedger` binds an existing MemoryReader and CaptureJournal.
Its foreground record operation revalidates both actual committed Lance records,
including shared metadata, current owner/workspace, lifecycle and original caller
policy under the shared Node/native operation writer. The new row must belong
privately to this agent; the other row must be currently visible through real
sharing. Both rows remain unchanged. The private derived observation includes
real source IDs and the Node conflict fields; text cuts keep complete Unicode.
A stable caller-scoped UUID accepts an identical retry and rejects a changed pair.

The authoritative `.adaptive-learning/conflict-log.jsonl` is replaced through
a private fsynced sibling and atomic rename. Complete old bytes are preserved.
Bounds are 64 MiB, 50,000 nonblank records and 1 MiB per new record. Malformed or
torn records, links/hardlinks, unsafe cache paths and exceeded bounds refuse;
no automatic truncation or foreign-source cleanup occurs. Unix directory rights
are restricted through the held directory handle; new files use mode 0600.
Windows retains verified directory DACLs and has no directory-fsync claim.

A per-caller `native-conflict-review-summary-<scope hash>.json` is derived after
the primary commit. Failure at that stage may return an error with a durable
primary row; retry repairs the cache without duplicating it. Summary reads
recompute from the bounded authoritative log, filtering owner/agent/workspace
before counts and bytes; a forged or stale cache supplies no result. Summary
reads participate in the writer/pending fence and can create its lock metadata.
Legacy Node's global summary remains untouched. No cross-file transaction is
claimed; cost is O(log bytes) per operation plus repeated source validation.

Sixteen twice-recorded actual Node cases preserve row fields and document the
legacy summary behavior. Seven SHA-bound native expectations cover unordered
timestamp extrema, UTF-8 byte counts, epoch zero, malformed/torn refusal and
complete counting beyond Node's 1,000-line bootstrap. Existing goldens remain
unchanged. This is post-store observation: pending candidates, normal-store path
and merge-hook composition, confirmed resolution and ProcessEngine activation
remain open. Automatic resolver jobs stay in RE-06, outside RX's native primitive.


## Frozen interference plans (RX6 / RE-D77)

`capture::interference` separates the actual Node search shape from immutable
strength patches. Its pure planner preserves candidate order, self/core
exclusions, one captured clock, exponential decay, multiplier and 0.01 floor.
Each planned patch carries the exact pre-change candidate snapshot for later
revision checks. It neither reads nor writes stores and conveys no authority.

Native bounds are 64 affected rows, 65 candidates and 32,768 finite vector
components. Source and the aggregate candidate set each have a 50,000-node,
depth-128 and 1,048,576-unit input budget. Duplicate target IDs, invalid options
and empty vectors refuse. Twenty-four twice-recorded actual Node cases include
six SHA-bound native refusals and preserve Node's partial-error evidence: a
second update can fail after the first succeeded, while Node reports affected=0.
No rollback or durable replay is inferred from a successfully computed plan.
Actual authorized search, original-caller receipts, revision-checked application
and normal-store path composition remain separate unfinished work.


## Durable private interference (RX6 / RE-D78)

`ops::interference::NativeInterference` applies the frozen plan to actual Lance
rows. Foreground entry uses the shared OperationContext lifecycle/mutation gate,
original caller policy, physical workspace/base handles and native/Node Neo
writer leases. The actual committed source and every target must have explicit
matching private owner/agent/workspace fields and pass current lifecycle and
tombstone checks. Shared, foreign and core rows are never weakened. Search keeps
the Node limit/threshold and 1/(1+distance) conversion, with private predicates
before acquisition and actual row validation after it. No provider is invoked.

Before any patch, a private atomic receipt freezes original Principal/AgentContext,
physical ownership proof, operation UUID/options, source, and exact declared
before/after row plus sharing metadata. Only strength and dynamics timestamp
may differ; receipt validation recomputes every planned effect. Every retry
requires the same original caller and request. A pending target must equal its
before or after snapshot, so an already-written patch is skipped. A completed
receipt refuses a reset or later changed target instead of weakening it again.
Errors can follow partial durable writes; no cross-row transaction or rollback
is claimed. Reusing the original operation UUID is required.

`open` inventories saved original callers and preflights all pending requests
before applying the first. It then rechecks each request under its writer lease,
without host resubmission or a newly invented principal. Frozen timestamps survive
clock advancement. Inventory is bounded to 512 receipts, 8 MiB each, 64 MiB total,
50,000 entries per scan and a 300-second startup deadline; actual bytes are counted
on each scan, not just the initial inventory. Receipts are retained for idempotency;
reaching capacity refuses new work instead of deleting history. Corruption, unsafe
links, changed roots, revoked policy or changed sources prevent recovery.

A new interference operation cannot overtake a pending one. Automatic Neo writers
also refuse pending interference, while interference refuses automatic pending
work; the owning component must recover first. Three real SIGKILL boundaries
(prepared receipt, applied patch, completed receipt) reopen without duplicate
weakening. This is component recovery; ProcessEngine startup order, shared host
policy composition, receipt retention and the actual normal-store path hook remain
unfinished. Native foreground application replaces no Node background scheduling
until that explicit composition is complete.


## Actual-source resolution proposals (RX6 / RE-D79)

`ConflictLedger::propose_resolution` writes a recommendation for an already
durable owned conflict observation. Current source snapshots and original policy
are checked under the shared operation writer; the observation log is rechecked
before/after publication. Both Lance rows remain unchanged. The proposal keeps
Node's fields and adds private derived authority, source/decision fingerprints
and a stable proposal UUID. Four concurrent exact retries create one row; an
altered decision under the same UUID refuses.

`find_resolution` filters current owner/agent/workspace before reverse selection.
It requires the exact original observation still to exist and both source
snapshots still to match. Removed observations, changed/deleted sources or revoked
access refuse. A large foreign tail cannot displace an owned recommendation.
The strong-recommendation condition is recomputed; review-only entries are skipped.
Neither a recommendation nor the pure confirmation-shape helper grants apply
authority. Actual bound confirmation and safe reconsolidation remain separate.

Ten actual Node proposal shapes, eighteen selectors and five confirmation gates
are frozen through the recorder. Pure proposal JSONL is byte-exact; text selectors
retain original UTF-16 units. A SHA-bound native exception refuses confidence
outside [0,1]. The actual persistent writer uses the existing strict JSONL codec,
so isolated surrogate strings and malformed/torn records refuse without lossy
replacement or truncation. Bounds remain 64 MiB / 50,000 records / 1 MiB per new
record. No automatic model call, resolver schedule or source mutation is added.
The normal-store hook, confirmed application and ProcessEngine composition remain
open.

## Concrete conflict-application review plans (RX6 / RE-D80)

`ConflictLedger::prepare_application` selects and validates the exact current
proposal supplied by its caller under the existing lifecycle, mutation and
workspace writer leases. It freezes the existing-ID target, selected text,
replacement vector, active embedding identity, original principal and agent
context, timestamp and complete safeUpdate successor. A domain-separated
`conflict-apply` payload fingerprint binds all of these fields and both complete
source snapshots. The concrete review exposes the target, before/after text,
successor ID, provenance and semantic drift without an embedding vector.

The target must be an actual private source owned by the current agent in the
current user/workspace; read access to a foreign shared source does not grant
write access. SafeUpdate's existing authorization and drift calculation are
reused, with no drift override. The declared vector space must match both the
active provider and actual store. Nonfinite/wrong-dimension vectors, drift above
0.45, changed/withdrawn proposals, changed sources and successor-ID collisions
refuse. Text is limited to 1 MiB, vectors to 32,768 components and the complete
plan to 8 MiB. Mutation provenance accepts a string reason or the pinned empty
fallback; non-string reasons remain valid proposal data but refuse preparation.

`validate_application` rechecks the exact original principal (including chat and
account), agent context, fingerprint, current policy, model, proposal and actual
source snapshots. The plan has no public constructor or Deserialize path.
Neither preparation nor validation writes a memory, calls a model, persists an
approval or grants mutation authority. Preparation returns an in-memory review plan; RE-D81 below persists that exact
plan only after explicit verification and implements its primary-commit recovery.
The existing frozen selectors and safeUpdate row builder are reused unchanged;
no golden, dependency, RPC or HostServices contract change is introduced.

## Confirmed conflict primary commit and restart (RX6 / RE-D81)

`apply_application` requires a trusted native `ConfirmationVerifier` and an
explicit proof for the exact `conflict-apply` operation/fingerprint/original
principal and agent context. There is no default approval, RPC capability or
production proof adapter in this component. The host adapter must validate the
proof, purpose, binding and expiry, and make an identical grant retry idempotent
if receipt publication failed. It runs locally and bounded under the writer
leases. Neither a recommendation nor a fingerprint is a permission.

Before writing Lance, the component atomically saves the exact reviewed plan and
original physical workspace proof in a private `native-conflict-application-*.json`
receipt. The approval proof is never persisted. A fresh operation requires the
unchanged source and an absent successor; a missing receipt cannot be guessed
from a matching already-applied version chain. A confirmed operation stores the
frozen successor first, then supersedes its source, checks both complete rows
and finally completes the receipt. The other observed memory remains unchanged.
Every check retains current caller/policy/model/physical roots, source visibility,
tombstones and exact proposal/observation references. Changed or deleted targets
and successors refuse; an exact retry never recreates or overwrites them.

The safeUpdate successor is projected through the actual Arrow row codec before
fingerprinting. Lance Float64 columns therefore compare exactly with the frozen
expected row, including integral timestamps and reset counters. This does not
introduce a floating tolerance or change the frozen safeUpdate row builder.

`ConflictLedger::open` inventories all pending original callers and preflights all
plans before applying any. It reconstructs the successor from the frozen sources,
proposal, vector and time, verifies the complete result/fingerprint, and checks
current original authority. No model, new confirmation or new startup principal
is used. Four real SIGKILL cuts cover confirmed-plan publication, successor
commit, source supersede and completion. A fresh component retains the original
successor and timestamp. Automatic Neo writers and the other operation-writer
users wait for pending applications; the owning adapter also fences pending
interference, C4 and automatic work.

Limits are 512 retained receipts, 8 MiB per receipt, 64 MiB actual aggregate bytes,
50,000 entries per directory scan and a 300-second startup deadline. Capacity,
corruption, unsafe links and current authority changes refuse; history is not
silently pruned. A failure may follow a partial durable write, and recovery
requires the original receipt. This is not a cross-Lance/JSONL transaction or a
rollback/external-writer atomicity guarantee. Runtime composition must share its
operation lifecycle/generation ownership. The result acknowledges the primary
version chain only: optional Neo graph/reconsolidation effects, a real host
confirmation adapter, normal-store composition and ProcessEngine startup remain
open. No new golden, dependency or protected interface is introduced.

## Normal-store merge identity and source provenance (RX6 / RE-D82)

`capture::durable_merge` provides the exact ordered write-key JSON, source lineage
and epistemic metadata used by the pinned normal-store merge. Validity markers
are positive JavaScript-safe integers or zero. Text and JSON serialization retain
UTF-16 units, including isolated surrogates in the pure protocol. The replacement
ID uses Node's SHA-256 preimage and fixed UUID nibble layout; it is not produced
by an unrelated namespace-UUID algorithm. Merging new, unestablished text with a
trusted source does not inherit that trust: the merged status is `untrusted`,
except `disputed` and `invalidated` remain so, and previous status is retained.

The new recorder verifies 396 pinned sources and records 20 write keys,
17 lineages, 13 epistemic projections and 22 replacement identities. Thirteen
actual Node `withDurableMerge` executions additionally record archive/store/delete
order, stale-source checks, preparation refusal, failed store/delete/verification
and exact/colliding preexisting replacements. These execution recordings use an
offline map database port and actual temporary archive/audit files; they do not
claim real Lance integration or an implemented Rust merge writer. Both complete
recordings and an independent full rerun are byte-identical. Only the temporary
archive root is normalized. The recorder asserts its actual host archive path
before executing and checks success cases reached deletion and audit.

The Rust tests currently cover the pure byte-exact protocol and identifiers.
Inputs use the existing bounds of 50,000 JSON nodes, depth 128 and 1,048,576 units;
the serialized key is also limited to 1,048,576 UTF-16 units. Native identity
inputs require a safe agent and canonical 36-character UUID. Cancellation fails
without producing an identity. These helpers grant no read/write authorization.
Actual normal-store selection/model composition, durable archive/replacement/delete
and post-store hooks remain separate work. No frozen MemoryOps method or RPC is
added. The hygiene exception is limited to the two new fixture files' exact
verified test-host import and source-provenance lines; production rules remain.

### RX6 archived normal-store merge commits (RE-D83)

`ops::durable_merge::NativeMerge` consumes an already prepared native replacement;
model selection, lexical decisions and ordinary-store row construction remain above
this adapter. It creates no MemoryOps or RPC method. The exact source and replacement
must be private to the original caller, active, visible under current tombstones and
policy, and use the current provider/store identity. Replacement identity, lineage
and epistemic metadata must match RE-D82. The actual Arrow codec projects the saved
replacement before full-row comparison. The writer freezes the entire caller,
source, replacement, time and physical store/state/workspace bindings in a private
receipt before any archive or Lance mutation.

Durable stages are preparation, original archive, verified replacement, delete
intent, original deletion, audit and completion. Archive uses the complete original
known row. An exact existing replacement is accepted, while any collision refuses.
The original is deleted only after an exact readback of both rows and a persisted
delete intent. An absent original can be resumed only after that intent; missing
receipts never recreate authority. Archive/audit collisions, changed or deleted
completed rows and missing completed evidence refuse without repair. The mandatory
Node-shaped destructive audit is deduplicated by the original merge key and checked
in full, preserving unrelated JSONL rows. Each JSONL replacement is individually
atomic; there is no transaction spanning Lance, archive, audit and receipts.

Component `open` inventories and validates all pending original callers before any
replay, then checks them again under the shared writer leases. It never constructs a
startup principal or re-runs a provider. Pending merges fence automatic capture and
other operations; merge itself refuses pending automatic, revision, interference
or confirmed conflict work. Actual tests include concurrent retries, eleven injected
cuts, seven SIGKILL cuts, clock-advanced component reopen, revoked policy, changed
sources and filesystem collisions. These are real Lance tests; the earlier thirteen
Node map-port recordings remain reference evidence, not thirteen claimed Rust
workflow parity tests.

Bounds: 512 retained receipts, 8 MiB per receipt/serialized input row/archive,
64 MiB aggregate receipts, 50,000 directory entries per scan, 300-second startup,
1 MiB source/replacement text, 32,768 vector components. Audit has the existing
64 MiB/50,000-record bounds. Capacity refuses rather than deleting idempotency
history. This costs repeated full-row and bounded-file checks. The runtime must
share lifecycle/generation ownership and writer services; external uncoordinated
writers are not made atomic. Full normal-store composition, post-store effects,
retention policy and ProcessEngine activation remain open.

### RX6 normal-store merge decision (RE-D84)

`capture::merge_decision` calls the existing host LLM port with the actual pinned
single-user prompt, 2,000 UTF-16 units per fragment and a 300-token budget. It leaves
temperature absent and uses only the caller's selected optional model. The fixed
purpose is `merge-decision`; the frozen LlmParams has no purpose field, so it remains
the adapter stage. The Node host route likewise does not forward jsonMode. No direct
provider fallback, credentials or new result cache is introduced.

The route passes a cancellation deadline of at most 30 seconds to the host and
checks cancellation after return; host cooperation is still required to interrupt
a synchronous provider. Missing route returns no decision; provider failure remains
an error for the store caller's explicit no-merge handling. JSON syntax/type refusal
returns no decision. The required fields are boolean merge/string reason; true
requires a string mergedText, even if empty. Later lexical/length/validity guards
remain separate. Unknown fields survive. JSON duplicate keys follow last-value,
first-insertion-position semantics, integer property keys sort first, and numeric
spelling follows ECMAScript. Persistent receipt validators remain stricter.

The actual Node recorder verifies fifteen source files and records 35 host-route
requests/results twice, with an independent byte-equal complete rerun. Rust checks
all raw prompt bytes and results. Two separate SHA-bound F3/RE-D17 expectations omit
unpaired units from outward host strings only; pure Node prompts and the generated
golden remain unchanged. Responses are capped at 1 MiB before parsing; JSON uses
50,000-node/depth128/1,048,576-unit limits and bounded normalization. No source read
or write authority is granted by this primitive. Normal-store candidate selection,
row construction, original-caller provider preflight and post-store effects remain
composition work.


### RX6 canonical private normal-store merge preparation (RE-D85)

`capture::normal_store` assesses immutable private input before provider work and
builds the ordered merged row from an explicit decision/vector/source. Twenty-seven
actual pinned `storeMemoryFromToolParams` executions are recorded twice using offline
DB/model/embedding ports and real temporary archive/audit files; an independent
rerecord is byte-identical. The recorder verifies 396 source files and asserts the
resolved archive stays under its temporary root. Golden SHA-256:
`310e35ded7324daf22ce70cd0e986edf8ac756c83a1da7d1715e35ba173b621f`.

Comparison covers actual category/importance assessment, write keys, deterministic
replacement IDs, TTL, validity union/disjointness, summary/dynamics, epistemic fields,
provenance and refusal gates. Raw prepared row fields preserve Node ordering and
UTF-16 cuts. Separate SHA-bound exceptions retain the D130 original owner/workspace
(the Node private path writes empty fields), their consequent key/ID, existing C7
explicit core-importance/finite-TTL refusal and F3 outward complete-character cuts.
The raw key never reconstructs from the outward-projected provenance. Provider text
must already be valid Unicode. Schema defaults fill only at the typed store boundary;
provider vector numbers then become Float32 and must remain finite. The oracle uses
an offline DB port, not a Node Lance vector round-trip.

This component accepts already canonical safe-integer millisecond validity values,
private scope only and explicit caller-bound ownership. It does not authorize a
source snapshot or call a provider. Resource bounds include 1 MiB source/provider
text, 32,768 vector components and the shared bounded JSON limits. Native tests also
refuse foreign owner/workspace, inactive sources, invalid validity, malformed Unicode,
empty/nonfinite/oversized vectors and Float32 overflow. Narrow hygiene exceptions
permit only the recorder and its generated provenance manifest to name pinned host
modules; application code does not import them.

Actual source authorization and revalidation around provider calls, candidate
selection, ordinary-store fallback, post-store effects and ProcessEngine composition
remain open. No protected contract, dependency or existing golden changed.


### RX6 authorized normal-store host merge composition (RE-D86)

`NativeMerge::merge_normal` joins canonical private assessment, the actual host LLM
port, the reader's actual embedding provider and the durable RE-D83 Lance writer for
an already selected source ID. It derives ownership from the admitted principal and
agent; no ownership field from the input supplies authority. Before either provider,
and after both successes and failures, short shared writer leases reread the entire
source and current ACL/tombstone/policy, config and physical store/workspace/state
bindings. No writer lease spans inference. Pending automatic, interference, conflict
application or merge work fences admission. A final callback keeps config/physical
checks active through durable publication; RE-D83 owns source CAS after deletion
becomes legitimate.

The host route honors enabled/explicit autoApply, feature model, agent feature and
agent-default overrides, then global default. Missing host route or unavailable,
failed or malformed completion yields no merge; denied authority and cancellation
remain errors. Direct transport and thinking controls unsupported by frozen
LlmParams refuse instead of silently using the host route. The cooperative decision
budget is at most 30 seconds and can be shortened by configured timeout. Lexical,
length, fact-preservation and disjoint-validity checks precede the next disclosure
to the embedding provider. Exactly one finite vector in the actual store/provider
dimension is required. Initial assessment fixes TTL; final preparation time fixes
creation/provenance and the durable intent. No invented placeholder embedding is
used to reach the preparation gates.

Real Lance tests cover success, configuration/provider gates and model precedence,
current source/policy/config changes during either provider, cancellation, physical
workspace/state/store replacement, foreign/missing/inactive sources and committed
tombstones. Interrupted publication recovers the original vector and time without
another provider call. If its replacement has since expired, current visibility
refuses recovery before deleting the original; pending intent remains for explicit
repair rather than extending TTL or resurrecting data. Existing SIGKILL tests cover
the shared durable writer; this new composition adds deterministic interruption.

The raw provider/config snapshot is not persisted. Once the RE-D83 intent is durable,
recovery uses that exact original plan under current original-caller policy and
physical/model authority, without inference or a new configuration decision. Full
Core config-generation admission/draining remains a separate integration gate.
Candidate retrieval, score/duplicate selection, ordinary-store fallback and its
request admission, curation/knowledge-pending/interference effects, shared scopes,
raw date parsing and ProcessEngine activation remain unfinished. This internal
selected-candidate method is not an advertised engine RPC or complete store facade.
No new golden, dependency, TS change or protected-contract edit.


### RX6 normal-store candidate policy reference (RE-D87)

Twenty-four actual pinned candidate selections record `MemoryDB.findSimilar`,
`findMergeCandidate`, `vectorSearchActive` and the engine's safe-duplicate validity
selector over an offline preordered query port. Fixed SQL/query limits and actual
results are retained; this does not claim real Node Lance distance execution. The
recorder verifies pinned sources, asserts temporary host paths, records twice and
passes an independent byte-identical rerecord. Golden SHA-256:
`45a86a8f41786b723707a92ef6d7d63e8d2c143162cadaf5b2bd79f23af66e45`.

Pure `capture::normal_candidates::select` consumes already authorized active nearest
rows. It preserves the first-ten duplicate acquisition, exact text alternative,
inclusive duplicate threshold, first-five merge band with exclusive upper bound,
stable tie order and exact lexical/equivalent-normalized-validity duplicate gate.
Merge projections retain the actual Node fields/defaults; duplicate entries remain
raw. Legacy invalid/unknown validity normalizes to zero here, while normal-store
front-door canonical input validation remains separate. Native query evidence must
have finite nonnegative numeric distances, valid active status and no invalidated
source; bounded JSON, 1,024 input rows and finite nonnegative thresholds refuse misuse.

Two SHA-bound D130 exceptions record how applying authority after Node's 10/5 caps
can hide a valid duplicate or merge behind foreign rows. Expected native output is
an actual rerun of the same Node selectors on their own authorized source set;
unfiltered Node observations are preserved. This pure component does not query
Lance or grant access. Actual private query filtering, bounded acquisition, current
authority/source revalidation and the selection-to-writer bridge remain separate.
No existing golden, dependency or protected contract changed.


### RX6 actual private candidate acquisition and immutable merge admission (RE-D88)

`NativeMerge::select_normal` now embeds one authorized input and queries the actual
private Lance store. Fixed predicates bind agent, storedBy, owner, workspace and
private scope before nearest-neighbor acquisition. Query projection contains only
ID/vector/distance; full text is not bulk-loaded. The window grows from ten by four
until ten eligible rows or exhaustion, capped at 50,000 and a dimension-dependent
64 MiB estimate for projected vectors/IDs. Exceeding the bound refuses instead of
silently missing an authorized candidate. Full records are read individually;
current vectors must match their query projection, and current source authority,
expiry, tombstones and physical bindings are checked under shared writer leases.
Selected full snapshots have an aggregate 64 MiB bound. RE-D87 then applies the
unchanged 10/5 semantic budgets to this authorized ordered set.

An opaque `NormalCandidatePlan` holds original principal/agent, params, input vector,
assessment time, raw config, current source, Neo proof and physical store/workspace/
state/registry anchors. It is not serializable or accepted as a wire credential.
`merge_selected` verifies the original caller and current policy, config, full source,
registry and physical bindings before invoking the RE-D86 host-model/embedding/writer
path. Later chats cannot borrow it; a different reader registry cannot substitute
missing tombstones. Initial TTL survives selection/model delay, while creation and
provenance retain final preparation time. Duplicate and forgotten outcomes do not
invoke a model; a committed input fingerprint blocks before input embedding.

Actual Lance tests include one-input-vector duplicate refusal, input-plus-merged
vector success, 100 nearer foreign-agent/owner rows, 14 nearer committed tombstones,
input-policy/config drift, changed source/caller/config/policy after selection and
attempted registry substitution. Source text in the merge fixture differs from the
incoming text: actual Node treats exact text as a duplicate even below threshold.
A direct pinned MemoryDB probe also confirms that independent thresholds remain
legal when merge > duplicate: the merge band is empty but duplicates still work.
The unnecessary ordered-threshold restriction in the pure selector was removed;
existing goldens remain unchanged, with a dedicated regression test.

This composes actual private selection through durable merge. `Separate` still
requires the ordinary-store writer and its admission/recovery; no storage success is
reported for it. Curation/knowledge/interference post-effects, shared scopes/raw date
parsing and ProcessEngine/Core generation lifecycle remain separate. Query/window
and byte limits bound inputs and projected data, not a promise of a hard process RSS
limit or atomicity with uncoordinated external Lance writers. No new golden,
dependency, TS source or protected-interface changes.


### RX6 ordinary new-row preparation (RE-D89)

`AssessedStore::ordinary` prepares an unattributed private new card from the actual
input vector, an explicit original operation UUID and a frozen preparation time.
The original assessment fixes TTL; neither UUID nor time is regenerated by the row
builder. `PreparedStoreRow` holds the common ordered row/key projection and typed
schema-default/F3/Float32 boundary (`PreparedMerge` remains a compatibility alias).
Empty/oversized/nonfinite vectors, nil operation ID, invalid safe-integer clocks,
invalid encoding bounds and cancellation refuse. Preparation confers no storage or
recovery authority.

Thirty actual pinned `storeMemoryFromToolParams` executions with autoApply disabled
cover all categories, all origins, TTL, importance, validity, provenance, summaries,
dynamics and injected input. Offline DB/model/embedding ports, verified temporary
host path isolation, 396 pinned source hashes, twice plus independent byte-identical
rerecord. No model is called and exactly one actual hash embedding is used per case.
Golden SHA-256:
`e3420069cb1c0294b56292943b14ff3515cf372e5d4f828e108d46bc70cc2185`.

Separate SHA-bound exceptions retain the original D130 owner/workspace, the native
operation UUID in place of normalized actual Node random UUID, existing C7 explicit
core/finite-TTL refusal and F3 outward provenance cuts. The raw write key remains
Node-compatible with its owner binding and raw UTF-16 cuts. New rows carry no invented
source turn/role; they remain untrusted. Schema filling does not claim Node Lance
Float32 byte parity. A dedicated test separates initial TTL from later creation and
provenance time. No existing golden/dependency/protected contract changed.

This closes row preparation only. Actual ordinary-store durable admission/write/open
recovery, curation/knowledge-pending/interference effects and ProcessEngine/Core
lifecycle integration are still open; no `Separate` selection is reported stored.

## Original-caller Unimport graph cleanup (RX3 / RE-D129)

`NativeMemory` attaches canonical Neo graph cleanup to the same `Unimporter`,
private routes and operation generation. Admission captures the original
Principal/AgentContext, physical workspace/base and host configuration before
archive callbacks. The optional import request binding never becomes the cleanup
caller. No frozen trait or RPC changes are needed.

After card rollback and durable receipts, cleanup reopens the actual deleted,
invalidated private rows. Every removed graph revision needs explicit original
user/agent/workspace ownership; both endpoints must resolve to private rows of
that caller. An edge's visibility never grants access to its peer. Row fingerprints
are retained and rechecked before publication. User-shared/ownerless/ambiguous
rows and edges do not gain a destructive grant from their IDs.

The cleanup holds the existing kernel and interoperable Neo writer leases plus
pending-plan guards. It shrinks a journal without append-cap housekeeping: unknown
retained bytes must not be parsed as new append input. Only complete, unambiguous
JSON object lines with string endpoint IDs can be removed; malformed bytes, blank
lines, incomplete tails and duplicate-key objects remain byte-identical. Each
removed historical revision counts, matching the Node operation. Canonical graph
only is modified, as in Node; legacy aliases remain outside this cleanup.

Source reads retain an ordinary-file descriptor, identity, mtime and SHA. A private
synced staging file replaces the live graph only after checking the exact source
bytes/identity, original caller, configuration, policy, import lease and card
fingerprints again. Reads are bounded to 64 MiB and 50,000 physical lines. Only row
fingerprints, not all peer vectors, are retained in the cleanup evidence map.
Existing staging limits and directory pins apply. This is not an atomic CAS
against an uncoordinated external writer after the final check.

Card rollback is already committed when derived cleanup starts. A cleanup failure
increments `cleanupErrors`; rerunning the same rollback retries its already-deleted
cards. Blocked matching edges remain intact and contribute one graph cleanup
error. Mirror callbacks stay separate: the old Node vault confirmation binds
agent/workspace/vault but has no user principal, so it is not promoted to new
native user authority (controller question F14). No vault move, approval migration
or deferred RE-07 import task is activated here.

Reference: `tests/fixtures/ops/golden/unimport-graph.json`, six actual calls into
`createNeoStore().removeGraphEdgesTouching()` at pinned `9f34008c`, recorded twice
and independently repeated after verifying the full engine/lib source tree.
`unimport-graph-native-exceptions.json` binds SHA
`3e060b36afc57d06ac983f47dc970acd5936a4ba650374a1e7a155ad2a4e9afb`
to stricter authority, source fencing and byte-preservation behavior. Original
Node results—including ownerless deletion, numeric coercion and whitespace/tail
normalization—remain unchanged. Three vectors compare native counts/replay with
explicit native ownership stamping; separate real-Lance tests exercise owner,
policy, root, source, cancellation and lease failures.

Known native composition boundary: frozen import semantics store default
agent-private cards without user/workspace bindings. Their rollback can complete,
but this graph cleanup reports a failure and retains edges: even a correctly
stamped edge cannot supply missing card ownership. The facade test exercises this
refusal through the actual import/link/unimport path. This increment does not
silently change the pinned import-row format or claim those legacy cards have
full graph-cleanup coverage.

### Serialized graph endpoint claims (RX3 / RE-D130)

An edge may carry the Node `sourceOwnership`, `targetOwnership`, nested `ownership`
and `ownershipStatus` fields in addition to native outer visibility. When any of
those claims exists, cleanup requires all four endpoint tuples to be unambiguous,
version 1, `agent-private`, and equal to the original caller's exact agent, user
and workspace. A partial/null/unbound tuple or `needsRebuild` cannot be repaired
from the outer record. Duplicate tuple keys are preserved without deletion.
Actual private source rows and their late fingerprints are still required.

An actual-Lance regression first demonstrated that an outer owned record with a
foreign serialized source owner was removed. The additional check now preserves
it. The reference `ops/golden/graph-ownership.json` records six actual pinned
`isBoundGraphEdge`/`filterGraphEdgesForRequest` results; SHA
`96291be8c36ec14158fb060940aa5bdefb695c1aea17625cfd4ab25f4ef246b9`.
The Node agent-private filter accepts a different owner when the agent matches;
`graph-ownership-native-exceptions.json` explicitly binds the stricter native
private cleanup refusal. Existing recall ACL semantics are not changed. The
integration test consumes all six recorded inputs, binding synthetic
endpoint IDs and the original caller/workspace placeholders to the actual fixture;
foreign owners remain foreign. The older rollback fixture uses a v1 user, while
the pinned Node principal helper records a v2 user. Neither golden is changed.


### Automatic capture without Jev (RX6 / RE-D131, D125)

Automatic chunking without an explicitly composed decision model keeps the
existing whole-plus-parts (`beides`) fallback. `CapturePipeline::new` no longer
resolves a Jev secret or constructs its built-in external HTTP decision transport.
Available credentials do not authorize sending conversation content for that
purpose. Explicit native `CaptureChunkDecider` composition remains available;
this change installs no replacement model or ProcessEngine capability.

The frozen config keys and historical pure request/answer codec vectors remain
unchanged. `capture/d125-no-jev-native-exceptions.json` binds the existing rows
and chunk-decider golden SHA values. An additional actual CaptureRuntime/Lance
execution uses automatic mode with the unchanged recorded `chunking-both`
expectation. All 21 scenario executions assert zero secret lookups and zero
egress attempts, including an available synthetic secret and the explicitly
composed local whole-decision fixture. This is an explicit native policy
variation, not a new Node observation. The constructor regression first failed
with one secret lookup; after removal, all 29 tests in `capture_pipeline` and
`capture_rows` pass. No live external decision request is part of verification.


### Bound Neo graph source for namespace recall (RX2/RX6 / RE-D132)

`BoundGraphSource` holds the original canonical request and a trusted existing Neo
root. A configured `Pipeline.bound_graph` replaces the explicit preauthorized
in-memory edge input. The graph stage reads it after model callbacks, just before
traversal; a failed source never falls back. Metadata uses the existing latest
revision / ACL-before-tail reader, then validates all serialized endpoint tuples.
Each endpoint must match a real, live row in that physical namespace table,
including the valid-time window. Private endpoints additionally require the
original user and workspace (D130), even where the old matching-agent ACL would
accept another user's actual row. No request or table reuses another's row cache.

The source reads at most 5,000 authorized latest records, examines at most 400
records and loads at most 200 distinct endpoints, all of them in one table read
(RE-D231). Cancellation surrounds bounded
reads; duplicate JSON keys, unrepresentable strings, non-scalar graph fields and
invalid strengths do not become traversal input. Root identity is checked again
following row reads. Normal stage endpoint/hydration ACL and lifecycle checks
remain in place. These observations do not form an atomic Neo/Lance snapshot
against independent writers, and this increment does not activate ProcessEngine.

`ops/recall-graph-native-exceptions.json` binds the unchanged six-case Node
`graph-ownership.json` reference, SHA
`96291be8c36ec14158fb060940aa5bdefb695c1aea17625cfd4ab25f4ef246b9`.
Tests map only original fixture identities to actual rows, retaining mismatching
claims. A real red test demonstrated matching-agent foreign private access before
the additional user/workspace gate. Further actual-file/Lance tests cover row
rebinding, deletion, valid time, distinct tables, duplicate claims, later hidden
revisions, 400-record cap, cancellation and root replacement during provider work.
Historical unbound graph stage vectors remain unchanged.


### ProcessEngine static supplement (RX3/RX8 / RE-D133)

The actual engine facade caches the existing Node-parity system supplement at
construction, with `neo.enabled !== false` as in the pin. This pure response stays
stable across host config changes until a new engine is constructed and remains
readable after close. It neither opens a store nor warms a provider. The process
regression compares the complete serialized response to the unchanged Node
`recall/golden/render/system-supplement.json` for disabled, enabled and default
Neo configuration. Dynamic recall/capture readiness remains independent.


### Copied-store inspection through ProcessEngine (RX3/RX8 / RE-D134)

`ProcessEngine.stores()` now exposes the existing `StoreAdopter`, sharing the
engine's actual `EmbeddingService`, complete identity and host platform checks.
Construction remains lazy. An explicit inspection reads copied physical tables
and may invoke that service for bounded passage-vector comparison. Engine close
cancels its inspection token before closing the shared embedding service.
Both `dryRun` values preserve all source bytes and configuration; adopting or
activating a live pool is still the host's separate responsibility. This does not
advertise full recall/capture readiness or change a capability flag.

The actual-facade regression creates a real Lance store and compares matching
and orthogonal stored vectors using the explicitly selected flat embedding seam.
It verifies complete source-tree hashes, unchanged config, no engine state-root
creation and rejection after close. The existing complete Node/Lance adoption
matrix continues to exercise the underlying inspector without golden changes.


### Request-bound patterns in recall rendering (RX2/RX6 / RE-D135)

`BoundPatternSource` uses the existing physical Neo metadata reader with the
original canonical request. Latest revision and requester ACL precede the same
100-record limit used by the pinned assembler. A configured runtime source
replaces any prepared pattern snapshot after namespace selection and before
rendering. An ordinary source failure is an error, not an empty success or a
fallback to that snapshot. Disabled pattern surfacing and optional phases past
the budget do not read this source; cancellation keeps the existing degraded
recall response without injecting unverified patterns.

Graph and pattern sources share a strict projection that refuses duplicate JSON
keys and unrepresentable UTF-16 without rewriting persisted files. The original
Neo limits (50,000 scanned lines, 64 MiB windows) still apply. This is a bounded
metadata snapshot, not an atomic transaction with Lance or external writers.
Legacy explicit renderer inputs remain available when no source is composed;
ProcessEngine recall activation remains separate.

`recall/pattern-source-native-exceptions.json` binds unchanged references:
`capture/golden/neo-merged.json` at C4 `b097045b` (SHA
`33e8caabe57d1469ad04623b0fd3ddfc39251b6fb85e44763d8e6274bdd50e81`)
and `recall/golden/render/render-plain.json` at pin `9f34008c` (SHA
`a169d71712ac7c3f179b29ff23eba8ac3726e9e09bcef8bddc8b8964c52e2dff`).
Their existing suites check actual Node metadata/render behavior. New synthetic
integration tests use real Neo files, Lance selection and the full renderer;
they are not new Node observations. Coverage includes foreign-tail starvation,
latest hidden revision, original context, root replacement, duplicate keys,
100-record limit, same-user cross-agent visibility, cross-user refusal, source
failure, disabled reads and cancellation after namespace selection.

### Process-owned store opening (RE-D136)

`ProcessEngine.open` initializes the actual active namespace writer using the same
resolved embedding identity as its embedding service. Construction is lazy; the
first open requires the host-resolved `baseDbPath`. Contract agent IDs pass the
stricter physical-store segment validation before any directory is created.
The namespace pools retain their existing identity and physical-root checks.

`status.agents` counts distinct explicitly opened agents without filesystem work
or waiting for the pool mutex. As in the pinned Node implementation, closing an
agent handle removes that agent from the opened set; it does not delete a table.
Repeated close of that same handle cannot unregister a subsequent reopen. Engine
close serializes with opening, drops its cached pools, clears the count and refuses
new opens. Handles do not retain the pools after engine shutdown. The native
exception marker binds the original Node source SHA; tests use synthetic real
ProcessEngine/Lance stores, not newly recorded Node outcomes.

An open table grants no row authority and does not establish startup recovery,
capture draining, or readiness. Recall/capture/memory activation remains pending
its original-caller and recovery composition.

### Shared service adapters for native pipelines (RE-D137)

`Service::pipeline_embedder` and optional `Service::pipeline_reranker` expose native
provider ports over the same service instance. They retain its identity, batching,
cache, vector/hit validation, cancellation and close checks. No provider, model or
cache is rebuilt. Model selection and egress invalidation reach the original
providers. The adapters grant no data authority or new cache scope.

An absent reranker remains absent. A configured reranker's empty-result policy is
retained, and invalid hits are rejected by the service before the pipeline receives
them. Error projection uses existing content-free native error variants; it does
not reconstruct provider details already removed by the service contract. These
ports prepare composition without enabling unfinished memory/capture/recall routes.

### Active namespace tombstone lookup (RE-D138)

`NamespaceGenerationLookup` reads the existing active writer from already resolved
`NamespaceStores`. It never selects a legacy recall table or creates a missing
agent table. Only row reads are invoked on those runtime leases. The flat
`ActiveGenerationLookup` also checks its held pool root before and after agent
existence checks, so a replaced root cannot masquerade as a missing agent.

All twelve unchanged Node recovery vectors from the frozen S5 head
`1878af0b6b7eeaeba657f9d98f01a7bae5da26d8` run against real namespace tables with
conflicting legacy status. Complete reports/registry records match and all table
bytes remain unchanged. The native exception marker binds the source manifest
and golden SHA. This recovery source grants no snapshot-restore authority; process startup
composition is described below.

### Process startup tombstone gate (RE-D139)

The first successful `ProcessEngine.open` runs S5 reconciliation through the same
active namespace pools, using the host clock and engine shutdown token. Only then
may it initialize/register the requested agent. Construction remains lazy. Row or
registry errors refuse opening; a later open retries on the retained pinned pools.
This deliberately replaces S5's historical background warning-only startup path.
Pending attempts, missing rows and the existing grace interval retain their
recorded S5 behavior. No new row or restore authority is created.

Engine shutdown cancels reconciliation before waiting for the opening operation.
Tests compare actual ProcessEngine/Lance/registry output with the unchanged Node
records, reject corrupt registries without creating the agent, retry after repair,
and cancel during the startup clock callback before registry publication. The
source/golden SHA marker records this native admission policy. Capture-WAL/Neo
startup and complete readiness remain separate unfinished composition.

### Process memory reads (RE-D140)

`engine.memory.list`, `show`, and `state` use the existing native reader under
the original caller's operation context. They reuse the process namespace
pools and embedding service. The shared pools sit under the resolved namespace
base, including when the configured path ends in the writer namespace. Reads
lease existing tables and leave an absent namespace root absent. The startup
tombstone gate runs before the first existing table is admitted.

Process close drains admitted memory operations before releasing their pools.
An explicit Re-Embedding generation uses its validated layout.

### Selected Re-Embedding generation (RE-D141)

The process checks the selected manifest against the configured model fingerprint
and vector width before opening private or shared stores. It retains physical
pins for the namespace base, generations directory and selected directory.
The writer and shared pools stay inside the selected generation, including when
its name equals the writer namespace. Tombstone reconciliation keeps the original
configured registry path and reads the selected writer. A missing or mismatched
manifest prevents admission until the configuration and manifest agree.

### Process memory deletion (RE-D142)

`engine.memory.forget` uses the native `MemoryWriter` with the same operation context and namespace pools as the
read path. A private deletion archives the active writer's row and commits its tombstone before returning.
Retries retain the committed receipt. The registry masks older copies from the read view, and their physical
tables stay untouched. A shared row can be retracted only by its original sharing agent. Shared leases also
retain the outer generation directory pins through the actual store operation.

The process parity run uses deterministic receipt IDs with its explicitly authorized fixture clock. Other
runs allocate UUIDs normally. The pinned Node recording for list/show/forget matches the Rust process, including
the receipt, post-delete visibility and the remaining ordered cards.

### Where a deletion is recorded and looked up (RE-D242)

`forget` records a deletion in `_tombstones/<agent>.jsonl` beside the configured
`baseDbPath`, whatever namespace or re-embedding generation is active. Every read
path, import, sharing, promotion, the jobs, S5 recovery and the reapply after a
restore look there too.

A tombstone also names the message its card came from, in `refs.neo`. A card and the Neo turn
of its message share no key, and once the card is forgotten only a fingerprint of its text is
left, so `forget` looks for the turn while it still has the text, before it writes the
`attempted` line (`neo::forgotten_source`):

| Field | Holds |
|---|---|
| `v` | `1` |
| `match` | `run`: found, and the turn names the run of the card. `text`: found by role and text. `none`: looked for and not found. `open`: a journal could not be read, so nobody knows. `wide`: looked for later, and not certain enough (below) |
| `turns` | `{"id", "extent": "message"}` for each turn. A reader that does not know an extent withholds the whole message |
| `dreams` | IDs of the cards of the dreams that told of it, and of the cards made of these. Without it nobody has looked yet ("Dreams" below) |
| `derived` | IDs of the behavior cards of these turns. They name only the reaction they came from; memory candidates (`sourceTurnIds`), reactions (`turnId`) and episodes (`memoryIds`) name the turn |
| `sources` | `{"runId", "role", "messageKey"}`: how to recognize a turn that reaches the journal only later, because its Neo step was put off. `messageKey` is the fingerprint of the first 100 UTF-16 units of the message |

It holds no text. The turn has to belong to the card's owner (or to nobody) and agent, have its
role and begin as the card's `evidenceQuote` does. If the quote is the whole message, the turn
has to be the same message; otherwise it also has to contain the text of the card or name its
run. A corrected or merged card is looked for with the cards it replaced (`previousVersion`,
`mergedFrom`). New turns name their run in `captureContext.runId`; older ones and those of the
Node plugin are found by text. The search takes five seconds at most and never keeps a card
from being forgotten. The pinned plugin reads both files as before and ignores the new fields.

#### Who reads the messages of forgotten cards

Nobody who uses what they say. `neo::sources` is the one way to the messages in the Neo
journals; it leaves out the rows that belong to a forgotten message and those that were derived
from it (memory candidates, reactions, behavior cards). Light dreams, the jobs that read
conversations (`afterthought`, `feedback-report`, `meta-reflect`, `persona-evolve`,
`proactive-check`), episodes, the Neo prelude with its global search, curation and the embedding
drain get nothing of them. Nothing is removed: the rows stay in the journals.

- **How a row is recognized.** Its turn is in `turns`; or it is in `derived`; or run, role,
  beginning and person are those of an entry in `sources`. For the last one, rows derived from a
  turn keep `captureContext` `{runId, role, messageKey}`. That never leaves the journals and the
  candidate index: it is in no answer, no export and no prompt.
- **How much goes.** The whole message, also when the card held a piece of it. `Gone::add` in
  `neo/sources.rs` is the only place that would have to know another `extent`.
- **All agents.** Each agent's registry speaks for the rows of that agent, because journals of
  the Node plugin can let agents of a workspace read each other's messages. A registry that
  cannot be read hides the rows of its agent; if it is the reader's own, the read fails.
- **Until when a deletion counts.** The record is read again before a job publishes and after the
  prelude has embedded its query. If a source is gone by then, the result is thrown away. What a
  provider has already been given cannot be taken back.
- **Tombstones without `refs.neo`** (from earlier versions and the Node plugin) and with `match`
  `open` name no message. For these a wider rule holds: a message is hidden if its whole text is
  the forgotten one, and with `open` also if it begins like the message of the card. A person or
  role that the tombstone names is respected; one it does not name excludes nobody, so the
  assistant's literal repetition goes too. The rule stands in until the message is found, and
  stays where it is not certain (`wide`).

**References found later** (`neo::forgotten_later`, `ops::tombstone_refs`). After the start and
then every hour the recovery pass looks for the messages of such tombstones, also with Neo
switched off:

- With the card, which stays in its table, the search is the one of `forget`. Without it there is
  only the fingerprint: all messages with that text are meant if they are of one person, the
  tombstone's if it names one. Between two persons nobody is guessed.
- What is found never hides less than the wider rule did, with one exception: if the run of the
  card led to the message, a repetition of it is back. Otherwise, if a row would come back, the
  turns that were found are named and the rule stays: `match` is `wide`. The same if nothing was
  found, so a message that reaches the journal later is still hidden by its text.
- Once is enough: whatever comes of it is on record. A run looks at the size and the time of each
  registry and reads only those that changed. A journal that cannot be read is waited for, and
  nothing is written about the messages that could be in it
  (`engine.status.degraded`, `neo`: `forgotten-messages-not-all-named`). Before the first
  message is in a journal nothing is searched, because a journal can still be moved here.
- Written in parts, at most 50 deletions or what is done after ten seconds.

The result is one more line of the same deletion: same `tombstoneId`, the new `refs.neo`,
`"status": "attempted"` and `"purpose": "refs"`, after the `committed` line, which stays. **A
line `attempted` after `committed` is therefore no interrupted deletion.** A second `committed`
line would be counted by the Node plugin (`memory.state`, `reapply-tombstones`); it takes this
one for an attempt and goes by the line before. S5 leaves an attempt alone if its card has a
`committed` line. Who reads the registry must not judge a deletion by its last line alone.

**The same words again.** `forget` names every message with the words of the card, of the person
and role, so all that were said before are hidden. What is said again after that is a new message
with an ID of its own: readers get it, although no card is made of it, because the fingerprint
still refuses that. Only where the wider rule holds (`open`, `wide`, no `refs.neo`) it is hidden
like the others, because that rule goes by the text.

**A reminder made from the message** is a card of its own with the same text. It stays when only the
memory card is forgotten and comes up when it is due; forgotten by its own ID it does not. An
appointment that vanishes silently would do more harm.

**Episodes** tell of messages in other words, so they need more than a filter:

- New ones, also those that wait in the post-turn queue, are told without the forgotten message.
  An open episode keeps the first 600 units of each of its messages in the state of the session
  (`native-hook-state-*.json`). The next episode that is written for this person, in any session,
  takes the forgotten ones out of that file; until then they stay in it, unused.
- A stored one that names a forgotten message is hidden at once. `episodes-rebuild` tells it anew,
  however old it is, from the messages that are left and never from its old text. If some of these
  are gone as well, the episode gets shorter. With none left it is withdrawn: a last revision with
  `deleted`, `status` `tombstoned` and no text. The job has no default schedule, so an episode can
  stay hidden for long. Earlier revisions stay in `episodes.jsonl`, like the messages themselves.
- One that names no turn anybody knows is found by its time.
- A message that is forgotten while the provider works makes the result void, and the episode is
  told again without it, three times at most. A plan that is already on disk is finished, and its
  episode is hidden like any other: parts of it can be in the journal already.
- A reader of `episodes.jsonl` hides by the turns that a tombstone names. For tombstones without
  `refs.neo` only the rebuild knows better, because it sees the messages.

**Dreams** made before the deletion go with it (`neo::forgotten_dreams`). `forget` looks for them
where it looks for the message and writes the IDs of their cards into the same tombstone
(`refs.neo.dreams`). Whoever asks the tombstones for a card is answered for these as well
(`TombstoneRegistry::hides`, `recall_blocked_origins`): recall, `list`, `show`, history, correction,
sharing, promotion and the jobs. No row is changed, so without the tombstone a dream is back.

- **Which ones.** The ID of a dream's card is a hash over its record in `dream-diary.jsonl`. A light
  dream names its messages there (`sourceTurnIds`), a REM dream the cards of its patterns
  (`memberIds`). One forgotten source is enough, as for a pattern, however many others there are.
- **What was made of them.** A corrected dream, a card merged from one (`previousVersion`,
  `mergedFrom`) and the REM dream that used that card, over any number of steps, each card once. A
  card merged from the forgotten card itself is not looked for: a card that was merged is replaced
  by then and cannot be forgotten on its own.
- **Light dreams without `sourceTurnIds`** (before A3-2), and those with a message that is not in the
  journal any more while the forgotten one is not known either, go by their time. A light dream uses
  the messages of the 24 hours before it. Of a card whose message is not known the time counts, within
  a day. If the card is gone as well, all such dreams from before the deletion go
  (`engine.status.degraded`, `neo`: `dreams-hidden-by-their-time`).
- **Earlier deletions**, and those that could not read the dreams, have no `dreams`. The recovery pass
  adds it like the message, once; an empty list means that somebody looked. Records of the Node plugin
  give no card ID, and recall does not serve its dream cards in the first place.
- **How long it takes.** 40 to 95 ms with 5,000 records (21 MB, optimized build), so `forget` waits.
- **While a dream is made.** Its card is written under the mutation gate that `forget` holds, after the
  sources were asked for again.

**The diary** (`DREAMS.md`, of the person and in the workspace) tells the same as the card, so the
entry goes with it (`jobs::dream_diary::take_out`). The Core reads that file itself, so this is the
one place where text is replaced and not only hidden: `Eintrag entfernt` stands there instead of the
narrative and its fingerprint. The date stays, and the run, so that a repeated run does not write the
entry again. The narrative is still in `dream-diary.jsonl`, like the messages in their journals.

- **Only what the engine wrote.** An entry is touched if date, narrative and footer still read as they
  were written, in any time zone and with either kind of line break. Every other byte of the file
  stays. An entry that somebody changed stays as it is (`changed-entries-kept`).
- **When.** `forget` does it after its `committed` line, for one second at most, and stands whatever
  comes of it. The recovery pass looks after each agent whose registry or diary changed since it last
  did, so also after a restore, which only adds to `_tombstones` and brings the diaries back.
- **While a dream is made.** The entry of a light dream is written before its card. If a message is
  forgotten in between, the job takes the entry back.
- The file is replaced as a whole, under the lease of the diary, and never through a link.

**What was promoted from the card** (`KNOWLEDGE.md` in `memory/` of the workspace and of the persons below
`_knowledge/`) goes with it (`ops::promoted_copy::take_out`). Recall leaves such a copy out anyway, but the
workspace is open to the file tools of every chat.

- **Only what the promotion wrote.** The marker of a copy is a hash over the agent, the ID and the text of
  its card. If it still fits the quote below it, the copy goes from marker to quote, with either kind of line
  break. What somebody wrote below stays under a heading with the date alone, and so does every other byte.
  A copy with another text or without its marker stays (`changed-copies-kept`): the file tools show it as
  before, recall does not.
- **Which cards.** The forgotten one, those it replaced or was merged from, and the dreams and what was made
  of them (`refs.neo.dreams`). While a corrected card is alive the copy of its earlier text stays.
- **Which files.** Those of the persons, and the one in the directory the agent works in now. The key of a card
  can name another directory, which is left alone. `knowledge-cache.json` has the text too and is dropped.
- **When.** `forget` does it after its `committed` line, for one second at most, under the locks of a
  promotion, and stands whatever comes of it. The recovery pass does what is left (`copies-not-taken-out`),
  also with Neo switched off: for deletions from before, for those a restore or `import deletions` added, and
  for a file that came back. It looks again once the registry or one of the files changed.
- **A file that cannot be read** keeps no other copy back. While it is, or while `control/workspace-keys.json`
  is damaged and nothing may be changed, the pass reports it every hour, but it only looks whether that was
  put right. Then it searches again.
- **What was kept aside** by `knowledge-to-person` in `_knowledge-backup/` is cleaned by the pass in the same
  way, not by `forget` itself: no chat can open it.
- **What it does not reach:** backups, and a version control in the workspace.

Persona lines and the notes of `proactive-check` (`proactive.json`) made before the deletion stay (A4). A fact that is also in another message, such as the assistant's reply, is not covered.

Writers that compare, cap, move or repair rows need all of them: a row they did not see would be
written again. `neo/sources_tests.rs` lists every file that reads the journals directly, with the
reason; a new one makes the test fail.

The write guard of a table (`Store::upsert*`, `Store::patch`) used to derive the
registry from the table's own directory instead, as the pin does
(`splitAgentDbPath` in `MemoryDB.store` and `MemoryDB.update`, unchanged in
7.29.3). Both places agree only while the tables lie directly below the
configured base:

| Layout | Tables below | Guard looked beside |
|---|---|---|
| flat | `<base>` | `<base>` |
| base ends in the writer namespace | `<base>` | `<base>` |
| `namespaces`, base is the parent | `<base>/<ns>` | `<base>/<ns>` |
| `reembedding.activeGeneration` | `<base>/generations/<id>[/<ns>]` | the generation or its namespace |

In the last two rows a forgotten text could be captured again under a new run and
a card could be corrected to it. An embedding switch leads there without any
`namespaces` setting. The pin has the same gap in auto-capture; its `memory_store`
tool and its import check the configured base first.

Now the pools of `NamespaceStores` hand every private table the list of
registries that guard it: beside the configured base, the namespace parent, the
`generations` directory, the selected generation and the active namespace. A
committed deletion in any of them blocks. `forget` writes only the first. The
others keep the effect of registries from an earlier configuration of the same
tables, for example one whose base was the namespace directory itself.

A registry that cannot be read refuses the write too, but it is no deletion. Only
a deletion on record answers `TombstoneBlocked`, which capture settles as skipped.
A damaged or unreadable registry answers `Corrupt`, one held by another writer
`Busy`: capture then ends with `capture-incomplete`, so the turn stays in the Core
journal and is stored once the file is repaired. A dream run fails and is
repeated, an import rejects the card with `storage`. If one registry records the
deletion and another cannot be read, the deletion counts. The process log names
the file once with `engine.deletions.unreadable` (error level, path and cause
only) and again if it is damaged anew after a repair. Startup recovery still
checks only the registries beside the configured base, so damage at another level
does not show in the engine status.

The registries are found by place and agent name alone. Stores that share a parent
directory share one registry, as at the pin. When the configured base ends in the
writer namespace (`<root>/<ns>`), the registry beside `<root>` counts as well,
because the same tables may have been configured through `<root>`. If another
store with the same agent name lives beside `<root>`, its deletions block here
too. Nothing in a record tells the two cases apart.

A table opened on its own, without a pool, still has only the registry beside its
parent directory. Shared pools take their copies through `upsert_shared`, which
asks the registry beside the configured base. Lookups by card id (listing, recall
mask, reapply) stay there as well.

### Process schema maintenance (RE-D143)

The existing `engine.admin.migrate` wire method calls the native `SchemaMigrator` with an F7 grant. For each
maintenance call, the authenticated socket's kernel peer PID must match the trusted Core PID record. The
record can appear after EngineClient bootstraps. The grant carries the current Core instance and connection
lifetime. The migrator appends the projected audit entry to `state/engine-maintenance.jsonl` before changing
the schema marker. Re-embedding is served over the same grant since RE-D166 (below).

### Read-only warm recall in the process (RE-D148)

`engine.recall` with `warmOnly: true` checks the workspace policy and the persisted
generation switch barrier before model or store work. Private leases are read-only
and never create a table. Shared leases still use the caller's workspace and user
bindings. The warm path reads the native Neo prelude when available and uses the
active embedding service's memory cache for Lance searches. It returns no prompt
blocks and does not deliver events or run activity, retrieval or recovery writes.

An optional reranker only receives live rows that pass the caller ACL and the
deletion registry checks. A warm request masks an interrupted deletion until
normal startup can reconcile it. The isolated warm path has no query LLM.

The comparison covers warm results at the Node pin. Warming the canonical and
graph stages, retained embedding identities and shared scheduler priority are
still part of recall composition. See the SHA-bound warm process marker. The
foreground recall path and its readiness gate remain pending.

### Foreground recall in the process (RE-D150)

`engine.recall` without `warmOnly` runs the native recall runtime over the
process writer pools after the same admission, workspace policy and startup
tombstone gate as the memory readers. A disabled workspace answers an empty
result and announces nothing. Internal turns and prompts under five UTF-16
units answer an empty result. The prompt's emotion (tier 1/2) is applied to
the owner-bound mood before the store read and committed to its store before
the reply (RE-D230); a foreign or corrupt mood file is neither used nor
overwritten. Bound Neo graph and pattern sources are
read when present.

After admission, cancellation, unavailable capabilities and invalid input stay
typed errors. Every other failure, including store opening and a Neo source
that exists but cannot be opened, answers no blocks with the degradation
`{reason: "error", capability: "recall"}` and the usual `recall.degraded` and
`recall.completed` events. A1 counts only the rendered cards of a successful,
undegraded recall. The result carries no decision trace, as at the pin. The
status reports ready once capture, journal, jobs and the schema marker are
composed as well (RE-D154, RE-D157). Start
notices, session time, persona and other prompt additions, reminders, the
retrieval ledger and the Neo prelude are not composed yet.

### Query refinement (RE-D151)

At the pin, query refinement is on by default and deterministic
(`lib/query-refiner.js`, SHA-256
`136e4aa6b2408bffbe6a02791b118818abb5ae4e1c3a25d1565b27373453c389` at
`9f34008c`). When no vector hit reaches the minimum score, the native stages
remove stopwords, add up to three fixed synonyms, embed the refined text and
search the same table again. Lifecycle and the `refined-acl` check apply to the
second result. The two result sets merge by id (the higher score wins, first
position kept) and sort by score. The stage records a `query-refinement` guard.
Cancellation stops the stage as before; any other embedding or read failure
keeps the original hits, as the pin's `catch` does. The tables and 49 recorded
inputs are bound in `tests/fixtures/recall/query-refiner.json`; the
`recall/weak-hit-refined` parity scenario covers a hit that only the refined
query finds. This replaces the RE-04 assumption that refinement stays off.

Parity exception: the pin reads `SYNONYM_MAP[w.toLowerCase()]` from a plain
object literal, so a word whose lower case names an inherited `Object.prototype`
member (in practice only `constructor`) "expands" to that member's source text
(`function Object() { [native code] }`). The native port gives such a word no
synonym. `tests/fixtures/recall/query-refiner-native-exceptions.json` records
Node's output next to the native expectation for four inputs
(`record-query-refiner-exceptions.mjs`, same SHA-checked source).

### Recall locale (RE-D152)

Foreground recall resolves its language the way the pin's
`resolveCommandLocaleRecall` does for `Engine.recall`: `resolveLocale` over the
event's single user message (`lib/i18n.js` at `9f34008c`, SHA-256
`f9846591fc0bb8ec21b66c6ec178c1d9be4ef6619d8d7e6fb09ed9923e81e148`). Two or
more German function words among the last three user texts select `de`,
otherwise `en`. The time and reminder blocks use it. The detection is
deterministic and reads nothing; `tests/fixtures/recall/locale.json` binds the
word list and 44 recorded cases. SOUL.md tone is not composed.

### Tombstoned ids in recall (RE-D153)

The pin filters recall candidates only by lifecycle and ACL
(`lib/recall-pipeline.js` at `9f34008c`: vector search `:1701-1702`, refined
search `:1754-1761`, graph hydration `:1064-1065`, `:1102-1107`, `:1143-1148`)
and consults no tombstone registry. A card forgotten from the active writer can
therefore return through a retained legacy or cross-namespace copy, which the
native forget keeps on purpose (RE-D142). Native recall masks every row whose
owner's registry blocks its id. Foreground and warm recall use one predicate:
a committed deletion, or an attempt whose latest record is still `attempted`
(interrupted until S5 reconciles it). The mask runs after the ACL for vector
search in every namespace, the refined second search, graph endpoints and graph
hydration. Each owner's registry is resolved once per recall call, so every
source of that call sees one snapshot; right before rendering, the selected
rows are checked once more against a fresh resolution (one per owner, no
per-candidate I/O). A forget that commits after that second check yields an
answer linearized before the forget, as for list and show. A masked row appears
in the internal trace only as its id with the fixed reason `tombstoned`; it is
not rendered, counted by A1, counted in the prompt trace summary or announced.
An unreadable registry fails the recall, including on the refined second search
(whose read and embedding failures still keep the original hits), and the
process answers the degraded error result without data. Two intended
consequences: when the only hits at the minimum score are masked, refinement
runs where the pin would not; rows the pin reached only through the forgotten
card as a graph bridge are absent. Canonical knowledge sections have no memory
id and are not masked. A REM pattern goes as a whole when one of its
`memberIds` is blocked by the registry of the pattern's agent: recall does not
surface it, the REM dream neither continues nor retains it, and a resumed dream
record does not write it again. Internal render and projection failures after admission
are store errors and answer the same degraded result, never a typed `invalid`.
See the SHA-bound marker
`tests/fixtures/recall/tombstone-recall-native-exceptions.json`.

### Capture in the process (RE-D154)

`engine.capture` runs the RE-05 `CaptureRuntime` over the native
`CapturePipeline`, `NativeCaptureClassifier` and, when Neo is enabled,
`NativeNeoCaptureHook`. The runtime is composed once, behind the same S5 startup
tombstone gate as the memory readers, and writes through the active writer
route's own `StorePool` (the same pins and fixed identity as a route lease), so
forget, import, rebind and capture share one writer handle per agent store. The
re-embedding switching gate is part of the capture policy, as for recall; an
unreadable migration state counts as switching.

Composition runs on the first `Engine.open` of an agent or the first capture,
outside the capture state lock; concurrent callers wait for it. It takes an
inventory of durable admissions (`_capture-admissions`) and prepared Neo plans
and recovers nothing itself; recovery runs behind it, one owner at a time, and
is joined by that owner's own next turn (RE-D162). A killed turn is completed
exactly once, also when it was killed after its first row, and a replay of that
turn by its owner waits for it. Recovery is bound to the engine's shutdown
signal and handles every owner's retained admissions and prepared Neo plans on
their own, each owner with its own budget (RE-D156, RE-D159). Only shutdown, the
admission directory or the Neo root itself can fail the composition. Work that
stays (maintenance, a transient failure, an exhausted budget) is retried before
that owner's own next turn, under its own budget; it delays another owner's turn
only within the bounds of the wait graph in RE-D162 and never aborts it
(RE-D163). While such work waits or is being recovered, or
an unattributable file is kept, capture is served and the status reports
`{reason: "capture-recovery-deferred", capability: "capture"}` without touching
`ready`. A failed composition reports `startup-recovery-incomplete` and a
configuration the composition rejects `composition-invalid`. `Engine.open`
itself does not fail on a capture recovery failure. The status reflects capture
only after the first open or capture.

Capture's classifier and recall share one owner-bound mood pool (RE-D51 binding
unchanged) and one bounded set of per-owner emotion engines (256 bindings,
least recently used evicted first), keyed by agent, owner, logical workspace and
canonical workspace directory. Capture only reads the mood; a second owner of
the same agent neither reads nor overwrites the first owner's mood file. With
the opt-in inline tier 3 the owner's engine stays locked through the bounded
completion call. Tier 3 uses the host's guarded completion port only when the
effective configuration enables it; deferred mode makes no call at capture. No
pressure sampler, narrative provider or post-turn job is composed
(`scheduled = false`, so `deferPostTurnLlm` reports the existing inline
fallback). The pin's chunk decider is the Jev HTTP model route
(`lib/jev-chunk-decider.js`), not deterministic; D125 keeps whole-plus-parts.
As at the pin, Neo state exists only when Neo is enabled; the root is created on
the first composition. With Neo switched off an existing root is only looked at
for the age bound of plans an earlier run left prepared (RE-D163).

The native Neo journal binds only user-owned callers with a logical workspace
key and a host workspace directory. For any other owner the composition skips
Neo's pre-store work and closes the post-store step with the terminal refusal
`neo-owner-not-applicable` (RE-D155). KNOWN-GAP for RY-A: the pin writes Neo for
every owner; whether such owners get an agent-private Neo is an open decision.
A host failure while resolving the workspace is transient for this check, never
"not applicable".

`close()` raises the shutdown signal and cancels store opening, refuses new
turns, waits for a running composition and drains admitted capture work, all
within the caller's budget (30 seconds when none is given, as the pin's
`closeEngine`; an explicit zero is honored, unlike the pin). A composition that
finishes after close never admits a turn and its retained input is recovered by
the next open. When capture work is still settling past the budget, `close()`
completes the rest and reports `not-available/capture-drain-incomplete`. The
status is described in RE-D157 and its priority in RE-D159.

### Terminal post-store refusals close the admission (RE-D155)

A capture admission stays on disk until its classifier and Neo post-store steps
are done, so a restart can finish them. Before this decision a step that failed
deterministically (for example `speaker-media-authority-unavailable`, F11: a
media ID without proven host provenance) kept its admission open forever; every
later recovery refused it and open entries counted against the 512 pending
admissions. `CapturePipeline` closes such a step, records its fixed reason (no
content) in the admission's `postSkipped` until the admission completes, logs the
content-free capture warning and lets the other steps run. The stored rows
remain. RE-D156 generalizes which failures are terminal.

### Isolated admissions, failure classes and bounded retries (RE-D156)

Every retained admission is assessed on its own. The admission inventory checks
only the structure of each file (version, file name, key, size, link safety); a
malformed file is kept untouched, reported in the status and never recovered.
Another record's policy, configuration or workspace never decides a new
admission (capacity and file layout: RE-D159). Recovery then checks each record
against the current state:

- Revoked workspace policy (the owner switched capture off): the record is
  closed terminally and its retained turn content is discarded; rows written
  before stay, as at the pin. The same happens when the policy is revoked
  mid-turn (`not_captured`).
- Maintenance (re-embedding switching): the record stays pending without
  affecting anyone and is completed before the owner's next turn after the
  maintenance ends, or by the next open. The policy,
  including maintenance, is checked again before every row write, because each
  write saves the admission first.
- Another capture-semantic configuration (the projection in RE-D162) or vector
  space: closed (`config-changed`); the library cannot prove the remaining steps
  idempotent under a new configuration. A record of another admission root: closed
  (`workspace-identity-changed`), never written into another store. Another
  caller resolution: closed (`caller-changed`).

Failures are terminal unless they are on an explicit transient list
(`capture::failure::classify`, exhaustive matches without wildcard arms):
filesystem I/O, an unavailable or busy store, cancellation and shutdown, an
unavailable or failing host or embedding provider, a lost or busy lease and
maintenance. A transient failure keeps the work pending; everything else closes
the affected post-store step with a fixed reason, or closes a record whose
primary work cannot continue. Two
consequences follow from that: a terminal failure in the primary phase closes the
record (what becomes of its rows: "A turn cut off after its rows", RE-D162; a row
that was edited, shared or rebound since is no failure any more); a missing or
edited row in the
post-store preflight closes both post-store steps (classifier with reminders,
and the Neo episode) for all rows of the turn. For a turn that waited in a record this is
different: somebody may have changed or forgotten a card meanwhile. It loses only the classifier
step; Neo still gets what was said, without a message that was forgotten. A row that is gone
without a deletion on record is a failure there too. A turn that waits and whose texts the provider
does not embed is not finished without a card either: the attempt is given back. A reminder refused for its
content (an out-of-range time, empty text, an invalidated or foreign key match,
a tombstone) drops only that reminder; the turn stays. Each recovery attempt is
counted durably in the record before anything else runs (`recoveryAttempts`,
RE-D159); after five unsuccessful attempts the record is set aside
(`recovery-exhausted`, "Records that are set aside" below). What fails for something else than the record is no
attempt and is given back (`capture::failure::held_up`): a busy lease or another
plan, a Neo step that waited its whole time for a workspace that somebody else holds, a host that is gone (`HostError::Unavailable`), maintenance, a stop. A
deadline that ran out and a host that answers with an error are counted. The replay WAL is described in RE-D159.

`postSkipped` and `recoveryAttempts`, and later `neoJournaled` and `setAside`, are new record fields. An older binary reads
such a record as malformed; rolling back across this change is not supported
while such records are pending.

**Records that are set aside.** No record is discarded before Neo has its turn. A record says so itself
(`neoJournaled`, written with the next save after the journal step). Where a record is closed for good and
that is missing, or its attempts are used up, it moves to `<scope>/set-aside/<hash>.json` with the reason
(`setAside`: `recovery-exhausted`, `config-changed`, `workspace-identity-changed`, `caller-changed` or the
fixed reason of the step that refused). It keeps its format, its permissions and its place in a backup.
Nothing goes on with it by itself, and a turn reads nothing there, so later turns of the owner cost no more
and are not held up. Its rows are treated as at any close. It ends in one of these ways:

- The same turn is delivered again. As long as its cards are not stored it is captured anew. Once they are,
  the delivery hears `duplicate-turn`, and before that the record goes back among those that wait, under the
  settings of today and without the attempts it has had, so that Neo gets what it lacks.
- Its messages are forgotten (`memory forget`, a start, or the hourly look). If only some of them are, their
  text goes at once and the others stay (`shortened`).
- The storing in its workspace is switched off: with the switch itself, and when another program has set it,
  at the next start or within the hour.
- It is seven days old. That needs no turn: a start composes capture also when nothing but such records is
  left.
- A scope holds more than 512 records or 64 MiB of them; then the oldest goes and the log says so
  (`set-aside-full`).

What an interrupted write left beside it goes after an hour, as beside a record that waits. A list of deletions
or a settings file that cannot be read concerns only the records that go by it: they stay up to their age, the log
says `set-aside-not-swept`, and all others are looked at. `1staid check` (`memory.neo`) names the agent, the number
and the reason. A revocation discards a record that waits at once, whatever else has changed since and however many
attempts it has had. So does the age bound. A version from before does not know this directory: after a way back it
stays as it is, also after `memory forget`, until a version that knows it runs again.
Prepared Neo plans that are given up are removed as before: the record of their turn is still there, an
episode is told again from the journal, and a queue entry stays pending.

A turn that makes no card and one whose caller gives up after the last row have the same claim: while Neo
does not have them, their record stays for recovery.

### Engine status in the process (RE-D157)

With a configured store base, `engine.status` is the library `StatusReporter`
over the process's own sources, as the pin's `createStatusReporter`:

- `journal`: the host's `journalBacklog` (reverse `host.journalBacklog`), waited
  for at most 50 ms with one callback in flight; a slow, failing or invalid
  answer is `null`, as at the pin.
- `jobs`: the registry's ledger-derived health (RE-D158).
- `storeSchema.current`: `<base>/_schema.json` (`schemaVersion`); a missing
  marker is `"0"`, an untrusted or malformed one `null`. `expected` stays `"1"`.
- `models`, `agents`: the RE-03 readiness snapshot and the opened namespaces.
  `sharedMemory` keeps `{supported:false, mode:"unavailable"}`: sharing is not
  served in RX.

Status reads only; it creates no directory or file, takes no lease, binds or
closes no registry and does not wait for a job session or a capture
composition. After `close()` it asks no source: no host callback, no ledger read
(RE-D160).

`ready` is true, and model warming or failure degrades as at the pin
(`models-warming`/`model-failed`), except in these process states, which report
`ready: false`: closed (`closed/engine`); capture not served
(`startup-recovery-incomplete` or `composition-invalid` with `capture`, RE-D154
and RE-D156); the jobs root cannot be bound (`composition-invalid/jobs`); a base
schema marker every store open refuses (`schema-unsupported/store`, RE-D160).
One agent's failed job session start is not a status state (RE-D160). Which
degradation is reported follows the RE-D159 priority. A ledger
that only cannot be read reports `jobs.ledger: "unavailable"` and keeps `ready`,
as at the pin. A host without a backlog (`journal: null`) keeps `ready`, as at
the pin. Without a store base the frozen `{composition-pending, recall}` status
is unchanged.

### Job registry in the process (RE-D158)

`engine.jobs.*` is served by the native `jobs::registry::Registry` over
`<base>/_jobs` (the pin's `jobsRoot`). `list` is the frozen catalog of all 20
jobs. `history` reads an agent's ledger and returns nothing for an absent root;
it creates nothing. Runs emit the host event `job.run`, as at the pin.

F13 binds protected jobs to an explicit, non-delegable standing D109 grant for
one person, agent and job. The Core resolves the person from its verified grant
store and checks the current agent and private-memory rights and a live identity
link. Two eligible people for the same job and agent cause refusal. The engine
accepts the result only over its authenticated Core connection and checks the
workspace binding. Job ledgers contain run metadata only.

For `embedding-drain`, the grant has capability `memory.jobs.run`, scope
`always` and job ID `engine:embedding-drain`. With Neo enabled, the job
embeds only that principal's agent-private queued sources. Each run uses the
native writer's 1,000-attempt and five-minute bounds. With Neo disabled, the
job records the pin's `skipped/neo_disabled` outcome before any data access.
Dry runs perform no job writes and record no use of a grant. The native job
inventory below gives the current scope of each registered body.

The first run of an agent starts its registry session: the kernel lease, orphan
marker recovery and the configured legacy migration (`Registry::prepare`). The
start has a fixed budget and ends on shutdown or when its caller is cancelled
(RE-D160), so `close()` never waits for it and stays within its budget; nothing
is held across it but the agent's own slot. A failed start concerns only that
agent's runs and is retried by its next run (RE-D160). The process configures no legacy REM
state roots. The pin migrates them in `rem-dream`. The native REM body reads
its owner-bound current Neo records. Legacy partition state migration remains
open.

Health follows the pin's `health()`: every safe agent directory under the root
plus every agent with a run in flight, the latest finished run per job (by
`finishedAt`), the in-flight jobs (from the durable marker until the run is
finished), the rem/deep breaker for the current UTC sweep (limit 3, in-flight
sessions included) and the unreadable line count. A ledger is re-read only when
its length, modification time, inode or change time changed (RE-D160). A latest row that does not fit the
frozen `JobLastRun` is left out (the pin would project it as is).

### Owner-isolated capture recovery, bounded retained state and status priority (RE-D159)

Principle: an open admission or an open Neo plan of one owner never affects
another owner's capture, and nothing stays open or grows without bound.

Admissions (`_capture-admissions`):

- A file is named by `scope`, a 16-hex digest of agent and owner, and `hash`, the
  digest of agent and turn key (`<scope>-<hash>.json` here; `<scope>/<hash>.json`
  since RE-D162). Leases are per scope (`.leases/<scope>.lock`), so lease files
  are bounded by the number of owners.
- Completed and abandoned records are removed (unlink, directory sync) instead of
  being rewritten as `{"record":null}`. Idempotency of a run does not rest on that
  file: a closed envelope read as "fresh" already; the replay WAL
  (`_capture-turns`) keeps a delivered turn from being captured twice.
- `begin` and `save` never open another file. Only the caller's own scope
  counts: at most 512 open records and 64 MiB per scope, so a full scope refuses
  only its own owner. What they list, and when another owner's record with the
  same agent and turn key refuses an admission, is described in RE-D162.
- The startup inventory classifies the directory by scope from names alone. A
  file that no scope can be attributed to is kept, reported and never read; it
  counts against nobody's capacity. An operator removes or moves such a file out
  of `_capture-admissions`; the status clears at the next open, when the
  inventory is computed again. The old 50 000-entry ceiling is gone. Files of
  earlier formats: RE-D162.

Recovery per owner:

- Each scope, and each Neo plan binding, gets its own budget
  (`runtime.captureTimeoutMs` for admissions; for Neo plans see RE-D162). A scope
  that runs out of it is deferred; only shutdown ends the recovery as a whole.
- Before a turn, only that caller's own deferred scope is retried, under its own
  budget and the engine's shutdown signal. A retry failure or abort never refuses
  or aborts the turn; the scope stays deferred until a retry ends without
  failure. Where the retry runs and what it holds: RE-D162.
- Every attempt is counted durably before anything else runs, including the
  host, policy and workspace checks; maintenance gives the counted attempt back,
  also when it starts between the check and the attempt. So does whatever held the
  attempt up from outside (RE-D156), and a transient failure
  of an attempt that another person's delivery started. After five attempts the
  record is set aside and the plan is closed (`recovery-exhausted`). A crash between counting and
  giving back costs one attempt.
- Failure classes are refined: an embedding provider's client error (4xx other
  than 408 and 429) is terminal; a workspace policy that needs a workspace
  identity the caller lacks, or an invalid request, is terminal (`invalid-input`);
  an unreadable policy state stays transient and is counted. A host that answers
  with an unclassified error (`HostError::Failed`, for example an internal error
  of the reverse call) stays transient: it says nothing about the turn's content,
  and the attempt bound limits it.
- Neo plans (`native-{capture,episode,embedding}-pending-*.json`) follow the same
  rules per owner binding: revoked policy, a changed workspace, directory or
  binding, five attempts or a terminal failure remove the binding's plan files
  (journals written before stay); maintenance and transient failures keep them.
  A plan file that cannot be read is kept and reported. Attempt counts live in
  `<neoRoot>/.native-recovery-attempts/`.

Revocation discards retained plaintext: the admission file is removed by the
recovery after the next open, at a retry of that owner, or mid-turn; the
binding's Neo plans by the recovery after the next open or at that owner's next
turn (RE-D162).
For an unfinished primary turn the replay WAL entry is released as at the pin's
`onRowsKept` (no row is deleted), only when every pending row ID belongs to that
record. The process serves no native workspace-policy path in RX
(`workspace_policy` answers `not-available`), so there is no immediate discard
on a policy change. Pending WAL entries now expire after the same seven days as
settled ones (`REPLAY_GUARD_TTL_MS`, pin `turn-replay-guard.js` `fresh`; vector
`wal-failures.json` `expired-pending`), which ends the former Rust retention
exception. The WAL holds content hashes, never plaintext.

Status priority (first match wins): `closed/engine` > `composition-invalid`
(capture or jobs) > `schema-unsupported/store` (RE-D160) >
`model-failed/embedding` > capture not served
(`startup-recovery-incomplete`) > `models-warming/embedding` >
`model-failed/reranker` > `models-warming/reranker` >
`capture-recovery-deferred/capture` > the frozen `composition-pending/recall`.
The pin's model order (`types/engine.d.ts`, `status-reporter.js`
`degradedFromModels`) stays a subsequence. `degraded.reason` is a free string in
the frozen schema (`engine-contract.schema.json`, `Degraded.reason`), so
`capture-recovery-deferred` is a new value. It means: capture is served, some
owner's retained work waits (maintenance, a transient failure, its budget) or a
file cannot be attributed; it does not change `ready` and clears once the work
is done. `startup-recovery-deadline` is no longer reported.

### Truthful readiness, bounded job sessions and per-agent isolation (RE-D160)

Principle: `ready: true` only when recall and capture do not fail for a normal
caller on a state that is already known and lasting, and one agent's jobs never
affect another agent or the engine as a whole.

- Store schema: status reads `<base>/_schema.json` through the same reader every
  store open uses (`store::schema_version::read_base`). An unsupported version
  (for example `"2"`), a malformed, untrusted or unreadable marker makes every
  store open fail with `Corrupt`; status then reports `ready: false` with the
  fixed `schema-unsupported/store`, ranked directly after `composition-invalid`.
  A missing marker on a store not created yet is legacy `"0"`, as at the pin, and
  keeps `ready`. `storeSchema.current` keeps the lenient pin projection.
- Job session start: lease wait, orphan recovery and legacy migration get
  `SESSION_START_BUDGET` = 5 s, the library's comparable bounded waits
  (`store/tombstone.rs` `LOCK_TIMEOUT`, `store/sqlite.rs` `BUSY_TIMEOUT`, the
  registry's 5 s settle budget). An earlier request deadline narrows it. RPC
  requests carry no deadline: the server cancels a request's token only when its
  connection closes, so for an RPC caller the bound is the budget, or the
  closed connection, or engine shutdown, whichever comes first. Expiry answers
  `E_NOT_AVAILABLE` with the fixed reason `job-session-busy`; nothing is recorded
  and the agent's slot stays unstarted, so the next call simply tries again.
  `engine.jobs.history` never waits for the agent's slot: while a start or run
  holds it, the ledger file is read directly (no lock).
- Isolation: a failed session start (for example an unreadable ledger) answers
  `startup-recovery-incomplete` for that agent's runs only and is retried on its
  next call; it is not a status state. The pin keeps `ready` too and reports the
  unreadable ledger only as `jobs.ledger: "unavailable"`.
- Status has no side effects: a replaced jobs root is reported
  (`composition-invalid/jobs`), not closed or rebound; the next run rebinds it.
  A root no run has bound yet is read through a temporary directory handle.
  After close, status asks no source (no `host.journalBacklog`, no ledger read).
- A dry run creates nothing, also no `_jobs`; without a bound registry its
  `skipped/dry_run_unsupported` run is built by `jobs::registry::dry_run_report`.
- The health cache key adds inode and change time (Unix) to length and
  modification time, so a same-length rewrite is re-read.

### Capture recovery outside the composition (RE-D162)

Principle: no owner and no agent can delay or fail another owner's capture, except
through the normal order of single write steps on the same agent table. Nothing
stays open or grows without bound, and no plaintext stays in an unfinished
admission record for more than seven days. RE-D163 extends the last part to
prepared Neo plans and to temporary files and names the conditions under which
the bounds hold.

Configuration digest. A retained record is closed as `config-changed` only when a
key differs that changes what a resumed turn stores or which of its steps run. The
record's `config` field is the digest of this projection of the effective
configuration (`capture::admission::CAPTURE_SEMANTICS`); a missing key counts as
its own value:

| Key | Why it is part of the digest |
|---|---|
| `duplicateThreshold` | decides which prepared items are stored at all |
| `captureChunking`, `captureChunkingMode` | decide into which rows a message is split |
| `captureMaxChars` | the length from which a message is summarized or truncated |
| `summaryMaxWords` | the stored row summary |
| `merging.enabled` | whether an over-long message is summarized or truncated |
| `emotion.tier`, `emotion.t2.enabled`, `emotion.t3.enabled`, `emotion.t3.onlyWhenProviderAvailable`, `emotion.t3.escalationConfidence`, `emotion.t3.captureMode`, `emotion.t3.refineImportanceMin` | the classifier tier and the emotion status written into each row |
| `emotion.moodInfluence`, `emotion.intensityHalfLifeFactor`, `emotion.temperaments` | the mood and dynamics values written into each row |
| `memoryDynamics.flashbulbEncoding`, `recall.halfLifeDaysMap` | the memory class, strength and half-life encoded at capture |
| `reminders.autoExtract` | whether the post-store step extracts reminders |
| `namespaces.activeWriteNamespace` | the store the rows are written to: the capture pipeline writes through the pool of the writer route (`NamespaceStores::writer_pool`), and that route is this key; rows written before are not visible in another one |

`neo.enabled` left the digest with RE-D163: a resumed record applies the switch as
it is now (`capture_inner` and the Neo hook read the current configuration), so
the entry only discarded rows that were still to be written in order to protect
a Neo step that is skipped anyway. A record written under the RE-D162 projection
is closed once (`config-changed`); like the earlier formats it only existed on
this unpublished branch.

Everything else is operational and never closes a record: all of `runtime`
(time budgets, queue sizes, caches, `deferPostTurnLlm`, which has no scheduled
path in RX), `embeddingBatchSize`, every `timeoutMs`, credentials, endpoints and
model names (`llmRouter`, `merging.model`, `emotion.t3.model`; a language model's
answer is not reproducible, so no step's idempotency rests on its name),
`neo.agentEndBudgetMs`, `neo.embeddingDrain` and the settings of recall,
reranking and jobs. The vector space stays the record's own `space` field. A
record written under the earlier whole-configuration digest is closed once
(`config-changed`); that format only existed on this unpublished branch.

Admission layout. A record is `_capture-admissions/<scope>/<hash>.json`: `scope`
is the 16-hex digest of agent and owner, `hash` the digest of agent and turn key.
This replaces the RE-D159 file name. Leases stay `.leases/<scope>.lock`. `begin`
and `save` list the caller's own scope directory only (names and sizes, no file
is opened; the cost test counts opened files and listed entries), so a turn's
cost depends on no other owner's records and on no top-level file. An empty
scope directory is kept; like the lease files, the directories are bounded by
the number of owners. Only a fresh admission that inherits rollback IDs from the
replay WAL (after a kill or an abort) looks into the other scope directories for
a record of the same agent and turn key and is refused if one exists (the Node
key excludes the owner). The scope is a 64-bit digest prefix: two owners with the
same prefix would share lease, capacity and budget, never content, because a
record is only accepted under the scope its full digests name. This is left as it
is; a chance collision is negligible and a targeted one needs about 2^64 tries.

Earlier formats. Top-level files named `<hash>.json` (RE-D156) or
`<scope>-<hash>.json` (RE-D159) are removed when the root is inventoried,
without migration and whatever they hold, with one directory sync at the end
instead of one per file. Both formats only ever existed on this unpublished
branch, so no installation holds a record worth migrating. Every other top-level
entry is left alone, counted and reported as `capture-recovery-deferred` until an
operator removes it; the count is taken again at the next open.

Age bound. A retained record whose admission time (`atMs`, host clock) is more
than seven days old is closed terminally (`recovery-expired`) and its plaintext
discarded; rows already written stay. A file with a record name in a scope
directory that is not a well-formed record of that scope defers and reports that
scope only, and is removed once its modification time is more than seven days
old. Seven days is the pin's pending TTL (`REPLAY_GUARD_TTL_MS`, inclusive like
the pin's `fresh`), so the replay entry of such a turn has expired as well.

Composition takes an inventory only. `Engine.open` and the first capture compose
the runtime. Until it is ready the composition lists `_capture-admissions` (owner
scope directories that hold a record file; earlier formats removed; everything
else counted) and the Neo workspace directories (prepared plan files per owner
binding; each plan file is read for its stored caller), and removes temporary
files that are more than an hour old (RE-D163). It asks the host for nothing
that concerns an owner (no `host.workspaceDir`; the configuration and the clock
are read, both local in the process host), calls no provider and waits for no
lease, so its duration depends on the number of directory entries and on the
number and size of the plan files, never on what any owner's work would do. The S5 tombstone gate before it is the one recall has. The result is the
pending set: owner scopes (admissions) and owner bindings (Neo plans,
`<workspace directory>/<binding digest>`). The library's
`CaptureRuntime::new` and `NativeNeoCaptureHook::open` still return after one
recovery pass; the process uses `CaptureRuntime::compose` and
`NativeNeoCaptureHook::open_deferred`.

Recovery runs behind the composition. The engine process composes capture by
itself when it starts and an earlier process left a record, a plan or queue entries behind.
A background pass
(`capture-recovery-pass`) goes through the pending set once, Neo bindings first,
then owner scopes, one after the other. Work that is held up from outside, then or
later while the engine runs (a plan or a record whose host went away, a drain that
lost it), brings the pass back after one second, and after twice as long each
time it does not help, up to an hour. Every scope, plan and drain has a wait of its own, so what stays
held up for good keeps nothing else waiting; a round starts up to eight attempts side by side and goes on
after five seconds beside one that hangs. The log hears of a state like that when it
begins and then once an hour, not with every round. These further rounds touch only plans, such
drains and records that have had no attempt of their own or whose last one was held up like that.
A process that ends between an answer and its drain leaves only entries in the queue. The pass
finds them with the caller that the last capture plan of the binding keeps, and runs that
person's drain as after a capture: the host has to prove the caller, and the policy, the deletions
and the settings hold as ever. The same goes for entries that were left `deferred`. The settled plan of an earlier version names no caller. Its entries
wait for the person's next turn or for the `embedding-drain` job, as before.

The Core registers its channels (`engine.channels.register`) after it has connected, and an engine that
starts anew beside a running Core is at work before that. A claim over a channel that is not registered
counts as not proved. For a new turn that is all. A record, a plan or an entry that was accepted while the
channel was registered waits for it: that is neither a changed caller nor an attempt.

Each attempt runs on its own thread
(`capture-recovery`, `neo-recovery`) under its own budget. The pass only waits for
it, at most the budget plus one second, and then goes on. An attempt's own host
calls run on a helper thread with the attempt's budget (RE-D163), so a host that
does not return ends the attempt with its budget and keeps no key busy. While an attempt
counts itself (`recoveryAttempts`; with `ownAttempts`, because earlier versions counted waiting
too, and without that mark the number is read as zero), assesses the record (host, policy) or waits
for its own scope lease, it holds neither an admission ticket nor a queue slot.
A budget that runs out defers the key; the attempt was counted and the bound of
five stays. Budgets:

- An owner scope gets `runtime.captureTimeoutMs`, the budget of a turn's capture.
- A Neo binding gets `min(runtime.captureTimeoutMs, max(1000,
  neo.agentEndBudgetMs || 20000))`. This is the budget of a turn's own Neo step
  at the pin (`engine/create-engine.js` `neoAgentEndBudgetMs`, applied in
  `engine/capture/capture-turn.js` with `deriveBudgetedSignal`); a resumed binding
  is that same step and gets no more. The former fixed 300 seconds are gone.
  Closing a binding's plans (`discard_plans`) waits for the workspace lease and
  the Neo write lock under the same budget; a lock held elsewhere defers the
  binding.

One write step per record. The row work of a retained record is one job in its
agent's capture queue, as a turn's is. In that job the scope lease and the turn
lease are only tried; a busy lease defers the record (not counted). The pin serializes
captures per agent, not per owner: `lib/runtime-scheduler.js` keys the capture
queue by agent (`enqueueCapture`, `agentId || "default"`) and runs
`maxConcurrentCapturePerAgent: 1` job at a time (`drainCapture`); a queued turn
whose caller gives up meanwhile is not captured. So a turn of another owner of
the same agent waits for one retained record exactly as it would wait for one
running turn of that owner, and for nothing else.

Before a turn. Only while something is pending or in flight does a turn resolve
its owner before admission. It parks its admission ticket (it keeps its place,
nobody waits behind it), resolves its identity with a deadline, and joins the
attempt of its own scope and its own binding, or starts it; a second attempt is
never started. It waits at most that key's budget and its own cancellation, and
never for another owner, except when another owner scope retains this very turn
(see "A turn cut off after its rows"). Turns of one owner that waited for the same recovery go
on in their order. A lookup that gets no answer in time ends only that turn:
`aborted` when its caller cancelled, otherwise the result of a failed lookup (the
pin's `detailOf(error)`). The identity lookup of the admission itself has the
same deadline (the caller's, at most `runtime.captureTimeoutMs`). The turn asks
for it before it waits for its place in the agent's order (RE-D163). A turn that
has no identity one second after it began to ask, because it still waits for a
place for its lookup or because the host has not answered, no longer holds the
agent's order: its ticket is parked until the answer arrives. The second is
counted per turn from the moment it began to ask, so it does not add up over
turns in a row. At the pin that
lookup holds no agent-wide order at all (`engine/create-engine.js`,
`host.workspaceDir` inside `replayGuard.run`). The additional lookup before a
turn, made by every turn while any owner retains something, stays; it is bounded
by that second and by the places for outstanding lookups (RE-D163).

Mid-turn cleanup. When a turn is refused or revoked mid-turn, a failed discard of
its admission or a failed release of its replay entry is logged and the caller
still hears `not_captured`; the record then stays for its owner's next recovery.
The durable acknowledgements after committed rows (`settle`, `keep_partial`) wait
at most five seconds for the agent's WAL lease instead of without bound; past
that the turn stays replayable.

Age sweep. Once an hour of the host's clock the pass checks the pending scopes
against the age bound and discards what is older than seven days; it makes no
recovery attempt and counts none. Retained plaintext of an admission record is
therefore gone at most seven days and one hour after its admission while the
engine runs, and at the next open otherwise. This holds unless one of the
conditions listed in RE-D163 ("RX known gaps → RY") applies. Neo plans and temporary
files are swept too (RE-D163).

Close. `close()` raises the shutdown signal, which ends every attempt at its next
check and the pass at once; no attempt starts afterwards. Close waits for the
queue, the admitted turns, the attempts in flight and the pass within its one
budget and reports `capture-drain-incomplete` when something is still settling
(for example a host lookup that is still out; its thread is left to finish).

Status. While a scope or binding waits or is being recovered, or a top-level file
is owned by nobody, the status is `capture-recovery-deferred` and `ready` stays
true; the priority of RE-D159 is unchanged.

Wait graph after RE-D162 and RE-D163. "Blocks another owner" means: can a turn of
another owner wait here because of this owner's retained work.

| Path | Waits for | Bound | Blocks another owner |
|---|---|---|---|
| Composition (`ProcessCapture::runtime`, `Slot::Composing`) | directory listings, plan files read for their caller, file times, one directory sync per directory with removals | number of entries, number and size of plan files | no |
| Composition, S5 tombstone gate (`recall_pools`) | store open | shutdown | no; not owner-related, same gate as recall |
| Pass, scope attempt (`CapturePipeline::recover_scope`): count, scope lease | `.leases/<scope>.lock` | `captureTimeoutMs` per scope | no; holds no ticket and no slot |
| Scope attempt, host callbacks (`asked`: assessment, identity before the job; helper thread `capture-recovery`) | host, policy | scope budget; one of the agent's two places | no; holds nothing. A host that never answers keeps the helper thread and its place, never the key |
| Scope attempt, record job (`recover_record`) | the agent's queue slot; leases tried only | `captureTimeoutMs` from the slot, cut by the scope budget | same agent, one record: as at the pin |
| Pass, binding attempt, workspace lookup (`EpisodeStore::resolved`; helper thread `neo-recovery`) | host | Neo budget; one of the agent's two places | no; asked before any lease |
| Binding attempt under workspace lease and `.neo-write.lock` (assessment, replay), also `discard_plans` | policy file, file system; no host callback | Neo budget | same workspace, one Neo write step: as at the pin, which has the same write lock |
| Sweep (`expire_retained`, hourly by the host's clock) | per pending scope its expire-only attempt, per expired binding its discard; directory listings for temporary files | per key its budget plus one second | no; holds nothing between keys |
| Pass and sweep, messages of earlier deletions (`ops::tombstone_refs`), after the bindings | journal reads; the registry's lock for one append per part | shutdown | no; no lease and no gate while it searches |
| Turn, place for an identity lookup (`HostCalls::begin`, on the turn's own thread) | one of the agent's two places, one of the runtime's 32 | caller, at most min(`captureTimeoutMs`, ten seconds) since the turn began to ask; the ticket is parked after one second at the latest | same agent: at most two lookups of an agent are out at a time, whoever its owners are; the agent's order is held for one second at most |
| Turn before admission (`accept::execute`, ticket parked): identity lookup | host | caller, at most `captureTimeoutMs`; one of the agent's two places | no |
| Turn before admission: its own scope's and binding's attempt (`recover_owner`), Neo binding lookup (`neo-identity`) | the attempt in flight; host | the key's budget; Neo budget; caller; shutdown | no |
| Turn before admission: `OwnerGate::wait_front` | earlier turns of the same owner that waited for the same recovery | caller | no; own owner only |
| Turn admission, WAL leases (`CaptureWal::begin_mode`) | an identical turn (ticket released), the agent's WAL write | caller | no; a write step on the agent's WAL file |
| Turn admission, identity lookup (asked for before the wait for the agent's order) | host | caller, at most `captureTimeoutMs`; the agent's order for at most one second since the turn began to ask, the wait for a place included | no beyond that second, which does not add up over turns in a row |
| Turn job (queue slot, scope lease) | the running job of the same agent | `captureTimeoutMs` from the slot | same agent, one turn: the pin's order |
| Turn job, Neo steps (pre-store journal, post-store episodes): workspace lease, `.neo-write.lock` | a Neo write step of the same workspace | Neo budget per step | same workspace: at most the Neo budget per step, then the turn is stored and its Neo step deferred (`engine/capture/capture-turn.js:399`) |
| WAL acknowledgements (`settle`, `keep_partial`) | the agent's WAL lease | five seconds | no; a write step on the agent's WAL file |
| Turn, fragment compactor note (RE-D161) | the compactor's counters and queue (two short in-memory locks) | none needed: no I/O under them | no |
| Compactor worker, fragment count (RE-D161) | opening its own store handle and the stats read | five seconds for both, shutdown | no; never the pool handle of capture or recall |
| Compactor worker, optimize (RE-D161) | opening its own store handle (on a bounded thread, as the count), then compact, prune, index; retry pauses | `runtime.lancedbCompaction.timeoutMs` for the open and the steps together (at least ten seconds per attempt), shutdown | no; other agents' checks wait behind it, as in the pin's one chain; turns and recall never |
| Close | queue, turns, attempts, pass, outstanding host lookups, compactor worker | close budget | - |

Neo attempt counts. A binding's attempt count
(`<neoRoot>/.native-recovery-attempts/`) is cleared when its plans are recovered
or closed, and also when its owner's own journal write replays a prepared plan
live and when a new plan is written for the binding. The file also names the
content of the plan it was counted for: if it could not be removed, the next plan
does not inherit it. A count never outlives the plan it was counted for, so a
later kill of the same binding starts at zero. A
count that cannot be read allows exactly one more attempt (it stands for the
bound minus one): the plans are neither closed without an attempt nor retried
without bound. The inventory's bound of 50 000 scanned entries holds per
workspace directory, not for all directories together, so one owner's large
workspace never cuts short the scan of another owner's directory.

#### A turn cut off after its rows

One turn can reach the engine under two person keys. `memory add` gives the live
capture and its journal line the same run ID; the live capture acts as the local
owner (`user:v2:`), the Core's journal replay as the CLI caller (`user:v1:`). The
turn key contains no person, so both are the same turn to the replay WAL. When the
Core stops during the live capture, the engine sees an abort, the CLI journals
the turn, and the next Core replays it. The abort used to remove the admission
record while the WAL still planned rows that name the local owner. The replay was
then refused as another owner's (`not_captured`), at every Core start until the
planned entry expired after seven days (`REPLAY_GUARD_TTL_MS`).

Principle: a record never goes while rows that only it can account for are still
planned. Whenever an unfinished turn's record is closed (an abort, a terminal
failure, or recovery closing it for good: `config-changed`,
`workspace-identity-changed`, `caller-changed`, `recovery-exhausted`), the engine
first compares the turn's rows with the digests in the record:

- The turn is stored whole: the replay entry is settled, bounded like every
  acknowledgement and without a host call. Every redelivery hears
  `duplicate-turn`. The post-store steps (reminders, Neo episode) are dropped, as
  for any abort after the settlement, unless Neo does not have the turn yet: then the
  record stays and recovery finishes them.
- Otherwise the turn is incomplete: the engine takes back the rows that are still
  exactly as it wrote them. The delete compares every column again at its commit.
  A row that differs in any column was forgotten, archived, superseded, edited or
  read since, and stays with the other rows of its message. The entry stays
  planned, so any redelivery captures the turn. The aborted capture reports
  `stored: 0`, so its caller does not take a part for the whole.

Neo gets a turn before its cards are stored, and what it has is not taken back. An
incomplete turn that Neo has, or has an open plan for, therefore keeps its record after an
abort, and recovery finishes it for its owner. A redelivery under the other person key first has
that record recovered and then hears `duplicate-turn`. As long as that record is not finished the
redelivery is refused as busy, also when the first delivery is only just ending; its caller keeps the
turn and delivers it again. Without the record it would get a
second row in Neo under an ID of its own, and the queue entries of the first one would wait
until that person says something again.

If any of this fails, the record stays and its scope is marked, but never past the
seven days: an expired record is discarded even if its rows could not be released.
Killed half way, the next start resumes the record. Ownerless rows are left as they are: until
the turn is acknowledged, any redelivery takes those back itself, and after that it is a duplicate. A policy revocation keeps its own rule
(rows stay, the entry is released).

What a repetition does with planned rows it finds (`capture::replayed`), be it a
recovery or a redelivery:

- Exactly as captured: replaced, as at the pin. With a record, the digest decides.
  Without one, only an ownerless row of this agent and run qualifies, and only if
  its status, scope, importance, timestamps and text are still those of the
  capture and no deletion record names it. A turn without a run ID has no such
  row, because nothing in the row says which turn wrote it.
- Anything else stays as it is, in every column, and its text is not written
  again. The other texts of the turn are captured and the turn is finished.
- A long message is stored in several rows. If one of them stays, all of them stay,
  and only parts that were never written are captured. If the row that stays
  matches no part any more, because its text was rewritten, nothing tells which part
  it was; missing parts of that message are then left out.

A turn can therefore consist of rows of different ages, and of rows of two person
keys. It is never refused because of a changed row, and as long as the replay entry
lives (seven days) a repetition does not bring back what somebody forgot, archived
or replaced. After that only the deletion registry still keeps a forgotten text
out, as at the pin. This supersedes RE-D156 where it
dropped the rest of such a turn. An unreadable deletion registry refuses the
repetition; the entry stays planned.

Whether a turn without a result is whole is told by its record, not by the replay
entry: that one plans the rows of every attempt, also replaced ones, and knows nothing
of a message whose embedding failed. The optional field `whole` is set with the digest
of the last row, before that row is written, if no text of the turn failed in this
attempt. That save happens anyway, so a capture writes and syncs no more often than
before. A turn cut off before its result is whole when its record says so and every
recorded row is there. Without the field, as in a record of an earlier version, it is
taken back. The field goes when an attempt replaces rows and once the result is
recorded. A binary that does not know it reads a record that has it as malformed, as
with the fields of RE-D156.

On a table with plugin columns the record also holds what was written into them for
each row (`stamps`, and `stamp` in a prepared reminder; see "Where a new card comes
from"). The digest covers the columns of the row contract only, so the delete compares
the plugin columns against this stamp and, for a column it does not name, against the
default. A row whose chat or level somebody changed since stays. Without a record the
row has to hold the chat of the request that repeats the turn; a row from another chat
stays, and its text is left out. Records of rows without a stamp do not have the field.

The take-back relies on a redelivery, and only the journal of `memory add` makes
one. A Core session keeps no journal: if the Core stops between two rows of its
capture, nothing of that turn is stored, where before one part of it stayed. The
same holds for a `memory add` that runs into the engine's own deadline.

A retained record can also be met by a redelivery under another person key, for
example when the Core went away without an abort. That redelivery then has this
one record recovered for its owner before it goes on, and no other record of that
scope. A transient failure it runs into gives the counted attempt back, so it
never spends the owner's attempts. An owner's turn that joins such an attempt
starts its own afterwards, as after a sweep.

All of this rests on a unique run ID, which Core sessions and `memory add` set.
Without a run ID and a session key, two people who send the same text to the same
agent share a turn key, and the second one hears `duplicate-turn`.

Lines that hung before this change drain at the next Core start: the stored rows
stay their owner's, and only what is missing is captured.

### Bounds that close the capture recovery (RE-D163)

Principle, extending RE-D162: nothing stays open or grows without bound, and no
plaintext stays for more than seven days in an unfinished record or plan that
Rust wrote.

Outstanding host lookups. A host lookup that runs on a thread of its own, because
the host may never answer, takes a place first (`capture::retained::HostCalls`):
two per agent and 32 per runtime, the numbers of the ruling. The thread holds
its place until the host call returns, not until its waiter gives up. A host that
hangs for one agent therefore leaves at most two threads behind for it, whatever
the number of turns, and takes at most two of the 32 places from everybody else.

Waiting for a place. A lookup that finds no place free waits for one on the
thread its caller already has; waiting starts no thread, so the two bounds hold
exactly however long the wait is. A turn waits until it has asked for
min(`runtime.captureTimeoutMs`, ten seconds), and always within its caller's own
cancellation; the helper lookups of recovery attempts and the Neo binding lookup
wait within their budget, at most ten seconds. Only a lookup without a place
after that is given up: a turn then ends as one whose lookup was not answered
(`Error textLen=...`, the pin's `detailOf(error)`), a recovery attempt as a
transient host failure. Such a turn was never admitted. It has no replay entry
and no admission record, so nothing makes up for it later; only a new call of
its caller captures it. The consequences:

- A host that answers, but slowly, loses no turn as long as a place frees within
  those ten seconds. Before this change the third turn of an agent was given up
  as soon as the two lookups in the way were older than one second.
- The two places belong to the agent, not to an owner: the turns of all owners
  of an agent and the helper lookups of that agent's recovery attempts share
  them. With a slow host at most two lookups of an agent run side by side, and
  the others wait.
- Places are not handed out in order. Under a host that stays saturated a turn
  can be passed by later ones and end unanswered after its ten seconds.
- On the admission path the ticket is parked after one second also while the
  turn still waits for a place, so a turn without a place holds its agent's
  order no longer than a turn whose host has not answered.

After close no lookup starts; a turn still waiting for a place or an answer then
ends `engine-closed`, as the closed queue would answer it. A turn whose admission
thread cannot be started ends alone, as an unanswered one; `accept` does not
fail for it.

Budget per host callback on a capture or recovery path:

| Host callback | Thread | Budget | When it runs out |
|---|---|---|---|
| Turn, identity before its owner's recovery (`accept::lookup`) | `capture-identity` | for a place min(`captureTimeoutMs`, ten seconds), then for the answer `captureTimeoutMs`; the caller's cancellation; shutdown | the turn ends as unanswered |
| Turn, identity for the admission (`accept::lookup`) | `capture-identity` | the same; the agent's order is held for at most one second since the turn began to ask | the turn ends as unanswered |
| Turn, Neo binding of its caller (`recover_owner`) | `neo-identity` | Neo budget, the caller's cancellation, shutdown | the turn joins no attempt and goes on |
| Scope attempt, assessment and identity (`CapturePipeline::asked`) | `capture-recovery` (helper) | the scope's budget (`captureTimeoutMs`), shutdown | the attempt ends; it was counted and the scope waits again |
| Binding attempt, workspace (`EpisodeStore::resolved`) | `neo-recovery` (helper) | Neo budget, shutdown | the attempt ends; it was counted and the binding waits again |
| Inside a queue job, of a turn or of a recovered record (ownership proof, policy, the Neo binding checks of a live step) | the job | `captureTimeoutMs` from the slot for the receipt | the receipt reports a timeout; the agent's slot is released when the job settles, as at the pin (`lib/runtime-scheduler.js`, `drainCapture`) |

No host callback under the Neo leases of an attempt. A binding's recovery attempt
asks the host once, before any lease: the workspace directory of the plan's
agent. Assessment and replay then run on a view of the store over that answer
(`ResolvedHost`), so under the workspace lease and the Neo write lock only the
file system and the policy file are read. Within one attempt (at most the Neo
budget) a change of the host's workspace mapping is therefore not noticed; the
directory identities on disk are still checked at every step. A live turn's own
Neo step asks the host as before; a host that does not return there holds the
workspace lease as a hanging turn does at the pin.

The wait of a Neo step. Every Neo step waits for the workspace lease and the Neo
write lock at most the Neo budget, `min(runtime.captureTimeoutMs, max(1000,
neo.agentEndBudgetMs || 20000))`, whatever its caller's own budget is. At the
pin this is the budget of a turn's whole Neo step (`engine/create-engine.js:867`
`neoAgentEndBudgetMs`, applied in `engine/capture/capture-turn.js:359` with
`deriveBudgetedSignal`), and a step that runs out of it is logged while the
capture goes on (`capture-turn.js:399`). Here a turn has two Neo steps, the
journal before the rows and the episodes after them; each waits at most that
budget. When the wait runs out the turn's rows are stored, its result is not
`aborted`, the Neo step stays open in the turn's admission record and is made up
by its owner's next recovery. Only the wait is bounded this way, not the work of
a step that has its leases.

Age bound of Neo plans. A prepared plan file that holds content is discarded
(`recovery-expired`) once it is more than seven days old: its modification time
against the host's clock, inclusive like the admission bound. This happens
whatever the attempt count is and counts no attempt. A binding is looked at when
the oldest of its plan files with content is past the bound; under the workspace
lease and the Neo write lock each of its plan files is then judged by its own
age, read again there. So a plan that its owner's turn wrote after the
inventory, or a younger plan of the same binding, stays and waits for its own
recovery. A plan is written once with its content, so its modification time is
the time it was prepared. A restore that keeps file times discards a plan
prepared more than seven days ago at the next inventory, which is the intended
result; a copy that does not keep them restarts the age, so the text can stay up
to seven more days. A plan file whose modification time cannot be read is not
discarded by age. The first pass applies the bound to the bindings the inventory
found. The
hourly sweep reads the workspace directories again, so a plan that a failed turn
left behind while the engine ran is found too; only bindings past the bound get
an attempt then, and that attempt discards them. With Neo switched off nothing
of Neo is written or resumed, but an existing Neo root is still swept this way.
Journals already written stay. A plan file that cannot be read stays and is
reported, as before; it may be in the pin's format. A binding whose plan files
are all settled (a capture plan without rows, an episode or embedding file whose
plan is null) holds no turn content: it is counted and logged, not
listed, and nothing of a valid plan is lost by that. Discarded plans are logged
with the number of their files.

Temporary files. The atomic writer creates `.<name>.<process id>.<nonce>.tmp`
next to its target and renames it. A writer killed in between leaves the whole
record or plan under that name, which no inventory lists. Such files in the
owner scope directories and in the Neo workspace directories are removed once
their modification time is more than an hour before the host's clock: at the
inventory and by the hourly sweep, without a lease, because after an hour no
writer is between writing and renaming. Only regular files of exactly that name
pattern are removed; the number removed is logged.

Sweep and pass. The sweep is due when an hour of the host's clock has passed
since the last one (or the clock went back); the pass looks at the clock once a
minute. A panic in the first pass or in a sweep is caught and logged: the first
pass still counts as finished (so `CaptureRuntime::new` returns), the next sweep
still runs, and no key stays in flight, because an attempt's key returns when
its own thread ends. A turn that joined a sweep's attempt, which resumes
nothing, starts exactly one attempt of its own afterwards if its scope still
waits.

Time of a resumed turn. A record that is being recovered writes a new Neo
journal plan with the time of its admission (`atMs`), not with the time of the
recovery, so a later turn of the owner that was captured first stays the later
one in the journal. A plan that was already prepared keeps its own time. The
episodes of the post-store step still carry the time at which they are written.

RX known gaps → RY. These are known limits that RX leaves as they are:

- Two Neo waits per turn (m2). A turn has two Neo steps, and each waits for the
  workspace lease and the Neo write lock up to the Neo budget. Behind a holder
  that does not let go a turn therefore waits up to twice the Neo budget (the
  pin: once, 20 seconds) and keeps its agent's queue slot that long; with
  `runtime.captureTimeoutMs` below twice the Neo budget the job runs into its
  own deadline first.
- The bound on outstanding lookups holds per runtime (m3). Each
  `CaptureRuntime` has its own places, and so has the library's own recovery
  (`Bounds::new`). A runtime composed again after a close starts at zero while
  threads of the closed one may still be inside the host.
- The clock outside the panic guard (m4). The recovery pass reads
  `host.now_ms()` outside `guarded`; a panic in it ends the pass thread, after
  which the first pass counts as finished and no sweep runs any more.
- Host calls while spinning on the Neo write lock (m7, as before RX). A live Neo
  step that waits for `.neo-write.lock` checks its binding every five
  milliseconds, three `host.workspaceDir` calls each time, and holds the
  workspace's kernel lease meanwhile, up to the Neo budget.
- A live Neo step asks the host under the workspace lease, and the engine gives
  those calls no budget of its own. In the process each call is bounded by the
  host client (`RpcHost`, 30 seconds per call). A holder that never returns
  disables Neo for that workspace: every other Neo step there runs out of its
  wait, and every record waits until its age bound. The status shows this only indirectly
  (`capture-recovery-deferred` while records wait, the capture log); the holder
  itself is not reported.
- A scope lease that another process holds without end: that owner's own records
  cannot be counted, closed or expired until the holder ends; nobody else is
  affected.
- A malformed file with a record name whose modification time cannot be read is
  never removed; its scope stays deferred and reported. A scope directory that
  cannot be opened is counted as owned by nobody and reported.
- A Neo plan file that cannot be read is kept without a time limit and reported;
  it may be in the pin's format. A readable one whose modification time cannot
  be read is not discarded by age either.
- A host call that never returns keeps its helper thread and its place (at most
  two per agent, 32 per runtime); inside a live queue job it keeps the agent's
  slot until it returns, as at the pin.
- Plan and temporary file ages compare file times with the host's clock; a skew
  between the two shifts the bound by that skew.

### Fragment compaction after capture (RE-D161)

Every stored capture row is a new LanceDB fragment of the agent table. The pin
(`engine/store/fragment-compactor.js`, wired in `engine/create-engine.js:1574-1589`
and `engine/capture/capture-turn.js:768-772`) counts the stored rows per agent
and compacts the table once it has enough fragments; until RE-D161 the process
had an optimize entry but no caller, so fragments grew without bound and recall
slowed with every turn. `store::fragment_compactor` ports the compactor:

- Configuration as at the pin: `runtime.lancedbCompaction` (`enabled` true,
  `fragmentThreshold` 64, minimum 8; `checkEveryWrites` 16, minimum 1;
  `checkIntervalMs` 600 000, minimum 60 000; `timeoutMs` 60 000, minimum 10 000;
  a non-integer or out-of-range value takes the default). `enabled: false` is the
  only off switch. Versions older than
  `dailyConsolidation.lancedbOptimize.keepVersionsHours` (default 24, minimum 1)
  are pruned. Both keys are in the existing configuration schema; nothing in the
  schema changed.
- After the store loop of a turn with at least one stored row, the pipeline notes
  the rows for the turn's agent table (`CapturePipeline::capture_inner`, after
  the post-store admission is saved, before the post-store steps). A recovered
  turn notes its rows the same way. The note only counts; a due check is queued
  and the turn neither waits for it nor hears of its failure (the pin's
  `runInBackground`). A turn without a stored row notes nothing.
- A check is due when an agent's total writes cross a multiple of
  `checkEveryWrites` (several crossings in one turn: one check) and every
  `checkIntervalMs` for every agent with a write, in first-write order. It reads
  the fragment count (unknown: the writes since the last compaction stand in) and
  optimizes at `fragmentThreshold`: compact, prune, then optimize indices (the
  pin's `table.optimize`), up to three attempts against retryable commit
  conflicts with one and two seconds of pause, within `timeoutMs`. Success resets
  the writes since compaction and the conflict streak; busy, no table or shutdown
  skip; a conflict is logged at debug, from the fifth in a row at warn; any other
  failure is logged at warn and resets the streak. The next due point retries.
- One check per agent is queued or running at a time, and one worker thread runs
  all checks one after the other (the pin's FIFO chain). No status reason is
  added; log lines name the agent as the pin does (`fragment-compactor.js`
  FC:180,183,187) and carry fixed reason codes only (no path or backend text).
  After a compaction the worker does not count again: the pin reports that count
  only in the check's outcome, which the worker discards (fixtures keep it).
  The timer fires on time also while checks are queued (the pin's `setInterval`);
  its agents join the end of the queue.

Node vectors: `tests/fixtures/capture/fragment-compactor.json`, recorded twice
byte-identically by `record-fragment-compactor.mjs` from the SHA-checked pin
sources (27 settings, 21 retention inputs, 17 scripted scenarios with every port
call, timer, log kind and outcome). `tests/capture_fragment_compactor.rs` replays
them through the native counters.

Native bounds beyond the pin (RE-D161):

- The table work runs on its own store handle (its own runtime thread), never on
  the pool handle that capture, recall, forget and import of the agent share; a
  slow compaction therefore holds no turn and no recall of any owner. Concurrent
  commits are resolved by LanceDB's optimistic commits, as at the pin.
- A step past its budget or after the shutdown signal is dropped at its next
  await point. At the pin a timed-out `optimize()` keeps running inside LanceDB
  and `close()` waits for it without bound; here `close()` cancels it and waits
  for the worker within its one budget, reporting `capture-drain-incomplete` when
  the worker is still inside a call. A dropped compaction leaves at most
  unreferenced data files, which a prune removes once they are older than seven
  days (LanceDB's unverified-file threshold, `delete_unverified` unset);
  committed data is never touched.
- The fragment count opens the table and reads its stats on a short-lived
  thread within one five-second budget (the pin's `fragmentCount`,
  `lib/db-adapter.js:1020-1039`, bounds both) or until shutdown; a hung open
  holds the worker at most that long and counts as unknown. At most four such
  threads may be stuck at once; beyond that the count is unknown at once.
- The per-agent counters are bounded at 1024 agents; the agent whose last
  activity is oldest is forgotten first (it loses only its write counts). The pin
  keeps every agent it has seen. With more than 1024 agents rotating so that an
  agent is always forgotten between two of its own writes, that agent never
  reaches a due point and the timer does not see it either; its fragments then
  grow until it stays tracked long enough (accepted, M3).
- `Store::optimize`, an unused second entry without the busy claim and without
  the index step, is removed; compaction has one path.
- After close no check starts and no write is counted; the process-wide
  busy set per table path stands in for the pin's per-path optimize lock
  (`ifBusy: "skip"`).

Not ported: the pin's `compactNow` (forced run) has no caller in the capture
path, and consolidate-daily's own optimize belongs to the job work (RE-06).

### Bounded job admission, status reads and per-agent caches (RE-D164)

- Admission: after the session start, a run's admission window (the agent's slot,
  the durable start marker with the ledger writer lease, the snapshot) waits at
  most `SESSION_START_BUDGET` (5 s) or the caller's earlier deadline, and ends on
  a closed connection or shutdown (`Registry::run_admitted`); expiry answers
  `job-session-busy`. The body and its 5 s settle keep the caller's token. Every
  holder of an agent's slot is therefore bounded, so the blocking slot lock in
  the run guard's drop is bounded as well. In total a `jobs.run` waits at most
  about two budgets (≈ 10 s) before `job-session-busy`: a session start of its
  own (5 s) and then its admission (5 s). A slot another call holds is waited for
  only once, in the admission; the session start does not wait for it.
- `job-session-busy` means "not started": it is reported only for the admission
  phase (slot, session start, start marker, snapshot), and only when the caller
  did not cancel. Once a body began, the run is started: an unfinished settle
  answers the registry's own error (`Cancelled`, the settle deadline), the start
  marker stays, and the next session start records the run in the ledger as
  `failed`/`crash` (`jobs/metadata.rs` `recovery_plan`). A next `jobs.run` is a new
  run under the registry's rules (singleton and breaker checks only).
- A marker written when the admission budget ends right after it (or when the
  snapshot read fails) is taken back in the same path (`JobSession::retract`):
  it carries the run's unique ID, so nothing else can race for it. Without a
  written marker the retraction waits for no lease.
- The watcher of a budgeted wait ends on every exit of the wait, also a panic
  (drop guard), so its thread scope never waits for it.
- `history` reads the ledger directly while the slot is held; a read that
  overlaps an append (the reader sees the size change, `ledger/io.rs` `read`) is
  retried at most three times, 5 ms apart, within 250 ms, then answers as before.
  The overlap is reachable: the direct read happens exactly while a run of the
  same agent holds the slot to append its row.
- Per-agent bounds: a registry keeps at most 32 idle agent slots; the least
  recently used idle slot is released, a slot in use never. Each started session
  holds at least two file descriptors (agent directory, lease file); a process
  started by launchd on macOS has a soft limit of 256 descriptors
  (`launchctl limit maxfiles`), shared with the store pools, sockets and Lance
  handles, so 32 sessions use at most a quarter. More agents in turn only cost a
  new session start (orphan recovery) per run. A health cache keeps at most 1024
  ledger projections (the compactor's tracked-agent bound), least recently used
  first; projections hold no descriptor. A failed session start keeps
  `_jobs/<agent>/` and its lease file: removing them could race a parallel start
  in another process that holds or waits for the same lease file, so they stay
  (empty directory, empty lock file).
- Status reads: `_schema.json` is opened only as a regular file, without
  following a final link and without blocking on a FIFO or device, and read up to
  64 KiB (`store::schema_version::read_marker_text`, also used by every store
  open). A FIFO or device opens without blocking and is then refused by its
  descriptor type (`Corrupt`), as is a larger file; a symlink is refused before
  opening (`assert_trusted_path`: `UntrustedPath`; one swapped in later fails the
  `O_NOFOLLOW` open: `Io`); a socket cannot be opened (`ENXIO`: `Io`). Every one
  of these makes the store open fail too, so status reports
  `schema-unsupported/store` for all of them.
  A health read skips a ledger that is not a regular file (`ledger:
  "unavailable"`) and never holds the cache lock while it reads, so a slow ledger
  never holds another status caller.
- `job-session-busy` and the other job reasons are internal; on the wire they
  are `operation-unavailable` (`rpc/methods.rs`).

### The remaining memory operations in the process (RE-D165)

`rpc/engine_memory.rs` serves `engine.memory.correct`, `share`, `propose`,
`proposals.list/accept/reject`, `unimport`, `stats`, `promote` and
`curation.list/resolve/keep/drop` by composition only; the library decides every
outcome. The earlier methods (list/show/state/forget/link/import/rebind/unbind)
keep their own components and behavior.

- Composition. Reads, share, propose, proposal list/reject, stats and an
  unimport preview use the process reader and writers over `EngineStores`
  (`UnimportStores` is implemented there with the same shared pools the reads
  use). Correct and proposal acceptance use the facade
  `ops::facade::NativeMemory` without a journal of its own, composed at
  construction without any file access; their Neo effects resolve the
  human-operation journal only at their first use
  (`NativeMemory::with_effect_journal`), that is after the library admitted the
  caller (`destructive_workspace`), found the card visible to it (ACL,
  tombstone), wrote its archive and ran the embedding. Promote, curation and the
  graph cleanup of an applying unimport use a facade with the journal, and only
  for a caller the journal can bind: the origin the operation admits (curation:
  a foreground user; promote: a foreground user or system caller; applying
  unimport: a foreground system caller asking for its own agent), a user
  principal with a logical workspace key and a host workspace directory. Only
  then is the Neo root (`neo.statePath`, default `<baseDbPath>/_neo`) opened, and
  it is created (mode 0700) only when Neo is enabled. Any other caller gets the
  library's own refusal (`denied`, `invalid-input`, `not-found`) and creates
  nothing. The journal's policy is the explicit workspace decision (enabled and
  not in a re-embedding switch), read from the same
  `control/workspace-policy.json` as capture.
- Neo switched off and no Neo root: correct and accept run without Neo effects;
  promote answers every requested ID `skipped/disabled` from the A1 plan
  (`promotion_plan.rs`, the reason it gives when publication is off), nothing is
  published; curation lists the library's empty result
  (`neo::curation::list` over no records) and a resolve finds nothing
  (`not-found`); an applying unimport has nothing to clean (all counters 0, as
  at the pin). The pin (contract 1.17.0) has neither promote nor curation, so
  the library is the reference here. With Neo off and an existing root, the
  root is used as with Neo on.
- A Neo root that cannot be created or opened: correct and accept go on without
  Neo effects (logged); promote and curation, whose library code needs the
  journal's leases (`NativePromotion::run` via `with_operation_writer`,
  `NativeCuration` via `curation_reader`), refuse with `invalid-input`.
- Authority. Every call runs in the foreground with its caller's principal; the
  operation context, row ACL and owner checks are the library's. Correct and
  accept apply Neo effects only for a caller with a Neo partition; any other
  owner corrects without them (RE-D155; the pin writes Neo for every owner,
  RY-A). An applying unimport without a partition counts its graph cleanup as
  one error (`derived.cleanupErrors: 1`, KNOWN-GAP F14/RE-D129). No new
  authority source exists: no binding source for background reads (D130), no
  shared routes for several identities.
- Promote publishes in the foreground and plans no job: no `knowledge-update`
  job is started or queued (F13); entries of `knowledge-pending.json` that were
  not promoted stay pending, as at the pin without a running update (the pin's
  update runs as an LLM tool, `engine/tools/memory-tools.js`, over the same
  `knowledge-pending.json`/`knowledge-update.lock`). `schicht15.enabled` is off by
  default, so promote answers `skipped/disabled` unless it is configured.
- Stats read the per-agent HMAC counters (`_recall-stats`), at most 500 IDs,
  and return only cards the caller can currently see; no query text.
- `engine.admin.share` and `engine.admin.forget` stay `composition-pending`
  (fail closed): there is no native implementation and no productive Harness
  caller (only the client's method table). KNOWN-GAP → RY.
- Contract 1.18.0 and capability flags (A1-5, RE-D167). The schema assigns the
  former `a1-pending` members `x-since: "1.18.0"`, `x-contract` is `1.18.0` and
  the process reports `contract: "1.18.0"` (`ContractVersion` keeps the pin's
  `1.17.0` beside it, so recorded pin payloads still decode). A flag is set only
  where its surface is served (`ProcessEngine::new` in `rpc/engine.rs`):
  `recallStats` when a base is configured, so the stats reader and the recall
  counting hook are wired (it equals `memoryLink`; if the counting sidecar fails
  at run time, recall continues without counting, `rpc/engine_recall.rs`, the
  flag stays `true` and `stats` answers `storage`), `memoryCuration` when the
  curation slot serves list/resolve. The Core reads the flags of the last
  handshake per use: curation and `knowledge.update` per call, the dreams'
  statistics and promotion per run (`a1CandidateMemory`), so an engine that
  starts after the Core is used without a Core restart.
  `knowledgePromotion` stays `false` in RX: the flag also covers the
  `knowledge-update` job, which answers `job-authority-unbound` until RY-A binds
  its authority (F13), so the Core would plan a job that always fails.
  `engine.memory.promote` still answers on the wire; the Core does not call it
  behind the flag. KNOWN-GAP → RY-A. Without a store base all three are `false`.
  `engine.memory.curation.keep` and `.drop` stay `x-stability: experimental`
  aliases of `curation.resolve` on the RPC surface; the Core calls only
  list/resolve.
- Status `sharedMemory` reports what the last share decision found
  (`SharedStores::supported` on `EngineStores`, which share, propose and accept
  ask first; it is kept in an atomic, so status takes no lock and opens no
  store, pool or host call): supported with the platform's mode as at the pin
  (`defaultSharedMemoryMode`: `fd-capability` on Linux, `verified-path` on macOS
  and Windows), or `unavailable/unsafe-root` when the pools were found
  unsupported (no store yet, routes that cannot be composed, a pinned root that
  changed). Before the first share decision it reports the cautious
  `{supported: false, mode: "unavailable"}`; a share may then still succeed.
  Several identities per call are not served (Multi-Identity KNOWN-GAP).

#### Bounds of the mutation gate (RE-D165)

The library's foreground operations serialize their writes through one
engine-wide mutation gate (`OperationContext::mutation`, since RX3; the pin has
none). It protects private tables, shared pools, the tombstone registry, the
proposal store and the audit log, and the "recheck under the gate" steps. It
stays engine-wide in RX; a gate per agent table would no longer serialize the
shared pools and is a rebuild (KNOWN-GAP → RY). Its waits are bounded:

- Holders. No step under the gate runs on an unbounded token in the process.
  - The embedding of correct, accept and share runs on `BudgetedEmbedder`:
    engine shutdown and min(`embedding.requestTimeoutMs`, 15 s), whatever token
    the library passes; a caller's earlier deadline is kept. A configured value
    below one second is treated as not set (15 s), exactly as the configuration
    normalizer does for the provider itself (`embedding/normalize.rs`, the
    `requestTimeoutMs` filter `>= 1000`, default 15 000), so the budget never
    differs from the provider's own timeout. When the budget ends the provider
    call ends with `Cancelled` and the operation with the library's error for an
    unavailable provider (`storage`). Correct has then written its archive
    snapshot (`archive::archive`, before the embedding) but no store row and no
    audit entry; share and accept have written nothing.
  - A correction's Neo effects run on a token taken at their first use, after
    the gate and the embedding: shutdown and three Neo budgets (RE-D163; event
    lookup, edge rewrite and event append each wait for the Neo leases at most
    one Neo budget), so at the default at most 60 s. The effects come after the
    durable version boundary (successor stored, old card superseded); the
    library ignores their failure, as Node isolates optional Neo effects after
    that boundary. A failed or skipped effect is logged
    (`plur1bus_engine::memory`, warn, fixed words without memory text, ID or
    path), as the pin's `safe-update.js` warns for a failed edge rewrite or
    event append. With less than two Neo budgets left before the edge rewrite,
    neither the edges nor the event is written (`deferred`), so no edge points
    to a version whose event is missing; only a shutdown between the two
    appends can still split them, as a failure between them can at the pin.
  - Promote and curation run on shutdown and 60 s; each Neo lease wait inside is
    bounded by the Neo budget.
  So a holder keeps the gate at most 15 s (share), 15 s + 60 s (correct,
  accept with Neo effects) or 60 s (promote, curation resolve), plus one step
  that cannot be interrupted (below).
- Waiters. A call waits for the gate at most `MUTATION_WAIT` (20 s): longer than
  one budgeted embedding, so ordinary queueing behind a share or a correct
  without Neo effects succeeds; behind a holder in its Neo leases or a promote
  it may run out while the holder is still within its own bound. At most
  `MAX_MUTATION_WAITERS` (4) callers wait at a time; a further caller is
  refused at once. Both answer `E_NOT_AVAILABLE` with `engine-busy`, the reason
  the server already uses for "temporarily busy, retry" (no new
  `degraded.reason`). The process server serves at most eight requests per
  connection (`MAX_IN_FLIGHT`); one holder and four waiters leave three for
  recall, capture and status. A waiter does not see its caller's cancellation
  (the memory trait methods take no token); it is bounded by the cap and the
  20 s instead. A close during the wait refuses the waiter as a closed context.
- Close cancels `store_cancel` first, which ends every holder's token, refuses
  gate waiters, and waits for admitted operations at most for what is left of
  its budget (`OperationContext::close_within`). A holder inside a step that
  cannot be interrupted (a local model's inference run; waiting for model
  readiness ends with the token) stays on its request worker, holding the gate
  until that step returns, and then writes nothing more: `assert_open` precedes
  every write step. Close then reports `capture-drain-incomplete`, as it does
  for capture work still settling.

Waits added by these paths ("blocks another owner" as in the wait graph of
RE-D162/RE-D163):

| Path | Waits for | Bound | Blocks another owner |
|---|---|---|---|
| First journaled call (`JournalCache::get`) | the cache lock while the Neo root is created and opened | one directory creation and open | other callers' first composition only; never held across an operation |
| Every gate user (forget, correct, share, propose, accept, reject, applying unimport, promote, curation resolve, workspace policy) | the engine-wide gate | 20 s (`MUTATION_WAIT`) and at most four waiters, then `engine-busy`; close refuses at once | waits for others, see the holder rows |
| Correct, accept, share under the gate | the embedding provider (`BudgetedEmbedder`) | min(`requestTimeoutMs`, 15 s), shutdown; plus one local inference step | yes, up to that bound |
| Correct and accept under the gate, Neo effects | workspace lease and `.neo-write.lock` (three steps) | three Neo budgets from the first effect, shutdown | yes, up to that bound |
| Promote and curation resolve under the gate | workspace lease and `.neo-write.lock` (`with_operation_writer`); `knowledge-update.lock`/`knowledge-pending.lock` tried only | the Neo budget per lease wait; 60 s for the call; shutdown | yes, up to that bound |
| Curation list | workspace lease and `.neo-write.lock` | the Neo budget; 60 s; shutdown | no; it holds no gate |
| Unimport (applying) | the agent's import lease, then the gate | the caller's token, at most 120 s for the lease; then 20 s for the gate | no while it waits for the lease; for its write steps and graph cleanup (Neo budget) yes |
| Stats | `_recall-stats` SQLite (`busy_timeout` 5 s) | 5 s | no |
| Close | admitted memory operations (drain) | what is left of the close budget; an outstanding holder is reported | - |

Capture, recall, import, rebind and link never take the gate.

Parity notes (RE-D165). `memory.state` (pin 11, Rust 6 on `store-v1`) and a
windowed `memory.list` after an import (pin 6, Rust 8) differ by RE-D31/F4: the
pin fetches `limit + 1` rows per pool before the ACL check and counts lifecycle
rows without it, Rust continues past hidden rows and counts only visible ones.
Rust is right here; the parity scenarios avoid both (see
`tests/engine-parity/README.md`).

RX known gaps → RY (RE-D165):

- The mutation gate is engine-wide, not per agent table; another owner's write
  waits up to one holder's bounded step or gets `engine-busy`.
- The gate is not FIFO: a release wakes every waiter and a caller arriving then
  may take it first; within its 20 s a waiter can be passed repeatedly.
- A local model's inference step cannot be interrupted; its holder keeps the
  gate until the step returns (waiters run into their 20 s meanwhile).
- Gate waiters do not see their caller's cancellation; they are bounded by the
  cap of four and the 20 s.
- An owner without a user principal gets no Neo for correct or accept, is
  refused for promote and curation, and its unimport graph cleanup is counted as
  an error (RY-A, F14).
- The journaled facade keeps its Neo root handle for the process lifetime. If
  the root is replaced while the engine runs, every journaled call fails closed
  (`untrusted-path` / `invalid-input` from the identity check) until restart;
  the plain facade is not affected.

### Re-embedding in the process (RE-D166)

Reference: the coordinator, planner, backend, projection and switch semantics
are those of the pin plus the C2 fix `088ba31e44` (RE-D168, below); "as at the
pin" in this section means `9f34008c` where both agree (state store,
confirmation, composition root, validation).

`engine.admin.reembedding.{plan,apply,resume,status,validate}` are served by
`rpc/maintenance.rs` over the F7 `MaintenanceGrant` (only the authenticated Core
link creates it; it is no person and no data path takes it). The composition
binds the existing library and adds no outcome of its own:

- One `ReembeddingCoordinator` per process, composed at the first maintenance
  call (`rpc/maintenance_reembedding.rs`): the `MigrationStateStore` at
  `<base>/control/reembedding-state.json`, a `GenerationBackend`, the
  `NativeRuntime` (provider factory `build_for_fingerprint`, credential scope
  unchanged; policy snapshot from `control/workspace-policy.json`; free space of
  the base) and the `engine-maintenance.jsonl` audit that `admin.migrate` uses.
  The backend roots follow the pin's composition root
  (`createLanceGenerationBackend` in `engine/create-engine.js`): state root is
  `baseDbPath`; the active data root and shared base follow the namespace layout
  of the process routes (`writer_layout`), inside the selected generation when
  `reembedding` is configured (its manifest is checked as in RE-D141); the active
  generation is `legacy-active` without a selection; the active fingerprint,
  its redacted SecretRef and the config revision
  (`sha256(JSON.stringify({fingerprintId, selection, namespaceMode, activeWriteNamespace}))`)
  are derived as at the pin. Composition opens no store and creates nothing; a
  composition failure is audited and answered closed. Without a store base the
  methods stay `composition-pending`.
- Answers. `plan` returns the pin's `{plan, planDigest, confirmation: {token,
  persisted}, record}`; the operator proof goes to the Core once, the state file,
  `status` and the audit keep only its hash (`confirmation.rs`). `apply`,
  `resume` and `validate` return the migration record, `status` the record or
  `null`. Each `apply`/`resume` commits at most one durable batch
  (`maxBatchesPerOperation` 1, `coordinator.rs`); the Core's driver calls `resume`
  until `validating`, then `validate` (`ready_to_switch`). Records contain counts,
  states, fingerprints, table IDs and versions, no memory text.
- One `apply`/`resume`/`plan`/`validate` at a time per engine: the coordinator's
  `try_lock` (`coordinator.rs`, `exclusive`) refuses a second with its typed busy
  error, on the wire `E_LOCKED`/`lock-busy`. `status` does not take it and reads
  the record while a batch runs.
- Errors map the coordinator's fixed categories onto the existing vocabulary:
  source drift, changed policy, another active migration and an occupied target
  are `conflict`, an unknown migration `not-found`, other invalid input
  (including an invalid or expired confirmation and an unchanged fingerprint)
  `invalid-input`, state/generation lock contention `lock-busy`, provider
  failure `embedding-unavailable`, cancellation `aborted`/`timeout`. No record,
  path or provider body reaches an error.
- Fixed texts (R1). The Core's migration driver classifies re-embedding failures
  by their text (`packages/core/src/embedding-migrate/driver.ts:114-115` final
  source drift / invalid confirmation, `:183` nothing to migrate, `:187`
  another migration holds the store). For exactly these classes the process
  sends the pin's own constant as the JSON-RPC message: the seven texts of
  `REEMBEDDING_ERRORS` (`rpc/methods.rs`), carried internally in
  `EngineError::Invalid { field: "engine.reembedding" }` and sent only after an
  exact match against that static list (fixture
  `crates/plur1bus-engine/tests/fixtures/ops/reembedding-wire-errors.json`, read
  by the Rust unit and process tests and by
  `packages/core/test/embedding-migrate/rust-wire-errors.test.ts`). The source
  version drift text omits the pin's `: <tableId>` suffix; the driver's pattern
  matches it either way. Every other failure keeps its class's generic text.
- `rollback`, `switch` and the person-bound `AdminOps.reembedding` ports stay
  fail closed (F7). The Core keeps RBAC and the privacy acknowledgment; the
  engine stores none.
- Test seam: under an authorized process seam (`--test-internals`), the target
  provider is the pin's flat `reembeddingTargetProvider` (unit vector of the
  target width, identity from the target fingerprint), so no target model is
  loaded. `PLUR1BUS_TEST_REEMBEDDING_HOLD=<dir>` (read only with such a seam)
  holds a target passage batch while `<dir>/hold` exists, bounded by 60 s and the
  call's cancellation; the process tests use it instead of timing.

Running work. `apply`/`resume` read the active tables through read-only Lance
handles at their latest version and write only `<base>/generations/<target>`.
They never take the memory mutation gate (RE-D165), the per-table compaction
claim (RE-D161) or a capture admission or recovery lease (RE-D162), and none of
those takes the re-embedding locks; nothing waits on the other. Recall, capture,
the capture recovery worker and memory writes go on against the active
generation. A write by any of them changes a source table version; the
coordinator compares every source table version before each batch
(`assert_source(record, true)`) and before `validate`, and refuses with
`conflict` and the pin's drift text: nothing of the changed source reaches the
target unnoticed.

Re-embedding belongs in a quiet window. Any write to the active generation
(capture, correct, forget, the recovery worker) ends a running migration for
good: `resume` performs the same check and does not pick up piecewise, the
Core's driver records `failed/source-drift`, and the engine record stays
`running` and refuses new plans (`another reembedding migration is active`)
until its confirmation expires (the Core plans with one hour). A store of N
rows needs N/8 write-free calls in a row (one batch of 8 per call, the Core
pausing 250 ms between them). This is the reference's behavior.

Compaction pause (deviation in favor of operation, R2). Fragment compaction
changes the table version without changing a row, so a due compaction alone
would end a quiet run. While a run is in progress, from `apply` until `validate`
ends, a step fails or the lease of 5 minutes after the last `apply`/`resume`
runs out (longer than the Core's largest pause between batches, 60 s), the
process's compactor skips the tables below the run's active data root as
`busy` (`store/fragment_compactor.rs`, `CompactionPause` and `paused`, checked
in the production tables' `optimize`). The write counters stay, so the next
due check after the run compacts. The signal is a process-wide registry
guarded by one mutex taken only to register or check; neither side waits on
the other and the compactor holds nothing for it. A second caller's
`lock-busy` leaves the running pause alone. After an engine restart the pause
exists again from the next `resume`. Compaction's prune removes only versions
older than its cutoff; the backend reads the latest version per read
(`checkout_latest`).

Waits on this path:

| Path | Waits for | Bound | Blocks another owner |
|---|---|---|---|
| Any call | the coordinator | none: a second operation is refused at once (`lock-busy`) | no |
| State write (`state.rs`, `mutate`) | `control/reembedding-state.lock` | none: `JobLock::acquire` does not wait; held means `lock-busy` | no |
| Target create/write (`backend.rs`) | `generations/reembedding-generation.lock` | as above | no |
| Target batch | the target provider | the caller's link (disconnect, close), the coordinator deadline (1 h, `MigrationLimits`) and the provider's own request timeout; a local inference step runs to its end | no |
| Close | the in-flight call | the connection's cancellation revokes the grant; every step checks it; the server's stop deadline detaches what is left | - |

Close and crash. Server close cancels every connection, which revokes the
grants; the coordinator checks the grant before every step and write, so no step
starts after close, and the durable cursor stays at the last committed batch.
After close or SIGKILL, `resume` continues from that cursor; a batch that was
written but not recorded is replayed idempotently (`write_target` accepts an
identical existing row).

Policy. The start of a run (`apply`/`resume`, `coordinator.rs:659-664`)
takes over a changed workspace policy and records it; within the call each
batch compares it and refuses a change with the policy text. `validate`
does not compare it (`assert_source(record, false)`). This is the C2 fix's
behavior (RE-D168); at `9f34008c` a changed policy also refuses `validate`.

Lock files after SIGKILL. A kill inside a state write (`state.rs`, `mutate`)
or a target write (`backend.rs`, `write_target`) leaves its `JobLock` file
behind. It is taken over once its owner's PID is dead and it is older than
30 s (`store/lock.rs`); until then `resume` answers `lock-busy`, which the
Core records as a halted, resumable run. Not tested: a kill there cannot be
placed without a sleep race. A kill inside the embedding (the tested case)
holds no lock.

Audit. Every call the grant admits is audited once, also when the coordinator
never sees it: a failed composition, an unreadable `plan` request; an
`apply`/`resume` without ID or proof reaches the coordinator with empty values,
which audits and refuses it. Only an ID of the library's grammar (`id_valid`)
is written, otherwise `{"invalid":true}`.

Test hook. `PLUR1BUS_TEST_REEMBEDDING_HOLD` is read only under an authorized
process seam (`--test-internals` with `PLUR1BUS_ALLOW_TEST_INTERNALS=1`). It
writes the markers `held` and `cancelled` into the directory the variable
names, without a trust check of that directory; a production start never reads
it.

`apply` without `switch`. The library ends a complete copy in `validating`;
`validate` moves it to `ready_to_switch`. Nothing in the engine activates the new
generation in RX: `switch` and `rollback` are fail closed (F7). Activation is the
Core's own half (`SwitchPort`, `packages/core/src/embedding-migrate/switch.ts`):
it writes the `engine.reembedding` selection and restarts, and the next process
opens the selected generation (RE-D141). The engine record stays
`ready_to_switch`; the next plan retires it once its confirmation expired, as at
the pin.

RX known gaps → RY (RE-D166):

- Writes to the active generation between `validate` and the Core's switch and
  restart are not in the new generation; the pin's Harness-owned switch has the
  same window (its engine-owned switch would hold the maintenance gate).
- New generations are created below `baseDbPath/generations`, a selected one is
  opened below the namespace parent's `generations` (as at the pin); with a
  `baseDbPath` whose last segment is the writer namespace the two differ.
- No parity scenario: the confirmation proof is random per run, the plan digest
  covers the free bytes of the disk, and the parity runner's steps have static
  arguments, so `apply` cannot use the proof `plan` returned.

### Re-embedding reference commit (RE-D168)

Nine of the ten re-embedding goldens under
`crates/plur1bus-engine/tests/fixtures/ops/golden/reembedding-*.json` were
recorded from the Node engine at `088ba31e44` ("fix(reembedding): revalidate
source under the gate before switch, harden resume/retry/projection", branch
`fix/reembed-switch-revalidate`), not from the pin `9f34008c`. This is
intended: `088ba31e44` is the C2 correctness fix, which the freeze (D129) kept
out of the Node engine; it lives only in Rust. It is a sibling of the pin
(merge base `98dfe2f033`), not an ancestor.

- Reference `088ba31e44`: `coordinator`, `plan`, `backend`, `projection`,
  `switch`. Their difference to the pin is the C2 fix (against `98dfe2f033`:
  `lib/reembedding/{coordinator,lance-backend,planner,runtime-config,switch-runtime}.js`,
  one line in `engine/create-engine.js`):
  - the switch rechecks source table versions and config revision under the
    maintenance gate and refuses on drift;
  - an explicit `apply`/`resume` acknowledges and records a changed workspace
    policy; `validate` no longer refuses on policy;
  - migration IDs and target generations over 64 characters are refused; a long
    ID gets a valid hashed default generation;
  - the backend finishes an interrupted generation creation (no manifest)
    instead of failing every retry;
  - an existing target is reused only if its manifest matches the plan; a target
    owned by a completed or rolled-back migration is refused;
  - the switch projection keeps `local.maxTokens` and the remote vector-space
    identity fields.
- Unchanged between both commits (sources identical): `confirmation`, `state`,
  `provider-identity`, `runtime-probe`.
- From the pin: `validation` (`9f34008c`, which adds `validate` with contract
  1.17.0 in `98e18b6b0a`, including the empty-source case `semanticRecall:
  true`; that commit is not in `088ba31e44`).

The process (RE-D166) therefore follows the pin's wire and state contract with
the C2 semantics above. No code change.

### Reranker credential scope, two pin alignments and named parity exceptions (RE-D175)

Reranker credentials (`tests/rerank_key_scope.rs`, pin `9f34008c`). Rust selects the secret name as the pin does:
`apiKeyRef`, then `apiKeyEnv` (a host secret name, never an environment read), then the preset default
(`COHERE_API_KEY`, `JINA_API_KEY`, `VOYAGE_API_KEY`); `remote` runs keyless and a preset without any credential is
disabled. The matrix (provider x source x origin) proves that the bearer reaches only the configured origin, that a
cross-origin redirect drops it, that two rerankers never share one and that a plaintext non-loopback origin is
refused. An unknown provider is refused by the typed configuration, as by the pin's plugin schema. The preset default
name follows an overridden `baseUrl`, exactly as at the pin, and is reachable only through the typed configuration
with a literal `apiKey` (a placeholder, never used as the bearer): the RPC configuration loader refuses `apiKey`
and requires `apiKeyRef` or `apiKeyEnv` for presets. This is recorded as a test and accepted as pin-equal.

Two alignments with the pin:

- `jobs.run` without a `trigger` is a `harness` run (pin `engine/create-engine.js`, `trigger: opts?.trigger ?? "harness"`),
  for dry and real runs. The default is applied in the process facade (`rpc/engine_jobs.rs`); the registry library
  keeps the Node registry's own default `manual`, as its recorded Node scenarios do. The trigger is only a recorded
  ledger field, not a key. Test
  `a_run_without_a_trigger_is_a_harness_run_like_the_pin`; scenario `jobs/run-default-trigger`.
- `admin.migrate` on a missing or empty store base reads schema 1 (pin `baseDbPathIsFreshStore` writes the marker when
  the engine is created), so `0 -> 1` conflicts and `1 -> 1` is not applied. `admin.migrate` itself writes nothing
  (no directory, no marker); the base is initialised by the process at its start, or with its first entry (below). The bare `SchemaMigrator`
  keeps its marker-only meaning; the process composition opts in with `with_fresh_base_current`. Test
  `migration_on_a_fresh_store_base_conflicts_like_the_pin_and_writes_nothing`; scenario `ops/admin-migrate-empty`.
  A base with other content and no marker stays schema 0, and `from` must equal the current version.
- `engine.status` reports the same current schema (pin `engine/status/status-reporter.js`, `storeMigrator.current()`),
  through one shared reading (`ops::status::current_schema`), so status, `admin.migrate`, the Core start warning and
  `plur1bus repair` (`store.migrate`) can no longer disagree on a fresh base. The process composition opts in with
  `StatusReporter::with_fresh_base_current`; the bare reporter and `ops::adopt` keep the marker-only reading (the
  pin's adopt reads the source marker without the fresh rule). Tests `status_and_migrate_read_a_fresh_store_base_alike`
  and `status_and_migrate_read_a_legacy_store_base_without_a_marker_as_schema_zero`.
- A fresh store base gets its marker at the start of the engine process, as at the pin, which writes it when the
  engine is created: `main.rs` calls `initialize_base` once for the configured store base. The Harness relies on the
  base existing before any memory does (its backup snapshot reads the store directory; found by the system suites,
  RE-D176). A failure there is logged to stderr and does not stop the start. The library constructor
  (`ProcessEngine::new`) and every read path still write nothing, so a library composition gets the marker with
  its first entry, whatever creates it: the process composition promises the
  base a marker (`store::schema_version::guard_base`, no I/O) and every directory creator of the store layer
  (`secure_dir`, `TrustedDirectory::create_child`, `atomic_write`) calls `before_create` first: if the base is
  fresh, `initialize_base` writes marker 1, then the entry is created. This covers the job ledger (`_jobs`), the
  capture leases, replay and admission roots, `_rebinds`, `_links`, `_imports`, `_neo`, `_recall-stats` and the
  first store alike, with no per-site call. A base that already holds content (a legacy store without a marker)
  is only read: it stays schema 0 and `admin.migrate` raises it. Tests
  `the_same_first_writes_leave_a_legacy_store_base_at_schema_zero` (process),
  `the_first_run_in_a_fresh_base_brings_the_marker_in_the_library_composition` (library composition),
  `store_fresh_base_marker` and the unit tests of `store::schema_version` (store layer, `create_child`, release of
  the promise). `every_first_write_into_a_fresh_store_base_leaves_the_current_marker` (process) shows that the first
  wire writes keep the marker the start wrote. The promise ends with the first creator that finds the base
  initialised or holding content, so later writes do not read the base again.

Named parity exceptions (no scenario, see `tests/engine-parity/README.md`): `jobs.run` for an unknown agent
(Node `failed`/`error:Error`, Rust `skipped`/`neo_disabled`; Rust is more precise), jobs other than `embedding-drain`
(F13, KNOWN-GAP), fresh card IDs after a capture, and `memory.state` (F4/RE-D31).

### System suites against the Rust engine (RE-D176)

`PLUR1BUS_ENGINE_IMPL=rust` makes `tests/system/helpers.ts` run the system suites against the Rust engine. Each test
home gets `engine.implementation: "rust"` through `plur1bus config set` before its first start, `PLUR1BUS_ENGINE_BIN`
points at the built `plur1bus-engine` (default: beside `PLUR1BUS_BIN`), and the home path is canonical, because the
engine refuses a home reached through a symlink. The selector fails closed: `rust` without a built engine binary is an
error, never a silent run with the Node engine; unset or `node` changes nothing. Only the test helpers read the
variable; the product knows only the setting.

What the suites expect differently with the Rust engine, each with its reason:

| Suite | With the Rust engine | Reason |
|---|---|---|
| `two-session-recall` | `status` lists 20 jobs. Standalone restart waits for the old engine writer to exit | A1 adds `knowledge-update`. The automatic owner grant authorizes GC and the protected grant keys survive the restart |
| `memory-ops` | `sharedMemory` is not asserted before the first share decision. A proved local person can share to user scope | RE-D165 and RE-D228 |
| `admin` | `admin embedding serve --stop` is not run | `engine.embedding.serve` is `E_NOT_AVAILABLE` (KNOWN-GAP → RY) |
| `backup` | a row forgotten after backup stays gone after restore. Startup reapplies the latest tombstones under the engine writer lock | RE-D153 and RE-10 T2 |
| `kill-soak` | one healthy `engine` child runs beside the core. An add journals during the engine start window and a recall degrades | RE-D172 and RY-B B2. Local drain evidence is in the [parity report](evidence/engine-parity-phase1.md) |
| `reembed` | plan, run, validate, switch and reverse planning go through the native wire | RY-B B1 adds `schemaVersion` and `prefixScheme` and serves the switch and rollback requests |

The first run found one defect that RX fixes: `backup create` on a home without any memory failed, because the store
base did not exist yet (the start initialisation of RE-D175 above). It also found the `reembed` gap in the table, which
RX does not fix: the suite is part of the CI system job with the Node engine, so the gap closes before the default
changes (RY).

The Linux Rust-engine system leg is advisory. It includes the Linux store-owner assertion in `kill-soak` and the Rust
owner/grant system test. Its gate promotion is tracked in RE-09 T4.

`tests/system/dreams.test.ts` fails with both engines since `e5178f29cb` (its invalid-cron case expects exit 1, the
exit table gives 2 for `E_INVALID_PARAMS`). It is not part of the CI system job and is not changed here.


## Native job reads and writes (RY-A)

The native process binds private background work to a standing D109 grant
with capability `memory.jobs.run`, scope `always` and selector
`engine:<job>`. The Core verifies current RBAC, the exact human and a live
workspace. The authenticated reverse RPC carries the attestation. An agent
ID, trigger, row owner or unbound system identity supplies no grant. Each job
uses the exact `agent-private` partition unless a separate policy explicitly
supports a broader route. The process registry still writes content-free run
metadata to `<baseDbPath>/_jobs/<agent>/`.

| Jobs | Background reads | Writes |
| --- | --- | --- |
| `embedding-drain` | Exact-owner Neo queue, source records and source revision checks | Native embedding sidecars and queue state under the Neo writer lease |
| `episodes-rebuild` | Owned episodes and bounded Neo turns | Episode revisions and rebuild checkpoint |
| `post-turn-refine` | Bound owner queue, original Capture principal and authenticated turn metadata | Episode/checkpoint and queue acknowledgement. Current Core Capture uses the inline path |
| `afterthought` | Latest completed owned foreground session revision | Private prepared reflection. Delivery pending |
| `feedback-report`, `persona-evolve` | Owned foreground Neo turns and same-session user replies | Private aggregate report and validated persona voice, the voice from direct chats only |
| `meta-reflect` | Latest owned foreground session and bounded owned Neo candidates | Private coverage report. Recall-dependent metrics require recall evidence |
| `proactive-check` | Owned recent foreground turns and owner-local cooldown state | Private patterns and bounded nudge intents |
| `auto-accept-stale`, `classify-recent` | Active, bound Lance cards and current visibility policy | Conditional critical expiry or type update. The configured direct classifier may cache validated labels by exact owner and route |
| `emotion-refine` | Scoped staged emotional facts and conditional row state | Importance verdict and publication through the existing staging writer |
| `gc-run` | Owned Lance candidates and protection flags | Private archive first, then conditional archived status |
| `consolidate-daily` | Scoped Lance rows, canonical Capture Neo journals, episode checkpoints, pending targets, graph edges and owned promotion candidates | TTL, decay, retained journal archives, graph prune and workspace-budgeted private promotion |
| `knowledge-update` | Owned Neo candidates, exact private source cards, tombstones and workspace promotion timestamps | Existing knowledge publication transaction, workspace-wide 24-hour reservations and pending-queue state |
| `discover-semantic-links` | Live owned Lance source vectors and tombstones | Private `_semantic/<binding>/link-index.json` |
| `reminder-dispatch` | Live owned reminders and scoped delivery receipts; the number of open reminders without a person | Idempotency-keyed egress and durable acknowledgement/retry state |
| `skill-miner`, `skill-benefit-backfill` | Owned live Lance evidence and scoped proposal history | Private `_skills/<binding>` proposal history and terminal decision memo. Benefit backfill changes the benefit field |
| `light-dream`, `rem-dream` | Owned foreground Neo turns, episodes, REM patterns and scoped live recall neighbors | Private Neo narrative/pattern records, the agent Markdown diary and optional low-weight private Lance dream memory |

The pinned Node job metadata recordings remain in the RE-09 scenarios. Job
body deltas and source fixtures live under
`crates/plur1bus-engine/tests/fixtures/jobs/`. Those fixtures cover specific
behaviors such as archive-before-mutation, Neo retention ranking, episode
rebuild, and the approval envelope. The full per-job store parity matrix
remains open.

## Rust background job grants and diaries (RY-B)

### RE-D227 · Personal consent and automatic owner grants

`memory.jobs.run` with `jobId: "engine:*"` covers the built-in catalogue of the running version, including jobs added to later versions. A person with access to the agent can grant or revoke their own permission. The explicit CLI path is `plur1bus grant add memory.jobs.run --agent alpha --scope always --job-id 'engine:*'`. It uses the existing OS confirmation for an unattested connection. The Recurring Tasks page offers the same consent. Job runs do not renew grants. A proved, stored turn by the person extends an active grant. Only the next own turn can reissue an expired automatic owner grant. A revoked catalogue grant prevents automatic reissue for that pair. Revoking an individual grant leaves other valid grants effective.

### RE-D228 · Owner and local identity

Agent ownership is recorded separately from administrative rights. For a legacy agent with no unambiguous owner, an Owner or Admin can use `plur1bus agent assign-owner <agent> <person>`. The selected person must be active and able to use the agent. The command only assigns the initial owner. For locally authenticated Rust CLI captures, the person key is the same as for Desktop and job authorization. An unassigned or unverifiable agent cannot run private background jobs.

Rust stores the mood of a proved local person under a file name derived from their owner, agent and workspace binding. An existing workspace mood is read as a starting point only when the complete binding matches; with a fixed workspace key the directory is no part of it ("Mood goes with the directory" below). A replayed legacy offline CLI entry keeps its historical identity and uses the older capture path.
On a copied physical Lance store, `plur1bus-engine ownerless-inventory --store <directory>` counts NULL and empty owner keys without reading memory content or writing anything. Run it once per physical store, including old read namespaces. An absent owner column counts all rows. For historical repair, review the source turn's authenticated person and exact workspace against the row's original capture provenance. Keep rows without a unique proved mapping unchanged. Agent ownership or a local username alone cannot prove who made the capture.

### RE-D229 · Scoped jobs and private diaries

The Core supplies the owner or authorized maintenance principals over its authenticated reverse connection. Opaque partition and due keys are stored in the job ledger. Back up the complete engine database directory, including `_jobs/partition.key`. Losing the key leaves the earlier ledger readable without individual attribution and allows at most one extra successful completion per affected scheduled due and person. The physical capture compactor remains a store operation shared by the agent. It is not run inside each person's maintenance body.

New Rust dream diary entries are stored under `state/dream-diaries/<agent>/<person digest>/DREAMS.md`. The Core grants diary read access to the recorded owner. The shared workspace may still contain historical files. These entries are not automatically copied because their ownership cannot be established from the file.

## Foreground recall latency (2026-11-15)

Three changes to where a foreground recall spends its time. None changes what a successful recall returns; RE-D230
changes one failure case, named there. The measurements are in the [parity report](evidence/engine-parity-phase1.md). Besides them, the trace redactor compiles the patterns of the
shared redaction catalogue once per process instead of once per request.

### RE-D241 · Read-only Recall comparison

`engine.recall.compare` runs the native recall selector with candidate pools of 40, 50
and 100. It accepts a foreground user query from the verified live Core link. Before
forwarding, the host authorizes the person and binds the query to the selected agent
and project. The engine resolves that principal with the ordinary recall ACL and
checks the host workspace binding. The diagnostic result returns ordinary memory
IDs in their selected order after tombstone revalidation, initial authorized
candidate counts across tables, selected canonical counts, elapsed milliseconds
per pool, and the reason for the difference from the 40-candidate case. A degraded case is marked incomplete.
The ID order is measured before prompt text clipping.

The three cases use the same read-only namespace routes and the last stored mood
projection. Store opening skips recovery and table creation. The embedding facade
uses the same provider, batch bounds, and vector validation without consulting or
populating the embedding cache. Recall statistics, mood updates, knowledge-cache
writes, retrieval ledgers, and host events are excluded. The production defaults
and the host's public RPC surface stay unchanged. Run a corpus comparison without
concurrent writes to its fixture stores so differences can be attributed to the pool.

### RE-D230 · The turn's mood is committed beside retrieval

A foreground recall applies the prompt's emotion to the caller's mood and scores with the result, as before. The
durable part of that update, two atomic file replacements with their file and directory syncs (about 16 ms on macOS,
where a sync is `F_FULLFSYNC`), no longer runs before retrieval. `MoodStore::update_deferred` does everything up to the
first write (authority, the kernel writer lease, the reread state, the update) and hands back a `PendingMood`. Its
`commit` runs on a worker thread while the namespace pipeline runs, and the request joins it before it replies, on
every exit after the mood turn. So when a recall has returned, its mood write has either completed or failed; it is
never still running. A request that is cancelled before the first write commits nothing, as before; that is not logged
as a failure.

The pending update keeps the writer lease. Another writer of the same state, in this process or another, waits for
the commit and then starts from the committed file. File and cache change only at the commit; a dropped or cancelled
pending update leaves both as they were. `MoodStore::update` is the same two steps in a row and behaves as before,
with one difference: the cache lock is held only to look up and to store the cached state, no longer across file
reads and syncs, because the lease already excludes every other writer.

A commit that fails after the mood was used is logged (`recall: mood state not persisted`). The reply keeps the mood
it was scored with and the next turn starts from the last committed state. The pin does the same: it catches errors
around both mood files and keeps its in-memory state (`engine/recall/assemble-prompt-context.js` at `9f34008c`).
Before this change the native path ran such a recall without a mood. A failure before the first write (foreign or
corrupt file, lease, authority) still gives a recall without a mood, and no file is touched.

### RE-D231 · One table read for graph endpoints

The graph stage read every endpoint row with its own `Store::get`: once per distinct endpoint in the bound graph
source, again per reachable endpoint for the endpoint check, and again per graph hit at hydration. Each is now one
`Store::get_many` (an `id IN (...)` filter, 200 identifiers per pass). The order of checks, rejections and results is
the caller's own order, as before; the endpoint bound of the graph source is applied before the read, to the same
identifiers in the same first-seen order. No row is cached across the three reads, requests or tables. One ordering
differs: the rows are read before the per-row checks, so where a table read and the tombstone check of an earlier row
would both fail, the error reported is the table's.

### RE-D232 · Shape of the process-wide inference pool

The ONNX Runtime pool had one thread per logical processor and no spinning. From eight logical processors it now has
two thirds of them and its workers spin between the parallel sections of an inference. Below eight processors the
shape is unchanged; no such machine was measured. A rerank of a few short pairs spends much of its time between those
sections, so spinning shortens it, but only while processors are left for the rest of the process and the machine:
with all 18 processors in the pool and other load on the machine, spinning made the same rerank slower than no
spinning at all. Scores do not depend on the shape (the local embedding parity suite passes unchanged). The media
sessions keep their own pool of half the processors (`media/session.rs`); they wait while text inference is pending,
and the two pools were not measured together.


### Exact and lexical recall (RE-D12 and RE-D15)

Native `recall.hybridEnabled` opts into exact ID and metadata lookup, BM25 over German and English terms, and vector retrieval. The physical `memories` table supplies every returned row. The query's validity window, lifecycle, row authorization and committed tombstones apply before reranking or display. Each source contributes at most one reciprocal rank per ID, with denominator offset 60. Equal totals retain source discovery order.

The writer maintains a separate Lance table named `_lexical`. It indexes the analyzed text and summary with whitespace tokenization on both fields. The match query uses OR, unit boosts and no stored positions. The watermark in `lexical-state.json` records the memories version and analyzer version. A repair compares SHA-256 over text, NUL, summary, NUL and status. It adds missing rows, updates changed terms and deletes terms for absent or inactive rows. A store-local file lock serializes repair. Read-only leases can consume an existing index. Writers can rebuild an index from committed text without loading a model.

### Group reasoning filter (D137 Ü2)

The native input filter checks the start of the supplied group message bodies. It strips one transport label followed by a colon and whitespace, with a limit of 80 UTF-16 units inside brackets and 61 for a plain label. A plain display name can start with a bracketed tag. It accepts the effective enable flag, the configured prefix list and the channel adapter's verified sender identifier. An individual exact entry in `allowFrom` or `groupAllowFrom` exempts that sender. Wildcard entries grant no exemption. A matching event returns an ignore decision with at most a hash of the sender. Direct conversations pass through.

At the Core flip, the channel adapter must apply this decision before constructing a model turn. It supplies a trusted chat classification and sender ID in the same namespace as both allow lists. On an ignore decision, the host claims the event without an automatic response. The log entry may carry the returned hash and omits the message body and raw routing identifiers.

### Persisted afterthought schedule (D137 Ü3)

The authorized Afterthought job draws a due time once, 15 to 120 minutes after the latest foreground assistant turn in the owner-bound journal. It stores `schedule.generation` and `schedule.dueAt` alongside the session's reflection state. Older state can be read without the schedule fields. Repeat checks and engine restarts use the persisted value. The newest user turn clears its session's schedule. A changed assistant revision gets its own due time. A fresh check binds the journal revision and current policy before the model call and before durable publication. The current quiet hours and the 120-minute end of the eligibility window also apply.

`not_due` marks a scheduled revision before its due time. `delivery_pending` marks a durable intent whose outcome still needs to be established. A new intent uses the revision as its idempotency key. Repeated checks of a pending intent skip model work and delivery. System instructions and the bounded, escaped conversation travel in distinct model messages.

At the Core flip, the host must invoke the authorized path after recording the completed turn, check it every minute, and bind each check to the same owner, agent and workspace grant. Delivery composition must claim the idempotency key durably and use a receipt tied to the same generation. A pending intent with an unknown transport outcome requires reconciliation before retry. New activity and current routing authority are checked again at the delivery boundary.

### Daily compaction and conflict proposals (RY-B3)

The daily job takes candidates from the authorized agent's physical Lance generation. Its scan is scoped to agent, workspace, owner and the current ACL partition. It considers live, non-protected cards from the last 30 days. It groups identical normalized text across batch boundaries. Remaining rows can form similarity groups in batches of 50 at cosine 0.88 when the table's embedding identity is verified. The newest row anchors each group. Compatible rows may receive a merge suggestion from the configured merging route. Deterministic actions cover other cases. The proposal retains the source IDs, evidence state and validity bounds. Changes to those inputs, ownership or tombstones are checked before publication.

Native proposals and the compatible compaction cursor fields live below `_consolidation/<owner-binding>/.adaptive-learning`. The partition hash incorporates agent, workspace and owner. The job keeps the existing Node envelope fields in `merge-proposals.jsonl`. It advances the per-partition cursor after durable proposal publication and reuses matching exact candidates from the preceding page. A retry after publication recognizes the existing snapshots. Private output stays in the bound sink.

A configured host completion route can review up to 20 unresolved, explicitly owned conflict pairs at least seven days old. The job checks both current rows and the workspace log before model access and again before publication. `conflict-resolved.jsonl` keeps the original observation and unknown fields, the Node-compatible recommendation and a timestamp. Missing, stale or ambiguous observations remain pending in the source log. The Node resolver recognizes an exported native receipt when reopening the same synthetic observation. Appending a recommendation grants no authority to apply it.

### Where a new card comes from (RS2-7a)

Capture and reminders take the origin of a new card from the proved request alone (`recall::origin::CardOrigin`). The session key a caller sends with a turn is free text and is not read. `origin` follows the kind of chat: `dm` for a direct chat, `group` for a group or a channel, whatever the text of the turn looks like. The pinned Node capture looks for `:group:` in the session key and for group markers in the text; the Core sends `session:<id>`, so group cards were stored as `dm`. An inferred request leaves the origin empty.

A table with plugin columns also gets, as far as it has them, `sessionKey` in the form `agent:<agent>:<provider>:<account>:direct:<peer>` or `agent:<agent>:<provider>:<group|channel>:<peer>`, and in `sensitivity` with source `rules` the level of the plugin's rules for the card text. The key is written only if the read check finds the same chat in it; a peer with `:thread:` in it or an account named like a chat kind, for example, leaves it empty. How the account of a Matrix bot is written stands under RS2-12a. A level of the rules never lets a card leave its chat. A plugin's table gains no column.

The engine's own tables have three of these columns, `sessionKey`, `sensitivity` and `sensitivitySource` (RS2-7b). A new table has them from its first commit; an existing one gets them when a pool opens it for writing, private or shared, in every namespace that is written. Read-only opens and read-only namespaces change nothing. The step is one commit that changes the schema and no data file, so a large table costs what a small one does and a crash leaves all three columns or none. Of two writers one adds them and the other finds them. A table in Lance's first file format cannot take columns without data; it stays as it is, its new cards have no chat, and the log says so once per process.

Each of the three carries the field metadata `plur1bus.origin-columns = 1`. A table counts as the engine's own only if these are its only plugin columns and all three are marked. Everything else with a plugin column is a plugin's table and stays locked for reading. Columns that are there already are never marked. The exact set matters because a plugin that opens such a table appends the columns it misses and leaves the marks in place; from the first appended column on the table is a plugin's, and it can still be written.

NULL in `sessionKey` says that a card is older than the column. The engine never writes it: a card whose chat is not known gets an empty text, also one it dreams or imports. Rewrites, new versions, compaction and generation copies keep the difference. In `active` a card with an empty text counts as one of an unknown chat and stays back, and a NULL card is served as before the columns, until it is decided what old cards may do; `OriginFilter::applies_to_silent` is the one place. What `origin` says on such a card is not used, because group cards were stored as `dm`. Cards the pinned Node engine writes into such a table are NULL too.

To go back, stop the engine and drop the three columns, which again changes the schema alone. The table then has the 69 columns it had and an earlier engine reads and writes it; the stored chats are gone. If this engine opens the table for writing again later, it adds the columns anew and every card in it then counts as an old one, also those whose chat was known before. Without that step an earlier engine takes such a private table for a plugin's and refuses to read it, and refuses a shared one, and one a plugin has extended since, as corrupt. `import verify` lists the three columns under `columns.own`.

### What a derived card keeps of its chat (RS2-7c)

A new version of a card, from a correction, a safe update or a resolved conflict, stays in the chat of the old one, wherever it was made. Its level is empty when its text changed, unless a person set a strict one.

Two cards become one only if both were certainly made in the same chat, by the same reading of the key as in the check below. An unknown chat is never the same as another one. So **cards from before the origin columns (NULL) cannot be merged at all, not even with each other**, and neither can cards with an empty text, with a key that names no chat or contradicts `origin`, or a pair of which one lies in another table. A fact of the current request is folded into a card only in that card's chat. The refusal is `native-merge-chat-binding-mismatch`. It comes before the model is asked, is checked again before the receipt, and leaves the table without a commit. It holds in every mode of the origin check, `shadow` included, because a merged text cannot be taken apart again. A table without any origin column says nothing about its cards; merges there go on as before. No product path calls `NativeMerge`, `ConflictLedger` or `safe_update` today. Whoever connects them has to expect the refusal for all old cards, store the fact as a card of its own then, and pass an `origin` that fits the chat of the request.

The merged card keeps the chat and, if one of its sources is confidential or has a level that cannot be read, that level. Any milder level was given to another text and is left out.

A merge or conflict receipt that is already there is finished without that question, because an open one blocks every later merge. Its card names the chat only if both sources certainly share it, otherwise it gets the empty text; it keeps a strict level all the same, and counts as confidential if a source lies in another table.

A shared copy has the chat and the level of its original, whose text it has. The copy of an old card gets the empty text, never NULL, because a copy is a new card. The key names a peer or a group, and other people read the shared table: it is a note for the origin check and in no answer, refusal, event, log line or archive. Copies made before this keep the empty text. In `active` a copy with a chat is served in that chat only, to everybody who may read the shared table and asks there; whether sharing should let a card out of its chat is not decided.

### When a text counts as stored already (RS2-7d)

Capture drops a text whose vector is as near to an active card as `duplicateThreshold` asks. Such a card does not count if it was certainly made in another chat than the one that speaks: each chat keeps what was said in it, once. Both chats have to be known. A card without a chat, one from before the origin columns and a request without a proved chat count as before, so an old card does not make every text come twice. The role of the speaker is not compared. `recall::origin::elsewhere` is the one place that says when two chats are different. The direct chats of one person, such as the terminal and Telegram, are two chats there until the owner has decided otherwise.

One scan of the table finds the cards that are near enough, the nearest 640 at most, and reads only their ids and chats. In `active` the cards that remain are read whole. If none of 640 cards with the same text counts, the text is stored.

In `active` a card also counts only if the speaker's request could read it: alive, not forgotten, allowed by the ACL and kept by the origin check. What was just said can therefore always be found, and `skipped` does not tell of a card the speaker may not know. If the check cannot answer, the text is stored. **When a store is switched from `shadow` to `active`**, a text that `shadow` skipped because of a card without a chat cannot be found until it is said again.

A reminder is not asked about its chat, see the next section.

The normal store path finds duplicates by the same rule and proposes only cards for a merge that a fact of this request may be folded into. In `active` recall keeps the card of the asking chat of two that say nearly the same, wherever it ranked. `memory.propose` answers for a card that is held back as for one that does not exist, whatever text is proposed, and leaves no file, event or log line that a missing card would not leave.

### Reminders and whose they are

A reminder belongs to the person who made it. Capture stores agent, person and workspace with it, as with a card. Node stores no person, only the bare directory, and shows a due reminder to whoever asks first, in any chat. A request that proves no person makes no reminder; what was said is kept as a card.

A due reminder comes up in the `reminder` block of a recall by its person in a direct chat: never for somebody else, never in a group, never for a speaker nobody can name. The chat it was made in does not matter, also in `active`, because only the person who made it can see it there. This exemption is the block's alone. The card with the same text follows the origin check like any other.

A reminder comes up once. Recall marks it `presented` with `remindedAt`, as Node does, provided it is still as it was read. Recall does not wait for another change of the store: if the mark cannot be set at once, the reminder comes up again. A reminder shown while its webhook delivery is on the way counts as settled. If the webhook took the request and never answered, the job ends as `incomplete` with `reminder_delivery_unconfirmed` and does not send again; `reminder_status_write_failed` is left for a status that could not be written.

The key of a reminder is made of agent, directory, text and due time. The due time is in milliseconds, counted from when the text was said, so the key catches a turn that is captured again and hardly ever two requests for the same thing. It names no person, so capture also compares the person: the same reminder of two people is two.

**Reminders without a person** come from Node and from earlier versions of this engine. One that says in which direct chat it was made comes up in that chat, which only one person has. Any other is shown to nobody. It is not deleted either: `reminder-dispatch` reports the number as `withoutPerson`, and `plur1bus 1staid check` warns in the row `engine.reminders`. Assigning them to a person is not part of this. Node does not find reminders made by this engine after a change back, because it looks for the bare directory.

Neither engine runs `reminder-dispatch` on a schedule. Without it a reminder comes up the next time its person writes.

### Patterns and the voice, learned from several chats (RS2-7e)

A REM pattern is made of several cards. Where recall applies the origin check (`active`), it surfaces a pattern only if the check would keep every card in `memberIds`. A card that no table of the request has, or that the request may not read, counts as withheld. A withheld pattern is as good as absent: the next one takes its place, and neither the answer nor the trace shows it. If the cards of a pattern cannot be judged, that recall shows no pattern and serves its cards. `rem-dream` still makes patterns across chats.

A new Neo turn names its chat in `captureContext`: `chatKind` (`direct`, `group`, `channel`) and `chatKey`, the chat as a card stores it. Both come from the request the host proved, never from the session key of the caller. A chat that is not proved leaves no field, and no field means unknown. Older turns stay readable. Node has neither field.

`persona-evolve` learns from direct chats only, in both modes. A turn without `chatKind` does not count. The profile is `_reflection/<binding>/persona-voice-direct.json`. The one from before, `persona-voice.json`, was learned from all chats of the person. It is no longer written, the model does not see it, and in `active` recall does not speak it. In `shadow` both count as one profile: newer lines first, a line that is in both once, and together no more than `personaVoice.maxBullets`, for which the oldest earlier lines go first. Until something new is learned, the text is what it was. The new profile has a file of its own because an earlier build refuses a profile with a field it does not know.

`proactive-check`, `feedback-report` and `meta-reflect` read the turns of a person from all chats, and `rem-dream` writes one diary about the cards of all chats. Recall reads none of these files. Whoever delivers one of them to a chat needs the origin check first.

### Changing a card where it is seen (RS2-7f)

`memory.forget`, `memory.correct`, `memory.share` and the proposals look a card up with the same check as `memory.show`. **A person can forget each of their cards at least in the chat in which they see it**: with one setting for both, seeing and changing always have the same answer. A card that is held back is answered like one that does not exist (`not-found`), before anything is archived, recorded or written. A forget that was cut off goes on in the chat of its card. If a card cannot be judged, the change fails with `storage`, as `memory.show` does, because `not-found` would say that the card is gone.

`recall.contextWeighting.change` switches this alone; without it `mode` counts. `active` for seeing and `shadow` for changing lets a person forget a card by its ID in a chat that does not show it.

A proposal names the chat it was made in (`chatKey` and `chatOrigin` in its file, in no answer). In `active` it is known only there, and only while its card may be read there: elsewhere it is not listed, and `accept` and `reject` answer `not-found` without marking it `stale`. Its new text and its note were said in its own chat, so this also holds for a card that may be read in both. Two agents that work in one group know each other's proposals there, also when they use different bot accounts and belong to different people, because the key of a group names neither. Two direct chats are two chats, also those of one person with two agents: there, or with the proposal in a chat and the decision at the terminal, `active` lets nobody decide. That waits for the owner's answer whether the direct chats of one person count as one. `recall::origin::relation` asks that in one function, `one_chat`, for reading, changing, proposals, duplicates and merges alike. A proposal from before names no chat. Its text may come from a group, so in `active` it is held back everywhere, and it does not stand in the way of a new one. `plur1bus-engine proposals-without-chat --root <store base>` counts them, pending and resolved, before the switch.

Other ways out for the text of a card:

- `memory.promote` copies cards into `memory/KNOWLEDGE.md` of the workspace, which every chat reads. In `active` recall leaves out the copy of a card that the check withholds. What somebody wrote below the copy or elsewhere in the file stays.
- The Core exports an agent from `memory.list`, as the account `admin-export`, which is no chat. In `active` cards of chats are missing from that list, so it is marked `truncated`, and the Core refuses the export. `engine.status.degraded` says `memory:export-incomplete`. A list read by break-glass, as the account `breakglass`, is marked in the same way and says `memory:break-glass-incomplete`. The accounts grant nothing.
- `memory.state` counts all cards of the person, also those that are held back. A number is no text.
- `memory.curation.list` shows statements from the Neo turns of all chats of the person. It is not checked: the Core asks for it as the account `curation`, which is no chat either, so in `active` the list would always be empty.

### Which keys are one chat (RS2-12a)

A key keeps what the channel adapter or the host of the plugin wrote. Whether two keys name one chat is decided when they are read, by fixed rules for each channel (`recall::origin::channels`). So the rules hold for cards from before them, and no row is rewritten. The origin check, duplicates, proposals, merges, the chat of a Neo turn, reminders without a person and `origin-forecast` all use them. An id that does not match its pattern exactly is a chat of its own.

| Channel | The chat is the id without | `channel` and `group` with one id |
|---|---|---|
| Telegram | `:<message_thread_id>`, digits only, behind a numeric id. Replies in a group without topics have one too | two chats |
| Slack | `:<ts>`, as `1700000000.123456`, behind the id of a conversation | two chats: Slack does not document that its ids are unique |
| Matrix | `:$<event>` behind a room id. The port of the server stays | one chat: the id names the server that gave it |
| Discord | nothing. A thread has an id of its own and may be private, so it stays a chat of its own | one chat: Discord guarantees unique ids |
| Signal | the `uuid:` in front of a peer without a number | two chats |
| E-mail, Buzz and all others | nothing | two chats |

Whoever is in a group can read all its topics, so a card from one topic comes up in the others.

The account of a Matrix bot is a whole user id with colons in it, `@bot:example.org:8448`. In the key of a direct chat they are written as `%3a`, and a `%` as `%25`: `matrix:@bot%3aexample.org%3a8448:direct:<room>`. Before that such an account was refused, and cards from direct chats with a Matrix bot were stored without a chat. That cannot be made up for. An account with a colon on any other channel is still refused. The keys of all other channels are written as before.

### What the system may read, and where a dream promotes to (RS2-7g)

The Core asks as origin `system` where no person asks: dreams choose cards, an import looks for a card that is there already, learning compares the card a finding is about. It asks from an account in which nobody ever said anything, so with the origin check it would find nothing. **`memory.list`, `memory.show` and `memory.stats` therefore do not apply the check to `system`**; the rights of the agent stay as they are. Recall still answers `system` with nothing, and it can neither forget, correct, share nor propose. Only the Core sets the origin, a client cannot name it. Such an answer holds cards of all chats, so none of its text may get into a chat, into a file a chat can open or into a new card. `packages/core/test/engine/system-origin.test.ts` lists every place of the Core that names `system` and fails for a new one until somebody has checked that.

**Dreams** keep a hash, the ID and counters of the cards they list, and hand the chosen IDs to `memory.promote`. That copies their text into `memory/KNOWLEDGE.md` of the workspace. Recall checks every copy there, but the workspace is also open to the file tools of every chat. So where the check applies, `memory.promote` for `system` writes to the file of the person instead, `_knowledge/<person>/KNOWLEDGE.md` below the store base, which the file tools are denied:

- It is the file, the format, the locks and the daily limit (`schicht15.maxPromotionsPerRun`) of the scheduled `knowledge-update`. Both add to it, and neither writes a card twice.
- Recall reads it in direct chats of that person only and leaves out every copy whose card is forgotten, dead or held back in the asking chat, and every dream that told of something forgotten. Such a dream is not promoted either. What a dream promotes no longer comes up in a group.
- The Core names a terminal here, not a person. So the engine asks the host who the agent's owner is, as for `knowledge-update`, and only with the same consent. A card without a person, a card of somebody else and every card where the host names nobody is not promoted: it is answered with `scope-not-publishable`, which the dream counts as skipped and tries again the next time, and `knowledge:card-without-proved-person` is on record.
- `recall.contextWeighting.recall`, or else `mode`, decides, because recall is what reads the copy. In `shadow` everything goes to the workspace as before. A promotion asked for as `user` always does.

What was promoted into the workspace before stays there and stays open to the file tools. The file belongs to the user as well, so nothing moves or removes it by itself.

**`plur1bus-engine knowledge-to-person --home <Harness home>`** moves these copies to the file of their person. Without `--apply` it reads only and prints what it would do, as numbers. The home says where each agent works and under which key its cards are filed now. The key on a card can name a directory of another computer, so **`--root <store base>`** looks in the directories the cards name and only counts. It is meant for after the switch to `active`: in `shadow` the workspace is still where dreams write and recall reads. Stop the Harness before `--apply`. The command takes the locks of a promotion, but the file tools of a running agent do not know them.

A copy moves if it still is exactly what the promotion wrote below its marker, its card is alive and certainly the private card of one agent, one person and this workspace, and the forecast does not show the card in every chat. Everything else stays, and `stay` counts why:

| Field | Counts |
|---|---|
| `files`, `changedFiles` | `KNOWLEDGE.md` files found, and those that change |
| `workspacesWithoutFile`, `workspacesNotFound` | workspaces in which nothing was promoted, and those whose directory is not there |
| `agentsWithoutWorkspace` | the names of the agents without a directory. Empty with `--root`, which knows no agents |
| `copies` | sections that name a card |
| `moved`, `alreadyInPersonFile` | copies that go to the file of their person, and those it holds already. Both leave the workspace |
| `notesKept` | moved copies with something written by hand below. That stays, under a heading with the date alone |
| `stay.readInEveryChat` | recall shows the card in every chat, so its copy may lie there |
| `stay.withoutProvedPerson` | the card names nobody the Harness knows, or its rows disagree |
| `stay.cardGone` | the card is forgotten or dead, so nobody can tell whose it was. Recall leaves these copies out, the file tools do not. The copy of a forgotten card is only there until the engine has taken it out, or if somebody changed it |
| `stay.cardOfAnotherWorkspace` | the card is alive, but filed under another key than the workspace has now. `plur1bus memory workspace-key show` says which keys an agent has cards under |
| `stay.changedByHand`, `stay.withoutMarker` | the text is not the one that was promoted, or the marker is missing |
| `stay.personFileFull` | the file of the person would grow beyond 2 MiB, more than recall reads |
| `busyFiles` | files somebody else was writing to. Run it again |

The old files are kept first in `_knowledge-backup/<time>/` below the store base, one directory for each workspace with the place it came from in `place.json`. Then the file of the person is written, and last the one of the workspace. If the command is cut off, a copy can lie in both, and the next run finishes. The backup holds the text of the copies. The recovery pass takes the copy of a forgotten card out of it, but not one that somebody changed, and nothing removes the backup itself. So delete it when all is well.

**Before the switch to `active`**, `plur1bus-engine origin-forecast --root <store base>` says what would be left. It reads only, prints numbers only and asks the check itself:

| Field | Counts |
|---|---|
| `cards.total` | live cards of all agents, each once |
| `cards.madeIn` | the kind of chat they name, `unknownChat`, and `beforeOriginColumns` for older ones |
| `cards.readIn` | where they could be read: `everyChat`, `everyDirectChat` (a model judged them banal), `ownChatOnly`, `noChat` |
| `cardsWithoutPerson` | cards that name no person |
| `cardsUnderAccountName` | cards from a direct chat whose key has a name for the bot account where the Harness has the id of the bot, as the plugin's host writes it. No chat of the Harness is that one, also where `readIn` says `ownChatOnly`. Counted for Telegram, Discord, Slack, Signal and Matrix, whose ids have a form of their own |
| `accountNames` | for Telegram, the names that could be assigned to a bot and what that shows ("Account names of a plugin"): `names`, `cards` that recall would show in their direct chat with every name assigned, `assignedNames` and `assignedCards` with the file as it is, and `file` (`none`, `ok`, `unusable`) |
| `sharedCopies` | the same for the copies in shared tables, as an agent without the original sees them |
| `chats` | different chats in which a card would be kept |
| `promotedInWorkspace` | `KNOWLEDGE.md` files found, copies of cards in them, and those recall would not show in every chat (`notInEveryChat`) |
| `proposalsWithoutChat`, `remindersWithoutPerson` | as the commands of that name count them |

A card is judged as its own person would be answered. It takes all tables below the store base, also those of namespaces and generations the configuration does not read. Of the cards from `everyDirectChat` at most five come up in one answer. The workspace of a card is the directory its key names. If the workspace has moved since, its `KNOWLEDGE.md` is not found there and not counted, which `promotedInWorkspace.files` shows.

### Origin and confidentiality of recalled cards (RS2-3)

Recall, recall comparison, warm-up, `memory.list` and `memory.show` share one check, `recall::origin::OriginFilter`. It runs after lifecycle, row authorization and committed tombstones and can only take cards away. A card from the asking chat stays as it is. A card from another chat stays only if a model or a person judged it banal and neither the current rules nor an imported plugin verdict object. Such cards are ranked down (group card in a direct chat 0.85, another group 0.5, another direct chat or unknown origin 0.35) and at most five of them remain in one answer. In a group or channel, and where the asking chat is not known, a stored plugin judgment does not count, so only cards from that chat remain. In `active` a withheld card is treated as absent: recall, comparison and warm-up search on past it, in at most four rounds and up to 2000 rows (behind more withheld cards than that, cards of the asking chat can be missing), the time window of an "after the …" question opens at the nearest card the chat may read, and the decision trace does not count it. A card gets the strictest answer over all rows with its ID, live or not, in the private and shared tables of the request, and a shared copy that was judged `personal` or `confidential` holds back its original and the other copies of the same text in other chats. An imported verdict holds for every later version and shared copy of the card it names, along the predecessors and originals of all these rows; a chain that cannot be followed to its start, or is longer than 63 versions, keeps the card back while there are imported verdicts. `memory.show` answers a withheld card like an unknown ID, and `memory.stats` leaves it out. A judgment belongs to the text and summary it was made for: a correction, a patch or a write over the row clears `sensitivity` and `sensitivitySource`. A `personal` or `confidential` level that neither the rules nor a model set stays.

`recall.contextWeighting.mode` is `shadow` or `active`; `recall`, `warm`, `list`, `show` and `change` in the same object override it for one path, and comparison follows `recall`. `shadow` is the default: answers do not change, and one log line per request (`recall origin: …`) holds the path, the mode, the kind of chat and counts, without IDs, text or chat names. Where only the engine's own tables are asked, `shadow` does not read their origin columns, because that took 3.5 to 4.5 ms per recall in a release build; every card then counts as unjudged. `active` applies the check as soon as one private or shared table of the request has plugin columns, and then to all of them: a card that only tables without these columns hold has an unknown origin and stays back, and beside a plugin's table that includes the cards the engine's own tables hold from before their origin columns. Where only the engine's own tables are asked, the check applies to the cards written since they have the columns. Where no table has them nothing is applied. A shared table that is there and cannot be opened or read makes the request fail in `active`. There is no setting that turns the check off.

The read lock on tables with plugin columns (`native-recall-origin-unverified`) is separate, and neither mode opens it: these tables are refused before the check runs. The one word that opens it is `imported`, for recall alone (next section). A card on such a table that this engine corrected before a correction cleared the judgment can still carry `banal`/`llm` for a text nobody judged. Taking the table over (RS2-11) has to clear `banal` once on every row with a `previousVersion` before cards of other chats are ever served from it.

### Recall from tables a plugin wrote (RS2-11a)

`recall.contextWeighting.recall: "imported"` lets recall read tables with plugin columns in a proved direct chat, and serves the cards of that chat only. It is off unless an operator sets it. The value belongs to `recall`; `mode` and the other paths do not take it.

| Request | Answer with `imported` |
|---|---|
| no table with plugin columns, private or shared | as in `shadow` |
| such a table, a person writes in a proved direct chat | the cards of this chat |
| such a table, any other request: group, channel, chat not proved, background | refused as before (`native-recall-origin-unverified`) |
| warm-up, comparison, `memory.list`, `memory.show`, expanding a card, proposals, curation, `promote`, `share`, all jobs | refused as before |

**One place opens the lock**, `EngineStores::admit_recall`. It asks the check of this request (`OriginFilter::open_imported`), not the configuration, and hands the same check on to retrieval. `Store::origin_unverified_now` answers as before, so an entry that is added later is shut.

**What comes up in such a chat.**

- Cards certainly made in it: same provider, bot account and peer, with the rules above. Cards of other chats stay away whoever judged them, also those of the same person in another direct chat, and so do cards whose key is missing, contradicts `origin` or names the account by a name that nobody has assigned to this bot (next section).
- Patterns that rest on cards of this chat only, and lines of the learned voice profile that are known to come from it. The part of the voice that a person wrote stays.
- The reminders of the person who asks, wherever they made them.
- No knowledge file at all, neither `memory/KNOWLEDGE.md` nor the private one. A text without a card in it names no chat (the import puts the old `MEMORY.md` there), and a section with one is the copy of a card that the search finds itself.

The search for further cards ends at 2000 rows here too. A direct chat with few cards in a large table can therefore miss some. With `recall.hybridEnabled`, the word statistics count all rows of the table, so cards of other chats can change the order of the cards served, never which chat they come from.

Capture follows: beside such a table only a text this chat can find makes a new one a duplicate. Otherwise something said again in a direct chat would be dropped because a group has it, and recall would not find it.

**The deletion records have to be here first.** What was forgotten in the plugin stands in `_tombstones`, which the import leaves behind. The engine cannot see that they are missing: an agent that never forgot anything has no such file either. So `plur1bus import deletions` takes them over and says so in `<store base>/control/imported-deletions.json` ("Taken over deletions" below). Without it, or if it does not name every plugin's table of the request, or if the registries or imported verdicts hold less than it says, recall in that direct chat is refused with `native-recall-deletions-unverified`. The answer is kept until one of these files changes.

**Back:** set `recall` to `shadow` or remove it. Recall changes no card; reminders it has shown stay marked as shown.

### Account names of a plugin (RS2-12c)

The host of a plugin writes a direct chat as `agent:<agent>:telegram:<account name>:direct:<user id>`, where somebody chose the name in its configuration; without one it is `default`. The Harness has the id of the bot in that place. Nothing in a store says which name is which bot, so such a card is not in the chat of its person until somebody says so. `<store base>/control/chat-accounts.json` holds the answer:

```json
{"schemaVersion":1,"accounts":[{"channel":"telegram","name":"default","botId":"123456","recordedAt":1796083200000}]}
```

**The request is translated, never the card.** Where recall opens a plugin's table (`imported`), `OriginFilter::open_imported` reads the file and gives the asking chat the names of its bot. A card under such a name is then from this chat if it is a direct chat with the same user id. Everything else in the check stays: a contradicting `origin`, a copy from another chat and a deletion record still hold it back. Two cards are never compared by such names, and no other path reads the file. Capture follows recall: what a card under an assigned name says already is not stored again.

**It joins bots, never persons.** Telegram gives a user one id, which is the same for every bot and in a private chat also the id of the chat (<https://core.telegram.org/api/bots/ids>). The host writes that id into the key, so a wrong name can show a person at most what they themselves said to another bot. The bot may be a new one that the plugin never had. Two cases to know:

- With `identityLinks` the host writes a chosen name in place of the user id. Such a chat is assigned to nobody. If somebody chose the id of one person as the name for several, the plugin kept them as one person, and so does this.
- Only `session.dmScope: per-account-channel-peer` puts the account into every such key. At `main`, the default of the host, the key is `agent:<agent>:main`, which names neither bot nor person; only the chats of further accounts that no binding gives to an agent have the long form there. Cards without an account in their key stay back, and no assignment helps.

**Nothing is guessed.** Without the file no name stands for anything. The file counts as a whole or not at all: if it is damaged, of another version, a link, not this user's or open to others (Unix), names another channel, holds something that is no name or no bot id, or has two entries for one name, the cards stay back and the log says `chat-accounts-unusable`. A bot may have several names. A name that is itself a number of up to 20 digits is read as the id of a bot and cannot be assigned.

**The command** `plur1bus memory chat-account` writes it (`ops/chat_accounts.rs`; the CLI takes the locks of a restore, `plur1bus-engine chat-account` reads and writes).

- `show` lists the names in the direct chats of the store with their cards, chats and bot. If the direct chats of the store name only one bot id, it is suggested; nobody assigns it but the person who runs the command.
- `set --name <name> --bot <id>` and `clear [--name <name>]` show what would change. `--apply` does it, with the Core stopped. Only a name the store has can be set. `clear` without a name takes the file away, also a damaged one, and everything is as before.
- It prints names, bot ids and numbers. The audit log holds numbers only.

An import replaces the store with its `control/`, so the names have to be set again after it. A backup holds the file.

**Other channels** are not covered. Signal writes the same two things, a name and a person, but a phone number can pass to another person. On Discord, Slack and Matrix the host names the user and the Harness the room, so the account is not the only difference.

### Fixed workspace keys (Z1 to Z3)

An agent's workspace key is the real path of its directory. `<store base>/control/workspace-keys.json` fixes it, and the agent then keeps it in whatever directory it works. This is how cards, folders and settings filed under an old directory stay reachable after a move. The engine writes the key of each agent down by itself, before a move. A key from a store that was taken over is written by an operator with `plur1bus memory workspace-key` (below).

```json
{"schemaVersion":1,"agents":[
  {"agentId":"alpha","workspaceKey":"workspace-dir:v1:/old/place","source":"import","recordedAt":1796083200000,"sharedWith":["beta"]},
  {"agentId":"beta","workspaceKey":"workspace-dir:v1:/old/place","source":"import","recordedAt":1796083200000,"sharedWith":["alpha"]}]}
```

`source` is `recorded` (written by the engine, the agent's own key at that time) or `import` (given by an operator), `recordedAt` is in milliseconds. `sharedWith` may be left out. It lists every other agent with the same key, in each of their entries.

`RequestContext::build_bound` is the one place where a directory becomes a key, and there the entry takes the directory's place. Everything that compares, filters or names a folder by workspace takes the key from the context. A proved request may claim the fixed key or the directory the agent really works in; the engine resolves the claimed path itself, so a link or, where the file system ignores case, another spelling is the same directory. Any other claim is still `conflicting workspace identity`. One writer files by the bare path, as the pin does: the reminder. In another directory it uses the path in the fixed key.

**An entry with the key of the agent's own directory changes no byte** of keys, folder names or Neo ids, and neither does the lack of a file. Without a file the cost is one look whether it exists, about 0.5 µs per request context in a release build. With it, it is 14 µs, or 22 µs with ten entries. A recall builds 3 contexts and a capture 45. An older fault remains until the entry is there: if a Core is started past the CLI with a home typed in another spelling, on a file system that ignores case, it claims the typed one and the engine finds the one on the disk, and the request is refused.

**How a key is written down (`rpc/engine_keys.rs`).** A thread of its own does it, once per agent and process, behind the opening of the agent or its first turn. **The first thing that is stored for an agent waits for it**, so that no backup holds something whose key it does not name: two seconds at most, and never longer than half of the time the caller has left. After that the agent goes on as without the file, and the entry follows. This is so for captures, for memory operations, for jobs and for the mood that a recall notes beside its search, without which it does not end. Lists and statistics never wait, and what only asks makes no store for the key. Only the first write of an agent in a process can wait. An agent that has an entry waits for no search, and the later writes look into memory only and read no file. First the thread looks for something of this agent under another key: cards in its own tables and in the shared pools of workspaces, Neo journals and states of sessions, unfinished captures, plans (also those in `.native-waiting-plans`) and decisions, and capture switched off. If there is something, the agent has moved before. Then nothing is written, the agent goes on under its directory as before, and the log says `earlier-key-found`. Cards that name no workspace are no sign. The search may take ten seconds; opening an agent with 100,000 cards, searching them and writing the entry together took less than 0.1 s in a release build. If it runs out of time, nothing is written and the next start searches again (`search-incomplete`). Before the write, under `control/workspace-keys.lock`, the engine asks once more for the directory, and searches again if it has changed. If the write fails, everything goes on as without the file (`not-recorded`).

**Agents that work in one directory** share its key, as they always did. Their entries are written in one replacement of the file and name each other; if one of them has something under another key, none is written. A further agent that comes to work there is added in the same way, and it is served from its first request on. All that holds only while everyone with that key works in the directory and has a `recorded` entry. If one has moved away, a new agent in the old directory is refused, because the key belongs to those who left with it. The engine never adds a name to an entry with source `import`.

**A file that cannot be used refuses, and never falls back to the directory**, because rows would then be stored under the wrong key. That holds for every request of every agent that has a directory or claims a workspace, inferred ones too. The reasons on the wire are:

- `workspace-keys-unusable`: the file is gone although there was one, a link or not a regular file, another owner or a mode wider than `0600` (Unix), unreadable, larger than 1 MiB, not valid, an unknown `schemaVersion`, an agent listed twice, or one key for two agents that do not name each other. For one agent alone: its entry is gone or names another key than its note.
- `workspace-key-conflict`: the key is the directory of another agent. Both are refused, the one with the entry and the one in the directory. Agents with a `recorded` entry of their own may work in each other's directories.

The process log gets one `engine.status.degraded` record per category and minute, component `workspace-keys`, without a path or an agent.

**How a lost file is noticed.** For each entry it writes, the engine leaves a note with the key in `<store base>/_workspace-keys/<agent>.json`. The file is written first. An entry without a note gets one; a note without the file or its entry, or with another key, refuses. This also holds after a restart and after a restore from a backup without the file. A backup from before both counts as a first start, and the search finds out if it was restored elsewhere. Whoever edits the file by hand has to change the notes as well; `workspace-key` does both.

**Unfinished work that was begun under an earlier key** is not dropped as long as no entry says which key the agent keeps. It waits as during maintenance, and new turns go on. No attempt is counted, also not when the engine closes in the middle of one. After `workspace-key set` with that key the next start finishes it. If the agent is to keep the key of its directory, the earlier one has to be set first, because the command does not give up unfinished work (`captures-pending`); the message names it. The seven-day limit on retained text still applies.

**A backup holds both**, as parts of the store, and a restore replaces both, so that none of the replaced store is left beside them. Capture is not stopped for a backup, so the files are copied in an order: everything else first, then the notes, and `control/workspace-keys.json` last. Whatever was copied therefore finds its key in the copy. The other files in `control/` keep their place before the data: `workspace-policy.json`, because a newer one could allow more than the data it comes with, `reembedding-state.json`, because a newer one could name a generation that was not copied, and `imported-deletions.json`, because a newer one could vouch for deletion records that are not in the copy. For `chat-accounts.json` the place does not matter: it says nothing about the age of the data, and where an entry is missing the cards stay back. On another computer the home and with it every directory has another path. The agents then keep the keys of the old one, and their cards, journals and reminders are found as before.

To find a conflict the engine asks the Core for the directories of the other agents it knows, which are those the file names and those with a folder in the store or in one of its namespaces. It does so once per agent and version of the file and keeps only the good answer; if the Core does not answer, the request fails as for any other missing host answer. An agent that comes into the directory later is judged on its own request.

**What the engine found, for `1staid check` (`workspace_key/findings.rs`).** `control/workspace-keys-findings.json` holds agent, category and time of what the writing thread reports: `earlier-key-found`, `cards-under-the-directory`, `search-incomplete`, `not-recorded`. The file exists only while there is something to say. An agent that is looked at again, on the next start or by the command below, replaces what was said about it. No request reads the file. One that is damaged or of another version counts as empty and is replaced; one that cannot be written changes nothing else. `engine.status` does not carry it. `plur1bus-engine workspace-key check` puts it together with the state of file and notes for the row `engine.workspace-keys` ([`doctor.md`](doctor.md)); it opens no table.

**The operator's command (`workspace_key/`).** `plur1bus memory workspace-key show|set|clear|repair` works on the store without a Core. The CLI takes the locks of a restore and asks; `plur1bus-engine workspace-key`, a hidden subcommand, reads and writes. The steps from an import to the first start are in [`import.md`](import.md) 2.4.1.

- `show` lists for each agent the fixed key, the key of its directory and every other key the store has something of it under: private cards, reminders, shared cards, Neo journal lines, capture switched off. Unfinished captures and states of sessions are counted as well. Archived, superseded and deleted cards do not count, and a card that is in several generations counts once. It only reads and needs no lock.
- **Files kept for single persons hang on the key, too.** Their folder is named by a hash of agent, person and key: the knowledge file that recall reads (`_knowledge/`), the style profile (`_reflection/`, `persona-voice*.json`), skill proposals (`_skills/`), and in the agent's directory its mood towards the person (`.emotional-state-….json`). `show` counts them under each key, and `set` and `clear` say beforehand how many are no longer read. They are neither moved nor joined, and the former key brings them back. The hash cannot be read backwards, so they are found through the persons that cards and journals name; folders of anybody else are given as one number (`unassignedFolders`), also before a change, because the count may then be too low. Conversations that wait for their episode (`_post-turn/`) are counted as well and get none under another key. Not counted is what jobs keep for themselves and derive anew (`_consolidation/`, `_semantic/`, `_proactive/`, `_emotion_refine/`, reports in `_reflection/`). Private dream diaries hang on agent and person alone and are not affected.
- `set` takes only a key that `show` finds for the agent or for one of those named with `--share-with`. All of them get an entry with source `import` in one replacement of the file. Whoever has the key already must be named, and nobody who has another key is moved along.
- `clear` removes entry and note. Who shared the key keeps it, and its entry no longer names the agent. Then the directory decides again, and the next start searches as on a first one.
- `repair` brings file and notes in line. Without a usable file it builds one from the notes. An entry made that way has the source `import`, because the note does not say more and that is the stricter of the two, and agents whose notes name one key share it; the question names them. A file whose text is valid and only its rights are too wide is taken as it is, except for entries without a note. If file and note name different keys, `--from file` or `--from notes` has to say whom to believe. A note that cannot be read is written anew from the file; without an entry nobody can tell the key, and the agent stays refused until `clear`.
- `repair` does not wait for unfinished captures, because without a file none can be finished. What was captured under a key that is given up is dropped at the next start; the preview says for whom. It also ends when agents are still refused afterwards, and names them: `set` and `clear` need a file that can be used. From a usable file it shuts nobody out.
- A change by `set` or `clear` is refused if an agent would then be refused that is served today, or if one that is served today would lose recall to a shared table that a plugin wrote. An agent whose own table is refused already gets the key all the same.
- For `set` and `clear`, an agent that gets another key must have no unfinished capture (`_capture-admissions/`, prepared Neo plans, a decision that was cut off) that is bound to another key than the new one.
- Capture that is off for an agent stays off: if it is not off under the new key, the command switches it off there before it writes the key.
- Before writing, the key file, the notes and `workspace-policy.json` are copied to `backups/workspace-keys-<time>-<id>/`. The file is replaced first, then the notes. After an interruption in between the engine refuses the agent until the same command has run again; `clear` and the key in the note work as well.

A key contains a path and often the name of a person. Messages, the JSON document and the audit log name keys by an id, `wk-` and the first 12 hex digits of the SHA-256 of the key. The readable text adds the path only on a terminal.

**Capture while the file cannot be used.** Retained captures and prepared Neo plans wait as they do during maintenance: no attempt is counted, and after the repair the owner's next turn or the next start finishes them. The seven-day limit on retained text still applies. A new turn is not taken; the answer is `stored: 0` with the reason. `memory add` then keeps the text in the CLI's journal, which is replayed at the next Core start. A turn from a chat is only logged by the Core and does not become a memory later. No restart is needed after the repair.

**Capture switched off** (`control/workspace-policy.json`) is filed under the key. The Node engine does not know the fixed keys and files it under the directory. For an agent that keeps its key in another directory, off under either of the two is off, and switching sets both.

**Mood goes with the directory.** Its files lie in the directory of the agent (`.emotional-state-….json`, `.current-mood-….txt`). As long as no key is fixed, their name and the owner in them hold the real path. With a fixed key both hold agent, person and key alone (`ownership.version` 2), and a move with the directory changes nothing. If the agent works in another directory and the old one is left behind, its mood stays there and begins anew.

- *Files from before* are taken over once, with the first update under the fixed key. A file counts if its owner names this agent, this person and this key, whatever directory it names, and if it has the name that owner gives it. Of several the newest counts, by the time in the state and not by that of the file. New state and display file are written; every file from before stays where it is. The log says so (`mood`: `earlier-file-left` for further ones of the same person, `earlier-file-unreadable` for one that cannot be read).
- *Older identities* (`user:v1:`) share `.emotional-state.json`. It keeps its name, and only its owner is written anew.
- *A key file that cannot be used* refuses the request. Nothing is read, taken over or begun anew until it is repaired.
- *Two copies of a home* go on for themselves: a directory that a file names is never opened, only the one the agent works in. If two homes give the same agent the same directory and key, they share the mood as before, and the locks in `.mood-leases/` keep their updates apart.
- *After `clear`* the file from before counts again, until the key is written down anew. An engine from before this change does not see the new file and goes on with the old one.

**Neo goes on, too.** Its session state, retained captures and prepared Neo plans hang on the key and the ID of their root and go on ("A root is known by its ID"), also an episode that was open. Turns are not doubled, because their ids hang on the key. Nor are they told twice: which turns an episode tells is session state, but where that begins anew because its file is lost, the episodes themselves are asked. If the very same words are said again in the same session, no second episode is made of them.

**Changing to the Node engine and back.** While key and directory are the same, both engines file alike. After a move the Node engine files shared cards, journals and reminders under the directory, and this engine does not see them. It says so at the next opening of the agent (`cards-under-the-directory`) and joins nothing. `plur1bus config set engine.implementation` names these agents before it asks, and first those whose capture is off under the key only, because the Node engine would capture again. The web interface and a change by hand say nothing; there `1staid check` does, also with the Node engine selected.

The Node engine knows one mood per directory, for all persons: `.emotional-state.json` and `.current-mood.txt`, without an owner. It does not see the files per person. It begins with what `.emotional-state.json` holds, also if this engine wrote it for an older identity, or anew, and overwrites it. Back in this engine every person goes on from their own file as it was before the change; the mood of the Node engine is taken for nobody. An older identity, whose mood lies in that one file, gets none until the file is moved away.

**The read lock comes first.** With the old key a shared folder that a plugin wrote is reachable again. While `native-recall-origin-unverified` stands, that refuses recall, listing and show for every agent with this key, also for one whose own table is clean and who was served before the entry. Capture goes on. `imported` opens only recall in direct chats. So do not give an agent the key of a plugin's workspace if it has to be served elsewhere too.

### Taken over deletions

An import takes over the tables of a plugin store and nothing beside them. What the plugin knows of forgotten and of private cards comes with `plur1bus import deletions` (`ops/import_deletions.rs`; for users: `docs/import.md` 10.8). Until then nobody can say whether a card in such a table was forgotten.

**The proof** is `<store>/control/imported-deletions.json`, mode `0600`, no link, written last:

```json
{"schemaVersion":1,"at":1796169600000,"tables":["agent-alpha",".plur1bus-shared/workspaces/w-1f"],
 "deletions":[{"agentId":"agent-alpha","rows":12}],"verdictLines":3}
```

- `tables`: the directories of the tables it speaks for, relative to the store, as in the flat layout. A table below `generations/<g>/` is the same table embedded anew: the part behind that counts.
- `deletions`: for each agent, how many different `tombstoneId` the rows with `"adopted":1` in `_tombstones/<agent>.jsonl` have. There is always at least one: the move writes a row with `sourceOp: "import-receipt"` and the status `failed`, which hides nothing.
- `verdictLines`: how many lines that are not empty `_sensitivity/verdicts.jsonl` has.

**It holds** only if the file can be read, is this user's and open to nobody else (Unix), has this version, names the table, and at least as many rows and lines are there as it says. More is fine: records are only ever added. Otherwise the deletions of the table are not proved, and a reader that needs the proof refuses. Recall and `import verify` ask the same function (`store/imported_deletions.rs`). A proof that cannot be used is written anew by the next `import deletions --apply`.

- *Backup and copy.* The records lie beside the store. Whoever copies only the store, or records from before the proof, has a proof without its rows, and it does not hold.
- *Another import* replaces the store as a whole, and the proof goes with the old one. Taking an import back removes the store or brings the old one back with its own proof. The import for Hermes copies the whole directory, also a `control/` in it. A proof from there does not hold, because the rows it counts, at least the receipt, are not here.
- *Later lines.* What the engine makes up for in a record is one more line of the same deletion. It keeps the mark and the id, so the number stays.
- *Not noticed:* somebody replaces the directory of a single table by hand.

**What is taken over.** The records beside the old store, and those inside it from when one of its directories was the store itself. The last committed record of each deletion goes in, unchanged but for the mark. In doubt it stays forgotten: an attempt without an end counts as committed. One that failed is left out, because its card was left there on purpose.

- *Fingerprints.* 7.18.4 takes the fingerprint of the whole text of a group message, 7.29.3 leaves out the line with the speaker. If the card is still in a table, both are recorded. If not, a text with such a line is also compared without it.
- *Workspaces and persons.* The plugin names both otherwise (`workspace:v1:`, `user:v1:`), and a fixed workspace key settles only one of them. A record with the mark therefore holds for every request of the same kind (private, workspace, person) to that agent, with a fixed key or without.
- *Verdicts.* Only `personal` and `confidential` go in, and only where they are stricter than what is there. A level that cannot be read counts as `confidential`. A `banal` is left out; it would release nothing here anyway.

**Limits.** If a card is gone from every table and 7.18.4 recorded it with its speaker, the same words without that line can become a card again. Old light dreams and other things the plugin made of a forgotten card are not looked for; native recall shows none of the plugin's dreams. Copies the plugin promoted into `KNOWLEDGE.md` do go, with the next recovery pass ("What was promoted from the card").

### A root is known by its ID

Plans, checkpoints and open captures are only good for the store they were written in. They used to say so with the path, the device and the inode of the workspace and of the root. A backup that is restored, a copy on a new disk and a moved home have others. Then Neo refused its own files for good: turns were stored as cards, but no journal line, no episode and no embedding was written any more, and nobody was told. A capture that was open when the backup was made was dropped.

**Now** each of the two roots, `_neo` and `_capture-admissions`, has a random ID in `root-id.json`. A file names the agent, the person, the workspace key and that ID. The ID is copied with the root, so a copy goes on where the original stopped. `workspaces/` out of another root has another ID and is refused as before. The file name hashes agent, person and key without the ID, so that a file of another root is found and refused, not overlooked.

**Within a process nothing changes.** The held directories are still compared by device and inode at every step, and an open store remembers the workspace directories it has seen. One that is replaced is refused until the engine starts anew.

**Files from before the ID** are taken over once, when a root gets its ID: `_neo` when the engine starts, `_capture-admissions` with the first capture or before its first records are read. The owner in the file, its name and its directory have to fit together. Files of one owner from several paths become one: of each session the furthest checkpoint, and every open capture and episode plan one after the other. An episode plan was made for one checkpoint; one that waits adds what it has to the checkpoint it finds, and one whose messages are told already is dropped. If its episode went on elsewhere meanwhile, it is given up (`earlier-plan-superseded`). Of several open embedding plans the one goes on that fits the vector file; what the others had is still pending in the queue and is embedded again. A file that cannot be read or does not fit stays where it is (`earlier-file-left`); if it is the caller's own checkpoint, the session is refused instead of beginning at zero. New files are written before the old ones go, and `adopting` stays true until all are done, so a takeover that is cut off is finished under the same ID. Once a root has an ID, no file without one is taken over. An old backup replaces the whole root, has no ID, and is taken over anew.

**A lost or damaged ID** refuses all work on that root and is reported (`root-id`: `root-id-missing`, `root-id-damaged`). The engine never writes a new one beside files that name another, because that would cut them off. Open plans and captures wait, and no attempt is counted. To repair it, stop the Core and put `root-id.json` back from the backup. Without one the ID stands in every file that names it, as `neoRootId` or `rootId`: write `{"version":1,"id":"<that ID>","adopting":false}` with mode `0600`.

**What was forgotten meanwhile stays forgotten.** A plan or a capture that waited asks the tombstones before it writes, also those that a restore added. Journal rows of a forgotten message and their queue entries are left out; an embedding plan that has one is given up and the rest is embedded again. An episode plan that has one is made again from its other messages, for the checkpoint that there is then.

**Not covered.** The directory of an agent may be deleted and made anew under the same path; its old checkpoint then goes on, like its cards and journals, which hang on the key as well. Two copies of one home have the same ID, which does no harm while each runs for itself. A version of the engine from before the ID does not see the new files: it begins its sessions at zero and does not embed. What it writes is not taken over afterwards. The receipt of a job-ledger migration still names inodes; it only exists while the migration runs and is in no backup. Merges, inserts, duplicates, interferences and confirmed conflicts are not connected to the running engine. A receipt of theirs from before the ID is skipped and keeps nobody waiting; what they need before they are connected stands at `NativeMerge`, `NativeInterference` and `ConflictLedger`.
