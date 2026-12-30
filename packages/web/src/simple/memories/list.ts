// The view "Memories": search, and all memories by day.
import { h } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { lang, t } from "../../i18n.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import { Button, Empty, Failed, glyph, Panel, Sentence, Waiting } from "../ui/index.ts";
import { ForgottenNote } from "./forgotten.ts";
import { DEEP_LOOK, FIRST_LOOK, search, type Agent, type Found, type Known, type Rights, type Trouble } from "./model.ts";
import { MemoryRow } from "./row.ts";
import { byDay } from "./say.ts";
import { reasonFor, type FeedState } from "./state.ts";

/** How long the page waits for the next letter, and from how many letters on it asks. */
const PAUSE = 300;
const MIN = 2;
/** Matches and near ones to show first, and how many more each time. */
const HITS = 20;
const NEAR = 5;

type Search = { active: boolean; busy: boolean; answer: { query: string; found: Found } | null; now: () => void; deeper: () => void };

/** Asks after a pause in typing; a newer question ends the one before, so an older answer never replaces a newer one. */
function useSearch(agents: readonly Agent[], rights: Rights, typed: string): Search {
  const query = typed.trim().replace(/\s+/g, " ");
  const active = [...query].length >= MIN;
  const [answer, setAnswer] = useState<Search["answer"]>(null);
  const [rush, setRush] = useState(0);
  const served = useRef(0);
  const [deep, setDeep] = useState("");
  const limit = deep === query ? DEEP_LOOK : FIRST_LOOK;
  useEffect(() => {
    const wait = rush === served.current ? PAUSE : 0;
    served.current = rush;
    if (!active) { setAnswer(null); return undefined; }
    const ctl = new AbortController();
    const timer = setTimeout(() => {
      // Only an abort rejects; an agent that fails is part of the answer.
      search(agents, query, ctl.signal, limit).then((found) => { if (!ctl.signal.aborted) { rights.saw([...found.hits, ...found.near]); setAnswer({ query, found }); } }, () => undefined);
    }, wait);
    return () => { clearTimeout(timer); ctl.abort(); };
  }, [agents, query, rush, limit]);
  const again = (): void => { setRush((n) => n + 1); };
  return { active, busy: active && (answer?.query !== query || answer.found.limit !== limit), answer, now: again, deeper: () => { setDeep(query); again(); } };
}

/** The agents that did not answer. One that the person may not read is not mentioned: nothing is missing that would be theirs to see. */
function Missing({ troubles, onRetry }: { troubles: readonly Trouble[]; onRetry: () => void }): View | null {
  const silent = troubles.filter((x) => x.failure.kind !== "forbidden");
  if (silent.length === 0) return null;
  const who = new Intl.ListFormat(lang.value, { type: "conjunction" }).format(silent.map((x) => x.agent.name));
  return h(Sentence, {
    tone: "warn", live: true, text: t(silent.length === 1 ? "simpleMemories.missing.one" : "simpleMemories.missing.many", { who }),
    ...(silent.some((x) => x.failure.kind === "error") ? { actions: h(Button, { size: "s", onClick: onRetry }, t("simple.retry")) } : {}),
  });
}

export type ListProps = { agents: readonly Agent[]; rights: Rights; state: FeedState; typed: string; onType: (s: string) => void };

export function ListView({ agents, rights, state, typed, onType }: ListProps): View {
  const [open, setOpen] = useState<string | null>(null);
  const s = useSearch(agents, rights, typed);
  const box = useRef<HTMLDivElement>(null);
  const place = s.active ? `? ${s.answer?.query ?? ""}` : "";
  useEffect(() => state.settle, [place]);

  const rows = (items: readonly Known[], timed: boolean): View => h(Panel, { rows: true }, h("ul", { class: "memories-list" }, items.map((k) => {
    const id = k.card.id;
    if (state.last?.k.card.id === id) return h(ForgottenNote, { key: id, k, r: state.last.r, agents, rights, onAlso: state.also });
    return h(MemoryRow, { key: id, k, agents, rights, timed, open: open === id, onToggle: () => { setOpen(open === id ? null : id); }, onForgotten: (r) => { state.forgot(k, r); } });
  })));

  return h("div", { ref: box, class: "memories-known" },
    h("form", { role: "search", onSubmit: (e: Event) => { e.preventDefault(); s.now(); } },
      h("label", { class: "memories-search" }, glyph("search", 24, 2.1), h("span", { class: "sr-only" }, t("simpleMemories.search.label")),
        h("input", {
          type: "search", autocomplete: "off", enterkeyhint: "search", maxLength: 500, placeholder: t("simpleMemories.search.label"), value: typed,
          onInput: (e: Event) => { onType((e.target as HTMLInputElement).value); },
        }),
        s.busy ? h("span", { class: "s-dots", "aria-hidden": "true" }, h("i", null), h("i", null), h("i", null)) : null)),
    // Always there, so that what became of a memory is announced even when the next question takes the focus.
    h("p", { class: "sr-only", role: "status" }, state.last === null ? "" : t(`simpleMemories.forget.${state.last.r.how}`)),
    s.active ? h(Results, { s, state, agents, rows }) : h(Days, { state, rows, box }));
}

