// Canvas S1Agents: a card per agent; who it is, what it may do, what it thinks with; pause, archive with the way back, and a new
// agent in one step. Nothing is deleted here. Every button that would fail for the signed-in role is left out.
import { h } from "preact";
import { useEffect, useRef } from "preact/hooks";
import { t } from "../../i18n.ts";
import { registerArea } from "../../i18n/index.ts";
import * as area from "../../i18n/simple-agents.ts";
import { currentRole, roleIn, useLoad } from "../../pages/common/load.ts";
import { subSegments } from "../../router.ts";
import type { View } from "../../view.ts";
import type { SimplePageProps } from "../registry.ts";
import { Button, Empty, Failed, SimplePage, Waiting } from "../ui/index.ts";
import { readAgents } from "./data.ts";
import { AgentList } from "./list.ts";
import { NewAgent } from "./new.ts";
import { OneAgent } from "./one.ts";
import "./simple-agents.css";

registerArea("simpleAgents", area);

export type Rights = { create: boolean; pause: boolean; archive: boolean; admin: boolean };

export function AgentsPage({ item, sub }: SimplePageProps): View {
  const id = subSegments(sub)[0];
  const role = currentRole();
  const admin = roleIn(role, ["owner", "admin"]);
  const may: Rights = { create: admin, archive: admin, admin, pause: roleIn(role, ["owner", "admin", "operator"]) };
  // Reads again when the address changes; the last answer stays on the screen meanwhile.
  const { state, reload } = useLoad((signal) => readAgents(admin, signal), []);
  const seen = useRef(id);
  useEffect(() => { if (seen.current !== id) { seen.current = id; reload(); } }, [id]);
  const title = t("simpleAgents.title");
  const expert = { href: item.expert, about: title };

  if (state.status === "loading") return h(SimplePage, { title, expert }, h(Waiting, {}));
  if (state.status === "fail") return h(SimplePage, { title, expert }, h(Failed, { failure: state.failure, onRetry: reload }));
  const agents = state.data;
  if (id === undefined) return h(AgentList, { agents, may, expert, reload });
  if (id === "new") {
    return may.create
      ? h(NewAgent, { agents, expert, reload })
      : h(SimplePage, { title, expert }, h(Failed, { failure: { kind: "forbidden", message: "" } }));
  }
  const agent = agents.find((a) => a.id === id);
  if (agent) return h(OneAgent, { key: agent.id, agent, may, reload });
  return h(SimplePage, { title, expert },
    h(Empty, { title: t("simpleAgents.gone.title"), text: t("simpleAgents.gone.text"), icon: "warn" },
      h(Button, { kind: "primary", href: item.path }, t("simpleAgents.all"))));
}
