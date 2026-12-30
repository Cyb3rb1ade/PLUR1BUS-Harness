// Page id -> page. One line per page; each page is its own chunk, loaded when its address is opened for the first time.
import { h } from "preact";
import { t } from "../i18n.ts";
import { lazyView } from "../pages/lazy.ts";
import type { View } from "../view.ts";
import type { SimpleItem, SimplePageId } from "./nav.ts";
import { Failed, SimplePage, Waiting } from "./ui/index.ts";

/** What the frame hands to a page: its entry in ./nav.ts and the rest of the address, if any (still encoded: `subSegments` of router.ts decodes it). */
export type SimplePageProps = { item: SimpleItem; sub?: string };
export type SimplePageComponent = (props: SimplePageProps) => View | null;

const page = (load: () => Promise<SimplePageComponent>): SimplePageComponent =>
  lazyView<SimplePageProps>(load, ({ item }, failed, retry) =>
    h("div", { class: "s-arriving" }, h(SimplePage, { title: t(item.label) }, failed ? h(Failed, { failure: { kind: "error", message: "" }, onRetry: retry }) : h(Waiting, {}))));

export const SIMPLE_PAGES: Readonly<Record<SimplePageId, SimplePageComponent>> = {
  today: page(() => import("./today/page.ts").then((m) => m.TodayPage)),
  approvals: page(() => import("./approvals/page.ts").then((m) => m.ApprovalsPage)),
  chat: page(() => import("./chat/page.ts").then((m) => m.ChatPage)),
  projects: page(() => import("./projects/page.ts").then((m) => m.ProjectsPage)),
  agents: page(() => import("./agents/page.ts").then((m) => m.AgentsPage)),
  memories: page(() => import("./memories/page.ts").then((m) => m.MemoriesPage)),
  library: page(() => import("./library/page.ts").then((m) => m.LibraryPage)),
  settings: page(() => import("./settings/page.ts").then((m) => m.SettingsPage)),
  more: page(() => import("./more/page.ts").then((m) => m.MorePage)),
  setup: page(() => import("./setup/page.ts").then((m) => m.SetupPage)),
};

declare const __GALLERY__: boolean | undefined;
let gallery: SimplePageComponent | undefined;

export function simplePageFor(id: SimpleItem["id"]): SimplePageComponent {
  // Written inline so that the bundler drops the gallery from the shipped bundle, as in pages/registry.ts.
  if (typeof __GALLERY__ !== "undefined" && __GALLERY__ && id === "gallery") return (gallery ??= page(() => import("./gallery.ts").then((m) => m.SimpleGallery)));
  return SIMPLE_PAGES[id as SimplePageId];
}
