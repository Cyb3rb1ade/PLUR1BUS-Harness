// What the settings read. Every source stands on its own: one that is refused or missing leaves its line out and the rest of the area works.
// Only methods the browser may call (packages/api/src/rpc-route.ts); answers are read defensively, because they come from another process.
import { getApi } from "../../api/shared.ts";
import { limitView, normalizeStatus, usedIn } from "../../pages/budget/model.ts";
import { failureOf, type Failure } from "../../pages/common/load.ts";
import { mayChange, mayReadConfig } from "./changes.ts";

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
/** Known beforehand from the role: not asked, so that the audit log is not filled with refusals of our own making. */
const NO_RIGHT: { ok: false; failure: Failure } = { ok: false, failure: { kind: "forbidden", message: "" } };

export type Config = { value: Rec; revision: string };
export async function readConfig(signal?: AbortSignal): Promise<Config> {
  const o = rec(await ask("config.get", undefined, signal));
  return { value: rec(o.value), revision: str(o.revision) };
}

export type Agent = { id: string; name: string; paused: boolean };
/** Who works here or takes a break; archived and deleted ones are not listed. The names are in the configuration, which not everybody may read. */
export async function readAgents(config: Rec, signal?: AbortSignal): Promise<Agent[]> {
  const named = rec(config.agents);
  return recs(rec(await ask("agent.list", {}, signal)).agents).flatMap((a): Agent[] => {
    const id = str(a.agentId), life = rec(a.lifecycle);
    if (id === "" || life.archived === true || life.deleted === true) return [];
    return [{ id, name: str(rec(own(named, id)).displayName).trim() || id, paused: life.paused === true }];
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
  const [config, channels] = await Promise.all([
    mayReadConfig(role) ? got(readConfig(signal)) : NO_RIGHT,
    mayChange(role, "channel") ? got(readChannels(signal)) : NO_RIGHT,
  ]);
  return { config, channels, agents: await got(readAgents(config.ok ? config.data.value : {}, signal)) };
}

/** The models the agents answer with: the profile of each agent, else the default one, and its first model. A chat may have a choice of its own. */
export function thinkingWith(config: Rec, agents: readonly Agent[], names: ReadonlyMap<string, string>): string[] {
  const profiles = rec(config.modelProfiles), settings = rec(config.agents);
  const used = agents.length === 0 ? ["default"] : agents.map((a) => str(rec(own(settings, a.id)).model) || "default");
  const models = used.map((name) => str(recs(rec(own(profiles, name)).candidates)[0]?.model)).filter((m) => m !== "");
  return [...new Set(models.map((m) => names.get(m) ?? m.slice(m.indexOf("/") + 1)))];
}

export async function readModelNames(signal?: AbortSignal): Promise<Map<string, string>> {
  return new Map(recs(rec(await ask("models.list", {}, signal)).models).map((m) => [`${str(m.provider)}/${str(m.id)}`, str(m.displayName) || str(m.id)]));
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

/** How many standing permissions there are; `more` when the server has more than it answered. */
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
