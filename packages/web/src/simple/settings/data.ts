// What the settings read. Every source stands on its own: one that is refused or missing leaves its line out and the rest of the area works.
// Only methods the browser may call (packages/api/src/rpc-route.ts); answers are read defensively, because they come from another process.
import { getApi } from "../../api/shared.ts";
import { limitView, normalizeStatus, usedIn } from "../../pages/budget/model.ts";
import { failureOf, roleIn, type Failure, type RolePreset } from "../../pages/common/load.ts";
import { valueAt } from "./dial.ts";

type Rec = Record<string, unknown>;
export const rec = (v: unknown): Rec => (typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Rec) : {});
const recs = (v: unknown): Rec[] => (Array.isArray(v) ? v.map(rec) : []);
const str = (v: unknown): string => (typeof v === "string" ? v : "");
/** The value under a name that came from outside; never something inherited. */
const own = (o: Rec, name: string): unknown => (Object.hasOwn(o, name) ? o[name] : undefined);

const ask = (method: string, params: object | undefined, signal?: AbortSignal): Promise<unknown> => getApi().rpc(method, params, { write: false, ...(signal ? { signal } : {}) });

export type Got<T> = { ok: true; data: T } | { ok: false; failure: Failure };
export async function got<T>(answer: Promise<T>): Promise<Got<T>> {
  try { return { ok: true, data: await answer }; } catch (e) {
    if ((e as { kind?: unknown }).kind === "aborted") throw e;
    return { ok: false, failure: failureOf(e) };
  }
}
const OWNER: readonly RolePreset[] = ["owner"], ADMINS: readonly RolePreset[] = ["owner", "admin"];
/** Who gets an answer (docs/rbac.md; `models.list` and `budget.status` have no rule there yet, so the API answers them to the owner only). Nobody
 *  else is made to ask: the audit log would fill up with refusals of our own making. */
const READERS = { config: ADMINS, channels: ADMINS, people: ADMINS, permissions: ADMINS, models: OWNER, usage: OWNER, secrets: OWNER } as const;
export const mayRead = (role: string | undefined, what: keyof typeof READERS): boolean => roleIn(role, READERS[what]);
export const gotIf = async <T>(role: string | undefined, what: keyof typeof READERS, read: () => Promise<T>): Promise<Got<T>> =>
  (mayRead(role, what) ? got(read()) : { ok: false, failure: { kind: "forbidden", message: "" } });

export type Config = { value: Rec; revision: string };
export async function readConfig(signal?: AbortSignal): Promise<Config> {
  const o = rec(await ask("config.get", undefined, signal));
  return { value: rec(o.value), revision: str(o.revision) };
}

export type Agent = { id: string; name: string; /** What the agent is there for, in its own words; often empty. */ about: string; paused: boolean };
/** The first line of the description that says something, shortened; the page "Agents" shows the same. */
function aboutOf(persona: string): string {
  const line = persona.split("\n").map((l) => l.trim()).find((l) => l !== "" && !l.startsWith("#")) ?? "";
  return line.length > 120 ? `${[...line].slice(0, 117).join("")}…` : line;
}
/** Who works here or takes a break; archived and deleted ones are not listed. Name and description are in the configuration, which not everybody
 *  may read. */
export async function readAgents(config: Rec, signal?: AbortSignal): Promise<Agent[]> {
  const named = rec(config.agents);
  return recs(rec(await ask("agent.list", {}, signal)).agents).flatMap((a): Agent[] => {
    const id = str(a.agentId), life = rec(a.lifecycle);
    if (id === "" || life.archived === true || life.deleted === true) return [];
    const its = rec(own(named, id));
    return [{ id, name: str(its.displayName).trim() || id, about: aboutOf(str(its.persona)), paused: life.paused === true }];
  });
}

export type Channel = { id: string; name: string; on: boolean; /** Everything it needs is stored. */ ready: boolean; state: string; health: string };
export async function readChannels(signal?: AbortSignal): Promise<Channel[]> {
  return recs(rec(await ask("channel.list", {}, signal)).channels).flatMap((c): Channel[] => {
    const id = str(c.id);
    return id === "" ? [] : [{ id, name: str(c.displayName).trim() || id, on: c.enabled === true, ready: c.configured === true, state: str(c.state), health: str(c.health) }];
  });
}

/** What the whole page needs: the names for a sentence, and what the switches show. */
export type Basics = { config: Got<Config>; agents: Got<Agent[]>; channels: Got<Channel[]> };
export async function readBasics(role: string | undefined, signal?: AbortSignal): Promise<Basics> {
  const [config, channels] = await Promise.all([gotIf(role, "config", () => readConfig(signal)), gotIf(role, "channels", () => readChannels(signal))]);
  return { config, channels, agents: await got(readAgents(config.ok ? config.data.value : {}, signal)) };
}

/** "Only local models": the rule for everybody, and whose own rule says the opposite. The own one counts more (docs/egress.md), so a sentence
 *  about everybody has to name them. */
