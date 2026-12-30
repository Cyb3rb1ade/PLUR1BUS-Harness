// A small house for the simple "Agents" page: agent.list, the configuration and the grants, as the real core answers them.
// `house()` keeps its own state, so pause, archive, create and revoke show up in the next answer.
import type { App } from "./harness.ts";
import { rpcError } from "./mock-rpc.ts";

export type FixtureAgent = { id: string; name?: string; persona?: string; model?: string; channels?: string[]; paused?: boolean; archived?: boolean; activity?: string };
export type FixtureGrant = { id: string; agent: string; capability: string; scope?: string; kind?: string; path?: string };

export const AGENTS: readonly FixtureAgent[] = [
  { id: "bernd", name: "Bernd", persona: "Dein Begleiter im Alltag.", channels: ["telegram", "signal"] },
  { id: "forge", name: "Forge", persona: "Ich baue und repariere Software. Ich sage die Dinge direkt.", model: "work", activity: "recalling" },
  { id: "sentinel", name: "Sentinel", persona: "Prüft, was die anderen bauen.", paused: true },
  { id: "quill", name: "Quill", persona: "Schreibt Texte und Anleitungen.", archived: true },
];
export const GRANTS: readonly FixtureGrant[] = [
  { id: "g_1", agent: "forge", capability: "shell.exec" },
  { id: "g_2", agent: "forge", capability: "net.publish", scope: "session" },
  { id: "g_3", agent: "forge", capability: "comm.send", scope: "once", kind: "action" },
];

export function house(app: App, agents: readonly FixtureAgent[] = AGENTS, grants: readonly FixtureGrant[] = GRANTS): void {
  const list = agents.map((a) => ({ ...a }));
  let held = [...grants];
  const life = (a: FixtureAgent) => ({ paused: a.paused === true, archived: a.archived === true, deleted: false });
  const rpc = app.server.rpc;
  rpc.handle("agent.list", () => ({ agents: list.map((a) => ({ agentId: a.id, open: false, activity: { state: a.activity ?? "idle", since: 0 }, lifecycle: life(a) })) }), { write: false });
  rpc.handle("config.get", () => ({
    revision: "r1",
    value: {
      privacy: { localOnly: false },
      modelProfiles: { work: { candidates: [{ model: "anthropic/claude-sonnet" }] } },
      agents: Object.fromEntries(list.map((a) => [a.id, { displayName: a.name ?? a.id, ...(a.persona ? { persona: a.persona } : {}), ...(a.model ? { model: a.model } : {}), ...(a.channels ? { channels: a.channels } : {}), createdAt: "2026-11-02T09:00:00.000Z" }])),
    },
  }), { write: false });
  rpc.handle("grant.list", (params) => ({
    grants: held.filter((g) => g.agent === (params as { agent: string }).agent).map((g) => ({
      id: g.id, capability: g.capability, person: "owner", agent: g.agent, scope: g.scope ?? "always",
      match: { kind: g.kind ?? "capability", ...(g.path ? { path: g.path } : {}) }, state: "active", createdBy: "owner",
      createdAt: "2026-12-01T09:00:00.000Z", delegable: false, surface: 2,
    })),
  }), { write: false });
  rpc.handle("grant.revoke", (params) => { held = held.filter((g) => g.id !== (params as { id: string }).id); return {}; });
  const move = (patch: Partial<FixtureAgent>) => (params: unknown) => {
    const a = list.find((x) => x.id === (params as { agentId: string }).agentId);
    if (!a) throw rpcError("E_NOT_FOUND", "agent not found");
    Object.assign(a, patch);
    return { agentId: a.id, ...life(a) };
  };
  rpc.handle("agent.pause", move({ paused: true }));
  rpc.handle("agent.resume", move({ paused: false }));
  rpc.handle("agent.archive", move({ archived: true }));
  rpc.handle("agent.unarchive", move({ archived: false }));
  rpc.handle("agent.create", (params) => {
    const p = params as { name: string; displayName: string; persona: string };
    if (list.some((a) => a.id === p.name)) throw rpcError("E_AGENT_EXISTS", "agent already exists");
    list.push({ id: p.name, name: p.displayName, persona: p.persona });
    return { agentId: p.name };
  });
}

export function seed(app: App): void { house(app); }
