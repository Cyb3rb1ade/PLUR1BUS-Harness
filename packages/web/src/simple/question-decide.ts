// Answering a question of an agent: the one way of the simple view to `approval.decide`, shared by Today, the questions page and the chat.
//
// A yes never reaches further than the person said: without a choice it takes the narrowest scope the request offers, a scope it does not
// offer is not sent, and helpers of the agent are never included. What came of it is told in the simple view's own words; the server's text
// never reaches the page. When no clear answer comes back, the request itself is asked how it stands before anything is said about it.
import { getApi } from "../api/shared.ts";
import { t, type Key } from "../i18n.ts";
import { registerArea } from "../i18n/index.ts";
import * as area from "../i18n/simple.ts";
import type { ApprovalRecord, GrantScopeName } from "../pages/common/surfaces-rpc.ts";
import { refreshQuestions } from "./questions.ts";

registerArea("simple", area);

export type Decision = "approve" | "deny";
export type DecideOptions = {
  /** How far a yes reaches. Default: the narrowest scope the request offers. */
  scope?: GrantScopeName;
  /** The person has agreed to confirm at the computer PLUR1BUS runs on: its operating system asks there, and the call waits for the answer. */
  attest?: boolean;
};
export type DecideResult = { ok: true } | {
  ok: false;
  /** gone: answered, expired or withdrawn in the meantime. forbidden: this person may not answer. proof: a yes needs more than a tap, see
   *  `proof`; the questions page handles it. failed: nothing was decided, or it is not known (the message says which). */
  why: "gone" | "forbidden" | "proof" | "failed";
  message: string;
  /** For `why: "proof"`. ask: confirm at the computer (send again with `attest`). wait: it is asking there already. never: no yes from here. */
  proof?: "ask" | "wait" | "never";
};

type Refusal = { why: "gone" | "forbidden" | "proof" | "failed"; key: Key; proof?: "ask" | "wait" | "never" };
const GONE: Refusal = { why: "gone", key: "simple.ask.failed.gone" };
const FORBIDDEN: Refusal = { why: "forbidden", key: "simple.ask.failed.forbidden" };
const OTHER: Refusal = { why: "failed", key: "simple.ask.failed.other" };
const UNSURE: Refusal = { why: "failed", key: "simple.ask.failed.unsure" };
const SCOPE: Refusal = { why: "failed", key: "simple.ask.failed.scope" };
const STORE: Refusal = { why: "failed", key: "simple.ask.failed.store" };
const NOT_HERE: Refusal = { why: "proof", proof: "never", key: "simple.ask.failed.notHere" };

/** The reasons of docs/approvals.md §3.2 and §6. Each of them means that nothing was decided. */
const REASONS: Readonly<Record<string, Refusal>> = {
  "approval-used": GONE, "approval-expired": GONE, "approval-mismatch": GONE,
  "attestation-required": { why: "proof", proof: "ask", key: "simple.ask.failed.device" },
  "attestation-failed": { why: "proof", proof: "ask", key: "simple.ask.failed.deviceNo" },
  "attestation-in-progress": { why: "proof", proof: "wait", key: "simple.ask.failed.deviceBusy" },
  "attestation-unavailable": { why: "proof", proof: "never", key: "simple.ask.failed.deviceNone" },
  "surface-untrusted": NOT_HERE,
  "scope-unavailable": SCOPE,
  "approval-chain-broken": STORE, "permission-store-unavailable": STORE,
};

const refused = ({ why, key, proof }: Refusal): DecideResult => ({ ok: false, why, message: t(key), ...(proof === undefined ? {} : { proof }) });

/** What the state of the request says about an answer of this kind. */
function standing(status: unknown, decision: Decision): DecideResult {
  if (status === "pending") return refused(OTHER);
  const mine = decision === "deny" ? status === "denied" : status === "approved" || status === "used";
  return mine ? { ok: true } : refused(GONE);
}

async function ask(id: string, decision: Decision): Promise<DecideResult> {
  try {
    return standing((await getApi().rpc("approval.get", { id }, { write: false })).status, decision);
  } catch (e) {
    return refused((e as { errorCode?: unknown }).errorCode === "E_NOT_FOUND" ? GONE : UNSURE);
  }
}

async function explain(e: unknown, id: string, decision: Decision): Promise<DecideResult> {
  const o = (typeof e === "object" && e !== null ? e : {}) as { kind?: unknown; reason?: unknown; errorCode?: unknown; status?: unknown };
  if (typeof o.reason === "string" && Object.hasOwn(REASONS, o.reason)) return refused(REASONS[o.reason]!);
  if (o.errorCode === "E_NOT_FOUND") return refused(GONE);
  if (o.kind === "forbidden") return refused(FORBIDDEN);
  // Turned away before anybody looked at the answer.
  const early = o.kind === "csrf" || o.kind === "session-expired" || o.kind === "unauthenticated" || o.errorCode === "E_INVALID_PARAMS"
    || (o.kind === "http" && typeof o.status === "number" && o.status < 500);
  return early ? refused(OTHER) : ask(id, decision);
}

/** Sends the answer to one question. Never rejects. Whoever calls it sees to it that a second click does not call it again. */
export async function decideQuestion(a: ApprovalRecord, decision: Decision, { scope, attest = false }: DecideOptions = {}): Promise<DecideResult> {
  let params: { id: string; decision: Decision; scope?: GrantScopeName; attest?: boolean } = { id: a.id, decision };
  if (decision === "approve") {
    // A request that says nothing about its scopes is asked for the narrowest one; the server has the last word on it.
    const offered: readonly GrantScopeName[] = a.grantOptions?.map((o) => o.scope) ?? ["once"];
    const chosen = scope ?? offered[0];
    if (chosen === undefined) return refused(NOT_HERE);
    if (!offered.includes(chosen)) return refused(SCOPE);
    params = { ...params, scope: chosen, ...(attest ? { attest } : {}) };
  }
  let result: DecideResult;
  try {
    const status = (await getApi().rpc("approval.decide", params) as { approval?: { status?: unknown } } | null)?.approval?.status;
    result = status === undefined ? { ok: true } : standing(status, decision);
  } catch (e) {
    result = await explain(e, a.id, decision);
  }
  if (result.ok || result.why === "gone") void refreshQuestions();
  return result;
}
