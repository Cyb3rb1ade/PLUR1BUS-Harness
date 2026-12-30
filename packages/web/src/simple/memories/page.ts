// Canvas S1Memories: search and sentences, things to sort out one at a time, dreams as text to read.
// Addresses: #/simple/memories, .../review, .../dreams.
import { Fragment, h } from "preact";
import { useMemo, useState } from "preact/hooks";
import { t } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-memories.ts";
import { currentRole, useLoad, type Failure } from "../../pages/common/load.ts";
import { navigate, subSegments } from "../../router.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import type { SimplePageProps } from "../registry.ts";
import { Button, Empty, Failed, SimplePage, Waiting } from "../ui/index.ts";
import { DreamsView } from "./dreams.ts";
import { ListView } from "./list.ts";
import { loadAgents, reasonOf, Rights, type Agent } from "./model.ts";
import { ReviewView, useReview } from "./review.ts";
import { useFeed } from "./state.ts";
import { Views, type ViewDef } from "./views.ts";
import "./simple-memories.css";

registerArea("simpleMemories", area);

type ViewId = "list" | "review" | "dreams";
const viewOf = (sub: string | undefined): ViewId => { const s = subSegments(sub)[0]; return s === "review" || s === "dreams" ? s : "list"; };
/** The same view in expert mode (pages/memory/index.ts). */
const EXPERT: Readonly<Record<ViewId, string>> = { list: "", review: "/curation", dreams: "/dreams" };

export function MemoriesPage({ item, sub }: SimplePageProps): View {
  const view = viewOf(sub);
  const role = currentRole();
  const { state, reload } = useLoad(async (signal): Promise<Agent[] | Failure> => {
    try { return await loadAgents(role, signal); } catch (e) { if (signal.aborted) throw e; return reasonOf(e); }
  }, [role]);
  const agents = state.status === "ok" ? state.data : null;
  const body = agents === null ? h(Waiting, {})
    : !Array.isArray(agents) ? h(Failed, { failure: agents, onRetry: reload })
    : agents.length === 0 ? h(Empty, { title: t("simpleMemories.noAgents.title"), text: t("simpleMemories.noAgents.text"), icon: "agents" }, h(Button, { kind: "primary", href: simplePath("agents") }, t("simpleMemories.noAgents.go")))
    : h(Remembered, { agents, role, view });
  // The frame stays the same while the content arrives: the heading keeps the focus that the shell gives it.
  return h(SimplePage, { title: t("simpleMemories.title"), expert: { href: `${item.expert}${EXPERT[view]}`, about: t("nav.memoriesShort") } }, body);
}

function Remembered({ agents, role, view }: { agents: readonly Agent[]; role: string | undefined; view: ViewId }): View {
  const rights = useMemo(() => new Rights(role, agents), [role, agents]);
  const feed = useFeed(agents, rights);
  const review = useReview(agents, role);
  const [typed, setTyped] = useState("");
  const n = review.open.length;
  const views: ViewDef[] = [
    { id: "list", label: t("simpleMemories.view.list"), panel: () => h(ListView, { agents, rights, state: feed, typed, onType: setTyped }) },
    ...(review.there || view === "review" ? [{
      id: "review", label: t("simpleMemories.view.review"), panel: () => h(ReviewView, { s: review }),
      ...(n === 0 ? {} : { count: { shown: review.more ? `${n}+` : String(n), means: t(n === 1 ? "simpleMemories.view.one" : "simpleMemories.view.many", { n }) } }),
    }] : []),
    { id: "dreams", label: t("simpleMemories.view.dreams"), panel: () => h(DreamsView, { state: feed }) },
  ];
  return h(Fragment, null, h(Views, { label: t("simpleMemories.views"), views, selected: view, onSelect: (id) => { navigate(id === "list" ? simplePath("memories") : simplePath("memories", id)); } }));
}
