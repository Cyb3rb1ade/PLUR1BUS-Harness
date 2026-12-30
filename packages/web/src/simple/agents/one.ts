import { h } from "preact";
import { useState } from "preact/hooks";
import { formatDateTime, t } from "../../i18n.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import { Ask, Avatar, Button, type DetailItem, Details, Panel, Row, Sentence, SimplePage } from "../ui/index.ts";
import type { Brain, LifeMove, SimpleAgent } from "./data.ts";
import { askProps, runMove, type Outcome } from "./life.ts";
import type { Rights } from "./page.ts";
import { Permissions } from "./permissions.ts";
import { shortPersona, statusOf } from "./words.ts";

function thinksWith({ localOnly, auto, profile, profileId }: Brain): string {
  if (auto) return t("simpleAgents.think.auto");
  if (profileId === null) return t(localOnly ? "simpleAgents.think.localDefault" : "simpleAgents.think.default");
  const model = profile?.model ?? "";
  const family = /claude/i.test(model) ? "Claude" : /gpt/i.test(model) ? "GPT" : /gemini/i.test(model) ? "Gemini" : null;
  return profile?.name ?? family ?? t("simpleAgents.think.chosen");
}

export function OneAgent({ agent, may, reload }: { agent: SimpleAgent; may: Rights; reload: () => void }): View {
  const [asking, setAsking] = useState<LifeMove | null>(null);
  const [done, setDone] = useState<Outcome | null>(null);
  const [granted, setGranted] = useState<readonly DetailItem[]>([]);
  const status = statusOf(agent);
  const name = agent.name;
  const who = shortPersona(agent.persona);
  const awake = !agent.paused && !agent.archived;
  const ask = (move: LifeMove): void => { setDone(null); setAsking(move); };

  const details = [
    { label: t("simpleAgents.detail.id"), value: agent.id },
    ...(agent.createdAt && !Number.isNaN(Date.parse(agent.createdAt)) ? [{ label: t("simpleAgents.detail.created"), value: formatDateTime(new Date(agent.createdAt)) }] : []),
    ...(agent.brain?.profile ? [{ label: t("simpleAgents.detail.model"), value: agent.brain.profile.model }] : []),
  ];

  return h(SimplePage, { back: { href: simplePath("agents"), label: t("simpleAgents.all") }, expert: { href: `/agents/${encodeURIComponent(agent.id)}`, about: t("simpleAgents.title") } },
    done === null ? null : h(Sentence, { text: done.text, tone: done.tone, live: true }),
    h("div", { class: "agents-one" },
      h("section", { class: "agents-me", "data-off": String(!awake) },
        h("span", { class: "agents-face" }, h(Avatar, { id: agent.id, name, size: "xl" })),
        h("h1", { tabIndex: -1 }, name),
        who === "" ? null : h("p", { class: "agents-who" }, who),
        h("p", { class: "agents-status", "data-tone": status.tone }, status.text),
        asking !== null
          ? h(Ask, { ...askProps(name, asking), onNo: () => { setAsking(null); }, onYes: () => runMove(agent.id, name, asking, (o) => { setDone(o); setAsking(null); reload(); }) })
          : h("div", { class: "agents-moves" },
            awake ? h(Button, { kind: "primary", href: simplePath("chat") }, t("simpleAgents.chat")) : null,
            may.pause && !agent.archived ? h(Button, { kind: agent.paused ? "primary" : "plain", onClick: () => { ask(agent.paused ? "resume" : "pause"); } }, t(agent.paused ? "simpleAgents.do.resume" : "simpleAgents.do.pause")) : null,
            may.archive ? h(Button, { kind: agent.archived ? "primary" : "quiet", onClick: () => { ask(agent.archived ? "unarchive" : "archive"); } }, t(agent.archived ? "simpleAgents.do.unarchive" : "simpleAgents.do.archive")) : null)),
      h("div", { class: "agents-facts" },
        agent.persona === "" || agent.persona === who ? null : h(Panel, { title: t("simpleAgents.persona") }, h("p", { class: "agents-persona" }, agent.persona)),
        may.admin
          ? h(Permissions, { agentId: agent.id, name, onDetails: setGranted })
          : h(Panel, { title: t("simpleAgents.may", { name }) }, h("p", { class: "agents-note" }, t("simpleAgents.may.hidden"))),
        h(Panel, { rows: true },
          agent.brain === null ? null : h(Row, { title: t("simpleAgents.think"), detail: h("span", null, thinksWith(agent.brain), agent.brain.localOnly ? ` ${t("simpleAgents.think.local")}` : "") },
            h(Button, { size: "s", href: "/models", label: t("simpleAgents.think.change") }, t("simpleAgents.change"))),
          agent.channels.length === 0 ? null : h(Row, { title: t("simpleAgents.channels"), detail: agent.channels.map((c) => c.charAt(0).toUpperCase() + c.slice(1)).join(", ") }),
          h(Row, { title: t("simpleAgents.memory"), detail: t("simpleAgents.memory.text") },
            h(Button, { size: "s", href: simplePath("memories"), label: t("simpleAgents.memory.look") }, t("simpleAgents.look")))),
        h(Details, { items: [...details, ...granted] }))));
}
