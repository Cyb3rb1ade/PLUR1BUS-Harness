import { h } from "preact";
import type { View } from "../view.ts";
import { langPref, setLangPref, t, type LangPref } from "../i18n.ts";
import { icon } from "../icons.ts";
import { route } from "../router.ts";
import { simplePathOf } from "../ui-mode.ts";
import { compact } from "../layout.ts";
import { sessionState, signOut } from "../session.ts";
import { ModeLink } from "./mode-link.ts";
import { MoreMenu } from "./more-menu.ts";
import { setThemePref, themePref, type ThemePref } from "../theme.ts";

function select<V extends string>(id: string, label: string, value: V, options: readonly [V, string][], onChange: (v: V) => void): View {
  return h("div", { class: "inline-field" },
    h("label", { for: id }, label),
    h("select", { id, value, onChange: (e: Event) => onChange((e.target as HTMLSelectElement).value as V) },
      options.map(([v, text]) => h("option", { value: v, selected: v === value }, text))));
}

/** Theme and language pickers (system / light / dark; system / English / Deutsch). */
export function PreferenceControls({ idPrefix }: { idPrefix: string }): View {
  return h("div", { class: "prefs" },
    select<ThemePref>(`${idPrefix}-theme`, t("theme.label"), themePref.value,
      [["system", t("theme.system")], ["light", t("theme.light")], ["dark", t("theme.dark")]], setThemePref),
    select<LangPref>(`${idPrefix}-lang`, t("lang.label"), langPref.value,
      [["system", t("lang.system")], ["en", t("lang.en")], ["de", t("lang.de")]], setLangPref));
}

function UserBlock(): View | null {
  const s = sessionState.value;
  if (s.status !== "authenticated") return null;
  return h("div", { class: "user" },
    h("span", { class: "user-name" }, t("user.signedInAs", { name: s.user.id })),
    h("button", { type: "button", class: "btn btn-quiet", onClick: () => { void signOut(); } }, t("user.signOut")));
}

/** The way back to the simple view (D143), to the same subject when it has one there. */
function SimpleViewLink(): View {
  return h(ModeLink, { to: "simple", path: simplePathOf(route.value), class: "btn btn-quiet mode-link" }, icon("simple", 18), h("span", { class: "label" }, t("mode.simple")));
}

/** Header actions. Compact: everything except the page itself moves into a "More" disclosure (rule 5, step 6). */
export function HeaderActions(): View {
  const isCompact = compact.value;
  if (!isCompact) return h("div", { class: "header-actions" }, h(SimpleViewLink, {}), h(PreferenceControls, { idPrefix: "hdr" }), h(UserBlock, {}));
  return h(MoreMenu, { id: "more-panel", label: t("app.more"), class: "header-actions" }, h(SimpleViewLink, {}), h(PreferenceControls, { idPrefix: "more" }), h(UserBlock, {}));
}
