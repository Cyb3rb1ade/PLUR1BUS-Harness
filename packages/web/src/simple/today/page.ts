// Canvas S1Today: one sentence about the situation, the open question to answer right here, the live map, up to three pieces of news.
import { h } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { lang, t } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-today.ts";
import { sessionState } from "../../session.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import { questionText } from "../question-text.ts";
import { openQuestions } from "../questions.ts";
import { Button, Empty, Failed, Sentence, SimplePage, Waiting } from "../ui/index.ts";
import { useToday, type Today } from "./load.ts";
import { LiveMapView } from "./map.ts";
import { healthSettled, liveMap, partOfDay, provenFine, troubleOf, type Count, type Health, type NextJob, type Trouble } from "./model.ts";
import { QuestionRow, type Answer } from "./question.ts";
import "./simple-today.css";

registerArea("simpleToday", area);

type Said = { head: string; sub?: string };
type Hint = { text: string; href: string; action: string };

function saidOf(x: Trouble, h_: Health): Said {
  switch (x.kind) {
    case "core": return { head: t(`simpleToday.core.${x.look}`), sub: t(`simpleToday.core.${x.look}.sub`) };
    case "memory": return x.loading ? { head: t("simpleToday.memory.loading"), sub: t("simpleToday.memory.loading.sub") } : { head: t("simpleToday.memory.down"), sub: t("simpleToday.memory.down.sub") };
    case "channel": {
      const head = x.channels.length === 1 ? t("simpleToday.away.one", { name: x.channels[0]!.name }) : t("simpleToday.away.many", { n: x.channels.length });
      return provenFine({ ...h_, channels: { kind: "ok", value: [] } }) ? { head, sub: t("simpleToday.sub.rest") } : { head };
    }
    case "checks": return { head: x.failed === 1 ? t("simpleToday.checks.one") : t("simpleToday.checks.many", { n: x.failed }) };
  }
}

/** What can be done about it. Nothing for something that only takes a moment. */
function hintOf(x: Trouble): Hint | null {
  switch (x.kind) {
    case "core": return x.look === "starting" ? null : { text: t("simpleToday.checks.note"), href: "/doctor", action: t("simpleToday.why") };
    case "memory": return x.loading ? null : { text: t("simpleToday.checks.note"), href: "/doctor", action: t("simpleToday.why") };
    case "channel": return { text: t(x.channels.every((c) => c.look === "retrying") ? "simpleToday.away.retrying" : "simpleToday.away.broken"), href: "/switchboard", action: t("simpleToday.look") };
    case "checks": return { text: t("simpleToday.checks.note"), href: "/doctor", action: t("simpleToday.why") };
  }
}

const left = (n: number): string => (n === 0 ? t("simpleToday.left.none") : n === 1 ? t("simpleToday.left.one") : t("simpleToday.left.many", { n }));

function whenOf(at: number): string {
  const d = new Date(at), today = new Date(), tomorrow = new Date();
  tomorrow.setDate(today.getDate() + 1);
  const time = new Intl.DateTimeFormat(lang.value, { hour: "numeric", minute: "2-digit" }).format(d);
  if (d.toDateString() === today.toDateString()) return t("simpleToday.when.today", { time });
  if (d.toDateString() === tomorrow.toDateString()) return t("simpleToday.when.tomorrow", { time });
  return t("simpleToday.when.day", { day: new Intl.DateTimeFormat(lang.value, { weekday: "long" }).format(d), time });
}

function counted(c: Count, key: "fresh" | "review"): string {
  if (c.more) return t(`simpleToday.news.${key}.atLeast`, { n: c.n });
  return c.n === 1 ? t(`simpleToday.news.${key}.one`) : t(`simpleToday.news.${key}.many`, { n: c.n });
}

function News({ today, nameOf }: { today: Today; nameOf: (id: string) => string }): View | null {
  const { fresh, review, next } = today;
  const items: { key: string; text: string; href: string; action: string }[] = [];
  if (fresh.kind === "ok" && fresh.value.n > 0) items.push({ key: "fresh", text: counted(fresh.value, "fresh"), href: simplePath("memories"), action: t("simpleToday.look") });
  if (review.kind === "ok" && review.value.n > 0) items.push({ key: "review", text: counted(review.value, "review"), href: simplePath("memories"), action: t("simpleToday.news.sort") });
  if (next.kind === "ok" && next.value !== "none") {
    const job: NextJob = next.value;
    items.push({ key: "next", text: t("simpleToday.news.next", { when: whenOf(job.at), job: job.name, name: nameOf(job.agentId) }), href: "/recurring", action: t("simpleToday.news.change") });
  }
  if (items.length === 0) return null;
  return h("section", { class: "today-news", "aria-label": t("simpleToday.news.region") },
    items.map((i) => h("div", { key: i.key, class: "today-news-item" }, h("p", null, i.text), h("a", { href: `#${i.href}` }, i.action, h("span", { class: "sr-only" }, `: ${i.text}`)))));
}

