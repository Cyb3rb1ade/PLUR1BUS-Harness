// A PLUR1BUS with three agents, six channels and three people: everything the page "Settings" of the simple view asks for, kept in one object. A
// test can change it behind the page's back, as somebody else would, and see what was really written.
import type { App } from "./harness.ts";
import { rpcError } from "./mock-rpc.ts";

type Rec = Record<string, unknown>;
type Channel = { id: string; displayName: string; enabled: boolean; configured: boolean; state: string; health: string };

const at = (o: unknown, key: string): unknown => key.split(".").reduce<unknown>((x, part) => (typeof x === "object" && x !== null ? (x as Rec)[part] : undefined), o);
function put(o: Rec, key: string, value: unknown): void {
  const parts = key.split("."), last = parts.pop()!;
  let x = o;
  for (const p of parts) x = (x[p] ??= {}) as Rec;
  x[last] = value;
}

const channel = (id: string, displayName: string, enabled: boolean, configured = enabled): Channel => ({ id, displayName, enabled, configured, state: enabled ? "running" : "stopped", health: enabled ? "ok" : "unknown" });
const always = (n: number): Rec[] => Array.from({ length: n }, (_, i) => ({ id: `grant-${i}`, capability: "net.fetch", scope: "always", state: "active" }));

export class World {
  config: Rec = {
    core: { recall: { softBudgetMs: 400, hardBudgetMs: 600, capChars: 17_000 } }, engine: { implementation: "node" }, privacy: { localOnly: false, localEndpoints: [] },
    agents: {
      bernd: { displayName: "Bernd", persona: "# Bernd\n\nDein Begleiter im Alltag.\nMehr steht hier nicht." }, forge: { displayName: "Forge", persona: "Baut und repariert Software." },
      quill: { displayName: "Quill" },
    },
    modelProfiles: { default: { candidates: [{ model: "anthropic/claude-sonnet" }] } },
  };
  revision = 1;
  agents: { id: string; paused: boolean; archived?: boolean }[] = [{ id: "bernd", paused: false }, { id: "forge", paused: false }, { id: "quill", paused: false }];
  channels: Channel[] = [channel("telegram", "Telegram", true), channel("signal", "Signal", true), channel("matrix", "Matrix", false, true), channel("discord", "Discord", false), channel("slack", "Slack", false), channel("email", "E-Mail", false)];
  people: Rec[] = [{ id: "owner", displayName: "Alex", role: "owner" }, { id: "mara", displayName: "Mara", role: "admin" }, { id: "jonas", displayName: "Jonas", role: "member" }];
  devices: Rec[] = [{ id: "d1", name: "iPhone" }, { id: "d2", name: "iPad" }, { id: "d3", name: "MacBook" }, { id: "d4", name: "Altes Handy", revoked: true }];
  grants: Rec[] = [...always(3), { id: "once", scope: "session", state: "active" }];
  secrets: Rec[] = Array.from({ length: 6 }, (_, i) => ({ name: `name-${i}`, backend: "keyring" }));
  passkeys: Rec[] = [{ id: "k1", name: "MacBook" }];
  usage: Rec = { limits: [{ scope: "global", period: "month", metric: "tokens", soft: null, hard: 1_000_000, used: 420_000, state: "ok" }], periods: [] };
  /** `cloud`: closed while only local models may be used, as the real list says it. */
  models: { provider: string; id: string; displayName: string; cloud: boolean }[] = [
    { provider: "anthropic", id: "claude-sonnet", displayName: "Claude Sonnet", cloud: true }, { provider: "home", id: "small", displayName: "Kleines Modell", cloud: false },
  ];

  /** What `config.set` really wrote, call by call; a dry run is not in here. */
  writes: { key: string; value: unknown }[][] = [];
  /** Runs before a write is applied. Throw to refuse it; return "late" to apply it and lose the answer. */
  onWrite: (() => "late" | void) | null = null;
  /** The core comes back after a change that needs it. */
  comesBack = true;

