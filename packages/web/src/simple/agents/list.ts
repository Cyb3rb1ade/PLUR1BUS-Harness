import { h } from "preact";
import { useState } from "preact/hooks";
import { t } from "../../i18n.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import { Ask, Avatar, Button, Empty, glyph, Panel, Row, Sentence, SimplePage } from "../ui/index.ts";
import type { SimpleAgent } from "./data.ts";
import { askProps, runMove, type Outcome } from "./life.ts";
import type { Rights } from "./page.ts";
import { shortPersona, statusOf } from "./words.ts";

type Props = { agents: readonly SimpleAgent[]; may: Rights; expert: { href: string; about: string }; reload: () => void };

function Card({ agent }: { agent: SimpleAgent }): View {
  const status = statusOf(agent);
  const who = shortPersona(agent.persona);
  return h("a", { class: "agents-card", href: `#${simplePath("agents", agent.id)}`, "data-off": String(status.tone === "off") },
    h("span", { class: "agents-face" }, h(Avatar, { id: agent.id, name: agent.name, size: "l" })),
    h("span", { class: "agents-name" }, agent.name),
    who === "" ? null : h("span", { class: "agents-who" }, who),
    h("span", { class: "agents-status", "data-tone": status.tone }, status.text));
}

export function AgentList({ agents, may, expert, reload }: Props): View {
  const [asking, setAsking] = useState("");
  const [done, setDone] = useState<Outcome | null>(null);
  const here = agents.filter((a) => !a.archived);
  const away = agents.filter((a) => a.archived);
  const newHref = simplePath("agents", "new");

  return h(SimplePage, { title: t("simpleAgents.title"), expert },
    done === null ? null : h(Sentence, { text: done.text, tone: done.tone, live: true }),
    agents.length === 0
      ? h(Empty, { title: t("simpleAgents.empty.title"), text: t(may.create ? "simpleAgents.empty.text" : "simpleAgents.empty.ask"), icon: "spark" },
        may.create ? h(Button, { kind: "primary", href: newHref }, t("simpleAgents.new")) : null)
      : h("ul", { class: "agents-grid", "aria-label": t("simpleAgents.title") },
        here.map((a) => h("li", { key: a.id }, h(Card, { agent: a }))),
        may.create ? h("li", { key: "+new" }, h("a", { class: "agents-card agents-new", href: `#${newHref}` },
          h("span", { class: "agents-plus", "aria-hidden": "true" }, glyph("plus", 42)),
          h("span", { class: "agents-name" }, t("simpleAgents.new")),
          h("span", { class: "agents-who" }, t("simpleAgents.new.hint")))) : null),
    away.length === 0 ? null : h(Panel, { title: t("simpleAgents.archive"), rows: true },
      away.map((a) => asking === a.id
        ? h("div", { key: a.id, class: "agents-asking" }, h(Ask, {
          ...askProps(a.name, "unarchive"),
          onNo: () => { setAsking(""); },
          onYes: () => runMove(a.id, a.name, "unarchive", (o) => { setDone(o); setAsking(""); reload(); }),
        }))
        : h(Row, { key: a.id, lead: h(Avatar, { id: a.id, name: a.name, size: "xs" }), title: h("a", { class: "agents-link", href: `#${simplePath("agents", a.id)}` }, a.name) },
          may.archive ? h(Button, { size: "s", label: t("simpleAgents.bringBack.named", { name: a.name }), onClick: () => { setDone(null); setAsking(a.id); } }, t("simpleAgents.do.unarchive")) : null))));
}
