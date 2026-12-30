// The live map of the canvas: channels lead to agents, all agents lead to one memory. Three columns of equally high rows with a strip of
// wires between them, so a wire always meets the middle of its row without measuring anything. A pulse runs only along a wire that is in
// use right now (the agent's own activity, `agent.activity`); the API does not say which channel is busy, so those wires stay still.
import { h } from "preact";
import { useState } from "preact/hooks";
import { t, type Key } from "../../i18n.ts";
import type { View } from "../../view.ts";
import { simplePath } from "../nav.ts";
import { Avatar, duoOf } from "../ui/index.ts";
import { rowY, wire, type LiveMap, type MapAgent } from "./model.ts";

const doing = (a: MapAgent): string => t(`simpleToday.doing.${a.waiting ? "waiting" : a.paused ? "paused" : a.doing}` as Key);
const busy = (a: MapAgent): boolean => !a.paused && !a.waiting && a.doing !== "idle";
/** Where the wires meet at the memory: the orb sits a little above the middle, its name below it. */
const ORB_Y = 460;

export function LiveMapView({ map, fresh }: { map: LiveMap; fresh: string | null }): View {
  const [picked, setPicked] = useState<string | null>(null);
  const { channels, agents, links } = map;
  const pick = (id: string): void => { setPicked(picked === id ? null : id); };
  const cid = (i: number): string => `c:${channels[i]!.id}`;
  const aid = (i: number): string => `a:${agents[i]!.id}`;
  // Picking somebody dims everything that has nothing to do with them.
  const near = (id: string): boolean => picked === null || picked === id || links.some((l) => (cid(l.from) === picked && aid(l.to) === id) || (aid(l.to) === picked && cid(l.from) === id));
  const agentLit = (i: number): boolean => picked === null || picked === aid(i) || links.some((l) => l.to === i && cid(l.from) === picked);
  const node = (id: string, cls: string): object => ({ type: "button", class: cls, "aria-pressed": picked === id, "data-dim": String(!near(id)), onClick: () => { pick(id); } });

  const reach = (i: number): string | null => {
    const names = links.filter((l) => l.to === i && !l.off).map((l) => channels[l.from]!.name);
    return names.length === 0 ? null : t("simpleToday.map.reach", { name: agents[i]!.name, list: names.join(", ") });
  };

  return h("section", { class: "today-map", "aria-label": t("simpleToday.map.region"), "data-channels": String(channels.length > 0) },
    channels.length === 0 ? null : h("ul", { class: "today-channels", "aria-label": t("simpleToday.map.channels") }, channels.map((c, i) => h("li", { key: c.id },
      h("button", node(cid(i), "today-channel"), h("span", { class: "today-dot", "data-look": c.look, "aria-hidden": "true" }), h("span", { class: "today-name" }, c.name), h("span", { class: "sr-only" }, `, ${t(`simpleToday.channel.${c.look}`)}`))))),
    channels.length === 0 ? null : h("svg", { class: "today-wires today-in", viewBox: "0 0 100 1000", preserveAspectRatio: "none", "aria-hidden": "true", focusable: "false" },
      links.map((l) => h("path", {
        key: `${l.from}-${l.to}`, d: wire(rowY(l.from, channels.length), rowY(l.to, agents.length)), "data-colour": l.off ? "off" : duoOf(agents[l.to]!.id).a,
        "data-dim": String(picked !== null && picked !== cid(l.from) && picked !== aid(l.to)),
      }))),
    h("ul", { class: "today-agents", "aria-label": t("simpleToday.map.agents") }, agents.map((a, i) => {
      const how = reach(i);
      return h("li", { key: a.id },
        h("button", node(aid(i), "today-agent"), h(Avatar, { id: a.id, name: a.name, waiting: a.waiting }),
          h("span", { class: "today-who" }, h("span", { class: "today-name" }, a.name), h("span", { class: "today-doing", "data-waiting": String(a.waiting) }, doing(a))),
          how === null ? null : h("span", { class: "sr-only" }, `. ${how}`)));
    })),
    h("svg", { class: "today-wires today-out", viewBox: "0 0 100 1000", preserveAspectRatio: "none", "aria-hidden": "true", focusable: "false" },
      agents.map((a, i) => h("path", { key: a.id, d: wire(rowY(i, agents.length), ORB_Y), "data-colour": duoOf(a.id).b, "data-dim": String(!agentLit(i)) })),
      agents.map((a, i) => (busy(a) && agentLit(i) ? h("path", { key: `p-${a.id}`, class: "today-pulse", d: wire(rowY(i, agents.length), ORB_Y) }) : null))),
    h("a", { class: "today-memory", href: `#${simplePath("memories")}`, "aria-label": [t("simpleToday.map.openMemory"), ...(fresh === null ? [] : [fresh])].join(", ") },
      h("span", { class: "today-orb", "aria-hidden": "true" }, "1"),
      h("span", { class: "today-memory-words" }, h("span", { class: "today-name" }, t("simpleToday.map.memory")), fresh === null ? null : h("span", { class: "today-doing" }, fresh))),
    map.more > 0 ? h("a", { class: "today-more", href: `#${simplePath("agents")}` }, t("simpleToday.map.more", { n: map.more })) : null);
}
