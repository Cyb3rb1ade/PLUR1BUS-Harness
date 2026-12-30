// The simple view's page "Memories" (src/simple/memories/): first what it asks and what it makes of the answers, then the page in a browser.
import assert from "node:assert/strict";
import { after, afterEach, before, describe, test } from "node:test";
import type { Page } from "playwright";
import type { Api } from "../src/api/client.ts";
import { asErrorCode, ForbiddenError, HttpError, RpcError, UnavailableError } from "../src/api/errors.ts";
import { setApiForTests } from "../src/api/shared.ts";
import * as texts from "../src/i18n/simple-memories.ts";
import { registerArea } from "../src/i18n/index.ts";
import { answer, Feed, forget, loadAgents, loadQuestions, mayReview, reasonOf, Rights, saysTheSame, search, type Agent, type Known } from "../src/simple/memories/model.ts";
import { byDay, dayHeading, nightHeading, sentenceOf, short } from "../src/simple/memories/say.ts";
import { browserSkip, setup, teardown, until, type App } from "./harness.ts";
import { MockRpcError, rpcError } from "./mock-rpc.ts";
import { card, day, dream, install, listed, many, NOW, world, type World } from "./simple-memories-fixtures.ts";
import { expectSimplePage, PHONE, visibleText, withSimple, type SimpleOptions } from "./simple-harness.ts";

const HOUR = 3_600_000;

before(setup);
after(teardown);

type Handler = (params: unknown) => unknown;
type Call = { method: string; params: Record<string, unknown> };
/** The answers of the fixtures without a browser; a refusal arrives as the class that the real client (src/api/client.ts) makes of it. */
function offline(w: World): { calls: Call[]; handle: (method: string, fn: Handler) => void } {
  const methods = new Map<string, Handler>(), calls: Call[] = [];
  const handle = (method: string, fn: Handler): void => { methods.set(method, fn); };
  install({ server: { rpc: { handle } } } as unknown as App, w);
  setApiForTests({
    rpc: async (method: string, params: Record<string, unknown>) => {
      calls.push({ method, params: structuredClone(params) });
      try { return structuredClone(await methods.get(method)!(params)); } catch (e) {
        if (!(e instanceof MockRpcError)) throw e;
        if (e.code === "E_DENIED") throw new ForbiddenError(e.message, e.reason);
        if (e.code === "E_NOT_AVAILABLE" || e.code === "E_CORE_UNAVAILABLE") throw new UnavailableError(e.message, e.reason ?? "core-unavailable", { errorCode: e.code });
        throw new RpcError(-32000, e.message, undefined, asErrorCode(e.code), e.reason);
      }
    },
  } as unknown as Api);
  return { calls, handle };
}

const ANNA: Agent = { id: "a", name: "Anna" }, BEN: Agent = { id: "b", name: "Ben" }, CLEO: Agent = { id: "c", name: "Cleo" };
const ALL = [ANNA, BEN, CLEO];
const NEVER = new AbortController().signal;
const small = (cards: World["cards"], questions: World["questions"] = {}): World => ({ names: {}, cards, questions });
const ids = (items: readonly Known[]): string[] => items.map((k) => k.card.id);

describe("memories: what is asked", () => {
  afterEach(() => { setApiForTests(undefined); });

  test("the list of all agents only ever grows at its end, holds everything once, and asks for a topic or a time, never both and never as somebody", async () => {
    const { calls } = offline(small({
      a: many("a", 75),
      b: Array.from({ length: 40 }, (_, i) => card(`b-${i}`, `Ben ${i}`, NOW - i * 7 * HOUR - 1)),
      c: [card("c-1", "Cleo 1", NOW - 200 * HOUR), card("c-2", "Cleo 2", 0)],
    }));
    const feed = new Feed(ALL);
    let shown: string[] = [];
    for (let rounds = 0; feed.more; rounds++) {
      assert.ok(rounds < 20, "the list comes to an end");
      await feed.load(NEVER);
      const now = ids(feed.known);
      assert.deepEqual(now.slice(0, shown.length), shown, "nothing is put in between later");
      assert.ok(now.length > shown.length, "every part brings something");
      shown = now;
    }
    assert.equal(shown.length, 75 + 40 + 2);
    assert.equal(new Set(shown).size, shown.length);
    const times = feed.known.map((k) => k.card.createdAt!);
    assert.deepEqual(times, [...times].sort((x, y) => y - x));
    assert.equal(feed.ended, false);
    await search(ALL, "Cleo", NEVER);
    for (const { params } of calls) {
      assert.notEqual("topic" in params, "since" in params, JSON.stringify(params));
      assert.equal("caller" in params, false);
      assert.ok(!("until" in params) || "since" in params);
    }
  });

  test("many memories from one moment (an import) neither stop the list nor hide what is older; when they fill the largest part, the list says so", async () => {
    const same = (n: number): World["cards"] => ({ a: [...Array.from({ length: n }, (_, i) => card(`i-${i}`, `Import ${i}`, NOW - HOUR)), ...many("old", 5, 10)] });
    offline(small(same(90)));
    const feed = new Feed([ANNA]);
    while (feed.more) await feed.load(NEVER);
    assert.equal(feed.known.length, 95);
    assert.equal(feed.ended, false);

    offline(small(same(150)));
    const long = new Feed([ANNA]);
    for (let i = 0; long.more && i < 9; i++) await long.load(NEVER);
    assert.equal(long.more, false);
    assert.equal(long.ended, true);
  });

  test("an agent that does not answer does not hide the others, and is asked again", async () => {
    const w = small({ a: many("a", 3), b: many("b", 3) });
    const { handle } = offline(w);
    const good = new Map<string, unknown>([["a", { agentId: "a", items: w.cards.a, truncated: false }], ["b", { agentId: "b", items: w.cards.b, truncated: false }]]);
    let broken = true;
    handle("memory.list", (p) => { const { agentId } = p as { agentId: string }; if (agentId === "b" && broken) throw rpcError("E_STORAGE"); return good.get(agentId); });
    const feed = new Feed([ANNA, BEN]);
    await feed.load(NEVER);
    assert.equal(feed.known.length, 3);
    assert.deepEqual(feed.troubles.map((x) => [x.agent.id, x.failure.kind]), [["b", "error"]]);
    assert.equal(feed.allFailed, false);
    broken = false;
    await feed.load(NEVER);
    assert.equal(feed.known.length, 6);
    assert.deepEqual(feed.troubles, []);

    broken = true;
    const alone = new Feed([BEN]);
    await alone.load(NEVER);
    assert.equal(alone.allFailed, true);
  });

  test("a shared copy and its original are one memory, dreams are not in the list of memories", async () => {
    const own = card("m-1", "Mara mag Tee.", NOW - 2 * HOUR), copy = card("s-1", own.text, NOW - HOUR, { scope: "workspace", sharedBy: "a", sourceId: "m-1" });
    offline(small({ a: [own, dream("d-1", "Tee am Meer. Alle saßen dort.", NOW - 3 * HOUR)], b: [copy], c: [copy] }));
    const feed = new Feed(ALL);
    await feed.load(NEVER);
    assert.deepEqual(ids(feed.known), ["m-1"]);
    assert.deepEqual(ids(feed.dreams), ["d-1"]);
    const found = await search(ALL, "tee", NEVER);
    assert.deepEqual(ids(found.hits).sort(), ["d-1", "m-1"]);
  });

  test("a search tells what holds every word from what is merely close, and which agents did not answer", async () => {
    const { handle, calls } = offline(small({
      a: [card("1", "Müller bringt den Schlüssel am Montag.", NOW), card("2", "Der Schlüssel liegt im Büro.", NOW)],
      b: [card("3", "Etwas ganz anderes.", NOW)], c: [],
    }));
    const found = await search(ALL, "  MULLER   schlüssel ", NEVER);
    assert.deepEqual(ids(found.hits), ["1"]);
    assert.deepEqual(ids(found.near).sort(), ["2", "3"]);
    assert.equal(found.truncated, false);
    assert.equal(calls.length, 3);
    handle("memory.list", (p) => { if ((p as { agentId: string }).agentId === "b") throw rpcError("E_DENIED"); throw rpcError("E_INTERNAL"); });
    const none = await search(ALL, "Schlüssel", NEVER);
    assert.deepEqual(none.troubles.map((x) => [x.agent.id, x.failure.kind]).sort(), [["a", "error"], ["b", "forbidden"], ["c", "error"]]);
  });

  test("the names come from the settings for those who may read them; a deleted agent is left out, an archived one is not", async () => {
    const { handle, calls } = offline(world());
    handle("agent.list", () => ({ agents: [{ agentId: "bernd", lifecycle: { archived: true } }, { agentId: "gone", lifecycle: { deleted: true } }, { agentId: "quill" }, { agentId: 7 }, null] }));
    handle("config.get", () => ({ value: { bernd: { displayName: "Bernd der Große" } }, revision: "r" }));
    assert.deepEqual(await loadAgents("owner", NEVER), [{ id: "bernd", name: "Bernd der Große" }, { id: "quill", name: "Quill" }]);
    calls.length = 0;
    assert.deepEqual(await loadAgents("member", NEVER), [{ id: "bernd", name: "Bernd" }, { id: "quill", name: "Quill" }]);
    assert.deepEqual(calls.map((c) => c.method), ["agent.list"], "nobody asks for settings they may not read");
    handle("config.get", () => { throw rpcError("E_DENIED"); });
    assert.equal((await loadAgents("admin", NEVER)).length, 2, "without the names the page still works");
  });

  test("when the API asks to slow down, the page waits as long as it is told and asks again", async () => {
    const { handle, calls } = offline(small({ a: [card("1", "Eins.", NOW)] }));
    let refusals = 2;
    handle("memory.list", () => { if (refusals-- > 0) throw new HttpError(429, "slow down", { retryAfterSeconds: 0.01 }); return { agentId: "a", items: [card("1", "Eins.", NOW)], truncated: false }; });
    const feed = new Feed([ANNA]);
    await feed.load(NEVER);
    assert.deepEqual(ids(feed.known), ["1"]);
    assert.equal(calls.length, 3);
    refusals = Infinity;
    await feed.load(NEVER);
    const again = new Feed([ANNA]);
    await again.load(NEVER);
    assert.equal(again.troubles[0]?.failure.kind, "error", "it does not wait for ever");
  });

  test("a lost connection is something to try again, a refused form of the question is not", () => {
    const kind = (e: unknown): string => reasonOf(e).kind;
    assert.equal(kind(new UnavailableError("gone", "network")), "error");
    assert.equal(kind(new UnavailableError("starting", "core-unavailable", { errorCode: "E_CORE_UNAVAILABLE" })), "error");
    assert.equal(kind(new UnavailableError("bad gateway", "http-502", { status: 502 })), "error");
    assert.equal(kind(new UnavailableError("not here", "http-404", { status: 404 })), "unavailable");
    assert.equal(kind(new UnavailableError("off", "engine", { errorCode: "E_NOT_AVAILABLE" })), "unavailable");
    assert.equal(kind(new RpcError(-32601, "method not found", undefined, null, undefined)), "unavailable");
    assert.equal(kind(new RpcError(-32000, "caller", undefined, "E_INVALID_PARAMS", undefined)), "unavailable");
    assert.equal(kind(new RpcError(-32000, "gone", undefined, "E_NOT_FOUND", undefined)), "not-found");
    assert.equal(kind(new ForbiddenError("no")), "forbidden");
    assert.equal(kind(null), "error");
  });
});