type Rows = (items: readonly Known[], timed: boolean) => View;

function Results({ s, state, agents, rows }: { s: Search; state: FeedState; agents: readonly Agent[]; rows: Rows }): View {
  const [round, setRound] = useState(0);
  const query = s.answer?.query;
  useEffect(() => { setRound(0); }, [query]);
  if (s.answer === null) return h(Waiting, { text: t("simpleMemories.search.busy") });
  const { found } = s.answer;
  const hits = state.shown(found.hits), near = state.shown(found.near);
  if (hits.length + near.length === 0) {
    return found.troubles.length === agents.length ? h(Failed, { failure: reasonFor(found.troubles), onRetry: s.now })
      : h("div", { class: "memories-known" }, h(Missing, { troubles: found.troubles, onRetry: s.now }), h(Empty, { title: t("simpleMemories.search.none"), text: t("simpleMemories.search.noneText"), icon: "search" }));
  }
  const some = HITS * (round + 1), few = (hits.length === 0 ? 2 * NEAR : NEAR) + HITS * round;
  const deeper = found.truncated && found.limit < DEEP_LOOK;
  const rest = hits.length > some || near.length > few;
  const told = hits.length === 0 ? t("simpleMemories.search.nearest") : t(hits.length === 1 ? "simpleMemories.search.one" : "simpleMemories.search.many", { n: hits.length });
  return h("div", { class: "memories-known", "aria-busy": s.busy },
    h("p", { class: "sr-only", role: "status" }, s.busy ? t("simpleMemories.search.busy") : told),
    h(Missing, { troubles: found.troubles, onRetry: s.now }),
    h("h2", { class: "memories-day" }, told),
    hits.length === 0 ? null : rows(hits.slice(0, some), false),
    near.length === 0 || hits.length === 0 ? null : h("h2", { class: "memories-day" }, t("simpleMemories.search.near")),
    near.length === 0 ? null : rows(near.slice(0, few), false),
    rest || deeper
      ? h("div", { class: "memories-end" }, h(Button, { busy: s.busy, onClick: () => { setRound(round + 1); if (!rest) s.deeper(); } }, t("simpleMemories.search.more")))
      : found.truncated ? h("p", { class: "memories-end" }, t("simpleMemories.search.limit")) : null);
}

function Days({ state, rows, box }: { state: FeedState; rows: Rows; box: { current: HTMLDivElement | null } }): View {
  const { feed, busy, load } = state;
  const items = state.shown(feed.known);
  const again = (): void => { void load(() => true); };
  if (items.length === 0) {
    if (busy) return h(Waiting, {});
    if (feed.allFailed) return h(Failed, { failure: reasonFor(feed.troubles), onRetry: again });
    if (!feed.more) {
      return h("div", { class: "memories-known" }, h(Missing, { troubles: feed.troubles, onRetry: again }),
        h(Empty, { title: t("simpleMemories.empty.title"), text: t("simpleMemories.empty.text") }, h(Button, { kind: "primary", href: simplePath("chat") }, t("simpleMemories.empty.go"))));
    }
  }
  const older = async (): Promise<void> => {
    const before = feed.known.length, seen = box.current?.querySelectorAll(".memories-item").length ?? 0;
    await load(() => feed.known.length >= before + 10);
    // The button goes away with the last part; the first memory that is new takes the focus over.
    if (!feed.more) requestAnimationFrame(() => { if (document.activeElement === null || document.activeElement === document.body) box.current?.querySelectorAll<HTMLElement>(".memories-item")[seen]?.querySelector<HTMLElement>("button")?.focus(); });
  };
  return h("div", { class: "memories-known" },
    h(Missing, { troubles: feed.troubles, onRetry: again }),
    byDay(items).map((d) => [h("h2", { key: `${d.day}-h`, class: "memories-day" }, d.day), h("div", { key: d.day }, rows(d.items, true))]),
    feed.more ? h("div", { class: "memories-end" }, h(Button, { busy, onClick: () => { void older(); } }, busy ? t("simple.loading") : t("simpleMemories.older")))
      : feed.ended ? h("p", { class: "memories-end" }, t("simpleMemories.ended")) : null);
}
