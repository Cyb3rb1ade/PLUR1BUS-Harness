// B5: `audit.verify`. Read-only on the log; the RBAC guard (rule `audit.verify` -> `audit.read`) decides who may call it.
import { RpcCallError, apiPrincipal, isClientContext, isEngineContext } from "@plur1bus/module-api";
import { authenticatedPrincipal, LOCAL_OWNER } from "../rbac/guard.ts";
import { RpcError } from "../rpc/errors.ts";
import type { Handler } from "../rpc/server.ts";
import type { AuditChain, AuditPin, VerifyResult } from "./chain.ts";

export type NativeVerify = (pin: AuditPin | undefined, signal: AbortSignal) => Promise<VerifyResult>;

type Page = VerifyResult | { pending: true };
type VerifyRequest = { pin?: AuditPin } | { continue: true };

// Per attempt: 64 byte-limited steps (1 GiB), 64 entry-limited steps (2 Mi records),
// plus four for anchors, block read-ahead and rounding. Three attempts share one budget.
const MAX_VERIFY_STEPS = 396;
const MAX_RETRIES = 2;

export async function readNativeProfile(call: (params: VerifyRequest) => Promise<Page>,
  pin: AuditPin | undefined, signal: AbortSignal): Promise<VerifyResult> {
  const start = pin ? { pin } : {};
  let request: VerifyRequest = start;
  let retries = 0;
  for (let step = 0; step < MAX_VERIFY_STEPS; step++) {
    signal.throwIfAborted();
    try {
      const page = await call(request);
      signal.throwIfAborted();
      if (!("pending" in page)) return page;
      request = { continue: true };
    } catch (e) {
      if (!(e instanceof RpcCallError && e.error === "E_STORAGE" && e.reason === "audit-verify-restart")
        || retries >= MAX_RETRIES) throw e;
      retries++;
      request = start;
    }
  }
  throw new RpcCallError(-32000, "E_STORAGE", "audit verification exceeded its step limit", "audit-verify-step-limit");
}

export function buildAuditMethods(d: { chain: AuditChain; native?: NativeVerify; verified?: (ok: boolean) => void }): Record<string, Handler> {
  return {
    "audit.verify": async (params, ctx) => {
      const pin = (params as { pin?: AuditPin }).pin;
      const who = d.native ? authenticatedPrincipal(ctx) : undefined;
      const local = who?.kind === "person" && who.userId === LOCAL_OWNER.userId && who.role === "owner"
        && !who.binding && !who.tokenScopes && apiPrincipal(ctx) === undefined && !isClientContext(ctx) && !isEngineContext(ctx);
      try {
        const result = local && d.native ? await d.native(pin, ctx.signal) : d.chain.verify(pin);
        d.verified?.(result.ok);
        return result;
      }
      catch (e) {
        if (local && e instanceof RpcCallError && (e.error === "E_DENIED" || e.error === "E_UNAUTHORIZED"
          || (e.error === "E_STORAGE" && (e.reason === "audit-verify-restart" || e.reason === "audit-verify-step-limit")))) {
          throw new RpcError(e.error, e.message, e.reason ? { reason: e.reason } : {});
        }
        // The log directory cannot be read or the writer lock never came free: say so, never claim the chain is fine.
        throw new RpcError("E_STORAGE", "the audit chain could not be read", { reason: "audit-unreadable", detail: e instanceof Error ? e.message : String(e) });
      }
    },
  };
}