describe("memories: forgetting", () => {
  afterEach(() => { setApiForTests(undefined); });
  const tea = card("m-1", "Mara trinkt am liebsten grünen Tee.", NOW);
  const known: Known = { card: tea, agent: ANNA };

  test("the same words: equal, or one inside the other, but not a few words in common", () => {
    assert.equal(saysTheSame("Mara mag Tee.", "  mara mag  TEE"), true);
    assert.equal(saysTheSame("„Mara mag Tee“", "Mara mag Tee!"), true);
    assert.equal(saysTheSame(tea.text, `Notizen vom Montag. ${tea.text} Und Kuchen.`), true);
    assert.equal(saysTheSame("Mara mag Tee.", "Mara mag Tee. Und Kuchen."), false, "too short to be sure");
    assert.equal(saysTheSame(tea.text, "Mara trinkt am liebsten schwarzen Tee."), false);
    assert.equal(saysTheSame("", ""), false);
  });

  test("what the server said is what is told", async () => {
    const run = async (receipt: Handler, show: Handler = () => { throw rpcError("E_NOT_FOUND"); }): Promise<[unknown, string[]]> => {
      const { handle, calls } = offline(small({ a: [], b: [], c: [] }));
      handle("memory.forget", receipt); handle("memory.show", show);
      const r = await forget(known, ANNA, []);
      return [r.ok ? `${r.how}${r.archived ? " archived" : ""}${r.copy ? " copy" : ""}` : r.why, calls.map((c) => c.method)];
    };
    const throws = (...e: Parameters<typeof rpcError>): Handler => () => { throw rpcError(...e); };
    const receipt = (archived: boolean, alreadyForgotten: boolean): Handler => () => ({ id: "m-1", archived, tombstoneId: "t", alreadyForgotten });
    const there: Handler = () => ({ card: tea });
    const both = ["memory.forget", "memory.show"];
    assert.deepEqual(await run(receipt(true, false)), ["done archived", ["memory.forget"]]);
    assert.deepEqual(await run(receipt(false, true)), ["already", ["memory.forget"]]);
    // Not a yes: then the memory itself is asked for.
    assert.deepEqual(await run(receipt(false, false), there), ["still-there", both]);
    assert.deepEqual(await run(() => null), ["unconfirmed", both]);
    assert.deepEqual(await run(throws("E_DENIED")), ["denied", ["memory.forget"]]);
    assert.deepEqual(await run(throws("E_NOT_FOUND")), ["gone", both]);
    // The engine reports a storage error as well when the memory is forgotten and only the entry in its log failed.
    assert.deepEqual(await run(throws("E_STORAGE")), ["unconfirmed", both]);
    assert.deepEqual(await run(throws("E_STORAGE"), there), ["still-there", both]);
    assert.deepEqual(await run(throws("E_STORAGE"), throws("E_CORE_UNAVAILABLE")), ["unclear", both]);
  });

  test("afterwards every agent is asked who else says the same, and it is told when one did not answer", async () => {
    const w = small({ a: [tea, card("m-2", "Mara kommt am Montag.", NOW)], b: [card("m-3", `Aus der Runde: ${tea.text}`, NOW)], c: [card("s-1", tea.text, NOW, { scope: "workspace", sharedBy: "z" })] });
    const { handle } = offline(w);
    const r = await forget(known, ANNA, ALL);
    assert.ok(r.ok);
    assert.deepEqual(ids(r.rest).sort(), ["m-3", "s-1"]);
    assert.equal(r.checked, true);
    handle("memory.list", (p) => { if ((p as { agentId: string }).agentId === "b") throw rpcError("E_INTERNAL"); return { agentId: "c", items: [], truncated: false }; });
    handle("memory.forget", () => ({ id: "m-1", archived: true, tombstoneId: "t", alreadyForgotten: false }));
    const half = await forget(known, ANNA, ALL);
    assert.ok(half.ok && !half.checked && half.rest.length === 0);
  });

  test("who may forget what: no button that the server would refuse", () => {
    const own: Known = { card: card("1", "Eigen.", NOW), agent: ANNA };
    const mine: Known = { card: card("2", "Nur für mich.", NOW, { scope: "user" }), agent: ANNA };
    const fromBen: Known = { card: card("3", "Von Ben geteilt.", NOW, { scope: "workspace", sharedBy: "b" }), agent: ANNA };
    const fromAfar: Known = { card: card("4", "Von jemandem geteilt.", NOW, { scope: "workspace", sharedBy: "z" }), agent: ANNA };
    const through = (r: Rights): (string | null)[] => [own, mine, fromBen, fromAfar].map((k) => r.through(k)?.id ?? null);
    for (const role of ["owner", "admin", "member"]) assert.deepEqual(through(new Rights(role, ALL)), ["a", "a", "b", null], role);
    assert.deepEqual(through(new Rights("viewer", ALL)), [null, null, null, null]);
    const operator = new Rights("operator", ALL);
    assert.deepEqual(through(operator), [null, null, null, null], "an operator sees every agent and may use only some");
    operator.saw([fromBen]);
    assert.deepEqual(through(operator), ["a", "a", null, null], "a memory of the workspace proves the right for the agent that served it");
    const refused = new Rights("owner", ALL);
    refused.refuse(ANNA);
    assert.deepEqual(through(refused), [null, null, "b", null]);
  });
});

