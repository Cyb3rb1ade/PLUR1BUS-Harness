// What the real server says to a call of a page, asked of the code that serves it: the gate of `POST /rpc`, the route table and the event list of
// packages/api, the role rules of packages/core, the RPC schema. The mock passes every call through here.
import { appendFileSync } from "node:fs";
import type { IncomingHttpHeaders } from "node:http";
import { buildChatHandlers, CHAT_ROUTES } from "../../api/src/chat-routes.ts";
import { CHANNEL_HANDOFF_ROUTES, channelHandoffHandlers } from "../../api/src/channel-handoff-routes.ts";
import type { CoreRpc } from "../../api/src/core-rpc.ts";
import { ApiError, errorBody } from "../../api/src/errors.ts";
import { WEB_EVENT_NAMES } from "../../api/src/events-route.ts";
import { COMPONENT_SCHEMAS, ROUTES, type HandlerInput, type RouteSpec } from "../../api/src/routes.ts";
import { rpcFailure, rpcRoute } from "../../api/src/rpc-route.ts";
import { validate as validateRest } from "../../api/test/openapi-validate.ts";
import { guardMethods } from "../../core/src/rbac/guard.ts";
import { AGENT_CREATION_RULES } from "../../core/src/rpc/agent-create-surface.ts";
import { apiAdmission } from "../../core/src/rpc/api-admission.ts";
import { LICENCE_RULES } from "../../core/src/rpc/licence-surface.ts";
import { bindApiPrincipal, type ApiPrincipal } from "../../module-api/src/api-principal.ts";
import { validateNotification, validateResult } from "../../rpc-schema/src/index.ts";

export type Refusal = { error: string; code?: number; reason?: string };

const LOG = process.env.PLUR1BUS_WEB_CONTRACT_LOG;
export function note(kind: string, what: string, why: string): void {
  if (LOG) appendFileSync(LOG, JSON.stringify({ file: process.argv[1]?.split("/").pop(), kind, what, why }) + "\n");
}

const CORE_RULES = { ...AGENT_CREATION_RULES, ...LICENCE_RULES };
/** The core's own order (core.ts): the guard with the role rules, inside it the admission of an API caller. */
async function admitCore(method: string, params: object, who: ApiPrincipal): Promise<void> {
  const resolve = (): ApiPrincipal => who;
  const guarded = guardMethods(apiAdmission({ [method]: async () => ({ agents: [] }) }, resolve, () => true), { resolve, now: Date.now, rules: CORE_RULES, jobGrantsEnabled: () => true });
  const ctx = { requestId: "mock", connectionId: "mock", signal: new AbortController().signal };
  bindApiPrincipal(ctx, who, "loopback");
  await guarded[method]!(params, ctx);
}
/** crates/plur1bus/src/supervisor/api_transport.rs `allowed`: a browser reaches the supervisor only as an owner or admin. */
function admitSupervisor(who: ApiPrincipal): void {
  if (who.kind !== "person" || (who.role !== "owner" && who.role !== "admin")) throw { error: "E_DENIED", code: -32000, reason: "role-denied" } satisfies Refusal;
}

export type Gate = { reached: { method: string; params: Record<string, unknown> } } | { refused: Record<string, unknown> };
/** Runs one request body through the real gate of `POST /rpc`. `reached` is what a handler of the core or supervisor would get. */
export async function gate(body: unknown, who: ApiPrincipal): Promise<Gate> {
  const asked = (body as { method?: unknown } | null)?.method;
  let reached: { method: string; params: Record<string, unknown> } | undefined;
  const core: CoreRpc = {
    call: async () => { throw new Error("a page call always carries its person"); },
    callAs: async (method, params, principal, endpoint) => {
      if (endpoint === "supervisor") admitSupervisor(principal); else await admitCore(method, params, principal);
      if (method === asked) reached = { method, params: params as Record<string, unknown> };
      return null as never;
    },
  };
  const answer = await rpcRoute(core, body, who);
  return reached ? { reached } : { refused: answer };
}
export { rpcFailure };

export function answerProblem(method: string, result: unknown): string | null {
  const v = validateResult(method, result);
  return v.ok ? null : [...new Set(v.errors)].slice(0, 6).join("; ");
}

export function eventProblem(name: string, data: unknown): string | null {
  if (!WEB_EVENT_NAMES.has(name) && name !== "restart") return "the server does not forward this event to a browser";
  if (name === "restart") return null;
  let params: unknown = data;
  if (typeof data === "string") { try { params = JSON.parse(data); } catch { return "the data is not JSON"; } }
  const v = validateNotification(name, params);
  return v.ok ? null : [...new Set(v.errors)].slice(0, 6).join("; ");
}

const DOC = { components: { schemas: COMPONENT_SCHEMAS } };
const compiled = ROUTES.map((spec) => ({ spec, re: new RegExp(`^${spec.path.replace(/\{[a-zA-Z]+\}/g, "([^/]+)")}$`), names: [...spec.path.matchAll(/\{([a-zA-Z]+)\}/g)].map((m) => m[1]!) }));
export type Matched = { spec: RouteSpec; pathParams: Record<string, string> };
/** The route of a request, or why there is none (404 unknown path, 405 unknown method), as server.ts looks it up. */
export function matchRoute(method: string, path: string): Matched | 404 | 405 {
  const hits = compiled.filter((r) => r.re.test(path));
  if (hits.length === 0) return 404;
  const hit = hits.find((r) => r.spec.method === method);
  if (!hit) return 405;
  const m = hit.re.exec(path)!;
  return { spec: hit.spec, pathParams: Object.fromEntries(hit.names.map((n, i) => [n, decodeURIComponent(m[i + 1]!)])) };
}
export function restBodyProblem(spec: RouteSpec, body: unknown): string | null {
  if (!spec.requestBody || spec.requestContentType === "multipart/form-data") return null;
  return validateRest(spec.requestBody, body, DOC).slice(0, 6).join("; ") || null;
}
export function restAnswerProblem(spec: RouteSpec, status: number, body: unknown): string | null {
  const schema = status === spec.successStatus ? spec.success.schema : spec.extra?.[status]?.schema ?? COMPONENT_SCHEMAS.Error!;
  return validateRest(schema, body, DOC).slice(0, 6).join("; ") || null;
}

const OWN_ROUTES = new Set([...CHAT_ROUTES, ...CHANNEL_HANDOFF_ROUTES].map((r) => r.id));
/** Whether the mock serves this route with the API's own handler (own chats and channel chats). */
export const servedByApi = (spec: RouteSpec): boolean => OWN_ROUTES.has(spec.id);
/** One request to a chat or channel route, answered by the API's own handler; `call` is the core. */
export async function serveOwnRoute(m: Matched, i: { query: URLSearchParams; headers: IncomingHttpHeaders; body: unknown }, call: (method: string, params: Record<string, unknown>) => Promise<unknown>): Promise<{ status: number; body: unknown }> {
  const core: CoreRpc = { call: async (method, params) => await call(method, (params ?? {}) as Record<string, unknown>) as never };
  const handlers = { ...buildChatHandlers(core, { emit: () => {} } as unknown as Parameters<typeof buildChatHandlers>[1]), ...channelHandoffHandlers(core) };
  try {
    const out = await handlers[m.spec.id]!({ pathParams: m.pathParams, query: i.query, headers: i.headers, body: i.body, principal: { kind: "owner", id: "owner", role: "owner" } } as unknown as HandlerInput);
    return { status: out.status ?? m.spec.successStatus, body: out.body };
  } catch (e) {
    if (e instanceof ApiError) return { status: e.status, body: errorBody(e) };
    throw e;
  }
}
