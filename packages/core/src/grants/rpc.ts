// D109 §4: grant.list | grant.get | grant.create | grant.revoke. A grant belongs to the calling person: the person, `createdBy` and the surface level
// come from the authenticated connection (see `callerOf`), never from params. The store enforces the ceiling and the minimum surface of
// the capability; this file adds the wire mapping, the "never" classes, the agent check and the surface a grant of that scope needs.
import { createHash, randomUUID } from "node:crypto";
import { isEngineJobId } from "@plur1bus/rpc-schema";
import type { GrantCreateParams, GrantGetParams, GrantListParams, GrantMatch, GrantRecord, GrantRevokeParams } from "@plur1bus/rpc-schema";
import { guarded, operationAttester, type ApprovalMethodDeps, type Caller, type PermissionHandles } from "../approvals/rpc-common.ts";
import { grantRecordOf, page, parseIso } from "../approvals/wire.ts";
import { CAPABILITIES, maxScopeFor, requiredSurface, scopeRank, type CallFlags, type GrantScope } from "../policy/index.ts";
import { authorize } from "../rbac/authorize.ts";
import type { SurfaceTrustLevel } from "../rbac/surface.ts";
import type { Handler } from "../rpc/server.ts";
import { RpcError } from "../rpc/errors.ts";
import { GrantError, type CreateGrantInput, type GrantState, type StoredGrant } from "./store.ts";

const invalid = (reason: string, detail: string, message: string): RpcError => new RpcError("E_INVALID_PARAMS", message, { reason, detail });

function matchOf(m: GrantMatch | undefined): CreateGrantInput["match"] {
  if (m === undefined) return { kind: "capability" };
  if (m.kind === "path") {
    if (typeof m.path !== "string" || (m.access !== "read" && m.access !== "write")) throw invalid("invalid-grant", "match", "a path match needs path and access");
    return { kind: "path", path: m.path, access: m.access, recursive: m.recursive === true };
  }
  if (m.kind === "capability" || m.kind === "action") {
    if (m.path !== undefined || m.access !== undefined || m.recursive !== undefined) throw invalid("invalid-grant", "match", `a ${m.kind} match takes no path, access or recursive`);
    return { kind: m.kind };
  }
  throw invalid("invalid-grant", "match", "unknown match kind");
}

function mapGrantError(e: unknown): unknown {
  if (!(e instanceof GrantError)) return e;
  switch (e.code) {
    case "never-capability": return new RpcError("E_DENIED", e.message, { reason: "policy-never" });
    case "surface-too-low": return new RpcError("E_DENIED", e.message, { reason: "surface-untrusted" });
    case "ceiling-exceeded": return new RpcError("E_INVALID_PARAMS", e.message, { reason: "ceiling-exceeded" });
    case "duplicate-id": return new RpcError("E_INVALID_PARAMS", e.message, { reason: "duplicate-id" });
    default: return new RpcError("E_INVALID_PARAMS", e.message, { reason: "invalid-grant" });
  }
}

