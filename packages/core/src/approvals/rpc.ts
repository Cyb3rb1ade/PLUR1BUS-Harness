// D109 §5/§6: approval.list | get | decide | cancel | verify | audit, and (through buildGrantMethods) grant.list | get | create | revoke: the
// methods of the permission model. All of them are for a person only (the RBAC guard says so by `humanOnly`; `callerOf` says it again).
//
//  - The person, `createdBy` and the surface level of a decision come from the authenticated connection (`deps.principalOf`,
//    `deps.surfaceOf`), never from params. The nonce of a request never leaves the core: a session decides with `decideForSession`; a
//    nonce in the params is only compared (a channel relay holds one), never returned.
//  - A request of another person is invisible: E_NOT_FOUND, exactly like an unknown id.
//  - Refusals: E_DENIED reason approval-mismatch | approval-used | approval-expired | surface-untrusted | policy-never | agent-principal;
//    E_INVALID_PARAMS reason scope-unavailable | bad-cursor | ceiling-exceeded | invalid-grant; E_CONFLICT reason not-pending (cancel).
import type {
  ApprovalAuditParams, ApprovalCancelParams, ApprovalDecideParams, ApprovalDecideResult, ApprovalGetParams, ApprovalListParams, ApprovalRecord, ApprovalVerifyResult,
} from "@plur1bus/rpc-schema";
import { createHash } from "node:crypto";
import { buildGrantMethods } from "../grants/rpc.ts";
import { surfaceMayDecide, type GrantScope } from "../policy/index.ts";
import { RpcError } from "../rpc/errors.ts";
import type { CallContext, Handler } from "../rpc/server.ts";
import { grantRecordOf, page, approvalRecordOf, iso } from "./wire.ts";
import { guarded, operationAttester, type ApprovalMethodDeps, type Caller, type PermissionHandles } from "./rpc-common.ts";
import type { ApprovalView } from "./service.ts";

export type { ApprovalMethodDeps, PermissionHandles } from "./rpc-common.ts";

export const APPROVAL_METHODS = [
  "grant.list", "grant.get", "grant.create", "grant.revoke", "approval.list", "approval.get", "approval.verify", "approval.audit", "approval.decide", "approval.cancel",
] as const;
export type ApprovalMethodName = (typeof APPROVAL_METHODS)[number];

const notFound = (id: string): RpcError => new RpcError("E_NOT_FOUND", `no approval request ${String(id).slice(0, 64)}`);

const SCOPE_WORDS: Record<GrantScope, string> = {
  once: "one time only", task: "for this task", session: "for this session", always: "until revoked (at most 90 days unused)",
};
const printable = (v: string): string => v.replace(/[^\x20-\x7e]/g, "?").slice(0, 64);

/** What one OS confirmation covers: the concrete approval (request, action, capability, scope and so duration, agent, person). Nothing else. */
function attestationHash(v: ApprovalView, scope: GrantScope, delegable: boolean): string {
  return createHash("sha256").update(JSON.stringify(["plur1bus.attest/1", v.id, v.actionHash, v.capability, scope, delegable, v.subject.kind, v.subject.id, v.principal])).digest("hex");
}

