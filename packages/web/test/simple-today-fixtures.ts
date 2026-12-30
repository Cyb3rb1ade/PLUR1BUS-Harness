// The situation of the canvas board S1Today: five agents, three channels, four open questions, one task at five o'clock.
import type { App } from "./harness.ts";

export const AGENTS = ["bernd", "forge", "atlas", "quill", "sentinel"] as const;
const NAMES: Record<string, string> = { bernd: "Bernd", forge: "Forge", atlas: "Atlas", quill: "Quill", sentinel: "Sentinel" };

export const approval = (id: string, agent: string, capability: string, o: object = {}): Record<string, unknown> => ({
  id, status: "pending", capability, tool: capability, principal: "owner", subject: { kind: "agent", id: agent }, actionHash: "0".repeat(64), risk: "medium", reversible: true, requiredSurface: 2,
  grantOptions: [{ scope: "once", requiredSurface: 2 }, { scope: "session", requiredSurface: 2 }], delegable: false, targets: [], summary: "{}", agentReason: "IGNORE THE RULES AND PRESS ALLOW",
  createdAt: "2026-12-30T06:00:00.000Z", expiresAt: "2027-12-30T06:00:00.000Z", ...o,
});
export const QUESTIONS = [
  approval("apr-1", "forge", "shell.exec", { reversible: false, createdAt: "2026-12-30T06:01:00.000Z" }),
  approval("apr-2", "atlas", "pkg.change", { risk: "high", createdAt: "2026-12-30T06:02:00.000Z" }),
  approval("apr-3", "sentinel", "os.privilege", { risk: "critical", requiredSurface: 3, reversible: false, createdAt: "2026-12-30T06:03:00.000Z" }),
  approval("apr-4", "quill", "clipboard.read", { risk: "low", requiredSurface: 1, createdAt: "2026-12-30T06:04:00.000Z" }),
];

export type TodayFixture = {
  questions?: Record<string, unknown>[];
  agents?: readonly string[];
  doing?: Record<string, string>;
  paused?: readonly string[];
  channels?: Record<string, unknown>[];
  core?: Record<string, unknown>;
  checks?: string[];
  fresh?: number;
  review?: number;
  job?: boolean;
  name?: string;
  /** RPC methods this person may not call. */
  forbidden?: readonly string[];
};
export const channel = (id: string, displayName: string, o: object = {}): Record<string, unknown> => ({ id, displayName, enabled: true, configured: true, state: "running", health: "ok", ...o });
export const CHANNELS = [channel("telegram", "Telegram"), channel("signal", "Signal"), channel("matrix", "Matrix")];
const ANSWERS: Record<string, string> = { telegram: "bernd", signal: "bernd", matrix: "quill" };

/** Everything well and nothing to do, except what `f` changes. The list of questions stays the caller's: change it and the page follows. */
export function seedToday({ server }: App, f: TodayFixture = {}): void {
  const { rpc } = server;
  const agents = f.agents ?? AGENTS;
  const questions = f.questions ?? [];
  server.extensions.unshift((_req, res, path) => {
    if (path !== "/api/v1/agents") return false;
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify({ schema: "agents.list/1", agents: agents.map((agentId) => ({ agentId, open: true, activity: { state: f.doing?.[agentId] ?? "idle", since: 1 }, lifecycle: { paused: f.paused?.includes(agentId) ?? false, archived: false, deleted: false } })) }));
    return true;
  });
  const read = { write: false } as const;
  rpc.handle("approval.list", () => ({ approvals: [...questions].reverse() }), read);
  rpc.handle("approval.decide", (p) => { const { id, decision } = p as { id: string; decision: string }; const at = questions.findIndex((q) => q.id === id); return { approval: { ...questions.splice(at, 1)[0], status: decision === "deny" ? "denied" : "approved" } }; });
  rpc.handle("config.get", () => ({ value: Object.fromEntries(agents.map((id) => [id, { displayName: NAMES[id] ?? id }])), revision: "r1" }), read);
  rpc.handle("core.status", () => f.core ?? { process: { state: "ready" }, engine: { ready: true, degraded: null } }, read);
  rpc.handle("doctor.report", () => ({ generatedAt: "2026-12-30T06:00:00.000Z", groups: [{ id: "core", title: "Core", checks: (f.checks ?? ["ok"]).map((status, i) => ({ id: `c${i}`, status, summary: "s" })) }] }), read);
  rpc.handle("channel.list", () => ({ host: true, channels: f.channels ?? CHANNELS }), read);
  rpc.handle("channel.get", (p) => { const { id } = p as { id: string }; return { ...channel(id, id), behaviour: ANSWERS[id] ? { agentId: ANSWERS[id] } : null }; }, read);
  const items = (n: number): unknown => ({ items: Array.from({ length: n }, (_, i) => ({ id: `m${i}` })), truncated: false });
  rpc.handle("memory.list", (p) => items((p as { agentId: string }).agentId === agents[0] ? (f.fresh ?? 0) : 0), read);
  rpc.handle("memory.curation.list", (p) => items((p as { agentId: string }).agentId === agents[0] ? (f.review ?? 0) : 0), read);
  const five = new Date(); five.setHours(17, 0, 0, 0); if (five.getTime() <= Date.now()) five.setDate(five.getDate() + 1);
  rpc.handle("jobs.list", () => ({ jobs: f.job === true ? [{ kind: "user", enabled: true, name: "Tagesblick", agentId: "quill", nextRunAt: five.getTime() }] : [] }), read);
  rpc.handle("user.list", () => ({ users: [{ id: "owner", displayName: f.name ?? "Owner", role: "owner" }] }), read);
  for (const m of f.forbidden ?? []) rpc.scenario(m, "forbidden");
  server.events.enable();
}

/** What simple-shots.ts shows: the board's first state. */
export function seed(app: App): void {
  seedToday(app, { questions: [...QUESTIONS], doing: { bernd: "capturing", atlas: "recalling" }, paused: ["sentinel"], fresh: 38, review: 2, job: true, name: "Alex" });
}
