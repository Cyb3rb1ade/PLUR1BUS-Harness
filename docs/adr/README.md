# Architecture Decision Records

One file per decision: `ADR-NNN-<slug>.md`. Status flow: Proposed → Accepted (by the owner, Christian) → Superseded/Deprecated. All eleven Phase 0 ADRs were **Accepted** by the owner on 2026-09-22 (`docs/phase0/decisions-for-owner.md`, "Owner answers 2026-09-22"); ADR-003, ADR-005 and ADR-009 carry owner amendments D14, D12–D13 and D15 respectively. ADR-012 and ADR-013 record the owner decisions of 2026-09-24 for milestone M1b-2a (D1–D20 in `docs/superpowers/specs/2026-09-24-m1b-2a-core-daemon-cli-design.md` §2) together with the implementation rulings of plan H1 (2026-09-25); ADR-012 amends ADR-001.

Rules (from `docs/phase0/brief.md`):
- Every factual claim about a provider, protocol, SDK, binary or PLUR1BUS internal carries a source: URL with check date, or `file:line @ commit`. Research notes live in `docs/phase0/research/`; cite them by section, and cite the primary source they cite.
- If evidence contradicts the brief, the ADR says so in a **"Conflicts with the brief"** section with options — it never deviates silently.
- Options are named and compared; the recommendation is explicit; consequences include what becomes harder.
- No code beyond identifiers and interface sketches.

## Template

```markdown
# ADR-NNN: Title

**Status:** Proposed · **Date:** YYYY-MM-DD · **Deciders:** Christian (owner) · **Inputs:** docs/phase0/research/<file>.md §…

## Context
What is the situation, which forces and constraints from the brief apply, what the research found (with sources).

## Decision
The recommendation, stated in one paragraph, then the details.

## Options considered
### Option A: Name
| Dimension | Assessment |
|---|---|
| Complexity | Low/Med/High |
| Fit with brief D1–D11 | … |
| Cross-platform risk | … |
| Maintenance burden | … |
| Latency / token cost | … |
**Pros:** … **Cons:** …
### Option B: …

## Trade-off analysis
## Consequences
- Easier: …
- Harder: …
- Revisit when: …

## Conflicts with the brief
(only if any) Finding · Source · Options · Recommended resolution

## Open questions for the owner
## Action items
1. [ ] …
```

## Index

| ADR | Title | File | Status | Summary |
|-----|-------|------|--------|---------|
| 001 | Base architecture: TypeScript monorepo (Variant B) vs Hermes distribution (Variant A) | `ADR-001-base-architecture.md` | Accepted | Chooses a TypeScript monorepo as the harness architecture instead of distributing through Hermes. |
| 002 | PLUR1BUS engine extraction and the harness as native host | `ADR-002-plur1bus-engine-and-host.md` | Accepted | Separates the PLUR1BUS memory engine from a native harness that owns host integration. |
| 003 | Agent model, collaboration, group vs 1:1 behaviour | `ADR-003-agent-model-and-collaboration.md` | Accepted | Defines agent identity and how agents collaborate in group and one-to-one conversations. |
| 004 | Harness API and web UI | `ADR-004-harness-api-and-web-ui.md` | Accepted | Establishes the harness API and web UI as the user-facing integration surface. |
| 005 | Authentication policy and secret storage | `ADR-005-auth-policy-and-secrets.md` | Accepted | Sets authentication policy and the handling and storage of credentials and secrets. |
| 006 | Embedding and reranking service | `ADR-006-embedding-and-reranking.md` | Accepted | Defines the embedding and reranking service boundary and its licensing constraints. |
| 007 | Users, roles, identity linking | `ADR-007-users-roles-identity.md` | Accepted | Defines user roles and how identities are linked across channels. |
| 008 | Protocols — MCP, ACP, A2A | `ADR-008-protocols-mcp-acp-a2a.md` | Accepted | Specifies the harness's approach to MCP, ACP, and A2A protocol support. |
| 009 | Dreaming scheduler | `ADR-009-dreaming-scheduler.md` | Accepted | Assigns scheduled dreaming and its execution policy to the harness's scheduler. |
| 010 | Latency and caching | `ADR-010-latency-and-caching.md` | Accepted | Sets latency targets and caching strategies for responsive operation. |
| 011 | External coding agents | `ADR-011-external-coding-agents.md` | Accepted | Defines how external coding agents connect through supported agent interfaces. |
| 012 | Process model, languages, RPC contract and the core lock (amends ADR-001's single-stack wording) | `ADR-012-process-model-and-languages.md` | Accepted | Defines process boundaries, implementation languages, RPC contracts, and core locking. |
| 013 | Configuration and restart classes | `ADR-013-configuration-and-restart-classes.md` | Accepted | Defines configuration ownership and which changes require process restarts. |
| 014 | MCP host adapter and trust-routing provenance (D17, D19) | `ADR-014-mcp-host-adapter.md` | Proposed | Proposes an MCP host adapter with provenance-aware trust routing. |
| 015 | Decision service | `ADR-015-decision-service.md` | Proposed | Defines three primitives, Core client/module boundary, backend eligibility, deadlines, calibration, trace and privacy (D18/D70). |
| 016 | API stability and versioning | `ADR-016-api-stability-and-versioning.md` | Accepted | Defines API stability levels, compatibility expectations, and versioning policy. |
| 017 | Media generation and editing | `ADR-017-media.md` | Accepted | Image generation and editing for v0.1, video for v0.2, provider-neutral library, RPC and CLI. |
| 019 | Rust for new components, and the core's strangler path to Rust | `ADR-019-rust-new-components-and-core-strangler.md` | Accepted | New components in Rust; the TypeScript core moves to Rust before 0.1 (Phase 4); no TypeScript fixes (D129). |
| 020 | Code Mode for third-party tools is shelved | `ADR-020-code-mode-shelved.md` | Proposed | Measured before building: the frozen offer with `tool.invoke` (D120 H2-4) comes first; lists the threat model, the checked rulings and what would reopen Code Mode. |

ADR-018 is reserved for the Rust engine (RE-11 T5).

## Open-question numbering

Canonical numbering for owner questions is **`docs/assumptions.md` Q1–Q11** (Q1–Q5 follow the original commission §13; Q6+ were added on 2026-09-22). An ADR that also numbers its *own* open questions (ADR-001, ADR-002, ADR-009, ADR-010 …) numbers them locally and says so; a reference to a canonical question always cites `docs/assumptions.md`. The Phase-0 review consolidates both sets in `docs/phase0/decisions-for-owner.md`.