describe("memories: things to sort out", () => {
  afterEach(() => { setApiForTests(undefined); });
  const q = (id: string, status: string, text = "Etwas."): World["questions"][string][number] => ({ id, status, text, category: null }) as World["questions"][string][number];

  test("contradictions come first; a kind without words and an empty text are left out", async () => {
    const { handle } = offline(small({ a: [], b: [], c: [] }, { a: [q("1", "candidate"), q("2", "stale"), q("3", "merged")], b: [q("4", "conflict"), q("5", "conflict", "  ")] }));
    const all = await loadQuestions(ALL, NEVER);
    assert.deepEqual(all.items.map((x) => x.id), ["4", "2", "1"]);
    assert.equal(all.more, false);
    handle("memory.curation.list", () => { throw rpcError("E_DENIED"); });
    assert.equal((await loadQuestions(ALL, NEVER)).troubles.length, 3);
    assert.deepEqual(["owner", "admin", "operator", "member", "viewer"].filter(mayReview), ["owner", "admin", "member"]);
  });

  test("an answer that failed is followed by a look at what is true now", async () => {
    const w = small({ a: [] }, { a: [q("1", "conflict")] });
    const { handle, calls } = offline(w);
    const one = { id: "1", kind: "conflict", text: "Etwas.", agent: ANNA } as const;
    const refuse = (...e: Parameters<typeof rpcError>): void => { handle("memory.curation.resolve", () => { throw rpcError(...e); }); };
    refuse("E_DENIED"); assert.equal(await answer(one, "keep"), "denied");
    refuse("E_NOT_FOUND"); assert.equal(await answer(one, "keep"), "already");
    refuse("E_INTERNAL"); assert.equal(await answer(one, "keep"), "still-open");
    w.questions.a = []; assert.equal(await answer(one, "keep"), "already");
    handle("memory.curation.list", () => { throw rpcError("E_CORE_UNAVAILABLE"); }); assert.equal(await answer(one, "keep"), "unclear");
    handle("memory.curation.resolve", () => ({ agentId: "a", id: "1", status: "demoted" })); assert.equal(await answer(one, "drop"), "done");
    assert.deepEqual(calls.at(-1)?.params, { agentId: "a", id: "1", action: "drop" });
  });
});

describe("memories: words", () => {
  before(() => { registerArea("simpleMemories", texts); });
  const now = new Date(2026, 11, 30, 14, 20);
  const at = (y: number, m: number, d: number, h = 12, min = 0): number => new Date(y, m - 1, d, h, min).getTime();

  test("days as people say them", () => {
    const say = (ms: number | null): string => dayHeading(ms, now);
    assert.equal(say(at(2026, 12, 30, 0, 1)), "Today");
    assert.equal(say(at(2026, 12, 31, 1)), "Today", "a clock that runs ahead makes no tomorrow");
    assert.equal(say(at(2026, 12, 29, 23, 59)), "Yesterday");
    assert.equal(say(at(2026, 12, 24)), "Thursday");
    assert.equal(say(at(2026, 12, 23)), "December 23");
    assert.equal(say(at(2025, 12, 30)), "December 30, 2025");
    assert.equal(say(null), "Without a date");
    // The clocks changed on October 25: that day had 25 hours in Europe.
    assert.equal(dayHeading(at(2026, 10, 24, 23), new Date(2026, 9, 25, 23, 30)), "Yesterday");
    const items = [at(2026, 12, 30, 9), at(2026, 12, 30, 8), at(2026, 12, 29, 9)].map((t, i): Known => ({ card: card(String(i), "x", t), agent: ANNA }));
    assert.deepEqual(byDay(items, now).map((d) => [d.day, d.items.length]), [["Today", 2], ["Yesterday", 1]]);
  });

  test("a night is only a night", () => {
    assert.equal(nightHeading(at(2026, 12, 30, 3), now), "Last night");
    assert.equal(nightHeading(at(2026, 12, 29, 23), now), "Last night");
    assert.equal(nightHeading(at(2026, 12, 30, 12), now), "Today");
    assert.equal(nightHeading(at(2026, 12, 29, 4), now), "Yesterday");
  });

  test("a sentence is the short form without its label; a long one is cut at a word", () => {
    assert.equal(sentenceOf(card("1", "Lang.", NOW, { summary: "Kurz." })), "Kurz.");
    assert.equal(sentenceOf(card("1", " Lang. ", NOW)), "Lang.");
    assert.equal(sentenceOf(dream("1", "Ein Meer. Viel Wasser.", NOW)), "Ein Meer.");
    assert.equal(sentenceOf(card("1", "x", NOW, { summary: "Traum: vom Fliegen" })), "Traum: vom Fliegen", "only a dream has that label");
    assert.equal(short("Eins zwei, drei vier", 12), "Eins zwei …");
    assert.equal(short("  Eins \n zwei ", 12), "Eins zwei");
    assert.equal([...short("🙂".repeat(30), 10)].length, 12, "no half characters");
  });
});

// ---- In a browser ------------------------------------------------------------------------------------------------------------------------

const H1 = "Erinnerungen";
const JONAS = "Jonas hat am Freitag um 9:30 Uhr einen Zahnarzttermin.";
type Opts = SimpleOptions & { w?: World; /** Changes single answers after the fixtures are in place. */ set?: (app: App, w: World) => void };

/** The page over the fixtures: German, in Berlin, on a Wednesday afternoon. */
async function memories(path: string, { w = world(), set, ...opts }: Opts, run: (app: App, w: World) => Promise<void>): Promise<void> {
  const seed = async (app: App): Promise<void> => { await app.page.clock.setFixedTime(NOW); install(app, w); set?.(app, w); };
  await withSimple(path, { lang: "de", timezoneId: "Europe/Berlin", ...opts, seed }, (app) => run(app, w));
}
const params = (app: App, method: string): Record<string, unknown>[] => app.server.rpc.calls.filter((c) => c.method === method).map((c) => c.params as Record<string, unknown>);
const row = (page: Page, words: string | RegExp): ReturnType<Page["locator"]> => page.locator(".memories-row").filter({ hasText: words });
const sentences = (page: Page): Promise<string[]> => page.locator(".memories-text").allInnerTexts();
const headings = (page: Page): Promise<string[]> => page.locator(".memories-day").allInnerTexts();
const box = (page: Page): ReturnType<Page["locator"]> => page.getByRole("searchbox", { name: "Was willst du wissen?" });
const button = (page: Page, name: string): ReturnType<Page["locator"]> => page.getByRole("button", { name, exact: true });
const ask = (page: Page, name = "Wirklich vergessen?"): ReturnType<Page["locator"]> => page.getByRole("group", { name });
const focusOn = (page: Page, text: string): Promise<unknown> => page.waitForFunction((x) => document.activeElement?.textContent === x, text);
const pause = (ms: number): Promise<void> => new Promise((r) => { setTimeout(r, ms); });

