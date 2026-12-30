// The answers of the setup and what follows from them (pure apart from the browser's storage: no DOM, no calls). What is kept between two
// visits holds no secret: the code, the name and the password of the sign-in live in their form and nowhere else.
import { setupDefault } from "../../../../../config/shipped-models.ts";
import { slug } from "../../pages/agents/model.ts";
import { getPref, setPref } from "../../prefs.ts";

export const CHARACTERS = ["calm", "funny", "direct", "curious"] as const;
export type Character = (typeof CHARACTERS)[number];
export const THINK = ["claude", "gpt", "own"] as const;
export type Think = (typeof THINK)[number];
export const STEPS = ["name", "think", "bring", "account"] as const;
export type Step = (typeof STEPS)[number];
/** What to bring along: nothing, something from elsewhere, or a program that was found on this computer (its id in the list of import sources). */
export type Bring = "none" | "other" | `found:${string}`;

/** The agent that was made, and whether it can think already. */
export type Made = { id: string; name: string; think: Thinking };
export type Thinking = "ready" | "choose" | "connect" | "unsaved";

export type Answers = {
  step: Step;
  name: string;
  character: Character;
  think: Think;
  bring: Bring;
  /** One key per set of answers: a double click, a lost answer or a second visit creates the agent once. */
  key: string;
  made: Made | null;
};

export const NAME_MAX = 40;
const KEY = "setup.simple";

export const freshKey = (): string => globalThis.crypto.randomUUID();
export const start = (): Answers => ({ step: "name", name: "", character: "calm", think: "claude", bring: "none", key: freshKey(), made: null });

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const text = (v: unknown): string => (typeof v === "string" ? v : "");
const one = <T extends string>(list: readonly T[], v: unknown, or: T): T => ((list as readonly unknown[]).includes(v) ? (v as T) : or);

/** What an earlier visit left; anything unexpected starts afresh. */
export function load(): Answers {
  const base = start();
  try {
    const o: unknown = JSON.parse(getPref(KEY) ?? "null");
    if (!isObj(o)) return base;
    const made = isObj(o.made) && text(o.made.id) !== "" ? { id: text(o.made.id), name: text(o.made.name), think: one<Thinking>(["ready", "choose", "connect", "unsaved"], o.made.think, "unsaved") } : null;
    const bring = text(o.bring);
    return {
      step: one(STEPS, o.step, "name"), name: text(o.name).slice(0, NAME_MAX), character: one(CHARACTERS, o.character, base.character), think: one(THINK, o.think, base.think),
      bring: bring === "other" || /^found:[a-z][a-z0-9-]{0,63}$/.test(bring) ? (bring as Bring) : "none",
      key: /^[A-Za-z0-9_-]{16,128}$/.test(text(o.key)) ? text(o.key) : base.key, made,
    };
  } catch { return base; }
}
export const save = (a: Answers | null): void => { setPref(KEY, a === null ? "" : JSON.stringify(a)); };

/** Other answers are another agent for the server, so they get another key. */
export function change(a: Answers, p: Partial<Answers>): Answers {
  const next = { ...a, ...p };
  return next.name === a.name && next.character === a.character ? next : { ...next, key: freshKey() };
}

export const cleanName = (name: string): string => name.trim().replace(/\s+/g, " ");
/** The id follows from the name and stays for good. A name without a Latin letter gets a made-up one; "new" is an address of the agents page. */
export function idOf(name: string, key: string): string {
  const id = slug(name);
  return id === "" ? `agent-${key.slice(0, 8).toLowerCase()}` : id === "new" ? "new-agent" : id;
}

// ---- what to think with ------------------------------------------------------------------------------------------------

export type Model = { provider: string; id: string };

/** The models that can be talked to right now (`models.list`). */
export function readModels(v: unknown): Model[] {
  const list = isObj(v) && Array.isArray(v.models) ? v.models : [];
  return list.flatMap((m): Model[] => {
    if (!isObj(m) || text(m.provider) === "" || text(m.id) === "" || m.status === "unavailable" || m.locked !== undefined) return [];
    return m.kind === undefined || m.kind === "chat" || m.kind === "unknown" ? [{ provider: text(m.provider), id: text(m.id) }] : [];
  });
}

const HERE = /^(?:localhost|127(?:\.\d{1,3}){3}|\[::1\])$/i;
/** Providers that answer on this computer: the ones whose address in the configuration is this computer, and the model macOS brings along. */
export function readLocal(providers: unknown): ReadonlySet<string> {
  const out = new Set(["apple-fm"]);
  for (const [id, p] of Object.entries(isObj(providers) ? providers : {})) {
    const at = isObj(p) ? text(p.base_url) || text(isObj(p.profile) ? p.profile.base_url : "") : "";
    try { if (at !== "" && HERE.test(new URL(at).hostname)) out.add(id); } catch { /* no address: not known to be here */ }
  }
  return out;
}

/** The models behind one of the three answers. */
export function modelsFor(think: Think, models: readonly Model[], local: ReadonlySet<string>): Model[] {
  return models.filter((m) => (think === "own" ? local.has(m.provider) : m.provider === (think === "claude" ? "anthropic" : "openai") && !local.has(m.provider)));
}

/** The model to take without asking: the one PLUR1BUS ships as the default for this provider, or the only one there is. */
export function defaultFor(models: readonly Model[]): string | null {
  const shipped = [...new Set(models.map((m) => m.provider))].map((p) => setupDefault(p, models)).find((m) => m !== "");
  return shipped ?? (models.length === 1 ? `${models[0]!.provider}/${models[0]!.id}` : null);
}

// ---- what to bring along -----------------------------------------------------------------------------------------------

export type Found = { source: string; name: string; agents: number; memories: number };

/** What a look at another program's data found (`admin.import.detect`); null when there is nothing worth bringing. */
export function readFound(source: string, name: string, v: unknown): Found | null {
  const counts = isObj(v) && isObj(v.counts) ? v.counts : {};
  const n = (k: string): number => (Number.isSafeInteger(counts[k]) && (counts[k] as number) > 0 ? (counts[k] as number) : 0);
  const found = { source, name, agents: n("agents"), memories: n("memories") };
  return found.agents + found.memories > 0 ? found : null;
}
