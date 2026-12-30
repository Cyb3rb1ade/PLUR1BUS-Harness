// The three views of the page as tabs. Like components/tabs.ts, with a number behind a name: the board (canvas S1Memories) marks how many
// questions wait. The classes are the ones of that component, so `.s-tabs` in ../simple.css styles both.
import { h } from "preact";
import { useId, useRef } from "preact/hooks";
import type { View } from "../../view.ts";

export type ViewDef = {
  id: string;
  label: string;
  /** The number to show, and what it means for assistive technology. */
  count?: { shown: string; means: string };
  /** Drawn only while the view is selected. */
  panel: () => View;
};

/** ARIA tabs with automatic activation: one stop for Tab, the arrow keys, Home and End move and select. */
export function Views({ label, views, selected, onSelect }: { label: string; views: readonly ViewDef[]; selected: string; onSelect: (id: string) => void }): View {
  const base = useId();
  const list = useRef<HTMLDivElement>(null);
  const at = Math.max(0, views.findIndex((v) => v.id === selected));
  const onKeyDown = (e: KeyboardEvent): void => {
    if (e.altKey || e.ctrlKey || e.metaKey) return; // Alt+Left/Right is the browser's history
    // From the tab with the focus: the address, and with it `selected`, follows a moment later.
    const tabs = Array.from(list.current?.querySelectorAll<HTMLElement>("[role=tab]") ?? []);
    const from = tabs.findIndex((x) => x === document.activeElement), n = tabs.length;
    const to = ({ ArrowRight: (from + 1) % n, ArrowLeft: (from - 1 + n) % n, Home: 0, End: n - 1 } as Partial<Record<string, number>>)[e.key];
    if (from < 0 || to === undefined) return;
    e.preventDefault();
    tabs[to]?.focus();
    onSelect(views[to]!.id);
  };
  return h("div", { class: "s-tabs memories-views" },
    h("div", { ref: list, class: "tablist", role: "tablist", "aria-label": label, onKeyDown },
      views.map((v, i) => h("button", {
        key: v.id, id: `${base}-tab-${v.id}`, type: "button", role: "tab", class: "tab memories-tab", "aria-selected": i === at, "aria-controls": `${base}-panel-${v.id}`,
        tabIndex: i === at ? 0 : -1, onClick: () => { onSelect(v.id); },
      }, v.label, v.count === undefined ? null : [
        h("span", { key: "n", class: "s-count", "aria-hidden": "true" }, v.count.shown), h("span", { key: "m", class: "sr-only" }, v.count.means),
      ]))),
    views.map((v, i) => h("div", {
      key: v.id, id: `${base}-panel-${v.id}`, class: "tabpanel memories-panel", role: "tabpanel", "aria-labelledby": `${base}-tab-${v.id}`, tabIndex: 0, hidden: i !== at,
    }, i === at ? v.panel() : null)));
}