export function TodayPage(): View {
  const s = sessionState.value;
  const userId = s.status === "authenticated" ? s.user.id : "";
  const today = useToday(userId);
  const questions = openQuestions.value;
  // What the person just decided. It stays until they go on or somebody asks something new.
  const [answered, setAnswered] = useState<{ answer: Answer; name: string; known: ReadonlySet<string> } | null>(null);
  // Answered here: gone from the page at once, before the list has been asked for again.
  const [done, setDone] = useState<ReadonlySet<string>>(new Set());
  const page = useRef<HTMLDivElement>(null);
  useEffect(() => { if (answered !== null && questions?.some((q) => !answered.known.has(q.id))) setAnswered(null); }, [questions, answered]);
  // The buttons went away with the question: the new sentence is the place to continue from.
  useEffect(() => { if (answered !== null) page.current?.querySelector<HTMLElement>("h1")?.focus(); }, [answered]);

  const agents = today.agents.kind === "ok" ? today.agents.value : [];
  const nameOf = (id: string): string => agents.find((a) => a.id === id)?.name ?? id;
  const open = (questions ?? []).filter((q) => !done.has(q.id));
  const first = open[0];
  const trouble = troubleOf(today.health);
  const fine = provenFine(today.health);

  let said: Said;
  let hint: Hint | null = trouble === null ? null : hintOf(trouble);
  if (answered !== null) said = { head: answered.answer === "gone" ? t("simpleToday.ask.gone") : t(`simpleToday.head.${answered.answer}`, { name: answered.name }), sub: left(open.length) };
  else if (first !== undefined) {
    said = { head: t("simpleToday.head.waiting", { name: nameOf(first.subject.id) }) };
    if (open.length > 1) said.sub = open.length === 2 ? t("simpleToday.after.one") : t("simpleToday.after.many", { n: open.length - 1 });
    else if (fine) said.sub = t("simpleToday.sub.rest");
    // The question comes first, but what is broken is not kept back.
    if (trouble !== null) { const x = saidOf(trouble, today.health); hint = hint === null ? { text: x.head, href: "/doctor", action: t("simpleToday.why") } : { ...hint, text: x.head }; }
  } else if (trouble !== null) said = saidOf(trouble, today.health);
  else if (questions !== null && fine) said = { head: t("simpleToday.head.fine"), sub: t("simpleToday.sub.fine") };
  else if (!healthSettled(today.health)) said = { head: t("simpleToday.title") };
  else said = { head: t(questions === null ? "simpleToday.head.welcome" : "simpleToday.head.quiet") };

  const hello = t(`simpleToday.hello.${partOfDay(new Date())}`);
  const over = today.myName === null ? hello : t("simpleToday.helloName", { hello, name: today.myName });
  const waiting = new Set(open.filter((q) => q.subject.kind === "agent" || q.subject.kind === "subagent").map((q) => q.subject.id));
  const channels = today.health.channels.kind === "ok" ? today.health.channels.value : [];
  const fresh = today.fresh.kind === "ok" && today.fresh.value.n > 0 ? t("simpleToday.map.new", { n: today.fresh.value.more ? `${today.fresh.value.n}+` : today.fresh.value.n }) : null;

  return h("div", { class: "today-page", ref: page },
    h(SimplePage, { over, title: said.head, size: "big", live: true, ...(said.sub === undefined ? {} : { lead: said.sub }) },
      answered !== null && first !== undefined
        ? h(Sentence, { tone: "good", text: t("simpleToday.nextQuestion", { sentence: questionText(first, nameOf(first.subject.id)).sentence }), actions: h(Button, { kind: "primary", href: simplePath("approvals", first.id) }, t("simpleToday.goOn")) })
        : null,
      answered === null && first !== undefined
        ? h(QuestionRow, {
          key: first.id, approval: first, name: nameOf(first.subject.id),
          onAnswered: (answer) => { setDone(new Set([...done, first.id])); setAnswered({ answer, name: nameOf(first.subject.id), known: new Set(open.map((q) => q.id)) }); },
        })
        : null,
      hint === null ? null : h(Sentence, { tone: "warn", text: hint.text, actions: h(Button, { href: hint.href, ...(first === undefined ? { kind: "primary" as const } : {}) }, hint.action) }),
      today.agents.kind === "wait" ? h("div", { class: "today-map today-map-wait" }, h(Waiting, {}))
        : today.agents.kind === "failed" ? (trouble?.kind === "core" ? null : h(Failed, { failure: { kind: "error", message: "" }, title: t("simpleToday.agentsFailed") }))
        : agents.length > 0 ? h(LiveMapView, { map: liveMap(agents, channels, waiting, t("simpleToday.map.browser")), fresh })
        : today.agents.kind === "ok" ? h(Empty, { title: t("simpleToday.nobody.title"), text: t("simpleToday.nobody.text"), icon: "agents" }, h(Button, { kind: "primary", href: simplePath("agents") }, t("simpleToday.nobody.create")))
        : null,
      h(News, { today, nameOf })));
}
