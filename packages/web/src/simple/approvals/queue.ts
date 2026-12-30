// The open questions of this page: loading them, their order, and what became of one that is no longer open.
import { useCallback, useEffect, useRef, useState } from "preact/hooks";
import { getApi } from "../../api/shared.ts";
import { readAgents } from "../../pages/agents/model.ts";
import { failureOf, type Failure } from "../../pages/common/load.ts";
import type { ApprovalRecord } from "../../pages/common/surfaces-rpc.ts";
import { openQuestions, refreshQuestions } from "../questions.ts";

/** What one `approval.list` answers without a limit: a list this long may be cut, and the cut ones are the oldest. */
const LIST_DEFAULT = 100;
const LIST_MAX = 500;

const isQuestion = (v: unknown): v is ApprovalRecord => {
  const o = v as Partial<ApprovalRecord> | null;
  return typeof o === "object" && o !== null && typeof o.id === "string" && typeof o.capability === "string" && typeof o.subject?.id === "string";
};
const time = (iso: string): number => { const n = Date.parse(iso); return Number.isNaN(n) ? 0 : n; };

/** The question that has waited longest first. */
export function inOrder(list: readonly unknown[]): ApprovalRecord[] {
  return list.filter(isQuestion).sort((a, b) => time(a.createdAt) - time(b.createdAt) || a.id.localeCompare(b.id));
}

async function loadOpen(): Promise<ApprovalRecord[]> {
  const all: unknown[] = [];
  let cursor: string | undefined;
  do {
    const answer = await getApi().rpc("approval.list", { status: "pending", limit: LIST_MAX, ...(cursor === undefined ? {} : { cursor }) }, { write: false }) as { approvals?: unknown; nextCursor?: string } | unknown[];
    const part = Array.isArray(answer) ? answer : answer.approvals;
    if (!Array.isArray(part)) throw new Error("approval.list: unexpected answer");
    all.push(...part);
    cursor = Array.isArray(answer) || part.length === 0 ? undefined : answer.nextCursor;
  } while (cursor !== undefined);
  return inOrder(all);
}

export type Open = {
  /** null until they are known. */
  list: readonly ApprovalRecord[] | null;
  /** Set only while there is no list: a list once shown stays when asking again fails. */
  failure: Failure | null;
};

/** The open questions, kept current. The frame asks again on every event, when the page is seen again and when the network is back
 *  (../questions.ts); its answer is used here. Only when it has none, or a list that may be cut, the page asks itself, and then knows why. */
export function useOpenQuestions(): Open & { reload: () => void } {
  const [open, setOpen] = useState<Open>({ list: null, failure: null });
  const turn = useRef(0);
  const ask = useCallback((): void => {
    const mine = ++turn.current;
    loadOpen().then(
      (list) => { if (mine === turn.current) setOpen({ list, failure: null }); },
      (e: unknown) => { if (mine === turn.current) setOpen((was) => (was.list === null ? { list: null, failure: failureOf(e) } : was)); });
  }, []);
  useEffect(() => {
    const stop = openQuestions.subscribe((known) => {
      if (known === null || known.length >= LIST_DEFAULT) { ask(); return; }
      turn.current++;
      setOpen({ list: inOrder(known), failure: null });
    });
    return () => { stop(); turn.current++; };
  }, []);
  // The frame counts again as well, so that its number is not left behind by what this page knows.
  const reload = useCallback((): void => { setOpen((was) => (was.list === null ? { list: null, failure: null } : was)); void refreshQuestions(); ask(); }, []);
  return { ...open, reload };
}

/** Everything a person has seen of a question. When it differs, the question has changed and has to be read again. */
export function contentOf(a: ApprovalRecord): string {
  return JSON.stringify([a.id, a.actionHash, a.capability, a.tool, a.risk, a.reversible, a.requiredSurface, a.grantOptions, a.targets, a.summary, a.agentReason, a.tainted]);
}

/** Asks again a moment after the next question runs out. The server decides what has expired, so a clock that is wrong here does no harm. */
export function useExpiry(list: readonly ApprovalRecord[] | null, reload: () => void): void {
  const next = (list ?? []).map((a) => time(a.expiresAt)).filter((t) => t > Date.now()).sort((a, b) => a - b)[0];
  useEffect(() => {
    if (next === undefined) return;
    const timer = setTimeout(reload, Math.min(next - Date.now() + 1000, 0x7fffffff));
    return () => { clearTimeout(timer); };
  }, [next]);
}

/** What became of a question that is no longer open. pending: it is open after all. */
export type Fate = "pending" | "approved" | "denied" | "expired" | "cancelled" | "missing" | "unsure";

export async function fateOf(id: string): Promise<{ fate: Fate; record?: ApprovalRecord }> {
  try {
    const record: unknown = await getApi().rpc("approval.get", { id }, { write: false });
    if (!isQuestion(record) || record.id !== id) return { fate: "unsure" };
    const s = record.status;
    return { fate: s === "used" ? "approved" : s === "pending" || s === "approved" || s === "denied" || s === "expired" || s === "cancelled" ? s : "unsure", record };
  } catch (e) {
    return { fate: (e as { errorCode?: unknown }).errorCode === "E_NOT_FOUND" ? "missing" : "unsure" };
  }
}

/** Agent id -> the name the person gave it. Without the right to read the configuration, or for a stranger, the id has to do. */
export function useAgentNames(): (id: string) => string {
  const [names, setNames] = useState<ReadonlyMap<string, string>>(new Map());
  useEffect(() => {
    let live = true;
    readAgents().then((d) => { if (live) setNames(new Map(d.agents.map((a) => [a.id, a.name]))); }, () => { /* ids */ });
    return () => { live = false; };
  }, []);
  return (id) => names.get(id) ?? id;
}
