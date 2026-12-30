// The agents to talk to: who the person may see (GET /api/v1/agents, every role) and what they are called. The display names stand in the
// settings, which owner and admin may read; everybody else sees an agent by its id.
import { signal } from "@preact/signals";
import { API_ROUTES } from "../../api/index.ts";
import { getApi } from "../../api/shared.ts";
import { readAgents } from "../../pages/agents/model.ts";
import { currentRole, failureOf, roleIn, type Failure } from "../../pages/common/load.ts";

export type Agent = { id: string; paused: boolean };
export type Agents = { status: "loading" } | { status: "ok"; agents: readonly Agent[] } | { status: "fail"; failure: Failure };

export const agents = signal<Agents>({ status: "loading" });
const names = signal<ReadonlyMap<string, string>>(new Map());

export const nameOf = (id: string): string => names.value.get(id) ?? id;

type Listed = { agents?: { agentId: string; lifecycle?: { paused?: boolean; archived?: boolean; deleted?: boolean } }[] };

export async function refreshAgents(): Promise<void> {
  if (roleIn(currentRole(), ["owner", "admin"])) {
    // Only a courtesy: without the names the ids are shown.
    void readAgents().then((r) => { names.value = new Map(r.agents.map((a) => [a.id, a.name])); }, () => {});
  }
  try {
    const { agents: listed = [] } = await getApi().get<Listed>(API_ROUTES.agents);
    agents.value = { status: "ok", agents: listed.filter((a) => !a.lifecycle?.archived && !a.lifecycle?.deleted).map((a) => ({ id: a.agentId, paused: a.lifecycle?.paused === true })) };
  } catch (e) {
    if (agents.value.status !== "ok") agents.value = { status: "fail", failure: failureOf(e) };
  }
}

/** Whether the person may write at all (docs/rbac.md, chat:write); whether to this agent, only the server knows. */
export const mayWrite = (): boolean => roleIn(currentRole(), ["owner", "admin", "operator", "member"]);
