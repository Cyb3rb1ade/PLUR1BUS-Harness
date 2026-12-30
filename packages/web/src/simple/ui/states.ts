// What a part of a page shows while it has nothing to show: it is loading, it is empty, it failed, everything is done.
import { h, type ComponentChildren } from "preact";
import { useErrorBoundary, useLayoutEffect, useRef } from "preact/hooks";
import { t } from "../../i18n.ts";
import type { Failure } from "../../pages/common/load.ts";
import type { View } from "../../view.ts";
import { Button } from "./button.ts";
import { glyph, type GlyphName } from "./icons.ts";
import { SimplePage } from "./page.ts";

/** Loading. Announced politely; the page around it stays as it is. `h(Waiting, {})` */
export function Waiting({ text, children }: { text?: string; children?: ComponentChildren }): View {
  return h("div", { class: "s-state", "data-state": "loading", role: "status", "aria-busy": "true" },
    h("span", { class: "s-dots", "aria-hidden": "true" }, h("i", null), h("i", null), h("i", null)),
    h("p", { class: "s-state-text" }, text ?? t("simple.loading")),
    children);
}

/** Nothing there yet: say so in the page's own words, and what to do about it if there is something. */
export function Empty({ title, text, icon = "memories", children }: { title: string; text?: string; icon?: GlyphName; children?: ComponentChildren }): View {
  return h("div", { class: "s-state", "data-state": "empty" },
    h("span", { class: "s-state-icon" }, glyph(icon, 30)),
    h("h2", { class: "s-state-title" }, title),
    text === undefined ? null : h("p", { class: "s-state-text" }, text),
    children === undefined ? null : h("div", { class: "s-actions" }, children));
}

/** A call failed. The reason is told in everyday words; the server's own message never reaches the page. */
export function Failed({ failure, onRetry, title }: { failure: Failure; onRetry?: () => void; title?: string }): View {
  const kind = failure.kind === "forbidden" ? "forbidden" : failure.kind === "unavailable" ? "unavailable" : "error";
  return h("div", { class: "s-state", "data-state": kind, ...(kind === "error" ? { role: "alert" } : {}) },
    h("span", { class: "s-state-icon" }, glyph(kind === "forbidden" ? "lock" : kind === "unavailable" ? "expert" : "warn", 30)),
    h("h2", { class: "s-state-title" }, title ?? t(`simple.${kind}.title`)),
    h("p", { class: "s-state-text" }, t(`simple.${kind}.text`)),
    // Asking again does not change a missing right or a missing function.
    onRetry !== undefined && kind === "error" ? h("div", { class: "s-actions" }, h(Button, { onClick: onRetry }, t("simple.retry"))) : null);
}

/** The large tick: nothing left to do here. */
export function AllDone({ title, text, children }: { title: string; text?: string; children?: ComponentChildren }): View {
  return h("div", { class: "s-state s-done", "data-state": "done", role: "status" },
    h("span", { class: "s-done-mark", "aria-hidden": "true" }, glyph("check", 60, 2.6)),
    h("h2", { class: "s-done-title" }, title),
    text === undefined ? null : h("p", { class: "s-state-text" }, text),
    children === undefined ? null : h("div", { class: "s-actions" }, children));
}

/** Catches a render error of one page and offers to try again; the frame around it keeps working. The shell keys it by page. */
export function PageGuard({ title, children }: { title: string; children?: ComponentChildren }): View | null {
  const [error, reset] = useErrorBoundary((e) => { console.error("page failed to render", e); });
  const box = useRef<HTMLDivElement>(null);
  const failed = error !== undefined;
  useLayoutEffect(() => { if (failed) box.current?.querySelector<HTMLElement>("h1")?.focus(); }, [failed]);
  if (!failed) return h("div", { class: "s-guard" }, children);
  return h("div", { ref: box, class: "s-guard" }, h(SimplePage, { title }, h(Failed, { failure: { kind: "error", message: "" }, onRetry: reset })));
}
