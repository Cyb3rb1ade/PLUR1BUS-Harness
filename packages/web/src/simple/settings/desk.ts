// Making one change: see what is set now, try it without writing, write it, read back what is really set, and take it back. Everything works
// on what the server answers at that moment, never on what the page drew a while ago.
import { getApi } from "../../api/shared.ts";
import { langPref, setLangPref, type LangPref } from "../../i18n.ts";
import { setThemePref, themePref, type ThemePref } from "../../theme.ts";
import { mayChange, settingsOf, type Change, type Setting } from "./changes.ts";
import { localRule, readAgents, readChannels, readConfig, rec, type Channel } from "./data.ts";
import { dialState, valueAt } from "./dial.ts";

/** What a setting is, in one word: `on`, `paused`, `light`, `de`. The texts "so far" and "after" are made from it. */
type Is = string;
const wanted = (c: Change): Is => (c.kind === "localOnly" ? "on" : c.kind === "channel" ? (c.on ? "on" : "off") : c.to);

type Seen = {
  is: Is;
  /** The configuration keys of this change with their present values, and the revision they belong to. */
  settings: Setting[]; revision: string;
  channel?: Channel;
  /** The memory is tuned further than the dial reaches. */
  locked?: boolean;
  /** Agents that keep the cloud whatever the rule for everybody says. */
  except?: string[];
};

const isConfig = (c: Change): c is Extract<Change, { kind: "localOnly" | "recall" }> => c.kind === "localOnly" || c.kind === "recall";

/** What is set right now; null when the agent or the channel is not there any more. */
async function see(c: Change): Promise<Seen | null> {
  const plain = (is: Is): Seen => ({ is, settings: [], revision: "" });
  switch (c.kind) {
    case "language": return plain(langPref.value);
    case "look": return plain(themePref.value);
    case "agent": {
      const agent = (await readAgents({})).find((a) => a.id === c.id);
      return agent ? plain(agent.paused ? "paused" : "working") : null;
    }
    case "channel": {
      const channel = (await readChannels()).find((x) => x.id === c.id);
      return channel ? { ...plain(channel.on ? "on" : "off"), channel } : null;
    }
    case "localOnly": case "recall": {
      const { value, revision } = await readConfig();
      const settings = settingsOf(c).map(({ key }) => ({ key, value: valueAt(value, key) }));
      if (c.kind === "localOnly") {
        // Whose own rule is "no": as if the one for everybody were "yes".
        const others = (agents: Parameters<typeof localRule>[1]): string[] => localRule({ ...value, privacy: { localOnly: true } }, agents).except;
        const except = others(null).length === 0 ? [] : others(await readAgents(value).catch(() => null));
        return { is: settings[0]!.value === true ? "on" : "off", settings, revision, except };
      }
      const { stage, locked } = dialState(value);
      return { is: stage, settings, revision, locked };
    }
  }
}

type Restart = { ms: number | null } | null;
/** The answer of `config.set`: does PLUR1BUS start again for this, and is it back? */
function restartOf(answer: unknown): { restart: Restart; back: boolean } {
  const o = rec(answer), ms = rec(o.estimates).core;
  const restart = rec(o.restart).core === true ? { ms: typeof ms === "number" && ms > 0 ? ms : null } : null;
  return { restart, back: restart === null || (Array.isArray(o.restarted) && o.restarted.includes("core")) };
}

/** Writes. For the configuration `revision` is the state the person saw: anything else is refused by the server. */
async function put(c: Change, is: Is, settings: readonly Setting[], revision: string): Promise<{ restart: Restart; back: boolean }> {
  const done = { restart: null, back: true };
  switch (c.kind) {
    case "language": setLangPref(is as LangPref); return done;
    case "look": setThemePref(is as ThemePref); return done;
    case "agent": await getApi().rpc(is === "paused" ? "agent.pause" : "agent.resume", { agentId: c.id }); return done;
    case "channel": await getApi().rpc(is === "on" ? "channel.enable" : "channel.disable", { id: c.id }); return done;
    case "localOnly": case "recall": return restartOf(await getApi().rpc("config.set", { changes: settings, ifRevision: revision }));
  }
}

const same = (a: readonly Setting[], b: readonly Setting[]): boolean => a.length === b.length && a.every((s, i) => s.key === b[i]!.key && Object.is(s.value, b[i]!.value));
/** Is what one side of the plan says set right now? */
const holds = (c: Change, seen: Seen, is: Is, settings: readonly Setting[]): boolean => (isConfig(c) ? same(seen.settings, settings) : seen.is === is);

export type Refusal =
  | "same" | "forbidden" | "gone"
  /** So already, only not for everybody. */ | "except"
  /** The channel was never set up. */ | "setup"
  /** The memory is tuned further than the dial reaches. */ | "tuned"
  /** The memory itself still uses a service in the cloud. */ | "cloudMemory"
  /** Something else is running, or too many requests. */ | "busy"
  | "failed";

/** A refusal is certain: the server said no and wrote nothing. Null when it is not certain that nothing was written. */
function refused(e: unknown): "forbidden" | "cloudMemory" | "changed" | "busy" | "failed" | null {
  const { kind, reason, errorCode, status } = e as { kind?: string; reason?: string; errorCode?: string | null; status?: number };
  if (kind === "forbidden") return reason === "local-only" || reason === "local-only-shared-engine" ? "cloudMemory" : "forbidden";
  if (kind === "csrf" || kind === "unauthenticated" || kind === "session-expired") return "failed";
  if (kind === "http") return status === 429 ? "busy" : null;
  if (kind === "rpc-error" && errorCode === "E_CONFLICT") return reason === "config-changed" ? "changed" : "busy";
  if (kind === "rpc-error" && (errorCode === "E_CONFIG_INVALID" || errorCode === "E_INVALID_PARAMS" || errorCode === "E_NOT_FOUND" || errorCode === "E_AGENT_UNKNOWN")) return "failed";
  return null;
}

