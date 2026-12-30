// How many questions of the agents are open. One number for the whole simple view: the badge beside "Heute", the page Today, the page
// that asks them one after the other. `approval.list` is the only source; the event stream only says when to ask again.
import { signal } from "@preact/signals";
import { getApi } from "../api/shared.ts";
import type { SseEvent } from "../api/sse.ts";
import type { ApprovalRecord } from "../pages/common/surfaces-rpc.ts";

/** The open approvals, the one that waits longest first (the server answers newest first); null while unknown (not asked yet, no right to see them, or the call failed). */
export const openQuestions = signal<readonly ApprovalRecord[] | null>(null);

let turn = 0;

export async function refreshQuestions(): Promise<void> {
  const mine = ++turn;
  let next: readonly ApprovalRecord[] | null = null;
  try {
    const answer: unknown = await getApi().rpc("approval.list", { status: "pending" }, { write: false });
    const list = Array.isArray(answer) ? answer : (answer as { approvals?: unknown } | null)?.approvals;
    // A wrong number is worse than none.
    next = Array.isArray(list) ? [...(list as ApprovalRecord[])].sort((a, b) => Date.parse(a.createdAt) - Date.parse(b.createdAt)) : null;
  } catch { /* unknown: no badge */ }
  if (mine === turn) openQuestions.value = next;
}

/** Whether an /events message says that an approval was asked for or answered. */
export function isQuestionEvent(e: SseEvent): boolean {
  const known = (name: unknown): boolean => name === "approval.requested" || name === "approval.resolved";
  if (known(e.event)) return true;
  try { return known((JSON.parse(e.data) as { method?: unknown }).method); } catch { return false; }
}

/** Keeps the number current while the frame is on screen. Returns the stop function. */
export function watchQuestions(): () => void {
  const again = (): void => { void refreshQuestions(); };
  const seen = (): void => { if (document.visibilityState === "visible") again(); };
  again();
  const stream = getApi().events({ onEvent: (e) => { if (isQuestionEvent(e)) again(); }, onRestart: again });
  window.addEventListener("online", again);
  document.addEventListener("visibilitychange", seen);
  return () => {
    stream.close();
    window.removeEventListener("online", again);
    document.removeEventListener("visibilitychange", seen);
    turn++;
    openQuestions.value = null;
  };
}
