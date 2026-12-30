// What the setup asks and tells the server. Sign-in is the one PLUR1BUS has today (docs/user/en/passkeys.md): a one-time code creates the
// account, and a passkey can be added to it afterwards, which ends the session, so it always comes last.
import { getApi } from "../../api/shared.ts";
import { t, type Key } from "../../i18n.ts";
import { signInAccount } from "../../session.ts";
import { cleanName, defaultFor, idOf, modelsFor, readFound, readLocal, readModels, type Answers, type Found, type Made, type Think, type Thinking } from "./model.ts";

const read = (method: string, params?: unknown, signal?: AbortSignal): Promise<unknown> => getApi().rpc(method, params, { write: false, ...(signal ? { signal } : {}) });
const failure = (e: unknown): { kind?: unknown; errorCode?: unknown } => (typeof e === "object" && e !== null ? e : {});

// ---- the account ----

export type AccountResult = "ok" | "code" | "exists" | "username" | "password" | "wait" | "away" | "failed";

export async function createAccount(v: { proof: string; username: string; password: string }): Promise<AccountResult> {
  let res: Response;
  try {
    res = await fetch("/api/v1/accounts/bootstrap", { method: "POST", credentials: "same-origin", headers: { "content-type": "application/json", accept: "application/json" }, body: JSON.stringify(v) });
  } catch { return "away"; }
  if (!res.ok) {
    let reason: unknown;
    try { reason = (await res.json() as { reason?: unknown }).reason; } catch { /* the status says enough */ }
    return res.status === 403 ? "code" : res.status === 404 ? "exists" : res.status === 429 ? "wait" : res.status >= 500 ? "away" : reason === "username" || reason === "password" ? reason : "failed";
  }
  const signedIn = await signInAccount({ username: v.username, password: v.password });
  return signedIn.ok ? "ok" : "exists";
}

// ---- the agent ----

export type MakeResult = { ok: true; made: Made } | { ok: false; why: "taken" | "forbidden" | "away" | "failed" };

export async function makeAgent(a: Answers): Promise<MakeResult> {
  const name = cleanName(a.name), id = idOf(name, a.key);
  try {
    await getApi().rpc("agent.create", { name: id, displayName: name, persona: t(`simpleSetup.character.${a.character}.me` as Key), idempotencyKey: a.key });
  } catch (e) {
    const f = failure(e);
    return { ok: false, why: f.errorCode === "E_AGENT_EXISTS" ? "taken" : f.kind === "forbidden" ? "forbidden" : f.kind === "unavailable" || f.kind === "network" ? "away" : "failed" };
  }
  return { ok: true, made: { id, name, think: await setThinking(a.think) } };
}

/** Makes the answer to "what to think with" the model for chats. The agent is there already, so nothing of this may fail the setup. */
async function setThinking(think: Think): Promise<Thinking> {
  try {
    const [models, config] = await Promise.all([read("models.list"), read("config.get", {}) as Promise<{ value?: Record<string, unknown>; revision: string }>]);
    const list = modelsFor(think, readModels(models), readLocal(config.value?.providers));
    if (list.length === 0) return "connect";
    const now = (config.value?.modelRoles as { chat?: unknown } | undefined)?.chat;
    if (list.some((m) => `${m.provider}/${m.id}` === now)) return "ready";
    const model = defaultFor(list);
    if (model === null) return "choose";
    await getApi().rpc("config.set", { changes: [{ key: "modelRoles.chat", value: model }], ifRevision: config.revision });
    return "ready";
  } catch { return "unsaved"; }
}

/** What each of the three answers needs, as far as this person may know it: null before signing in. */
export async function readyFor(signal: AbortSignal): Promise<ReadonlySet<Think> | null> {
  try {
    const [models, config] = await Promise.all([read("models.list", undefined, signal), read("config.get", {}, signal) as Promise<{ value?: Record<string, unknown> }>]);
    const list = readModels(models), local = readLocal(config.value?.providers);
    return new Set((["claude", "gpt", "own"] as const).filter((x) => modelsFor(x, list, local).length > 0));
  } catch { return null; }
}

/** Whether PLUR1BUS has agents already. Unknown counts as no: then the setup runs, and the server has the last word. */
export async function hasAgents(signal: AbortSignal): Promise<boolean> {
  try {
    const list = (await getApi().get<{ agents?: unknown }>("/api/v1/agents", { signal })).agents;
    return Array.isArray(list) && list.length > 0;
  } catch { return false; }
}

/** Looks for the data of other programs on this computer. It only reads (docs/import.md §8.2); each program is told as soon as it is known. */
export async function findOthers(signal: AbortSignal, tell: (f: Found) => void): Promise<void> {
  let sources: { id: string; displayName: string }[] = [];
  try {
    const answer = await getApi().get<{ sources?: unknown; hostPathsAllowed?: unknown }>("/api/v1/import/sources", { signal });
    if (answer.hostPathsAllowed === true && Array.isArray(answer.sources)) sources = answer.sources as typeof sources;
  } catch { return; }
  await Promise.all(sources.map(async ({ id, displayName }) => {
    try {
      const found = readFound(id, displayName, await read("admin.import.detect", { source: { kind: "auto", family: id } }, signal));
      if (found !== null && !signal.aborted) tell(found);
    } catch { /* not here, or not readable: nothing to offer */ }
  }));
}
