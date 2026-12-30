// Everything Today asks the API. Each part comes on its own and may be missing on its own: a person without the right to read the channels
// sees a page without channels, not an error. The page never asks for more than it shows (at most MAX_AGENTS agents are looked at closer).
import { useEffect, useState } from "preact/hooks";
import { getApi } from "../../api/shared.ts";
import { readAgents } from "../../pages/agents/model.ts";
import { eventParams, listen } from "../events.ts";
import {
  MAX_AGENTS, nameAgents, readAgentList, readChannelAgent, readChannels, readChecks, readCore, readCount, readDoing, readItems, readMyName, readNextJob, settle, WAIT,
  type Count, type Health, type NextJob, type Part, type TodayAgent, type TodayChannel,
} from "./model.ts";

export type Today = {
  agents: Part<readonly TodayAgent[]>;
  health: Health;
  myName: string | null;
  /** Memories since midnight. */
  fresh: Part<Count>;
  /** Memories that somebody has to sort out. */
  review: Part<Count>;
  next: Part<NextJob | "none">;
};
const START: Today = { agents: WAIT, health: { core: WAIT, channels: WAIT, checks: WAIT }, myName: null, fresh: WAIT, review: WAIT, next: WAIT };

const HEALTH_EVERY_MS = 60_000;
/** While the core does not answer, the page looks more often whether it is back. */
const HEALTH_AGAIN_MS = 15_000;

export function useToday(userId: string): Today {
  const [today, setToday] = useState<Today>(START);
  useEffect(() => {
    const ctl = new AbortController();
    const { signal } = ctl;
    const put = (change: (t: Today) => Partial<Today>): void => { if (!signal.aborted) setToday((t) => ({ ...t, ...change(t) })); };
    const read = (method: string, params?: unknown): Promise<unknown> => getApi().rpc(method, params, { write: false, signal });
    const one = async <T>(call: Promise<unknown>, how: (v: unknown) => T | null): Promise<Part<T>> => settle((await Promise.allSettled([call]))[0]!, how);
    const health = (part: Partial<Health>): void => { put((t) => ({ health: { ...t.health, ...part } })); };

    let poor = false;
    const askHealth = (): void => {
      void one(read("core.status"), readCore).then((core) => { poor = core.kind === "failed"; health({ core }); });
      void one(read("doctor.report", {}), readChecks).then((checks) => { health({ checks }); });
      void (async () => {
        const channels = await one(read("channel.list", {}), readChannels);
        if (channels.kind !== "ok") { health({ channels }); return; }
        // The list first, who answers there as soon as it is known.
        const agentOf = await Promise.allSettled(channels.value.map((c) => read("channel.get", { id: c.id })));
        health({ channels: { kind: "ok", value: channels.value.map((c, i): TodayChannel => ({ ...c, agentId: agentOf[i]?.status === "fulfilled" ? readChannelAgent(agentOf[i].value) : null })) } });
      })();
    };

    const askPeople = async (): Promise<void> => {
      const [list, names] = await Promise.all([one(getApi().get("/api/v1/agents", { signal }), readAgentList), readAgents(signal).then((r) => r.agents, () => [])]);
      const agents: Part<readonly TodayAgent[]> = list.kind === "ok" ? { kind: "ok", value: nameAgents(list.value, new Map(names.map((a) => [a.id, a.name]))) } : list;
      put(() => ({ agents }));
      if (agents.kind !== "ok") { put(() => ({ fresh: { kind: "hidden" }, review: { kind: "hidden" } })); return; }
      const midnight = new Date(); midnight.setHours(0, 0, 0, 0);
      const some = agents.value.slice(0, MAX_AGENTS);
      const rest: Part<Count>[] = agents.value.length > some.length ? [{ kind: "hidden" }] : [];
      void Promise.all(some.map((a) => one(read("memory.list", { agentId: a.id, since: midnight.getTime(), limit: 100 }), readItems))).then((all) => { put(() => ({ fresh: readCount([...all, ...rest]) })); });
      void Promise.all(some.map((a) => one(read("memory.curation.list", { agentId: a.id, limit: 100 }), readItems))).then((all) => { put(() => ({ review: readCount([...all, ...rest]) })); });
    };

    const askAll = (): void => {
      askHealth();
      void askPeople();
      void one(read("jobs.list", { kind: "user" }), (v) => readNextJob(v, Date.now())).then((next) => { put(() => ({ next })); });
    };
    askAll();
    void one(read("user.list", {}), (v) => ({ name: readMyName(v, userId) })).then((me) => { if (me.kind === "ok") put(() => ({ myName: me.value.name })); });

    const stop = listen((e) => {
      const p = eventParams(e, "agent.activity");
      if (p !== null) put((t) => (t.agents.kind === "ok" ? { agents: { kind: "ok", value: t.agents.value.map((a) => (a.id === p.agentId ? { ...a, doing: readDoing(p.activity) } : a)) } } : {}));
      if (e.event === "core.state") askHealth();
    }, askAll);
    let asked = Date.now();
    const again = (): void => { if (document.visibilityState === "visible" && Date.now() - asked >= (poor ? HEALTH_AGAIN_MS : HEALTH_EVERY_MS)) { asked = Date.now(); askHealth(); } };
    const timer = setInterval(again, HEALTH_AGAIN_MS);
    document.addEventListener("visibilitychange", again);
    window.addEventListener("online", askAll);
    return () => { ctl.abort(); stop(); clearInterval(timer); document.removeEventListener("visibilitychange", again); window.removeEventListener("online", askAll); };
  }, [userId]);
  return today;
}