/** What the person is shown before anything happens. */
export type Plan = {
  change: Change;
  was: Is; will: Is;
  before: Setting[]; after: Setting[]; revision: string;
  /** PLUR1BUS starts again for this, by itself and at once. `ms`: how long that took last time. */
  restart: Restart;
  /** Agents it does not reach, because they have a rule of their own. */
  except: readonly string[];
};
export type Prepared = { ok: true; plan: Plan } | { ok: false; why: Refusal; except: readonly string[] };

/** Looks and tries; writes nothing. */
export async function prepare(change: Change, role: string | undefined): Promise<Prepared> {
  const no = (why: Refusal, except: readonly string[] = []): Prepared => ({ ok: false, why, except });
  if (!mayChange(role, change.kind)) return no("forbidden");
  try {
    const seen = await see(change);
    const will = wanted(change);
    if (seen === null) return no("gone");
    const { except = [] } = seen;
    if (seen.is === will) return no(except.length > 0 ? "except" : "same", except);
    if (seen.locked === true) return no("tuned");
    if (will === "on" && seen.channel !== undefined && !seen.channel.ready) return no("setup");
    const after = isConfig(change) ? settingsOf(change) : [];
    let restart: Restart = null;
    if (after.length > 0) {
      // Without a value from before there would be nothing to go back to, and without a revision no protection against somebody else's change.
      if (seen.revision === "" || seen.settings.some((s) => s.value === undefined)) return no("failed");
      restart = restartOf(await getApi().rpc("config.set", { changes: after, dryRun: true, ifRevision: seen.revision })).restart;
    }
    return { ok: true, plan: { change, was: seen.is, will, before: seen.settings, after, revision: seen.revision, restart, except } };
  } catch (e) {
    const why = refused(e);
    return no(why === null || why === "changed" ? "failed" : why);
  }
}

export type Done = {
  plan: Plan;
  /** settled: it is so now. starting: written, but PLUR1BUS or the channel is not back yet. trouble: the channel is on and does not run. */
  effect: "settled" | "starting" | "trouble";
};
export type Failed =
  /** Somebody else changed something in between; nothing of ours was written. */ | "changed"
  | "forbidden" | "cloudMemory" | "busy" | "failed"
  /** No answer, and no way to see what is set. */ | "unknown";
export type Written = { ok: true; done: Done } | { ok: false; why: Failed };

function effectOf(back: boolean, channel: Channel | undefined): Done["effect"] {
  if (!back) return "starting";
  if (channel === undefined || !channel.on || channel.state === "running") return "settled";
  // "stopped" while it is on: the switchboard has not come to it yet.
  return ["stopped", "waiting", "starting", "backoff"].includes(channel.state) ? "starting" : "trouble";
}

/** What is really set after an attempt to write. `lost`: the answer to the attempt never came. */
async function outcome(plan: Plan, back: boolean, lost: boolean): Promise<Written> {
  let seen: Seen | null;
  try { seen = await see(plan.change); } catch { return lost ? { ok: false, why: "unknown" } : { ok: true, done: { plan, effect: "starting" } }; }
  if (seen !== null && holds(plan.change, seen, plan.will, plan.after)) return { ok: true, done: { plan, effect: effectOf(back, seen.channel) } };
  return { ok: false, why: lost && seen !== null && holds(plan.change, seen, plan.was, plan.before) ? "failed" : "changed" };
}

/** Writes what the person said yes to, and reads back what came of it. */
export async function commit(plan: Plan): Promise<Written> {
  try {
    if (!isConfig(plan.change)) {
      // Agents and channels have no revision that the server could compare, so what the person was shown is looked at once more.
      const seen = await see(plan.change);
      if (seen === null || seen.is !== plan.was) return { ok: false, why: "changed" };
    }
    const { back } = await put(plan.change, plan.will, plan.after, plan.revision);
    return await outcome(plan, back, false);
  } catch (e) {
    const why = refused(e);
    return why === null ? outcome(plan, true, true) : { ok: false, why };
  }
}

/** After "no answer": looks once more. */
export const lookAgain = (plan: Plan): Promise<Written> => outcome(plan, true, true);

/** The way back as a plan of its own. */
export const turned = (plan: Plan): Plan => ({ ...plan, was: plan.will, will: plan.was, before: plan.after, after: plan.before });

/** Writes the values from before, but only while what this page wrote is still what is set. */
export async function takeBack({ plan }: Done): Promise<{ ok: true } | { ok: false; why: Failed }> {
  const { change, was, will, before, after } = plan;
  for (let attempt = 0; ; attempt++) {
    let seen: Seen | null;
    try { seen = await see(change); } catch { return { ok: false, why: "failed" }; }
    if (seen === null || !holds(change, seen, will, after)) return { ok: false, why: "changed" };
    let lost = false;
    try { await put(change, was, before, seen.revision); } catch (e) {
      const why = refused(e);
      // Something else was changed in the moment between looking and writing: look again, once.
      if (why === "changed" && attempt === 0) continue;
      if (why !== null) return { ok: false, why };
      lost = true;
    }
    const r = await outcome(turned(plan), true, lost);
    return r.ok ? { ok: true } : r;
  }
}
