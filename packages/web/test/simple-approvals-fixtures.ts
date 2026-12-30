// Questions of agents as the core answers them (packages/core/src/approvals/wire.ts), and a mock that keeps them: what is answered is no
// longer open. The four of the canvas (S1Approvals), with what `approval.list` really says about such actions.
import type { ApprovalRecord } from "../src/pages/common/surfaces-rpc.ts";
import type { App } from "./harness.ts";
import { rpcError } from "./mock-rpc.ts";

const ago = (minutes: number): string => new Date(Date.now() - minutes * 60_000).toISOString();

export function question(over: Partial<ApprovalRecord> = {}): ApprovalRecord {
  const id = over.id ?? "apr_forge";
  return {
    id, status: "pending", capability: "shell.exec", tool: "exec.run", risk: "medium", reversible: true, principal: "local-owner", subject: { kind: "agent", id: "forge" },
    actionHash: [...id].map((c) => c.charCodeAt(0).toString(16)).join("").padEnd(64, "0").slice(0, 64), sessionId: "ses_forge", requiredSurface: 2, originSurface: 2,
    grantOptions: [{ scope: "once", requiredSurface: 2 }, { scope: "task", requiredSurface: 2 }, { scope: "session", requiredSurface: 2 }, { scope: "always", requiredSurface: 2 }],
    osConfirmation: { required: false, status: "not_required" }, targets: ["/srv/arbeit/forge"], summary: '{"args":["-r","--filter","@plur1bus/core","test"],"cwd":"/srv/arbeit/forge","program":"pnpm"}',
    agentReason: "Ich will sicher sein, dass mein Umbau nichts kaputt macht.", createdAt: ago(4), expiresAt: new Date(Date.now() + 23 * 3_600_000).toISOString(), delegable: false, ...over,
  };
}

export const FORGE = question();
export const ATLAS = question({
  id: "apr_atlas", capability: "pkg.change", tool: "pkg.install", risk: "high", reversible: false, subject: { kind: "agent", id: "atlas" }, targets: [], sessionId: "ses_atlas",
  grantOptions: [{ scope: "once", requiredSurface: 2 }], summary: '{"manager":"apt","name":"ripgrep"}', agentReason: "Damit durchsuche ich die Doku schneller.", createdAt: ago(3),
});
export const SENTINEL = question({
  id: "apr_sentinel", capability: "os.privilege", tool: "service.restart", risk: "critical", reversible: false, subject: { kind: "agent", id: "sentinel" }, targets: [], sessionId: "ses_sentinel",
  requiredSurface: 3, grantOptions: [{ scope: "once", requiredSurface: 3 }], summary: '{"command":"sudo systemctl restart tailscaled"}', agentReason: "Der Weg zum Server ist veraltet.", createdAt: ago(2),
});
export const QUILL = question({
  id: "apr_quill", capability: "clipboard.read", tool: "clipboard.read", risk: "low", subject: { kind: "agent", id: "quill" }, targets: [], sessionId: "ses_quill",
  requiredSurface: 1, grantOptions: [{ scope: "once", requiredSurface: 1 }, { scope: "task", requiredSurface: 1 }, { scope: "session", requiredSurface: 1 }], summary: "{}", agentReason: "Du hast gesagt, der Text liegt dort.", createdAt: ago(1),
});
export const FOUR: readonly ApprovalRecord[] = [FORGE, ATLAS, SENTINEL, QUILL];

/** The same question as a connection sees it that has to confirm at the computer: how the core treats a browser today (docs/approvals.md §3.2). */
export const atComputer = (a: ApprovalRecord): ApprovalRecord => ({ ...a, osConfirmation: { required: true, status: "pending" } });

export const NAMES = { forge: "Forge", atlas: "Atlas", sentinel: "Sentinel", quill: "Quill" };

export type Desk = {
  /** Every request the mock knows, open or not. */
  all: ApprovalRecord[];
  /** Puts a question on the list, or replaces it, and tells the page. */
  put: (a: ApprovalRecord) => void;
  /** Something happened to a question elsewhere. */
  set: (id: string, status: ApprovalRecord["status"]) => void;
  /** An event as the core sends it. */
  tell: (name?: "approval.requested" | "approval.resolved") => void;
};

/** A core that has these questions. The list is newest first, as the real one. */
export function desk({ server }: App, questions: readonly ApprovalRecord[] = FOUR, names: Readonly<Record<string, string>> = NAMES): Desk {
  const all = [...questions];
  const find = (params: unknown): ApprovalRecord => {
    const a = all.find((x) => x.id === (params as { id?: unknown }).id);
    if (a === undefined) throw rpcError("E_NOT_FOUND");
    return a;
  };
  server.rpc.handle("approval.list", () => ({ approvals: all.filter((a) => a.status === "pending").sort((a, b) => b.createdAt.localeCompare(a.createdAt)) }), { write: false });
  server.rpc.handle("approval.get", find, { write: false });
  server.rpc.handle("approval.decide", (params) => {
    const a = find(params);
    if (a.status !== "pending") throw rpcError("E_DENIED", "refused", "approval-used");
    a.status = (params as { decision: string }).decision === "approve" ? "approved" : "denied";
    return { approval: a, grant: null };
  });
  server.rpc.handle("config.get", () => ({ value: Object.fromEntries(Object.entries(names).map(([id, displayName]) => [id, { displayName }])), revision: "r1" }), { write: false });
  server.events.enable();
  const tell: Desk["tell"] = (name = "approval.resolved") => { server.events.push({ event: name, data: { method: name } }); };
  return {
    all, tell,
    put: (a) => { const at = all.findIndex((x) => x.id === a.id); if (at < 0) all.push(a); else all[at] = a; tell("approval.requested"); },
    set: (id, status) => { find({ id }).status = status; tell(); },
  };
}

/** For test/simple-shots.ts. */
export function seed(app: App): void { desk(app, FOUR.map((a) => ({ ...a }))); }