export type LocalRule = { /** Undefined when the configuration does not say. */ on: boolean | undefined; except: string[] };
/** `agents`: who is there; null when that is not known, then everybody in the configuration counts. */
export function localRule(config: Rec, agents: readonly Agent[] | null): LocalRule {
  const on = valueAt(config, "privacy.localOnly");
  if (typeof on !== "boolean") return { on: undefined, except: [] };
  const except = Object.entries(rec(config.agents)).flatMap(([id, its]) => {
    const agent = agents?.find((a) => a.id === id);
    if (valueAt(its, "privacy.localOnly") !== !on || (agents !== null && agent === undefined)) return [];
    return [agent?.name ?? (str(rec(its).displayName).trim() || id)];
  });
  return { on, except };
}

export type Model = { name: string; /** It runs in the cloud, and only local ones may be used. */ locked: boolean };
/** The models the agents answer with: the first one of each agent's profile (of every profile it chooses from, if it chooses), else of the default
 *  profile; all of them where a profile mixes its models. A single chat may still have a choice of its own. */
export function thinkingWith(config: Rec, agents: readonly Agent[], models: ReadonlyMap<string, Model>): Model[] {
  const profiles = rec(config.modelProfiles), used = new Map<string, boolean>();
  for (const its of agents.length === 0 ? [{}] : agents.map((a) => rec(own(rec(config.agents), a.id)))) {
    const { mode, tiers } = rec(its.modelPolicy);
    for (const id of mode === "auto" && Array.isArray(tiers) && tiers.length > 0 ? tiers.map(str) : [str(its.model) || "default"]) {
      const profile = rec(own(profiles, id));
      for (const { model } of recs(profile.candidates).slice(0, profile.strategy === "moa" ? undefined : 1)) {
        const { name, locked } = models.get(str(model)) ?? { name: str(model).slice(str(model).indexOf("/") + 1), locked: false };
        if (name !== "") used.set(name, used.get(name) === true || (locked && valueAt(its, "privacy.localOnly") !== false));
      }
    }
  }
  return [...used].map(([name, locked]) => ({ name, locked }));
}

export async function readModels(signal?: AbortSignal): Promise<Map<string, Model>> {
  return new Map(recs(rec(await ask("models.list", {}, signal)).models).map((m) => [`${str(m.provider)}/${str(m.id)}`, { name: str(m.displayName) || str(m.id), locked: m.locked === "local-only" }]));
}

/** This month: a share of the limit when there is one, else how much. */
export type Usage = { percent: number } | { tokens: number };
export async function readUsage(signal?: AbortSignal): Promise<Usage> {
  const s = normalizeStatus(await ask("budget.status", undefined, signal));
  const limit = s.limits.find((l) => l.scope === "global" && l.period === "month" && l.metric === "tokens" && (l.hard ?? l.soft) !== null);
  if (limit) return { percent: limitView(limit).percent };
  const month = s.periods.find((p) => p.period === "month");
  return { tokens: month ? usedIn(month.total, "tokens") : 0 };
}

export type Person = { id: string; name: string; role: string; blocked: boolean };
export async function readPeople(signal?: AbortSignal): Promise<Person[]> {
  return recs(rec(await ask("user.list", {}, signal)).users).flatMap((u): Person[] => {
    const id = str(u.id);
    return id === "" ? [] : [{ id, name: str(u.displayName).trim() || id, role: str(u.role), blocked: u.disabled === true }];
  });
}

/** The names of the paired devices. Whoever manages PLUR1BUS sees all of them, everybody else their own. */
export async function readDevices(signal?: AbortSignal): Promise<string[]> {
  return recs(rec(await ask("device.list", {}, signal)).devices).filter((d) => d.revoked !== true).map((d) => str(d.name).trim() || str(d.platform)).filter((n) => n !== "");
}

/** How many standing permissions this person has given (nobody sees those of others); `more` when the server has more than it answered. */
export async function readPermissions(signal?: AbortSignal): Promise<{ n: number; more: boolean }> {
  const o = rec(await ask("grant.list", { state: "active", limit: 100 }, signal));
  return { n: recs(o.grants).filter((g) => g.scope === "always").length, more: str(o.nextCursor) !== "" };
}

export async function readPasskeys(signal?: AbortSignal): Promise<string[]> {
  const o = rec(await getApi().get("/api/v1/me/passkeys", signal ? { signal } : {}));
  return recs(o.keys).map((k) => str(k.name).trim()).filter((n) => n !== "");
}

/** How many names are stored, and whether all of them are in the system's keychain. Never a name, never a value. */
export async function readSecrets(signal?: AbortSignal): Promise<{ n: number; keychain: boolean }> {
  const all = recs(rec(await ask("secret.list", {}, signal)).secrets);
  return { n: all.length, keychain: all.length > 0 && all.every((s) => s.backend === "keyring") };
}
