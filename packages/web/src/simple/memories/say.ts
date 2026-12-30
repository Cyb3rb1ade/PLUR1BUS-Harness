// Everyday words for a memory: what it says, whose it is, and since when.
import { lang, t } from "../../i18n.ts";
import type { MemoryCard } from "../../pages/memory/rpc-types.ts";
import { isDream, nameFromId, type Agent, type Known } from "./model.ts";

/** The sentence of a memory: its short form when it has one. A dream's short form starts with a label (dream_memory.rs) that the page says itself. */
export function sentenceOf(card: MemoryCard): string {
  const s = card.summary.trim() === "" ? card.text.trim() : card.summary.trim();
  return card.origin === "dream" ? s.replace(/^(?:Traum|Dream):\s*/, "") : s;
}

/** A piece of a longer text, cut at a word. */
export function short(s: string, max: number): string {
  const c = [...s.replace(/\s+/g, " ").trim()];
  if (c.length <= max) return c.join("");
  const cut = c.slice(0, max).join("");
  const space = cut.lastIndexOf(" ");
  return `${(space > max / 2 ? cut.slice(0, space) : cut).replace(/[\s,;:.–-]+$/, "")} …`;
}

/** The name of the agent `id`, also of one this person cannot see (a copy that somebody else's agent shared). */
export const nameOf = (id: string, agents: readonly Agent[]): string => agents.find((a) => a.id === id)?.name ?? nameFromId(id);

export function fromWhom(k: Known, agents: readonly Agent[]): string {
  if (isDream(k)) return t("simpleMemories.from.dream", { who: k.agent.name });
  return k.card.sharedBy === undefined ? t("simpleMemories.from.agent", { who: k.agent.name }) : t("simpleMemories.from.shared", { who: nameOf(k.card.sharedBy, agents) });
}

const midnight = (d: Date): number => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
/** Days ago on the person's own calendar; a day of 23 or 25 hours is one day. A clock that runs ahead does not make a "tomorrow". */
const daysAgo = (d: Date, now: Date): number => Math.max(0, Math.round((midnight(now) - midnight(d)) / 86_400_000));
const format = (d: Date, o: Intl.DateTimeFormatOptions): string => new Intl.DateTimeFormat(lang.value, o).format(d);
const dayName = (d: Date, ago: number, now: Date): string =>
  ago < 7 ? format(d, { weekday: "long" }) : format(d, { day: "numeric", month: "long", ...(d.getFullYear() === now.getFullYear() ? {} : { year: "numeric" }) });

/** A heading over the memories of one day: "Today", "Yesterday", "Monday", "December 12". */
export function dayHeading(ms: number | null, now = new Date()): string {
  if (ms === null) return t("simpleMemories.day.none");
  const d = new Date(ms), ago = daysAgo(d, now);
  return ago === 0 ? t("simpleMemories.day.today") : ago === 1 ? t("simpleMemories.day.yesterday") : dayName(d, ago, now);
}

/** The same inside a sentence: "today", "yesterday", "on Monday". */
export function when(ms: number, now = new Date()): string {
  const d = new Date(ms), ago = daysAgo(d, now);
  return ago === 0 ? t("simpleMemories.when.today") : ago === 1 ? t("simpleMemories.when.yesterday") : t("simpleMemories.when.on", { day: dayName(d, ago, now) });
}
export const clock = (ms: number): string => t("simpleMemories.when.clock", { time: format(new Date(ms), { timeStyle: "short" }) });

/** The night of a dream. Dreams also happen in the daytime (the light phase runs every four hours), and then it was no night. */
export function nightHeading(ms: number | null, now = new Date()): string {
  if (ms !== null) {
    const d = new Date(ms), ago = daysAgo(d, now);
    if ((ago === 0 && d.getHours() < 9) || (ago === 1 && d.getHours() >= 21)) return t("simpleMemories.dreams.lastNight");
  }
  return dayHeading(ms, now);
}

/** Splits memories that are sorted by time into days. */
export function byDay(items: readonly Known[], now = new Date()): { day: string; items: Known[] }[] {
  const days: { day: string; items: Known[] }[] = [];
  for (const k of items) {
    const day = dayHeading(k.card.createdAt, now);
    const last = days.at(-1);
    if (last?.day === day) last.items.push(k); else days.push({ day, items: [k] });
  }
  return days;
}
