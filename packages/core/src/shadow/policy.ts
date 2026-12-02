import { decide, type Call, type Context, type Decision, type Deps, type Grant } from "../policy/decide.ts";
import { foldForDeny } from "../policy/paths-index.ts";
import type { DecisionShadow } from "./compare.ts";

/** Observe only the reads the primary evaluator made. Its GrantSource remains the live source. */
export function comparePolicy(shadow: DecisionShadow, call: Call, ctx: Context, deps: Deps): Decision {
  const revision = shadow.revision();
  let grants: readonly Grant[] = [];
  let maxDays: number | undefined;
  let now: number | undefined;
  const decision = decide(call, ctx, {
    clock: { now: () => now = deps.clock.now() },
    grants: {
      list: query => grants = deps.grants.list(query),
      get: id => deps.grants.get(id),
      ...(deps.grants.maxGrantDays ? { maxGrantDays: () => maxDays = deps.grants.maxGrantDays!() } : {}),
    },
  });
  // This port serves the local coding preflight, with no inherited grants or delegated context.
  if (grants.length > 64 || ctx.subject.kind !== "agent" || ctx.handoff || ctx.tokenScopes || ctx.headless) return decision;
  try {
    const aliases = new Map<string, string>();
    const alias = (id: string | undefined) => {
      if (!id) return id;
      if (!aliases.has(id)) aliases.set(id, String(aliases.size + 1));
      return aliases.get(id)!;
    };
    const context = {
      ...ctx, principal: { person: alias(ctx.principal.person) },
      subject: { ...ctx.subject, agentId: alias(ctx.subject.agentId) },
      sessionId: alias(ctx.sessionId), taskId: alias(ctx.taskId), projectId: alias(ctx.projectId),
    };
    const snapshot = grants.map(g => ({
      id: alias(g.id), person: alias(g.person), agent: alias(g.agent), capability: g.capability,
      scope: g.scope, match: g.match, surface: g.surface, createdAt: g.createdAt,
      lastUsedAt: g.lastUsedAt, lastJobTurnAt: g.lastJobTurnAt, expiresAt: g.expiresAt,
      revoked: g.revoked, consumedAt: g.consumedAt, actionHash: g.actionHash,
      sessionId: alias(g.sessionId), taskId: alias(g.taskId), projectId: alias(g.projectId), jobId: alias(g.jobId),
    }));
    const normal = (call.targets ?? []).map(foldForDeny);
    const projected = decision.kind === "allow" && decision.grantId !== undefined
      ? { ...decision, grantId: alias(decision.grantId) } : decision;
    const rule = decision.kind === "allow" ? decision.via : decision.kind === "ask" ? decision.why : decision.rule;
    shadow.submit("policy", revision, { call, context, grants: snapshot, now, maxDays }, { ...projected, normal }, rule);
  } catch { /* The primary decision has already completed. */ }
  return decision;
}
