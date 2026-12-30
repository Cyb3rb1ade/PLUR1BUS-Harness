// The frame of the simple view (D143, canvas page "Einfach": S1Sidebar, S1Phone): six goals, the settings and the way into expert mode on
// the left; on a phone four goals in a bar at the bottom, the rest behind "Mehr".
import { h } from "preact";
import { useEffect, useLayoutEffect, useRef } from "preact/hooks";
import { t, type Key } from "../i18n.ts";
import { registerArea } from "../i18n/index.ts";
import * as area from "../i18n/simple.ts";
import { NotFoundPage } from "./not-found.ts";
import { pageFor } from "../pages/registry.ts";
import type { Route } from "../router.ts";
import type { View } from "../view.ts";
import { expertPathOf } from "../ui-mode.ts";
import { ModeLink } from "../components/mode-link.ts";
import { SIMPLE_LANDING, simplePath } from "./nav.ts";
import { openQuestions, watchQuestions } from "./questions.ts";
import { simplePageFor } from "./registry.ts";
import { glyph, PageGuard, type GlyphName } from "./ui/index.ts";
import "./simple-tokens.css";
import "./simple.css";

registerArea("simple", area);

type Goal = { id: string; path: string; label: Key; icon: GlyphName };
const goal = (id: string, path: string, label: Key, icon: GlyphName): Goal => ({ id, path, label, icon });

// S1Sidebar. Projects and Library have no simple version: they open the existing page inside this frame.
const GOALS: readonly Goal[] = [
  goal("today", simplePath("today"), "nav.today", "today"),
  goal("chat", simplePath("chat"), "nav.chat", "chat"),
  goal("projects", "/projects", "nav.projects", "projects"),
  goal("agents", simplePath("agents"), "nav.agents", "agents"),
  goal("memories", simplePath("memories"), "nav.memoriesShort", "memories"),
  goal("library", "/library", "nav.library", "library"),
];
const SETTINGS = goal("settings", simplePath("settings"), "nav.settings", "settings");
// S1Phone.
const BAR: readonly Goal[] = [GOALS[0]!, GOALS[1]!, GOALS[4]!, goal("more", simplePath("more"), "app.more", "settings")];

/** The goal that is marked while a page is open: the questions belong to Today; on a phone everything without a place in the bar is behind "Mehr". */
function activeGoal(r: Route, goals: readonly Goal[]): string | null {
  const id = r.kind === "simple" || r.kind === "page" ? r.item.id : null;
  if (id === null) return null;
  const at = id === "approvals" ? "today" : id;
  return goals.some((g) => g.id === at) ? at : goals === BAR ? "more" : null;
}

function link(g: Goal, active: string | null, cls: string, size: number, stroke: number): View {
  const open = g.id === "today" ? (openQuestions.value?.length ?? 0) : 0;
  return h("li", { key: g.id }, h("a", { class: cls, href: `#${g.path}`, ...(g.id === active ? { "aria-current": "page" } : {}) },
    glyph(g.icon, size, stroke),
    h("span", { class: "label" }, t(g.label)),
    open > 0 ? h("span", { class: "s-count", "aria-hidden": "true" }, open > 99 ? "99+" : String(open)) : null,
    open > 0 ? h("span", { class: "sr-only" }, t(open === 1 ? "simple.questions.one" : "simple.questions.many", { n: open })) : null));
}

function Side({ r }: { r: Route }): View {
  const active = activeGoal(r, [...GOALS, SETTINGS]);
  return h("aside", { class: "s-side" },
    h("a", { class: "s-mark", href: `#${SIMPLE_LANDING}`, "aria-label": t("nav.wordmarkHome") }, "PLUR", h("span", { class: "one" }, "1"), "BUS"),
    h("nav", { "aria-label": t("nav.main") },
      h("ul", null, GOALS.map((g) => link(g, active, "s-nav", 20, 1.9))),
      h("ul", { class: "s-low" },
        link(SETTINGS, active, "s-nav", 20, 1.9),
        h("li", null, h(ModeLink, { to: "expert", path: expertPathOf(r), class: "s-nav" }, glyph("expert"), h("span", { class: "label" }, t("mode.expert")))))));
}

function Bar({ r }: { r: Route }): View {
  const active = activeGoal(r, BAR);
  return h("nav", { class: "s-bar", "aria-label": t("nav.main") }, h("ul", null, BAR.map((g) => link(g, active, "s-tab", 23, 2))));
}

function Content({ r }: { r: Route }): View {
  if (r.kind === "simple") {
    const Page = simplePageFor(r.item.id);
    return h(PageGuard, { key: r.item.id, title: t(r.item.label) }, h(Page, r.sub === undefined ? { item: r.item } : { item: r.item, sub: r.sub }));
  }
  if (r.kind === "page") {
    const Page = pageFor(r.item.id);
    return h(PageGuard, { key: r.item.id, title: t(r.item.label) }, h("div", { class: "s-borrowed" }, h(Page, r.sub === undefined ? { item: r.item } : { item: r.item, sub: r.sub })));
  }
  return h(NotFoundPage, {});
}

export function SimpleShell({ r }: { r: Route }): View {
  const main = useRef<HTMLElement>(null);
  const first = useRef(true);
  const key = r.kind === "simple" || r.kind === "page" ? r.item.id : r.kind;
  const bare = r.kind === "simple" && r.item.bare === true;
  // Keyboard and screen-reader users land on the new page's heading after a navigation, not on the first load.
  useLayoutEffect(() => {
    if (first.current) { first.current = false; return; }
    main.current?.querySelector<HTMLElement>("h1")?.focus();
  }, [key]);
  useEffect(() => (bare ? undefined : watchQuestions()), [bare]);

  const content = h("main", { id: "main", ref: main, class: "s-main", "data-page": key }, h(Content, { r }));
  if (bare) return h("div", { class: "s-app s-bare" }, content);
  return h("div", { class: "s-app" },
    h("a", { href: "#main", class: "skip-link", onClick: (e: Event) => { e.preventDefault(); main.current?.querySelector<HTMLElement>("h1")?.focus(); } }, t("app.skip")),
    h(Side, { r }), content, h(Bar, { r }));
}