  /** Somebody else changes the configuration. */
  elsewhere(key: string, value: unknown): void { put(this.config, key, value); this.revision += 1; }
  value(key: string): unknown { return at(this.config, key); }

  serve({ page, server: { rpc } }: Pick<App, "page" | "server">): void {
    const read = (method: string, answer: (p: Rec) => unknown): void => { rpc.handle(method, (p) => answer((p ?? {}) as Rec), { write: false }); };
    const write = (method: string, answer: (p: Rec) => unknown): void => { rpc.handle(method, (p) => answer((p ?? {}) as Rec)); };
    /** Applies a write unless the test says otherwise. */
    const apply = <T>(run: () => T): T => {
      const late = this.onWrite?.() === "late";
      const answer = run();
      if (late) throw rpcError("E_INTERNAL", "the answer got lost");
      return answer;
    };
    read("config.get", ({ key }) => ({ key: key ?? null, tier: null, value: structuredClone(key === undefined ? this.config : (at(this.config, String(key)) ?? null)), restartClass: null, restart: null, revision: `r${this.revision}` }));
    write("config.set", (p) => {
      const changes = p.changes as { key: string; value: unknown }[], dryRun = p.dryRun === true;
      if (p.ifRevision !== `r${this.revision}`) throw rpcError("E_CONFLICT", "changed", "config-changed");
      const core = changes.some((c) => c.key !== "privacy.localOnly" && c.key !== "core.recall.hardBudgetMs" && at(this.config, c.key) !== c.value);
      const answer = (): Rec => ({
        applied: !dryRun, dryRun, changed: changes.map((c) => c.key), restart: { live: [], core, modules: [] }, revision: `r${this.revision}`,
        restarted: !dryRun && core && this.comesBack ? ["core"] : [], durationMs: 3, ...(core ? { estimates: { core: 4200 } } : {}),
      });
      if (dryRun) return answer();
      return apply(() => {
        const done = answer();
        for (const c of changes) put(this.config, c.key, c.value);
        this.revision += 1;
        this.writes.push(structuredClone(changes));
        return { ...done, revision: `r${this.revision}` };
      });
    });
    read("agent.list", () => ({ agents: this.agents.map((a) => ({ agentId: a.id, open: true, activity: { state: "idle", since: 0 }, lifecycle: { paused: a.paused, archived: a.archived === true, deleted: false } })) }));
    for (const [method, paused] of [["agent.pause", true], ["agent.resume", false]] as const) {
      write(method, ({ agentId }) => apply(() => { const a = this.agents.find((x) => x.id === agentId)!; a.paused = paused; return { agentId, paused, archived: false, deleted: false }; }));
    }
    read("channel.list", () => ({ host: true, channels: structuredClone(this.channels) }));
    for (const [method, on] of [["channel.enable", true], ["channel.disable", false]] as const) {
      write(method, ({ id }) => apply(() => { const c = this.channels.find((x) => x.id === id)!; c.enabled = on; c.state = on ? "starting" : "stopped"; return { id, enabled: on, changed: true, restart: { live: [], core: false, modules: [id] }, missing: [] }; }));
    }
    read("user.list", () => ({ users: this.people }));
    read("device.list", () => ({ devices: this.devices }));
    read("grant.list", () => ({ grants: this.grants }));
    read("secret.list", () => ({ secrets: this.secrets }));
    read("budget.status", () => this.usage);
    read("models.list", () => ({
      models: this.models.map(({ cloud, ...m }) => ({ ...m, ...(cloud && this.value("privacy.localOnly") === true ? { locked: "local-only" } : {}) })), providers: [], newCount: 0, warnings: [],
    }));
    void page.route("**/api/v1/me/passkeys", (route) => route.fulfill({ json: { keys: this.passkeys } }));
  }
}

/** For the pictures (test/simple-shots.ts). */
export function seed(app: App): void { new World().serve(app); }