describe("simple: memories", { skip: browserSkip }, () => {
  test("the list: sentences by day, whose they are and since when; what is for one person alone carries a lock", async () => {
    await memories("memories", {}, async (app) => {
      const { page } = app;
      await row(page, "Zahnarzt").waitFor();
      assert.deepEqual(await headings(page), ["Heute", "Gestern", "Samstag", "18. Dezember"]);
      assert.deepEqual(await sentences(page), [
        "In der Anleitung sprechen wir die Leser mit „Du“ an.", "Die nächste Version soll Mitte Januar fertig sein.", JONAS,
        "Du trinkst nachmittags keinen Kaffee mehr.", "Vor dem Aktualisieren immer erst sichern.",
        "Rechnungen kommen am Monatsanfang und gehören in den Ordner Haushalt.", "Mara kommt an Silvester zum Essen.",
      ], "no dream among them");
      assert.deepEqual((await page.locator(".memories-from").allInnerTexts()).slice(0, 3), ["Von Quill, 11:40 Uhr", "Von Atlas, 10:05 Uhr", "Von Bernd, 08:12 Uhr"]);
      assert.equal(await page.locator(".memories-from").last().innerText(), "Geteilt von Bernd, 18:00 Uhr");
      assert.equal(await page.getByText("Nur mit dir").count(), 2);
      assert.equal(await row(page, "Zahnarzt").getByText("Nur mit dir").count(), 1);
      await expectSimplePage(app, H1);
      assert.equal(await page.getByRole("link", { name: "Alles zu Erinnerungen im Expertenmodus" }).getAttribute("href"), "#/memories");
      for (const c of app.server.rpc.calls) assert.equal("caller" in ((c.params ?? {}) as object), false, `${c.method} names nobody`);
    });
  });

  test("in English", async () => {
    await memories("memories", { lang: "en" }, async (app) => {
      await row(app.page, "Zahnarzt").waitFor();
      assert.deepEqual(await headings(app.page), ["Today", "Yesterday", "Saturday", "December 18"]);
      assert.match(await app.page.locator(".memories-from").first().innerText(), /^From Quill, 11:40\sAM$/);
      await row(app.page, "Zahnarzt").click();
      await app.page.getByText(/^Remembered today at 8:12\sAM\. Stored for you alone\.$/).waitFor();
      await button(app.page, "Forget").click();
      await ask(app.page, "Really forget this?").waitFor();
      await expectSimplePage(app, "Memories");
    });
  });

  test("opened, a memory tells what is known about it; a long text is read in full on request; one at a time", async () => {
    await memories("memories", {}, async (app) => {
      const { page } = app;
      const long = row(page, "Rechnungen kommen");
      await long.click();
      assert.equal(await long.getAttribute("aria-expanded"), "true");
      const full = page.locator(".memories-full");
      assert.match(await full.innerText(), /^Post und Rechnungen: So machen wir das ab jetzt\.\n+Die Rechnungen vom Büro/);
      const part = (await full.boundingBox())!.height;
      await page.getByText("Gemerkt am Samstag um 09:30 Uhr.").waitFor();
      await expectSimplePage(app, H1);
      await button(page, "Ganz lesen").click();
      await button(page, "Ganz lesen").waitFor({ state: "detached" });
      assert.ok((await full.boundingBox())!.height > part + 40);

      await row(page, "Zahnarzt").click();
      await page.getByText("Gemerkt heute um 08:12 Uhr. Nur für dich gespeichert.").waitFor();
      assert.equal(await full.count(), 0, "the sentence is not said twice");
      assert.equal(await long.getAttribute("aria-expanded"), "false");
      await page.getByText("Stimmt etwas nicht ganz? Sag es Bernd im Chat").waitFor();
      assert.equal(await page.getByRole("link", { name: "Zum Chat" }).getAttribute("href"), "#/simple/chat");
      await row(page, "Silvester").click();
      await page.getByText("Für alle hier gespeichert.").waitFor();
      await row(page, "Silvester").click();
      assert.equal(await row(page, "Silvester").getAttribute("aria-expanded"), "false");
    });
  });

  test("a text without spaces, with markup, and of enormous length stays text and inside the page, on a small phone too", async () => {
    const w = world();
    w.cards = { bernd: [card("x1", "W".repeat(6000), day(0, 9)), card("x2", "<img src=x onerror=alert(1)><h1>Nein</h1>", day(0, 8))] };
    await memories("memories", { ...PHONE, width: 320, w }, async (app) => {
      const { page } = app;
      assert.equal((await page.locator(".memories-text").first().innerText()).length, 242, "the row holds a part of it");
      await row(page, "<img src=x").waitFor();
      await row(page, "WWW").click();
      await button(page, "Ganz lesen").click();
      assert.equal((await page.locator(".memories-full").innerText()).length, 6000);
      await button(page, "Vergessen").click();
      await ask(page).waitFor();
      await expectSimplePage(app, H1);
    });
  });

  test("no agent yet, nothing remembered yet, still loading", async () => {
    await memories("memories", { w: { names: {}, cards: {}, questions: {} } }, async (app) => {
      await app.page.getByRole("heading", { name: "Es gibt noch keinen Agenten." }).waitFor();
      assert.equal(await app.page.getByRole("link", { name: "Zu den Agenten" }).getAttribute("href"), "#/simple/agents");
      await expectSimplePage(app, H1);
    });
    await memories("memories", { w: { names: {}, cards: { bernd: [], quill: [] }, questions: {} }, set: ({ server }) => { server.rpc.setDelay("memory.list", 700); } }, async (app) => {
      await app.page.getByText("Einen Moment …").waitFor();
      await expectSimplePage(app, H1);
      await app.page.getByRole("heading", { name: "Noch hat sich niemand etwas gemerkt." }).waitFor();
      assert.equal(await app.page.getByRole("link", { name: "Chat beginnen" }).getAttribute("href"), "#/simple/chat");
      assert.equal(await app.page.getByRole("tab").count(), 3);
      await expectSimplePage(app, H1);
    });
  });

  test("searching: asks once after the last letter, tells the match from what is merely close, and gives the list back", async () => {
    await memories("memories", {}, async (app) => {
      const { page } = app;
      await row(page, "Zahnarzt").waitFor();
      app.server.rpc.calls.length = 0;
      await box(page).pressSequentially("Zahnarzt", { delay: 30 });
      await page.getByRole("heading", { name: "1 Treffer" }).waitFor();
      assert.deepEqual(params(app, "memory.list").map((p) => [p.agentId, p.topic]).sort(), [["atlas", "Zahnarzt"], ["bernd", "Zahnarzt"], ["forge", "Zahnarzt"], ["quill", "Zahnarzt"]]);
      assert.equal((await sentences(page))[0], JONAS);
      assert.equal(await page.locator(".memories-from").first().innerText(), "Von Bernd, heute");
      assert.deepEqual(await headings(page), ["1 Treffer", "Das könnte auch passen"]);
      assert.equal((await sentences(page)).length, 1 + 5, "only a few of the near ones");
      await expectSimplePage(app, H1);
      await button(page, "Mehr zeigen").click();
      await page.waitForFunction(() => document.querySelectorAll(".memories-text").length > 6);
      await box(page).fill("");
      await page.getByRole("heading", { name: "Heute" }).waitFor();
      assert.equal(params(app, "memory.list").filter((p) => "since" in p).length, 0, "the list was still there");
    });
  });

  test("searching: Enter asks at once and does not ask twice; the last search wins over a slower one before", async () => {
    await memories("memories", {}, async (app, w) => {
      const { page } = app;
      app.server.rpc.handle("memory.list", async (p) => { if ((p as { topic?: string }).topic === "Kaffee") await pause(900); return listed(w, p); }, { write: false });
      await box(page).fill("Kaffee");
      await box(page).press("Enter");
      await until(() => params(app, "memory.list").some((p) => p.topic === "Kaffee"), "the first search");
      await box(page).fill("Sichern");
      await page.getByRole("heading", { name: "1 Treffer" }).waitFor();
      assert.equal((await sentences(page))[0], "Vor dem Aktualisieren immer erst sichern.");
      await pause(1100);
      assert.equal((await sentences(page))[0], "Vor dem Aktualisieren immer erst sichern.", "the late answer is dropped");
      assert.equal(params(app, "memory.list").filter((p) => p.topic === "Sichern").length, 4);
      app.server.rpc.calls.length = 0;
      await box(page).fill("Kaffee");
      await box(page).press("Enter");
      await page.waitForFunction(() => document.querySelector(".memories-text")?.textContent?.includes("Kaffee"));
      await pause(400);
      assert.equal(params(app, "memory.list").length, 4);
      assert.deepEqual(app.problems, []);
    });
  });

  test("searching: nobody knows exactly that; nobody knows anything; one letter is not a search", async () => {
    await memories("memories", {}, async (app) => {
      const { page } = app;
      await box(page).fill("Weltraum");
      await page.getByRole("heading", { name: "Genau das weiß niemand. Das kommt dem am nächsten:" }).waitFor();
      assert.ok((await sentences(page)).length > 0);
      await expectSimplePage(app, H1);
    });
    await memories("memories", { w: { names: {}, cards: { bernd: [] }, questions: {} } }, async (app) => {
      const { page } = app;
      await box(page).fill("x");
      await pause(400);
      assert.equal(params(app, "memory.list").filter((p) => "topic" in p).length, 0);
      await box(page).fill("xy");
      await page.getByRole("heading", { name: "Dazu weiß niemand etwas." }).waitFor();
      await expectSimplePage(app, H1);
    });
  });

  test("searching looks deeper when the first answer was not all there is, and says when there is still more", async () => {
    const w = world();
    w.cards = { bernd: many("bernd", 130) };
    await memories("memories", { w }, async (app) => {
      const { page } = app;
      await box(page).fill("Notiz");
      await page.getByRole("heading", { name: "40 Treffer" }).waitFor();
      assert.equal((await sentences(page)).length, 20);
      await button(page, "Mehr zeigen").click();
      await button(page, "Mehr zeigen").click();
      await page.getByRole("heading", { name: "100 Treffer" }).waitFor();
      assert.deepEqual(params(app, "memory.list").filter((p) => "topic" in p).map((p) => p.limit), [40, 100]);
      while (await button(page, "Mehr zeigen").count() > 0) await button(page, "Mehr zeigen").click();
      assert.equal((await sentences(page)).length, 100);
      await page.getByText("Es gibt noch mehr. Ein genaueres Wort findet es.").waitFor();
    });
  });

  test("older memories come in parts, each once, and the focus moves on when the button goes", async () => {
    const w = world();
    w.cards = { bernd: many("bernd", 70), quill: many("quill", 33) };
    await memories("memories", { w }, async (app) => {
      const { page } = app;
      await row(page, /^\S?\s*Notiz 1 von bernd\./).waitFor();
      let n = (await sentences(page)).length;
      assert.ok(n >= 30 && n < 103, `${n} at first`);
      await expectSimplePage(app, H1);
      const older = button(page, "Ältere zeigen");
      while (await older.count() > 0) {
        const before = await sentences(page);
        await older.click();
        await page.waitForFunction((x) => document.querySelectorAll(".memories-text").length > x, n);
        await page.waitForFunction(() => !Array.from(document.querySelectorAll(".memories-end button")).some((b) => b.getAttribute("aria-disabled") === "true"));
        const now = await sentences(page);
        assert.deepEqual(now.slice(0, before.length), before);
        n = now.length;
      }
      assert.equal(n, 103);
      assert.equal(new Set(await sentences(page)).size, 103);
      await page.waitForFunction(() => document.activeElement?.classList.contains("memories-row"));
    });
  });

  test("forgetting asks with the sentence itself, the safe answer first, and then tells what the server said", async () => {
    await memories("memories", {}, async (app) => {
      const { page } = app;
      await row(page, "Zahnarzt").click();
      await button(page, "Vergessen").click();
      const text = await ask(page).innerText();
      assert.ok(text.includes(`„${JONAS}“ Das lässt sich hier nicht rückgängig machen. Deine Chats bleiben, wie sie sind.`), text);
      await focusOn(page, "Behalten");
      await expectSimplePage(app, H1);
      await page.keyboard.press("Escape");
      await ask(page).waitFor({ state: "detached" });
      await focusOn(page, "Vergessen");
      assert.equal(params(app, "memory.forget").length, 0);

      await button(page, "Vergessen").click();
      await ask(page).getByRole("button", { name: "Vergessen" }).click();
      await page.locator(".s-sentence").getByText("Vergessen. Diese Erinnerung wird nicht mehr verwendet.").waitFor();
      await page.getByText("Eine Kopie des Textes bleibt im Archiv dieses PLUR1BUS. Steht es auch in einem Chat, bleibt es dort und kann wieder auftauchen.").waitFor();
      assert.deepEqual(params(app, "memory.forget"), [{ agentId: "bernd", id: "m1" }]);
      assert.equal(await row(page, "Zahnarzt").count(), 0);
      assert.equal(await page.evaluate(() => document.activeElement?.className), "memories-forgotten", "the focus stays where the memory was");
      assert.doesNotMatch(await visibleText(page), /gelöscht|rückgängig/i, "nothing is promised that the answer does not say");
      await expectSimplePage(app, H1);
      // The next one takes the note's place, and the first does not come back.
      await row(page, "Kaffee").click();
      await button(page, "Vergessen").click();
      await ask(page).getByRole("button", { name: "Vergessen" }).click();
      await page.waitForFunction(() => document.querySelectorAll(".memories-forgotten").length === 1 && !document.body.textContent!.includes("Kaffee"));
      assert.equal(await row(page, "Zahnarzt").count(), 0);
    });
  });

  test("the same in further entries: it is told, asked one by one, and what cannot be forgotten here is named", async () => {
    const w = world();
    w.cards.quill!.push(card("m8", `Aus dem Gespräch: ${JONAS}`, day(1, 9)));
    w.cards.forge!.push(card("m9", JONAS, day(2, 9)));
    w.cards.atlas!.push(card("s9", JONAS, day(3, 9), { scope: "workspace", sharedBy: "sven", sourceId: "elsewhere" }));
    await memories("memories", { w }, async (app) => {
      const { page } = app;
      await row(page, "08:12").click();
      await button(page, "Vergessen").click();
      await ask(page).getByRole("button", { name: "Vergessen" }).click();
      await page.getByText("Dasselbe steht noch in 3 weiteren Erinnerungen.").waitFor();
      const also = ask(page, "Auch diese vergessen?");
      const first = await also.innerText();
      await focusOn(page, "Behalten");
      await page.getByText("Dasselbe steht auch hier, und das kannst du nicht vergessen:").waitFor();
      assert.equal(await page.locator(".memories-locked li").innerText(), `„${JONAS}“ Geteilt von Sven.`);
      await expectSimplePage(app, H1);
      await also.getByRole("button", { name: "Auch vergessen" }).click();
      await page.waitForFunction((x) => { const e = document.querySelector<HTMLElement>(".s-ask"); return e !== null && e.innerText !== x && !e.innerText.includes("Einen Moment"); }, first);
      await also.getByRole("button", { name: "Behalten" }).click();
      await page.getByText("Auch vergessen: 1. Noch da: 2.").waitFor();
      assert.equal(await page.getByText("Dasselbe steht noch in").count(), 0);
      assert.equal(await page.evaluate(() => document.activeElement?.className), "memories-forgotten");
      const gone = params(app, "memory.forget").map((p) => p.id);
      assert.equal(gone.length, 2);
      assert.equal(gone[0], "m1");
      assert.equal(await row(page, JONAS).count(), 2, "the one that was kept and the one of somebody else");
    });
  });

  test("a shared copy is withdrawn through the agent that shared it, and nothing more is claimed", async () => {
    await memories("memories", {}, async (app) => {
      const { page } = app;
      await row(page, "Silvester").click();
      await button(page, "Vergessen").click();
      await ask(page).getByRole("button", { name: "Vergessen" }).click();
      await page.getByText("Zurückgezogen ist nur die geteilte Fassung. Bernd kann es weiter wissen.").waitFor();
      assert.deepEqual(params(app, "memory.forget"), [{ agentId: "bernd", id: "m7" }]);
      await expectSimplePage(app, H1);
    });
  });

  test("when forgetting fails, the page says what is true: still there, unclear, or gone without a confirmation", async () => {
    await memories("memories", {}, async (app, w) => {
      const { page } = app;
      const { rpc } = app.server;
      await row(page, "Zahnarzt").click();
      await button(page, "Vergessen").click();
      const yes = ask(page).locator('[data-kind="danger"]'), alert = ask(page).getByRole("alert");
      rpc.scenario("memory.forget", "error", { code: "E_STORAGE" });
      await yes.click();
      await alert.waitFor();
      assert.equal(await alert.innerText(), "Das hat nicht geklappt. Die Erinnerung ist noch da.");
      await expectSimplePage(app, H1);
      rpc.scenario("memory.show", "error", { code: "E_CORE_UNAVAILABLE" });
      await yes.click();
      await page.waitForFunction(() => document.querySelector("[role=alert]")?.textContent?.startsWith("Ob das geklappt hat, ist unklar."));
      rpc.scenario("memory.show", "success");
      w.cards.bernd = w.cards.bernd!.filter((c) => c.id !== "m1");
      await yes.click();
      await page.locator('.s-sentence[data-tone="warn"]').getByText("Diese Erinnerung ist nicht mehr zu finden, aber die Bestätigung kam nicht an.").waitFor();
      assert.equal(await page.getByText("Eine Kopie des Textes").count(), 0, "nobody said that");
    });
  });

  test("when the server says no, nothing was changed, and that agent has no button any more", async () => {
    await memories("memories", { set: ({ server }) => { server.rpc.scenario("memory.forget", "forbidden"); } }, async (app) => {
      const { page } = app;
      await row(page, "Zahnarzt").click();
      await button(page, "Vergessen").click();
      await ask(page).locator('[data-kind="danger"]').click();
      await ask(page).getByRole("alert").waitFor();
      assert.equal(await ask(page).getByRole("alert").innerText(), "Das kannst du hier nicht vergessen. Es wurde nichts geändert.");
      await ask(page).getByRole("button", { name: "Behalten" }).click();
      await page.waitForFunction(() => document.activeElement?.classList.contains("memories-row"));
      await page.getByText("Das kannst du hier nur lesen.").waitFor();
      assert.equal(await button(page, "Vergessen").count(), 0);
      assert.equal(params(app, "memory.show").length, 0);
      await row(page, "Anleitung").click();
      assert.equal(await button(page, "Vergessen").count(), 1, "another agent is another right");
    });
  });

  test("somebody who may only read sees no button that would fail, and no questions that are not theirs", async () => {
    await memories("memories", { server: { role: "viewer" } }, async (app) => {
      const { page } = app;
      for (const words of ["Zahnarzt", "Silvester"]) {
        await row(page, words).click();
        await page.getByText("Das kannst du hier nur lesen.").waitFor();
        assert.equal(await button(page, "Vergessen").count(), 0, words);
        assert.equal(await page.getByText("Stimmt etwas nicht ganz?").count(), 0);
      }
      assert.deepEqual(await page.getByRole("tab").allInnerTexts(), ["Erinnerungen", "Träume"]);
      assert.equal(params(app, "memory.curation.list").length, 0, "no refusal in the audit for a question nobody asked");
      assert.equal(params(app, "config.get").length, 0);
      await expectSimplePage(app, H1);
    });
  });

  test("a call that fails: everything, one agent, a missing right, a server that does not offer this to a browser yet", async () => {
    await memories("memories", { set: ({ server }) => { server.rpc.scenario("memory.list", "error", { code: "E_INTERNAL" }); } }, async (app) => {
      const { page } = app;
      await page.getByRole("heading", { name: "Das hat gerade nicht geklappt." }).waitFor();
      await expectSimplePage(app, H1);
      app.server.rpc.scenario("memory.list", "success");
      await button(page, "Noch einmal versuchen").click();
      await row(page, "Zahnarzt").waitFor();
    });
    let silent = true;
    await memories("memories", { set: ({ server }, w) => { server.rpc.handle("memory.list", (p) => { if (silent && (p as { agentId: string }).agentId === "quill") throw rpcError("E_STORAGE"); return listed(w, p); }, { write: false }); } }, async (app) => {
      const { page } = app;
      await page.getByText("Quill hat nicht geantwortet.").waitFor();
      await page.getByText("Hier kann etwas fehlen.").waitFor();
      await row(page, "Zahnarzt").waitFor();
      await expectSimplePage(app, H1);
      silent = false;
      await button(page, "Noch einmal versuchen").click();
      await row(page, "Anleitung").waitFor();
      assert.equal(await page.getByText("hat nicht geantwortet").count(), 0);
    });
    for (const [scenario, code, title] of [["forbidden", undefined, "Das ist für dich nicht freigegeben."], ["error", "E_INVALID_PARAMS", "Das gibt es hier noch nicht."]] as const) {
      await memories("memories", { set: ({ server }) => { server.rpc.scenario("memory.list", scenario, code && { code }); } }, async (app) => {
        await app.page.getByRole("heading", { name: title }).waitFor();
        assert.equal(await button(app.page, "Noch einmal versuchen").count(), 0);
        await expectSimplePage(app, H1);
        await box(app.page).fill("Zahnarzt");
        await app.page.waitForFunction(() => document.querySelector(".s-dots") === null);
        await app.page.getByRole("heading", { name: title }).waitFor();
      });
    }
    await memories("memories", { set: ({ server }) => { server.rpc.scenario("agent.list", "error", { code: "E_CORE_UNAVAILABLE" }); } }, async (app) => {
      await app.page.getByRole("heading", { name: "Das hat gerade nicht geklappt." }).waitFor();
      app.server.rpc.scenario("agent.list", "success");
      await button(app.page, "Noch einmal versuchen").click();
      await row(app.page, "Zahnarzt").waitFor();
    });
  });
});

