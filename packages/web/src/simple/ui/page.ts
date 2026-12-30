import { signal } from "@preact/signals";
import { Fragment, h, type ComponentChildren } from "preact";
import { lang, setLangPref, t, type Lang } from "../../i18n.ts";
import { setThemePref, themePref } from "../../theme.ts";
import type { View } from "../../view.ts";
import { glyph } from "./icons.ts";

const LANGS: readonly Lang[] = ["de", "en"];

const osLight = globalThis.matchMedia?.("(prefers-color-scheme: light)");
const light = signal(osLight?.matches ?? false);
osLight?.addEventListener("change", (e) => { light.value = e.matches; });

/** Light or dark. The button is called what it leads to; until somebody presses it, the operating system decides. */
function ThemeToggle(): View {
  const dark = themePref.value === "dark" || (themePref.value === "system" && !light.value);
  const label = t(dark ? "simple.theme.light" : "simple.theme.dark");
  return h("button", { class: "s-theme", type: "button", "aria-label": label, title: label, onClick: () => { setThemePref(dark ? "light" : "dark"); } }, glyph(dark ? "today" : "moon", 18, 2));
}

/** "Deutsch | English" and light or dark, at the top right of every page (not on a phone: there both are behind "Mehr"). Two boxes in a row
 *  for the page's header. */
export function LanguageToggle(): View {
  return h(Fragment, null,
    h("div", { class: "s-lang", role: "group", "aria-label": t("lang.label") },
      LANGS.map((l) => h("button", { key: l, type: "button", lang: l, "aria-pressed": lang.value === l, onClick: () => { setLangPref(l); } }, t(`lang.${l}`)))),
    h(ThemeToggle, {}));
}

export type SimplePageLayout = {
  /** The page's one <h1>; the frame moves the focus here on navigation. Leave it out only when the page draws its own
   *  `h("h1", { tabIndex: -1 }, …)`, as "one question at a time" does. */
  title?: string;
  /** Small line above the heading (a greeting). */
  over?: string;
  /** One sentence under the heading. */
  lead?: string;
  /** big: the sentence about the situation on Today. */
  size?: "normal" | "big";
  /** The heading changes while the page is open and is worth announcing. */
  live?: boolean;
  /** A way back at the top left. */
  back?: { href: string; label: string };
  /** The same subject in expert mode, as the last line of the page: `{ href: "/agents", about: t("nav.agents") }`. */
  expert?: { href: string; about: string };
  /** On a phone without the bar at the bottom, for a page that fills the screen and has its own way back: a conversation, one question. A page
   *  that draws its own frame sets the attribute `data-alone` on it. */
  alone?: true;
  children?: ComponentChildren;
};

/** The frame of every simple page: heading, language, light or dark, content, and the way to the same subject in expert mode.
 *  h(SimplePage, { title: t("nav.agents"), expert: { href: "/agents", about: t("nav.agents") } }, body) */
export function SimplePage({ title, over, lead, size = "normal", live = false, back, expert, alone, children }: SimplePageLayout): View {
  const words = title === undefined ? null : h("div", { class: "s-words", ...(live ? { "aria-live": "polite" } : {}) },
    over === undefined ? null : h("p", { class: "s-over" }, over),
    h("h1", { tabIndex: -1, "data-size": size }, title),
    lead === undefined ? null : h("p", { class: "s-lead" }, lead));
  const way = back === undefined ? null : h("a", { class: "s-back", href: `#${back.href}` }, glyph("back", 20, 2.2), back.label);
  return h("div", { class: "s-page", ...(alone ? { "data-alone": "" } : {}) },
    h("header", { class: "s-head" }, way ?? words, h(LanguageToggle, {})),
    way === null ? null : words,
    children,
    expert === undefined ? null : h("a", { class: "s-expert", href: `#${expert.href}` }, t("simple.expertAbout", { about: expert.about })));
}