export function buildApprovalMethods(d: ApprovalMethodDeps): Record<ApprovalMethodName, Handler> {
  const guard = guarded(d);
  // One dialog per request at a time: a second decision of the same request must not queue another OS prompt.
  const asking = new Set<string>();
  type Confirmation = NonNullable<ApprovalRecord["osConfirmation"]>;
  const confirmations = new Map<string, Confirmation>();
  const platform = (method: string): NonNullable<Confirmation["platform"]> => ({ "touch-id": "touchid", touchid: "touchid", "windows-hello": "windows_hello", uac: "uac", polkit: "polkit" }[method] as NonNullable<Confirmation["platform"]> | undefined) ?? "other";
  const requires = (v: ApprovalView, c: Caller): boolean => !!(c.surface === 1 && v.risk && v.flags && !surfaceMayDecide({ capability: v.capability, risk: v.risk as never, flags: v.flags as never }, 1, "once"));
  const mapped = (v: ApprovalView, c: Caller): ApprovalRecord => {
    const record = approvalRecordOf(v);
    const known = confirmations.get(v.id);
    if (v.status === "pending" && c.surface >= 2) record.osConfirmation = { required: false, status: "not_required" };
    else if (known) record.osConfirmation = { ...known };
    else if (v.status === "pending") record.osConfirmation = { required: requires(v, c), status: requires(v, c) ? "pending" : "not_required" };
    return record;
  };
  const change = (v: ApprovalView, status: Confirmation["status"], method?: string): void => {
    confirmations.set(v.id, { required: status !== "not_required", status, ...(method ? { platform: platform(method) } : confirmations.get(v.id)?.platform ? { platform: confirmations.get(v.id)!.platform! } : {}), updatedAt: new Date(d.clock()).toISOString() });
    if (confirmations.size > 1000) confirmations.delete(confirmations.keys().next().value!);
    d.notify?.confirmationChanged?.({ ...approvalRecordOf(v), osConfirmation: confirmations.get(v.id)! });
  };
  const unavailable = (): RpcError => new RpcError("E_NOT_AVAILABLE", "no OS confirmation is available here; this connection can decide low-risk requests only", { reason: "attestation-unavailable" });

  /** Issue #192: does this decision need, and may it get, one OS confirmation? `attested` is the surface-2 lift for exactly this call. */
  async function liftWithAttestation(p: ApprovalDecideParams, c: Caller, h: PermissionHandles, ctx: CallContext): Promise<{ attestedVia: string } | undefined> {
    if (p.decision !== "approve" || p.nonce !== undefined || c.surface !== 1) return undefined; // a relayed (nonce) decision never opens a host dialog
    const view = h.service.get(p.id, c.person);
    if (!view || view.status !== "pending" || view.risk === undefined || view.flags === undefined) return undefined;
    const scope: GrantScope = p.scope ?? "once";
    const req = { capability: view.capability, risk: view.risk as never, flags: view.flags as never };
    if (surfaceMayDecide(req, 1, scope) || !surfaceMayDecide(req, 2, scope)) return undefined; // T1 suffices, or even T2 would not (T3 needs the embedder's attestation)
    if (d.requireOsConfirmation?.() === false) return undefined; // disable the lift; the existing surface refusal still applies
    const attester = operationAttester(d, "approval.decide", c, ctx);
    if (!attester) return undefined; // no attestation wired in at all (an embedder that never asked for it): the D109 refusal stands unchanged
    if (asking.has(p.id)) throw new RpcError("E_CONFLICT", "another decision of this request is waiting for its OS confirmation", { reason: "attestation-in-progress" });
    const input = {
      actionHash: attestationHash(view, scope, p.delegable === true), person: c.person, requestId: view.id, agentId: view.subject.id, scope,
      text: `Allow agent "${printable(view.subject.id)}" to use ${printable(view.capability)}${view.tool ? ` via ${printable(view.tool)}` : ""} ${SCOPE_WORDS[scope]}${p.delegable === true ? ", also for the helpers it starts" : ""}`,
    };
    if (p.attest !== true) {
      const probe = await attester.probe(input);
      if (!probe.available) { change(view, "failed"); throw unavailable(); }
      change(view, "pending", probe.method);
      throw new RpcError("E_APPROVAL_REQUIRED", `this decision needs one confirmation by the operating system (${probe.method})`, { reason: "attestation-required", detail: probe.method });
    }
    asking.add(p.id);
    change(view, "pending");
    try {
      const r = await attester.attest(input);
      if (!r.ok) {
        change(view, r.reason === "cancelled" ? "denied" : "failed");
        if (r.reason === "unavailable") throw unavailable();
        throw new RpcError("E_DENIED", `the OS confirmation did not happen: ${r.reason}`, { reason: "attestation-failed", detail: r.reason });
      }
      change(view, "confirmed", r.method);
      return { attestedVia: `attested:${r.method}` };
    } finally { asking.delete(p.id); }
  }

  const record = (h: PermissionHandles, c: Caller, id: string): ApprovalRecord => {
    const v = h.service.get(id, c.person);
    if (!v) throw notFound(id);
    return mapped(v, c);
  };

  return {
    ...buildGrantMethods(d),

    "approval.list": guard("approval.list", async (p: ApprovalListParams = {}, c: Caller, h) => {
      const views = h.service.list({ principal: c.person, ...(p.status !== undefined ? { status: p.status } : {}) })
        .filter((v) => p.agent === undefined || v.subject.id === p.agent);
      const out = page("a", views, { filter: { agent: p.agent, status: p.status }, ...(p.limit !== undefined ? { limit: p.limit } : {}), ...(p.cursor !== undefined ? { cursor: p.cursor } : {}) });
      return { approvals: out.items.map(v => mapped(v, c)), ...(out.nextCursor ? { nextCursor: out.nextCursor } : {}) };
    }),

    "approval.get": guard("approval.get", async (p: ApprovalGetParams, c: Caller, h) => record(h, c, p.id)),

    "approval.decide": guard("approval.decide", async (p: ApprovalDecideParams, c: Caller, h, ctx): Promise<ApprovalDecideResult> => {
      if (!h.service.get(p.id, c.person)) throw notFound(p.id);
      const lift = await liftWithAttestation(p, c, h, ctx);
      if (lift && d.nativeAttester) {
        ctx.signal.throwIfAborted();
        const latest = await d.principalOf(ctx, "approval.decide", p);
        if (!latest || !operationAttester(d, "approval.decide", { ...c, principal: latest }, ctx)) throw unavailable();
      }
      const input = {
        requestId: p.id, decision: p.decision, person: c.person, surface: lift ? (2 as const) : c.surface,
        ...(p.scope !== undefined ? { scope: p.scope } : {}), ...(p.delegable === true ? { delegable: true } : {}),
        ...(lift ? { attestedVia: lift.attestedVia } : {}),
      };
      const res = p.nonce !== undefined ? h.service.decide({ ...input, nonce: p.nonce }) : h.service.decideForSession(input);
      if (!res.ok) {
        if (res.reason === "scope-unavailable") throw new RpcError("E_INVALID_PARAMS", "that scope is not available for this request", { reason: "scope-unavailable", detail: "scope" });
        throw new RpcError("E_DENIED", `the decision was refused: ${res.reason}`, { reason: res.reason });
      }
      if (p.decision === "approve" && !lift && confirmations.has(p.id)) {
        const view = h.service.get(p.id, c.person);
        if (view) change(view, "not_required");
      }
      const approval = record(h, c, p.id);
      const first = res.scope !== undefined && res.scope !== "once" ? res.grantIds[0] : undefined;
      const view = first !== undefined ? h.grants.inspect({ person: c.person }).find((v) => v.grant.id === first) : undefined;
      return { approval, grant: view ? grantRecordOf(view.grant, view.state) : null };
    }),

    "approval.cancel": guard("approval.cancel", async (p: ApprovalCancelParams, c: Caller, h) => {
      if (!h.service.get(p.id, c.person)) throw notFound(p.id);
      const res = h.service.cancel({ requestId: p.id, person: c.person });
      if (!res.ok) throw new RpcError("E_CONFLICT", "the request is no longer pending", { reason: "not-pending" });
      return record(h, c, p.id);
    }),

    "approval.verify": guard("approval.verify", async (_p: unknown, _c: Caller, h): Promise<ApprovalVerifyResult> => {
      const v = h.service.verify();
      // A broken chain is a finding. It has no trustworthy head to pin, so `head` is null then.
      const signatures = v.signatures;
      return v.ok
        ? { ok: true, entries: v.entries, head: v.head, signatures }
        : { ok: false, entries: v.entries, head: null, brokenAt: v.brokenAt, reason: v.reason, signatures };
    }),

    "approval.audit": guard("approval.audit", async (p: ApprovalAuditParams = {}, c: Caller, h) => {
      const byId = new Map(h.grants.inspect({}).map((v) => [v.grant.id, v.grant]));
      const rows = [];
      for (const e of h.grants.chainEntries()) {
        if (!e.kind.startsWith("approval.") && !e.kind.startsWith("grant.")) continue;
        const who = personOfPayload(e.payload, e.refId, byId);
        if (who !== c.person) continue;
        const capability = capabilityOfPayload(e.payload, e.refId, byId);
        rows.push({
          seq: e.seq, ts: iso(e.ts), kind: e.kind, refId: e.refId, createdAt: e.ts, id: String(e.seq),
          ...(capability ? { capability } : {}), ...(who ? { person: who } : {}),
        });
      }
      const out = page("a", rows, { filter: {}, ...(p.limit !== undefined ? { limit: p.limit } : {}), ...(p.cursor !== undefined ? { cursor: p.cursor } : {}) });
      return {
        entries: out.items.map(({ seq, ts, kind, refId, capability, person }) => ({
          seq, ts, kind, refId, ...(capability !== undefined ? { capability } : {}), ...(person !== undefined ? { person } : {}),
        })),
        ...(out.nextCursor ? { nextCursor: out.nextCursor } : {}),
      };
    }),
  };
}

function personOfPayload(payload: string, refId: string, byId: Map<string, { person: string }>): string | undefined {
  try {
    const p = JSON.parse(payload) as Record<string, unknown>;
    if (typeof p.person === "string") return p.person;
    const bound = p.bound as { principal?: unknown } | undefined;
    if (typeof bound?.principal === "string") return bound.principal;
    const def = p.def as { person?: unknown } | undefined;
    if (typeof def?.person === "string") return def.person;
  } catch { /* a malformed payload is omitted */ }
  return byId.get(refId)?.person;
}

function capabilityOfPayload(payload: string, refId: string, byId: Map<string, { capability: string }>): string | undefined {
  try {
    const p = JSON.parse(payload) as Record<string, unknown>;
    if (typeof p.capability === "string") return p.capability;
    const def = p.def as { capability?: unknown } | undefined;
    if (typeof def?.capability === "string") return def.capability;
  } catch { /* omitted */ }
  return byId.get(refId)?.capability;
}
