// Where a change stands: asked for, shown, being written, done, taken back. One change at a time for the whole page, whether it came from a
// sentence, a switch or the dial, so there is one place that shows it and one "undo".
import { useCallback, useEffect, useRef, useState } from "preact/hooks";
import type { AreaId } from "./areas.ts";
import type { Change } from "./changes.ts";
import type { LocalRule } from "./data.ts";
import { commit, lookAgain, prepare, takeBack, turned, type Done, type Failed, type Plan, type Refusal, type Written } from "./desk.ts";
import { read, type Names, type Reading } from "./phrases.ts";

export type Slot =
  | { at: "empty" } | { at: "looking" }
  /** Nothing was changed, and this is why. */
  | { at: "unclear"; reading: Exclude<Reading, { is: "change" }> }
  | { at: "refused"; why: Refusal; change: Change; except: readonly string[] }
  /** The preview, and the same while it is being written. */
  | { at: "plan" | "writing"; plan: Plan }
  | { at: "done" | "undoing"; done: Done }
  /** `undo`: it was the taking back that failed, and this is still in place. */
  | { at: "failed"; why: Failed; plan: Plan; undo: Done | null }
  | { at: "undone" };

export type Desk = {
  slot: Slot;
  /** Something is being written: nothing else can be asked for. */
  busy: boolean;
  say: (text: string) => void;
  propose: (change: Change) => void;
  yes: () => void; no: () => void; undo: () => void;
  /** After a change by somebody else: show what would be changed now. After no answer: look what is set. */
  again: () => void;
  /** Whatever is shown no longer fits what the person does. A change that is done stays, with its "undo". */
  settle: () => void;
};

export type DeskProps = {
  role: string | undefined;
  /** Null until the names are there; a sentence said before that waits for them. */
  names: Names | null;
  /** Whether only local models may be used now, as far as it is known. */
  local: LocalRule | undefined;
  open: (area: AreaId) => void;
  /** The settings on the page are out of date. */
  changed: () => void;
};

const areaOf = (c: Change): AreaId => (c.kind === "agent" ? "agents" : c.kind === "channel" ? "channels" : c.kind === "localOnly" ? "models" : c.kind === "recall" ? "memory" : "general");
/** How often, and how long, the page looks whether PLUR1BUS or a channel is back. */
const LOOKS = 15, EVERY_MS = 2000;

export function useDesk({ role, names, local, open, changed }: DeskProps): Desk {
  const [slot, setSlot] = useState<Slot>({ at: "empty" });
  const now = useRef(slot);
  now.current = slot;
  /** Counts what the person asked for, so that a late answer to something older is dropped. */
  const turn = useRef(0);
  const waiting = useRef<string | null>(null);
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);

  const busy = slot.at === "writing" || slot.at === "undoing";
  const isBusy = (): boolean => now.current.at === "writing" || now.current.at === "undoing";
  const show = (s: Slot): void => { now.current = s; setSlot(s); };

  const propose = async (change: Change): Promise<void> => {
    if (isBusy()) return;
    const mine = ++turn.current;
    show({ at: "looking" });
    open(areaOf(change));
    const r = await prepare(change, role);
    if (!alive.current || mine !== turn.current) return;
    show(r.ok ? { at: "plan", plan: r.plan } : { at: "refused", why: r.why, change, except: r.except });
  };

  const say = (text: string): void => {
    if (isBusy() || text.trim() === "") return;
    turn.current += 1;
    if (names === null) { waiting.current = text; show({ at: "looking" }); return; }
    const reading = read(text, names);
    if (reading.is === "change") { void propose(reading.change); return; }
    // Nothing to loosen: the cloud is allowed already.
    if (reading.is === "loosen" && local?.on === false) {
      open("models");
      show({ at: "refused", why: local.except.length > 0 ? "except" : "same", change: { kind: "localOnly" }, except: local.except });
      return;
    }
    show({ at: "unclear", reading });
    if (reading.is === "later") open("memory");
    else if (reading.is === "loosen") open("models");
    else if (reading.areas.length === 1) open(reading.areas[0]!);
  };
  useEffect(() => {
    if (names === null || waiting.current === null) return;
    const text = waiting.current;
    waiting.current = null;
    if (now.current.at === "looking") say(text);
  }, [names]);

  const finish = (plan: Plan, r: Written): void => {
    changed();
    show(r.ok ? { at: "done", done: r.done } : { at: "failed", why: r.why, plan, undo: null });
  };
  const yes = async (): Promise<void> => {
    if (now.current.at !== "plan") return;
    const { plan } = now.current;
    show({ at: "writing", plan });
    const r = await commit(plan);
    if (alive.current) finish(plan, r);
  };
  const undone = (done: Done, r: { ok: true } | { ok: false; why: Failed }): void => {
    changed();
    show(r.ok ? { at: "undone" } : { at: "failed", why: r.why, plan: done.plan, undo: done });
  };
  const undo = async (): Promise<void> => {
    const done = now.current.at === "done" ? now.current.done : now.current.at === "failed" ? now.current.undo : null;
    if (done === null) return;
    show({ at: "undoing", done });
    const r = await takeBack(done);
    if (alive.current) undone(done, r);
  };
  const again = async (): Promise<void> => {
    if (now.current.at !== "failed") return;
    const { why, plan, undo: done } = now.current;
    if (why !== "unknown") { await propose(plan.change); return; }
    show(done === null ? { at: "writing", plan } : { at: "undoing", done });
    const r = await lookAgain(done === null ? plan : turned(plan));
    if (!alive.current) return;
    if (done === null) finish(plan, r); else undone(done, r);
  };

  // Saved, but PLUR1BUS or the channel is still starting: look now and then what became of it.
  const pending = slot.at === "done" && slot.done.effect === "starting" ? slot.done : null;
  useEffect(() => {
    if (pending === null) return;
    let left = LOOKS;
    let timer = 0;
    const look = async (): Promise<void> => {
      const r = await lookAgain(pending.plan);
      if (now.current.at !== "done" || now.current.done !== pending || !alive.current) return;
      if (r.ok && r.done.effect !== "starting") { changed(); show({ at: "done", done: r.done }); return; }
      if (--left > 0) timer = window.setTimeout(() => { void look(); }, EVERY_MS);
    };
    timer = window.setTimeout(() => { void look(); }, EVERY_MS);
    return () => { window.clearTimeout(timer); };
  }, [pending]);

  const no = useCallback(() => { if (now.current.at === "plan") { turn.current += 1; show({ at: "empty" }); } }, []);
  const settle = useCallback(() => {
    if (isBusy() || now.current.at === "empty" || now.current.at === "done") return;
    turn.current += 1;
    waiting.current = null;
    show({ at: "empty" });
  }, []);

  return { slot, busy, say, propose: (c) => { void propose(c); }, yes: () => { void yes(); }, no, undo: () => { void undo(); }, again: () => { void again(); }, settle };
}
