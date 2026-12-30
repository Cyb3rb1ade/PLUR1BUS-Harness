// What the simple "Agents" page reads and writes. The list and the lifecycle state come from `agent.list` (every role), names and
// description from the configuration (owner and admin only), permissions from the grants of the signed-in person (`grant.list`).
import { getApi } from "../../api/shared.ts";

export type Life = { paused: boolean; archived: boolean };
export type Brain = { localOnly: boolean; auto: boolean; profile: { name: string | null; model: string } | null; profileId: string | null };
export type SimpleAgent = Life & {
  id: string;
  name: string;
  activity: string;
  /** The inline persona of the configuration; "" when there is none or the role may not read it. */
  persona: string;
  channels: string[];
  createdAt: string | null;
  /** null: the role may not read the configuration. */
  brain: Brain | null;
};

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const obj = (v: unknown): Record<string, unknown> => (isObj(v) ? v : {});
const str = (v: unknown): string => (typeof v === "string" ? v : "");

export function parseAgents(listed: unknown, config: Record<string, unknown> | null): SimpleAgent[] {
  const rows = obj(listed).agents;
  const out: SimpleAgent[] = [];
  for (const row of Array.isArray(rows) ? rows.filter(isObj) : []) {
    const id = str(row.agentId);
    const life = obj(row.lifecycle);
    if (id === "" || life.deleted === true) continue;
    const c = obj(obj(config?.agents)[id]);
    const profileId = str(c.model) || null;
    const profile = profileId === null ? null : obj(obj(config?.modelProfiles)[profileId]);
    const first = Array.isArray(profile?.candidates) ? obj(profile.candidates[0]) : {};
    const own = obj(c.privacy).localOnly;
    out.push({
      id,
      name: str(c.displayName) || id,
      paused: life.paused === true,
      archived: life.archived === true,
      activity: str(obj(row.activity).state),
      persona: str(c.persona),
      channels: Array.isArray(c.channels) ? c.channels.filter((x): x is string => typeof x === "string") : [],
      createdAt: str(c.createdAt) || null,
      brain: config === null ? null : {
        localOnly: typeof own === "boolean" ? own : obj(config.privacy).localOnly === true,
        auto: obj(c.modelPolicy).mode === "auto",
        profileId,
        profile: str(first.model) === "" ? null : { name: str(profile?.displayName) || null, model: str(first.model) },
      },
    });
  }
  return out.sort((a, b) => a.name.localeCompare(b.name) || a.id.localeCompare(b.id));
}

export async function readAgents(withConfig: boolean, signal: AbortSignal): Promise<SimpleAgent[]> {
  const api = getApi();
  const opts = { write: false, signal };
  const listed = await api.rpc("agent.list", {}, opts);
  let config: Record<string, unknown> | null = null;
  if (withConfig) {
    try { config = obj(obj(await api.rpc("config.get", undefined, opts)).value); }
    catch (e) { if ((e as { kind?: unknown }).kind !== "forbidden") throw e; }
  }
  return parseAgents(listed, config);
}

export type LifeMove = "pause" | "resume" | "archive" | "unarchive";

/** The state the core answered with, so the page says what really happened (unarchiving keeps a pause, for example). */
export async function moveAgent(agentId: string, move: LifeMove): Promise<Life> {
  const res = obj(await getApi().rpc(`agent.${move}`, { agentId }));
  if (typeof res.paused !== "boolean" || typeof res.archived !== "boolean") throw new Error("unexpected answer");
  return { paused: res.paused, archived: res.archived };
}

// Permissions. A grant widens what an agent may do without asking; taking it back returns to the default.
export type Grant = { id: string; capability: string; scope: string; kind: string; path: string; jobId: string };

export function parseGrants(rows: readonly unknown[], now: number): Grant[] {
  return rows.filter(isObj)
    .filter((g) => g.state === "active" && g.scope !== "once" && !(typeof g.expiresAt === "string" && Date.parse(g.expiresAt) <= now))
    .map((g) => ({ id: str(g.id), capability: str(g.capability), scope: str(g.scope), kind: str(obj(g.match).kind), path: str(obj(g.match).path), jobId: str(g.jobId) }))
    .filter((g) => g.id !== "" && g.capability !== "");
}

export async function readGrants(agent: string, signal: AbortSignal): Promise<Grant[]> {
  const rows: unknown[] = [];
  let cursor: string | undefined;
  do {
    const res = obj(await getApi().rpc("grant.list", { agent, state: "active", limit: 500, ...(cursor ? { cursor } : {}) }, { write: false, signal }));
    if (!Array.isArray(res.grants)) throw new Error("unexpected answer");
    rows.push(...res.grants);
    cursor = str(res.nextCursor) || undefined;
  } while (cursor !== undefined && rows.length < 5000);
  return parseGrants(rows, Date.now());
}

export async function revokeGrants(grants: readonly Grant[]): Promise<void> {
  for (const g of grants) await getApi().rpc("grant.revoke", { id: g.id });
}

// A new agent.
export const NAME_MAX = 80;
const ID_MAX = 64;
/** Words that mean something else: the address of the form, shared stores, and device names Windows cannot use as a folder. */
const RESERVED = /^(?:new|global|shared|system|con|prn|aux|nul|com\d|lpt\d)$/;
const UMLAUTS: Record<string, string> = { ä: "ae", ö: "oe", ü: "ue", ß: "ss" };

/** The id for a name: lower case, umlauts written out, everything else becomes a hyphen. `fallback` covers names without a Latin letter or digit. */
export function idFromName(name: string, fallback: string): string {
  const ascii = name.trim().toLowerCase().normalize("NFC").replace(/[äöüß]/g, (c) => UMLAUTS[c] ?? c).normalize("NFKD").replace(/\p{M}/gu, "");
  const id = ascii.replace(/[^a-z0-9]+/g, "-").replace(/^-+/, "").slice(0, ID_MAX).replace(/-+$/, "");
  if (id === "") return `agent-${fallback}`;
  return RESERVED.test(id) ? `${id}-agent` : id;
}

export async function createAgent(v: { id: string; name: string; persona: string; idempotencyKey: string }): Promise<void> {
  await getApi().rpc("agent.create", { name: v.id, displayName: v.name, persona: v.persona, idempotencyKey: v.idempotencyKey });
}
