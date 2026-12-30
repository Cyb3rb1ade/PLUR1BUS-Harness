// Canvas S1Settings: seven areas in everyday words, and a field that takes a change as a sentence. Addresses: `#/simple/settings[/<area>]`. On a
// phone the address without an area is the list of areas, and an area stands alone; both are in the page and the styles show one of them.
import { h } from "preact";
import { useEffect, useLayoutEffect, useMemo, useRef } from "preact/hooks";
import { t } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-settings.ts";
import { currentRole, useLoad } from "../../pages/common/load.ts";
import { navigate, subSegments } from "../../router.ts";
import { themePref } from "../../theme.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import type { SimplePageProps } from "../registry.ts";
import { glyph, SimplePage } from "../ui/index.ts";
import { AREAS, areaById, areaPath, type AreaId } from "./areas.ts";
import { AskBar } from "./ask.ts";
import { mayChange } from "./changes.ts";
import { readBasics, type Basics } from "./data.ts";
import { dialState, valueAt } from "./dial.ts";
import { read, type Names } from "./phrases.ts";
import { useDesk } from "./use-desk.ts";
import { AreaView } from "./views.ts";
import "./simple-settings.css";

registerArea("simpleSettings", area);

const localOnlyOf = (data: Basics | null): boolean | undefined => (data?.config.ok ? valueAt(data.config.data.value, "privacy.localOnly") === true : undefined);

/** Three sentences this person can say here and now: only what they may change, and only what would change something. */
function examplesFor(data: Basics, names: Names, role: string | undefined): string[] {
  const agent = data.agents.ok && mayChange(role, "agent") ? data.agents.data[0] : undefined;
  const stage = data.config.ok && mayChange(role, "recall") ? dialState(data.config.data.value).stage : "own";
  return [
    agent === undefined ? "" : t(agent.paused ? "simpleSettings.say.resume" : "simpleSettings.say.pause", { name: agent.name }),
    localOnlyOf(data) === false && mayChange(role, "localOnly") ? t("simpleSettings.say.local") : "",
    stage === "own" ? "" : t(stage === "light" ? "simpleSettings.say.middle" : "simpleSettings.say.less"),
    t(themePref.value === "dark" ? "simpleSettings.say.light" : "simpleSettings.say.dark"), t("simpleSettings.say.language"),
  ].filter((s) => s !== "" && read(s, names).is === "change").slice(0, 3); // an agent called "Aus" cannot be asked for in a sentence
}

export function SettingsPage({ sub }: SimplePageProps): View {
  const role = currentRole();
  const chosen = areaById(subSegments(sub)[0]);
  const shown = chosen ?? AREAS[0]!;
  const { state, reload } = useLoad((signal) => readBasics(role, signal), [role]);
  const data = state.status === "ok" ? state.data : null;
  const names = useMemo<Names | null>(() => (data === null ? null : { agents: data.agents.ok ? data.agents.data : [], channels: data.channels.ok ? data.channels.data : [] }), [data]);

  /** The area this page went to by itself, because a change belongs there. */
  const went = useRef<AreaId | null>(null);
  const open = (id: AreaId): void => { if (id !== chosen?.id) { went.current = id; navigate(areaPath(id)); } };
  const desk = useDesk({ role, names, localOnly: localOnlyOf(data), open, changed: reload });

  // The person went to another area: a preview that nobody answered is dropped. On a phone the link that was pressed is gone then, so the focus
  // moves to the area, and on the way back to its line in the list.
  const heading = useRef<HTMLHeadingElement>(null);
  const list = useRef<HTMLElement>(null);
  const last = useRef(chosen?.id);
  useEffect(() => {
    if (last.current === chosen?.id) return;
    if (went.current !== chosen?.id) desk.settle();
    went.current = null;
  }, [chosen?.id]);
  useLayoutEffect(() => {
    const from = last.current;
    if (from === chosen?.id) return;
    const here = document.activeElement;
    if (here instanceof HTMLElement && here !== document.body && here.checkVisibility()) return;
    (chosen ? heading.current : list.current?.querySelector<HTMLElement>(`[data-area="${from ?? ""}"]`))?.focus();
  }, [chosen?.id]);
  useEffect(() => { last.current = chosen?.id; }, [chosen?.id]);

  const title = t("simpleSettings.title"), name = t(shown.label);
  return h(SimplePage, { title },
    h(AskBar, { desk, examples: data === null || names === null ? [] : examplesFor(data, names, role) }),
    h("div", { class: "settings-areas", "data-open": String(chosen !== undefined) },
      h("nav", { ref: list, class: "settings-list", "aria-label": title }, h("ul", null, AREAS.map((a) => h("li", { key: a.id },
        h("a", { class: "settings-link", href: `#${areaPath(a.id)}`, "data-area": a.id, ...(a.id === shown.id ? { "aria-current": "page" } : {}) },
          glyph(a.icon, 21), h("span", { class: "settings-link-name" }, t(a.label)), h("span", { class: "settings-link-go" }, glyph("next", 20, 2.2))))))),
      h("section", { class: "settings-area", "aria-labelledby": "settings-area" },
        h("a", { class: "settings-back", href: `#${simplePath("settings")}` }, glyph("back", 20, 2.2), t("simpleSettings.allAreas")),
        h("h2", { ref: heading, id: "settings-area", class: "settings-name", tabIndex: -1 }, name),
        h(AreaView, { id: shown.id, data, role, desk, retry: reload }),
        h("a", { class: "s-expert settings-expert", href: `#${shown.expert}` }, t("simple.expertAbout", { about: name })))));
}