export function buildGrantMethods(d: ApprovalMethodDeps): Record<"grant.list" | "grant.get" | "grant.create" | "grant.revoke", Handler> {
  const guard = guarded(d);
  const viewOf = (h: PermissionHandles, person: string, id: string): { grant: StoredGrant; state: GrantState } | undefined =>
    h.grants.inspect({ person }).find((v) => v.grant.id === id);
  const ownJobGrant = (c: Caller, capability: string, agent: string): boolean =>
    d.jobGrantsEnabled?.() === true && capability === "memory.jobs.run"
    && authorize(c.principal, "grant.jobs.write", { kind: "agent", agentId: agent }).effect === "allow";
  const confirmations = new Set<string>();
  const inspected = (h: PermissionHandles, person: string): void => {
    h.grants.announceDue(person);
    d.onGrantsInspected?.(h.grants.inspect({ person }).map((v) => v.grant), d.clock());
  };

  return {
    "grant.list": guard("grant.list", async (p: GrantListParams = {}, c: Caller, h) => {
      inspected(h, c.person);
      const cap = p.capability?.trim().toLowerCase();
      const views = h.grants.inspect({ person: c.person, ...(p.agent !== undefined ? { agent: p.agent } : {}) })
        .filter((v) => (cap === undefined || v.grant.capability === cap) && (p.state === undefined || v.state === p.state));
      const out = page("g", views.map((v) => ({ ...v, id: v.grant.id, createdAt: v.grant.createdAt })), {
        filter: { agent: p.agent, capability: cap, state: p.state }, ...(p.limit !== undefined ? { limit: p.limit } : {}), ...(p.cursor !== undefined ? { cursor: p.cursor } : {}),
      });
      return { grants: out.items.map((v) => grantRecordOf(v.grant, v.state)), ...(out.nextCursor ? { nextCursor: out.nextCursor } : {}) };
    }),

    "grant.get": guard("grant.get", async (p: GrantGetParams, c: Caller, h): Promise<GrantRecord> => {
      inspected(h, c.person);
      const v = viewOf(h, c.person, p.id);
      if (!v) throw new RpcError("E_NOT_FOUND", `no grant ${p.id}`);
      return grantRecordOf(v.grant, v.state);
    }),

    "grant.create": guard("grant.create", async (p: GrantCreateParams, c: Caller, h, ctx): Promise<GrantRecord> => {
      const capability = typeof p.capability === "string" ? p.capability.trim().toLowerCase() : "";
      const def = CAPABILITIES.get(capability);
      if (!def) throw invalid("invalid-grant", "capability", `unknown capability ${capability.slice(0, 64)}`);
      if (def.base.inside === "never") throw new RpcError("E_DENIED", `${def.id} is a never capability; no grant can exist for it`, { reason: "policy-never" });
      if (p.scope !== "task" && p.scope !== "session" && p.scope !== "always") throw invalid("invalid-grant", "scope", "a grant is task, session or always; once is made by approval.decide");
      d.requireAgent(p.agent);
      const match = matchOf(p.match);
      const jobConsent = ownJobGrant(c, capability, p.agent);
      if (d.jobGrantsEnabled?.() && capability === "memory.jobs.run" && !jobConsent) {
        throw new RpcError("E_DENIED", "an active agent right is required", { reason: "object-right-required" });
      }
      if (jobConsent && (!isEngineJobId(p.jobId) || p.scope !== "always" || match.kind !== "capability"
        || p.delegable || p.taskId !== undefined || p.sessionId !== undefined || p.projectId !== undefined)) {
        throw invalid("invalid-grant", "jobId", "background consent covers one built-in job or engine:* for this agent");
      }
      let surface: SurfaceTrustLevel = c.surface;
      let attestedVia: string | undefined;
      let expiresAt: number | undefined;
      if (p.expiresAt !== undefined) {
        expiresAt = parseIso(p.expiresAt);
        if (expiresAt === undefined) throw invalid("invalid-grant", "expiresAt", "expiresAt must be an RFC 3339 time");
      }
      // §5: the surface a grant of this scope needs. A path grant is the way to reach outside the roots, so it is judged as outside them.
      // §3: a path grant that reaches a home, a drive root, `/`, `/Users`, `C:\Users` or a system tree is T3 and at most `task` (`systemTree`).
      // Only when the scope is within the capability's ceiling: the store reports an over-wide scope as ceiling-exceeded.
      if (def.ceiling !== null && scopeRank(p.scope) <= scopeRank(def.ceiling)) {
        const flags: CallFlags = { outsideRoots: match.kind === "path", denyListHit: false, ...(match.kind === "path" && h.grants.reachesSystemTree(match.path, match.recursive) ? { systemTree: true } : {}) };
        if (scopeRank(p.scope) > scopeRank(maxScopeFor(def, flags))) {
          throw new RpcError("E_INVALID_PARAMS", `a ${p.scope} grant on a home, drive root or system tree is not possible; at most ${maxScopeFor(def, flags)}`, { reason: "ceiling-exceeded" });
        }
        const required = requiredSurface(def, p.scope as GrantScope, flags);
        if (jobConsent && surface === 1 && required === 2 && p.attest === true && (d.attester || d.nativeAttester) && d.requireOsConfirmation?.() !== false) {
          const attester = operationAttester(d, "grant.create", c, ctx);
          if (!attester) throw new RpcError("E_DENIED", "a more trusted surface is required", { reason: "surface-untrusted" });
          const key = JSON.stringify([c.person, p.agent]);
          if (confirmations.has(key)) throw new RpcError("E_CONFLICT", "background consent is already awaiting confirmation", { reason: "attestation-in-progress" });
          confirmations.add(key);
          try {
            const actionHash = createHash("sha256").update(JSON.stringify(["memory.jobs.run", c.person, p.agent, p.jobId, p.expiresAt ?? null])).digest("hex");
            const confirmation = await attester.attest({ actionHash, person: c.person, requestId: randomUUID(), agentId: p.agent, scope: "always",
              text: `Allow background memory work (${p.jobId}) for ${c.person} with agent ${p.agent}?` });
            if (!confirmation.ok) throw new RpcError("E_DENIED", "background consent was not confirmed", { reason: "attestation-failed", detail: confirmation.reason });
            ctx.signal.throwIfAborted();
            const latest = await d.principalOf(ctx, "grant.create", p);
            if (latest?.userId !== c.person || !ownJobGrant({ ...c, principal: latest }, capability, p.agent)) {
              throw new RpcError("E_DENIED", "background consent is no longer available", { reason: "object-right-required" });
            }
            surface = 2;
            attestedVia = `attested:${confirmation.method}`;
          } finally { confirmations.delete(key); }
        }
        if (surface < required) {
          throw new RpcError("E_DENIED", `a ${p.scope} grant for ${def.id} needs a more trusted surface than this connection`, { reason: "surface-untrusted" });
        }
      }
      let g: StoredGrant;
      try {
        g = h.grants.create({
          capability: def.id, person: c.person, agent: p.agent, scope: p.scope, match, createdBy: c.person, surface, ...(attestedVia ? { attestedVia } : {}),
          ...(expiresAt !== undefined ? { expiresAt } : {}), ...(p.taskId !== undefined ? { taskId: p.taskId } : {}), ...(p.sessionId !== undefined ? { sessionId: p.sessionId } : {}),
          ...(p.projectId !== undefined ? { projectId: p.projectId } : {}), ...(p.jobId !== undefined ? { jobId: p.jobId } : {}),
          ...(p.delegable === true ? { delegable: true } : {}), ...(p.acknowledgedUnsandboxed === true ? { acknowledgedUnsandboxed: true } : {}),
        });
      } catch (e) { throw mapGrantError(e); }
      const rec = grantRecordOf(g, "active");
      d.notify?.grantChanged("created", rec);
      return rec;
    }),

    "grant.revoke": guard("grant.revoke", async (p: GrantRevokeParams, c: Caller, h): Promise<GrantRecord> => {
      const v = viewOf(h, c.person, p.id);
      const general = authorize(c.principal, "grant.write", { kind: "system" }).effect === "allow";
      if (!v || (!general && !(v.grant.capability === "memory.jobs.run" && d.jobGrantsEnabled?.()
        && authorize(c.principal, "grant.jobs.read", { kind: "system" }).effect === "allow"))) {
        throw new RpcError("E_NOT_FOUND", `no grant ${p.id}`);
      }
      if (v.state === "revoked" || v.state === "consumed") return grantRecordOf(v.grant, v.state);
      const ended = h.grants.revoke(p.id, c.person);
      const now = viewOf(h, c.person, p.id) ?? v;
      const rec = grantRecordOf(now.grant, now.state);
      if (ended) d.notify?.grantChanged("revoked", rec);
      return rec;
    }),
  };
}
