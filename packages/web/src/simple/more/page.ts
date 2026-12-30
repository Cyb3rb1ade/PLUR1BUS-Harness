// On a phone the bar has room for four goals (canvas S1Phone); this page holds the others.
import { h } from "preact";
import { t, type Key } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-more.ts";
import { ModeLink } from "../../components/mode-link.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import type { SimplePageProps } from "../registry.ts";
import { glyph, Panel, SimplePage, type GlyphName } from "../ui/index.ts";
import "./simple-more.css";

registerArea("simpleMore", area);

type Goal = { path: string; icon: GlyphName; label: Key; text: Key };
const GOALS: readonly Goal[] = [
  { path: simplePath("agents"), icon: "agents", label: "nav.agents", text: "simpleMore.agents" },
  { path: simplePath("projects"), icon: "projects", label: "nav.projects", text: "simpleMore.projects" },
  { path: simplePath("library"), icon: "library", label: "nav.library", text: "simpleMore.library" },
  { path: simplePath("settings"), icon: "settings", label: "nav.settings", text: "simpleMore.settings" },
];

const words = (g: Goal): View => h("span", { class: "s-row-text" }, h("span", { class: "s-row-title" }, t(g.label)), h("span", { class: "s-row-detail" }, t(g.text)));

export function MorePage({ item }: SimplePageProps): View {
  return h(SimplePage, { title: t("simpleMore.title") },
    h(Panel, { rows: true },
      GOALS.map((g) => h("a", { key: g.path, class: "s-row more-link", href: `#${g.path}` }, glyph(g.icon, 24), words(g), glyph("next", 20, 2.2))),
      h(ModeLink, { to: "expert", path: item.expert, class: "s-row more-link" }, glyph("expert", 24), words({ path: "", icon: "expert", label: "mode.expert", text: "simpleMore.expert" }), glyph("next", 20, 2.2))));
}