describe("simple: memories, to sort out and dreams", { skip: browserSkip }, () => {
  const title = (page: Page): ReturnType<Page["locator"]> => page.locator(".memories-question h2");

  test("one question at a time: the contradiction first, each with its own words, skipped ones come back", async () => {
    await memories("memories", {}, async (app) => {
      const { page } = app;
      const tab = page.getByRole("tab", { name: "Zu klären 3 offene Fragen" });
      await tab.click();
      assert.equal(await title(page).innerText(), "Stimmt das?");
      assert.equal(await page.evaluate(() => location.hash), "#/simple/memories/review");
      assert.equal(await page.getByRole("link", { name: "Alles zu Erinnerungen im Expertenmodus" }).getAttribute("href"), "#/memories/curation");
      await page.getByText("Bernd hat dazu Widersprüchliches gehört.").waitFor();
      assert.equal(await page.locator(".memories-statement-text").innerText(), "Mara kommt am Samstag.");
      assert.equal(await page.locator(".memories-statement").count(), 1);
      await expectSimplePage(app, H1);

      await button(page, "Nein, das stimmt nicht").click();
      await focusOn(page, "Gilt das noch?");
      await page.getByText("Verworfen: „Mara kommt am Samstag.“").waitFor();
      assert.equal(await page.locator(".memories-statement-text").innerText(), "Die Leser sind alle Anfänger.");
      await expectSimplePage(app, H1);
      await button(page, "Weiß ich nicht").click();
      await focusOn(page, "Soll Bernd sich das merken?");
      assert.equal(await page.getByText("Verworfen:").count(), 0);
      await expectSimplePage(app, H1);
      await button(page, "Ja, merken").click();

      await page.getByRole("heading", { name: "Das war’s fürs Erste." }).waitFor();
      await page.getByText("1 Frage hast du offen gelassen.").waitFor();
      await page.getByRole("tab", { name: "Zu klären 1 offene Frage" }).waitFor();
      assert.equal(await page.evaluate(() => document.activeElement?.className), "memories-review");
      await expectSimplePage(app, H1);
      await button(page, "Noch einmal durchgehen").click();
      await focusOn(page, "Gilt das noch?");
      await button(page, "Ja, das gilt noch").click();
      await page.getByRole("heading", { name: "Alles klar." }).waitFor();
      await page.getByRole("tab", { name: "Zu klären", exact: true }).waitFor();
      await expectSimplePage(app, H1);
      assert.deepEqual(params(app, "memory.curation.resolve"), [
        { agentId: "bernd", id: "q1", action: "drop" }, { agentId: "bernd", id: "q3", action: "keep" }, { agentId: "quill", id: "q2", action: "keep" },
      ]);
    });
  });

  test("an answer that did not get through leaves the question open; one that somebody else gave is told", async () => {
    await memories("memories/review", {}, async (app, w) => {
      const { page } = app;
      const { rpc } = app.server;
      await title(page).waitFor();
      rpc.scenario("memory.curation.resolve", "error", { code: "E_INTERNAL" });
      await button(page, "Ja, das stimmt").click();
      await page.getByRole("alert").getByText("Das hat nicht geklappt. Die Frage bleibt offen.").waitFor();
      await expectSimplePage(app, H1);
      rpc.scenario("memory.curation.resolve", "forbidden");
      await button(page, "Ja, das stimmt").click();
      await page.getByRole("alert").getByText("Das kannst du nicht entscheiden. Die Frage bleibt offen.").waitFor();
      rpc.scenario("memory.curation.resolve", "success");
      w.questions.bernd = [];
      await button(page, "Ja, das stimmt").click();
      await page.getByText("Schon geklärt: „Mara kommt am Samstag.“").waitFor();
      assert.equal(await title(page).innerText(), "Gilt das noch?");
    });
  });

  test("a double click answers once; more than one answer holds are fetched when the first are done", async () => {
    const w = world();
    w.questions = { bernd: Array.from({ length: 101 }, (_, i) => ({ id: `c${i}`, status: "candidate" as const, text: `Satz ${i}.`, category: null })), quill: [], atlas: [], forge: [] };
    await memories("memories/review", { w }, async (app) => {
      const { page } = app;
      await page.getByRole("tab", { name: "Zu klären 100 offene Fragen" }).waitFor();
      assert.equal(await page.locator(".s-count").innerText(), "100+");
      app.server.rpc.setDelay("memory.curation.resolve", 150);
      await page.locator(".memories-answers button").last().evaluate((b: HTMLElement) => { b.click(); b.click(); });
      await page.waitForFunction(() => document.querySelector(".memories-statement-text")?.textContent === "Satz 1.");
      assert.equal(params(app, "memory.curation.resolve").length, 1);
      app.server.rpc.setDelay("memory.curation.resolve", 0);
      w.questions.bernd = w.questions.bernd!.slice(99); // somebody else answered nearly all of them meanwhile
      for (let i = 1; i < 100; i++) {
        await button(page, "Ja, merken").click();
        await page.waitForFunction((x) => document.querySelector(".memories-statement-text")?.textContent !== `Satz ${x}.`, i);
      }
      await page.waitForFunction(() => document.querySelector(".memories-statement-text")?.textContent === "Satz 100.");
      await button(page, "Ja, merken").click();
      await page.getByRole("heading", { name: "Alles klar." }).waitFor();
    });
  });

  test("who has no questions to answer does not see the tab; the address says why; one agent of several is enough", async () => {
    const member = { server: { role: "member" } } as const;
    await memories("memories", { ...member, set: ({ server }) => { server.rpc.handle("memory.curation.list", () => { throw rpcError("E_DENIED"); }, { write: false }); } }, async (app) => {
      const { page } = app;
      await row(page, "Zahnarzt").waitFor();
      await until(() => params(app, "memory.curation.list").length === 4, "the questions of every agent");
      assert.deepEqual(await page.getByRole("tab").allInnerTexts(), ["Erinnerungen", "Träume"]);
      await page.evaluate(() => { location.hash = "#/simple/memories/review"; });
      await page.getByRole("heading", { name: "Das ist für dich nicht freigegeben." }).waitFor();
      await expectSimplePage(app, H1);
    });
    await memories("memories", { ...member, set: ({ server }, w) => { server.rpc.handle("memory.curation.list", (p) => { if ((p as { agentId: string }).agentId !== "quill") throw rpcError("E_DENIED"); return { agentId: "quill", items: w.questions.quill, truncated: false }; }, { write: false }); } }, async (app) => {
      await app.page.getByRole("tab", { name: "Zu klären 1 offene Frage" }).click();
      assert.equal(await title(app.page).innerText(), "Gilt das noch?");
    });
  });

  test("dreams: the text to read, the nights to choose from, no word about what an agent makes of it", async () => {
    await memories("memories/dreams", {}, async (app) => {
      const { page } = app;
      const story = page.getByRole("article");
      await story.getByRole("heading", { name: "Du brauchst abends mehr Ruhe" }).waitFor();
      await story.getByText("Letzte Nacht, geträumt von Bernd").waitFor();
      assert.equal(await story.locator(".memories-tale").innerText(), "In den letzten zwei Wochen hast du nach 21 Uhr oft geschrieben, dass du eigentlich Schluss machen wolltest. Meistens kam dann noch eine Frage von einem Agenten dazwischen. An den Tagen ohne Fragen warst du früher fertig.");
      assert.deepEqual((await page.locator(".memories-pick").allInnerTexts()).map((s) => s.replace(/\s*\n\s*/, " | ")), [
        "Letzte Nacht, Bernd | Du brauchst abends mehr Ruhe.", "Gestern, Quill | Zwei Projekte, eine Idee.", "Montag, Bernd | Freitags geht am meisten.",
      ]);
      await page.getByText("Ein Traum setzt frei zusammen, was gewesen ist. Nicht alles darin muss stimmen.").waitFor();
      await expectSimplePage(app, H1);
      await page.getByRole("button", { name: /^Gestern, Quill/ }).click();
      await focusOn(page, "Zwei Projekte, eine Idee");
      assert.equal(await page.getByRole("button", { name: /^Gestern, Quill/ }).getAttribute("aria-pressed"), "true");
      assert.equal(await page.getByRole("link", { name: "Alles zu Erinnerungen im Expertenmodus" }).getAttribute("href"), "#/memories/dreams");
      assert.deepEqual([...new Set(app.server.rpc.calls.map((c) => c.method).filter((m) => m.startsWith("dreams.")))], [], "the run log is technical and stays in expert mode");
    });
  });

  test("dreams: none yet; none as far as the page looked; an old one far behind many memories; one without a first sentence", async () => {
    await memories("memories/dreams", { w: { names: {}, cards: { bernd: many("bernd", 3) }, questions: {} } }, async (app) => {
      await app.page.getByRole("heading", { name: "Noch keine Träume." }).waitFor();
      assert.equal(await button(app.page, "Weiter zurück suchen").count(), 0);
      await expectSimplePage(app, H1);
    });
    const w: World = { names: {}, cards: { bernd: [...many("bernd", 700), card("d9", "nur ein Bild ohne Satz", NOW - 720 * HOUR, { origin: "dream" })] }, questions: {} };
    await memories("memories/dreams", { w }, async (app) => {
      const { page } = app;
      await page.getByText(/^Seit dem \d+\. Dezember 2026 war keiner dabei\.$/).waitFor();
      await expectSimplePage(app, H1);
      await button(page, "Weiter zurück suchen").click();
      await page.getByRole("heading", { name: "Ein Traum", exact: true }).waitFor();
      assert.equal(await page.locator(".memories-tale").innerText(), "nur ein Bild ohne Satz");
      assert.equal(await page.locator(".memories-nights").count(), 0, "one dream needs no choice");
      await expectSimplePage(app, H1);
    });
    await memories("memories/dreams", { set: ({ server }) => { server.rpc.scenario("memory.list", "error", { code: "E_INTERNAL" }); } }, async (app) => {
      await app.page.getByRole("heading", { name: "Das hat gerade nicht geklappt." }).waitFor();
      app.server.rpc.scenario("memory.list", "success");
      await button(app.page, "Noch einmal versuchen").click();
      await app.page.getByRole("heading", { name: "Du brauchst abends mehr Ruhe" }).waitFor();
    });
  });

  test("forgetting can take dreams with it: the page reads them again", async () => {
    await memories("memories", { set: ({ server }, w) => {
      server.rpc.handle("memory.forget", (p) => { const { id } = p as { id: string }; w.cards.bernd = w.cards.bernd!.filter((c) => c.id !== id && c.id !== "d1"); return { id, archived: true, tombstoneId: "t", alreadyForgotten: false }; });
    } }, async (app) => {
      const { page } = app;
      await page.getByRole("tab", { name: "Träume" }).click();
      await page.getByRole("heading", { name: "Du brauchst abends mehr Ruhe" }).waitFor();
      await page.getByRole("tab", { name: "Erinnerungen" }).click();
      await row(page, "Kaffee").click();
      await button(page, "Vergessen").click();
      await ask(page).locator('[data-kind="danger"]').click();
      await page.locator(".memories-forgotten").waitFor();
      await page.getByRole("tab", { name: "Träume" }).click();
      await page.getByRole("article").getByRole("heading", { name: "Zwei Projekte, eine Idee" }).waitFor();
      assert.equal(await page.getByText("abends mehr Ruhe").count(), 0);
      await page.getByRole("tab", { name: "Erinnerungen" }).click();
      await row(page, "Zahnarzt").waitFor();
      assert.equal(await page.locator(".memories-forgotten").count() + await row(page, "Kaffee").count(), 0, "the note went with its list");
    });
  });

  test("the tabs move with the arrow keys, the address and the heading of the page stay in step", async () => {
    await memories("memories", {}, async (app) => {
      const { page } = app;
      const at = async (hash: string, name: string): Promise<void> => {
        await page.waitForFunction((x) => location.hash === x, hash);
        await page.waitForFunction((x) => document.activeElement?.getAttribute("role") === "tab" && document.activeElement.textContent!.startsWith(x), name);
      };
      await page.getByRole("tab", { name: "Erinnerungen" }).focus();
      await page.keyboard.press("ArrowRight"); await at("#/simple/memories/review", "Zu klären");
      await page.keyboard.press("End"); await at("#/simple/memories/dreams", "Träume");
      await page.keyboard.press("ArrowRight"); await at("#/simple/memories", "Erinnerungen");
      assert.equal(await page.locator('[role=tab][tabindex="0"]').count(), 1);
      // Two presses before the page has drawn the first one.
      await page.evaluate(() => { for (let i = 0; i < 2; i++) document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true })); });
      await at("#/simple/memories/dreams", "Träume");
      await page.keyboard.press("Home"); await at("#/simple/memories", "Erinnerungen");
      await page.goBack();
      await page.getByRole("article").waitFor();
      assert.equal(await page.getByRole("tab", { name: "Träume" }).getAttribute("aria-selected"), "true");
    });
  });

  test("an agent that does not answer leaves a gap that every view names; nothing then claims to be empty or done", async () => {
    let silent = true;
    const set: Opts["set"] = ({ server }, w) => {
      const answers = (p: unknown): boolean => { if (silent && (p as { agentId: string }).agentId === "quill") throw rpcError("E_STORAGE"); return true; };
      server.rpc.handle("memory.list", (p) => answers(p) && listed(w, p), { write: false });
      server.rpc.handle("memory.curation.list", (p) => { answers(p); const { agentId } = p as { agentId: string }; return { agentId, items: w.questions[agentId] ?? [], truncated: false }; }, { write: false });
    };
    const w = world();
    w.cards = { bernd: [], quill: [...w.cards.quill!] };
    w.questions.bernd = [];
    await memories("memories", { w, set }, async (app) => {
      const { page } = app;
      const gap = page.locator(".s-sentence").getByText("Quill hat nicht geantwortet.");
      const nothing = async (): Promise<void> => {
        await gap.waitFor();
        await page.getByText("Von den anderen gibt es hier nichts.").waitFor();
        assert.doesNotMatch(await visibleText(page), /Noch hat sich niemand|Dazu weiß niemand|Alles klar|Noch keine Träume/);
        await expectSimplePage(app, H1);
      };
      await nothing();
      await box(page).fill("Anleitung");
      await page.waitForFunction(() => document.querySelector(".s-dots") === null);
      await nothing();
      await page.getByRole("tab", { name: "Zu klären" }).click();
      await nothing();
      await page.getByRole("tab", { name: "Träume" }).click();
      await nothing();
      silent = false;
      await button(page, "Noch einmal versuchen").click();
      await page.getByRole("heading", { name: "Zwei Projekte, eine Idee" }).waitFor();
      assert.equal(await gap.count(), 0);
      await page.getByRole("tab", { name: "Zu klären" }).click();
      await button(page, "Noch einmal versuchen").click();
      await title(page).waitFor();
    });
    // With something from the others the gap is named beside it.
    silent = true;
    await memories("memories/dreams", { set }, async (app) => {
      const { page } = app;
      await page.getByRole("heading", { name: "Du brauchst abends mehr Ruhe" }).waitFor();
      await page.getByText("Hier kann etwas fehlen.").waitFor();
      await expectSimplePage(app, H1);
      await page.getByRole("tab", { name: /^Zu klären/ }).click();
      await title(page).waitFor();
      await page.getByText("Hier kann etwas fehlen.").waitFor();
      await expectSimplePage(app, H1);
    });
  });

  test("on a phone nothing that opens or asks is hidden behind the bar at the bottom", async () => {
    await memories("memories", { ...PHONE, set: ({ server }) => { server.rpc.scenario("memory.forget", "error", { code: "E_STORAGE" }); } }, async (app) => {
      const { page } = app;
      const free = (what: ReturnType<Page["locator"]>): Promise<boolean> => what.evaluate((el: HTMLElement) => {
        const r = el.getBoundingClientRect(), top = document.elementFromPoint(r.x + r.width / 2, r.bottom - 2);
        return top !== null && el.contains(top);
      });
      const last = row(page, "Kaffee");
      await last.waitFor();
      assert.ok((await last.boundingBox())!.y + (await last.boundingBox())!.height > 700, "it stands at the lower edge");
      await last.click();
      assert.equal(await free(button(page, "Vergessen")), true);
      assert.equal(await free(page.getByText("Stimmt etwas nicht ganz?")), true);
      // The person scrolls until the button stands right above the bar: the question then opens below it.
      await button(page, "Vergessen").evaluate((b: HTMLElement) => { window.scrollBy(0, b.getBoundingClientRect().bottom - 755); });
      await button(page, "Vergessen").click();
      await focusOn(page, "Behalten");
      assert.equal(await free(ask(page).getByRole("button", { name: "Vergessen" })), true);
      await ask(page).getByRole("button", { name: "Vergessen" }).click();
      await ask(page).getByRole("alert").waitFor();
      assert.equal(await free(ask(page).getByRole("alert")), true);
    });
  });

  for (const colorScheme of ["light", "dark"] as const) {
    test(`every view on a phone and on a wide screen, ${colorScheme}, with something open`, async () => {
      for (const size of [PHONE, { width: 320, height: 640 }, { width: 1440, height: 900 }]) {
        await memories("memories", { ...size, colorScheme }, async (app) => {
          const { page } = app;
          const bar = page.locator(".s-bar");
          const frame = async (): Promise<void> => { await expectSimplePage(app, H1); assert.equal(await bar.isVisible(), size.width < 768, "the bar at the bottom stays on every view"); };
          await row(page, "Zahnarzt").click();
          await button(page, "Vergessen").click();
          await ask(page).waitFor();
          await frame();
          await ask(page).locator('[data-kind="danger"]').click();
          await page.locator(".memories-forgotten").waitFor();
          await frame();
          await box(page).fill("Kaffee");
          await page.getByRole("heading", { name: "1 Treffer" }).waitFor();
          await frame();
          await page.getByRole("tab", { name: /^Zu klären/ }).click();
          await title(page).waitFor();
          await frame();
          await page.getByRole("tab", { name: "Träume" }).click();
          await page.getByRole("article").waitFor();
          await frame();
        });
      }
    });
  }
});
