// What the views of the page share while it is open: the list as far as it is loaded, and what has been forgotten in the meantime.
import { useCallback, useEffect, useMemo, useRef, useState, type MutableRef } from "preact/hooks";
import type { Failure } from "../../pages/common/load.ts";
import { Feed, type Agent, type Forgotten, type Known, type Rights, type Trouble } from "./model.ts";

/** Memories the page wants to have before it stops asking by itself. */
const FIRST = 10;

export type FeedState = {
  feed: Feed;
  busy: boolean;
  /** Fetches parts until `enough` holds, the beginning is reached, or `rounds` parts were asked for. A call while another runs does nothing. */
  load: (enough: () => boolean, step?: number, rounds?: number) => Promise<void>;
  /** Whether the dreams view has already gone back through the list on its own. */
  looked: MutableRef<boolean>;
  /** The last memory that was forgotten keeps its place in the list with a note; the ones before it are left out. */
  last: { k: Known; r: Extract<Forgotten, { ok: true }> } | null;
  shown: (items: readonly Known[]) => Known[];
  forgot: (k: Known, r: Extract<Forgotten, { ok: true }>) => void;
  also: (id: string) => void;
};

export function useFeed(agents: readonly Agent[], rights: Rights): FeedState {
  const feed = useMemo(() => new Feed(agents), [agents]);
  const [, draw] = useState(0);
  const [busy, setBusy] = useState(true);
  const [gone, setGone] = useState<ReadonlySet<string>>(new Set());
  const [last, setLast] = useState<FeedState["last"]>(null);
  const running = useRef<AbortController | null>(null);
  const looked = useRef(false);

  const load = useCallback(async (enough: () => boolean, step?: number, rounds = 5): Promise<void> => {
    if (running.current !== null) return;
    const ctl = running.current = new AbortController();
    setBusy(true);
    try {
      for (let i = 0; i < rounds; i++) {
        await feed.load(ctl.signal, step);
        if (ctl.signal.aborted) return;
        rights.saw(feed.known);
        draw((n) => n + 1);
        if (!feed.more || enough()) break;
      }
    } catch { /* only an abort comes through: the page is gone */ } finally {
      if (running.current === ctl) { running.current = null; setBusy(false); }
    }
  }, [feed]);
  useEffect(() => {
    void load(() => feed.known.length >= FIRST);
    return () => { running.current?.abort(); running.current = null; };
  }, [load]);

  const forget = (id: string): void => { setGone((s) => new Set([...s, id])); };
  return {
    feed, busy, load, looked, last,
    shown: (items) => items.filter((k) => !gone.has(k.card.id) || k.card.id === last?.k.card.id),
    forgot: (k, r) => { forget(k.card.id); setLast({ k, r }); },
    also: forget,
  };
}

/** The one reason to tell when nobody answered: something to try again comes first, then a missing function, then a missing right. */
export function reasonFor(troubles: readonly Trouble[]): Failure {
  for (const kind of ["error", "not-found", "unavailable", "forbidden"] as const) { const x = troubles.find((y) => y.failure.kind === kind); if (x) return x.failure; }
  return { kind: "error", message: "" };
}
