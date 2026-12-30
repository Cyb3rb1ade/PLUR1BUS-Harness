import { effect } from "@preact/signals";
import { h } from "preact";
import type { View } from "./view.ts";
import { useLayoutEffect, useRef } from "preact/hooks";
import { ErrorBoundary } from "./components/error-boundary.ts";
import { HeaderActions } from "./components/controls.ts";
import { closeMenu, menuOpen, Sidebar } from "./components/sidebar.ts";
import { lang, t } from "./i18n.ts";
import { Palette } from "./palette/palette.ts";
import { bindPalette } from "./palette/hotkey.ts";
import { JoinPage } from "./pages/join.ts";
import { LoginPage } from "./pages/login.ts";
import { ConsentPage } from "./pages/consent.ts";
import { lazyView } from "./pages/lazy.ts";
import { NotFoundPage } from "./pages/not-found.ts";
import { pageFor } from "./pages/registry.ts";
import { navigate, path, query, resolve, route, type Route } from "./router.ts";
import { sessionState } from "./session.ts";
import { PageLoading, PageState } from "./components/page-state.ts";
import { frameFor, landing, uiMode } from "./ui-mode.ts";

let returnTo: string | null = null;

/** The frame of the simple view (D143) is a chunk of its own, like a page: expert mode does not pay for it. */
const SimpleShell = lazyView<{ r: Route }>(() => import("./simple/shell.ts").then((m) => m.SimpleShell), (_props, failed, retry) =>
  h("div", { class: "boot" }, failed ? h(PageState, { state: "error", title: t("state.loadFailed.title"), detail: t("state.loadFailed.body"), onRetry: retry }) : h(PageLoading, { label: t("state.loading") })));

/** The first-run setup is open before anybody has signed in, in either look. */
const isSetup = (r: Route): boolean => (r.kind === "page" && r.item.id === "setup") || (r.kind === "simple" && r.item.id === "setup");

/** Auth gate and document-level effects. Returns a disposer. */
export function bindApp(): () => void {
  const stops = [
    effect(() => {
      const s = sessionState.value;
      const r = route.value;
      if (s.status === "checking") return;
      if (s.status === "anonymous" && r.kind !== "login" && r.kind !== "join" && !isSetup(r)) {
        const p = path.value;
        const q = query.value.toString();
        const full = q ? `${p}?${q}` : p;
        const target = resolve(p).kind;
        returnTo = r.kind === "consent" ? full : target === "page" || target === "simple" ? p : null;
        navigate("/login", { replace: true, force: true });
      } else if (s.status === "authenticated" && r.kind === "login") {
        const to = returnTo ?? landing();
        returnTo = null;
        navigate(to, { replace: true, force: true });
      }
    }),
    bindPalette(),
    effect(() => { document.documentElement.lang = lang.value; }),
    effect(() => {
      const r = route.value;
      const name = r.kind === "page" || r.kind === "simple" ? t(r.item.label) : r.kind === "login" ? t("login.title") : r.kind === "consent" ? t("oauth.title") : t("notfound.title");
      document.title = `${name} · PLUR1BUS`;
    }),
  ];
  return () => stops.forEach((s) => s());
}

/** The routed page, from the registry, inside its own error boundary (keyed by page so a navigation resets a failure). */
function Routed({ r }: { r: Route }): View {
  if (r.kind !== "page") return h(NotFoundPage, {});
  const Comp = pageFor(r.item.id);
  const props = r.sub === undefined ? { item: r.item } : { item: r.item, sub: r.sub };
  return h(ErrorBoundary, { key: r.item.id, title: t(r.item.label) }, h(Comp, props));
}

function Shell({ r }: { r: Route }): View {
  const main = useRef<HTMLElement>(null);
  const first = useRef(true);
  const key = r.kind === "page" ? r.item.id : r.kind;
  // Move focus to the page heading on navigation (not on first load), so keyboard and screen-reader users land on the new page.
  useLayoutEffect(() => {
    if (first.current) { first.current = false; return; }
    main.current?.querySelector<HTMLElement>("h1")?.focus();
  }, [key]);

  return h("div", { class: "app", "data-menu": menuOpen.value ? "open" : "closed" },
    // A real in-page link so assistive tech and axe treat it as a skip link; the hash router must not see it, hence preventDefault.
    h("a", { href: "#main", class: "skip-link", onClick: (e: Event) => { e.preventDefault(); main.current?.querySelector<HTMLElement>("h1")?.focus(); } }, t("app.skip")),
    h(Sidebar, {}),
    h("div", { class: "content", inert: menuOpen.value, onKeyDown: (e: KeyboardEvent) => { if (e.key === "Escape") closeMenu(); } },
      h("header", { class: "topbar" }, h(HeaderActions, {})),
      h("main", { id: "main", "data-page": key, ref: main, class: "page" }, h(Routed, { r }))),
    h(Palette, {}));
}

export function App(): View | null {
  const s = sessionState.value;
  const r = route.value;
  if (s.status === "checking") return h("div", { class: "boot", role: "status" }, t("app.loading"));
  if (r.kind === "join") return h(JoinPage, {});
  if (r.kind === "login") return h(LoginPage, {});
  if (r.kind === "consent") return h(ConsentPage, {});
  if (s.status === "anonymous" && isSetup(r)) return r.kind === "simple" ? h(SimpleShell, { r }) : h("main", { id: "main", class: "page" }, h(Routed, { r }));
  if (s.status !== "authenticated") return h("div", { class: "boot", role: "status" }, t("app.loading"));
  return frameFor(r, uiMode.value) === "simple" ? h(SimpleShell, { r }) : h(Shell, { r });
}
