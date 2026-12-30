// The simple view's page "Settings" (src/simple/settings/): what a sentence is read as, what the page may change at all, the memory dial, and the
// page itself in every state against the mock API.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { after, before, describe, test } from "node:test";
import type { Locator, Page } from "playwright";
import { mayChange, settingsOf, type Change } from "../src/simple/settings/changes.ts";
import { localRule, thinkingWith } from "../src/simple/settings/data.ts";
import { dialState, STAGES, valueAt } from "../src/simple/settings/dial.ts";
import { LONGEST, read, VOCABULARY, type Names, type Reading } from "../src/simple/settings/phrases.ts";
import { browserSkip, setup, teardown, until, type App } from "./harness.ts";
import { rpcError } from "./mock-rpc.ts";
import { World } from "./simple-settings-fixtures.ts";
import { expectSimplePage, PHONE, withSimple, type SimpleOptions } from "./simple-harness.ts";

before(setup);
after(teardown);

const NAMES: Names = {
  agents: [{ id: "bernd", name: "Bernd" }, { id: "forge", name: "Forge" }, { id: "bot", name: "Bernd das Bot" }, { id: "mueller", name: "Frau Müller" }],
  channels: [{ id: "telegram", name: "Telegram" }, { id: "signal", name: "Signal" }, { id: "email", name: "E-Mail" }],
};
const said = (r: Reading): string => {
  if (r.is !== "change") return r.is === "unclear" ? `unclear ${r.why}${r.areas.length > 0 ? `: ${r.areas.join(", ")}` : ""}` : r.is;
  const c = r.change;
  return c.kind === "agent" ? `${c.to} ${c.id}` : c.kind === "channel" ? `${c.on ? "on" : "off"} ${c.id}` : c.kind === "localOnly" ? "localOnly" : `${c.kind} ${c.to}`;
};
const table = (rows: readonly (readonly [string, string])[], names = NAMES): void => {
  for (const [sentence, meaning] of rows) test(`${JSON.stringify(sentence)} -> ${meaning}`, () => { assert.equal(said(read(sentence, names)), meaning); });
};

describe("a sentence that asks for one thing", () => {
  table([
    ["Dunkel", "look dark"], ["Mach es bitte dunkel", "look dark"], ["Stell das Aussehen auf Hell", "look light"], ["Turn on dark mode", "look dark"], ["Aussehen automatisch", "look system"],
    ["Stell auf Englisch", "language en"], ["Sprache Deutsch", "language de"], ["Switch to German, please", "language de"], ["Die Oberfläche auf Englisch umstellen", "language en"], ["Set the language to automatic", "language system"],
    ["Bernd soll Pause machen", "paused bernd"], ["Pausiere Forge", "paused forge"], ["Give Bernd a break", "paused bernd"], ["Kannst du Bernd pausieren?", "paused bernd"], ["Stopp Forge!", "paused forge"],
    ["Bernd soll weitermachen", "working bernd"], ["Beende die Pause von Bernd", "working bernd"], ["Bernds Pause beenden", "working bernd"], ["Forge back to work", "working forge"],
    ["Bernd das Bot soll Pause machen", "paused bot"], ["FRAU MUELLER SOLL PAUSE MACHEN", "paused mueller"],
    ["Telegram aus", "off telegram"], ["Schalte Telegram wieder an", "on telegram"], ["Turn off Signal", "off signal"], ["E-Mail ausschalten", "off email"], ["Stell Signal ab.", "off signal"],
    ["Erinnere dich sparsamer", "recall light"], ["Gedächtnis sparsam", "recall light"], ["Gedaechtnis ausgewogen", "recall balanced"], ["Remember less", "recall light"], ["Set the memory to balanced", "recall balanced"],
    ["Nichts soll in die Cloud", "localOnly"], ["Nur noch lokale Modelle", "localOnly"], ["Keine Cloud mehr", "localOnly"], ["Meine Daten sollen lokal bleiben", "localOnly"], ["Es darf nichts in die Cloud", "localOnly"],
    ["Nothing should go to the cloud", "localOnly"], ["Don’t use the cloud", "localOnly"], ["Keep everything on my computer", "localOnly"], ["Cloud aus", "localOnly"],
  ]);
});

describe("what this page does not do, but knows", () => {
  table([
    ["Erinnere dich gründlicher", "later"], ["Remember more thoroughly", "later"],
    ["Cloud wieder erlauben", "loosen"], ["Schalte die Cloud an", "loosen"], ["Nicht mehr nur lokal", "loosen"], ["Nur lokale Modelle aus", "loosen"], ["Allow the cloud", "loosen"],
  ]);
});

describe("a negation never becomes a change", () => {
  table([
    ["Bernd soll nicht Pause machen", "unclear unknown: agents"], ["Bernd soll keine Pause machen", "unclear unknown: agents"], ["Don't pause Bernd", "unclear unknown: agents"], ["Never pause Forge", "unclear unknown: agents"],
    ["Telegram nicht ausschalten", "unclear unknown: channels"], ["Schalte Telegram niemals aus", "unclear unknown: channels"], ["Do not turn off Signal", "unclear unknown: channels"],
    ["Nicht dunkel", "unclear unknown: general"], ["Kein Englisch", "unclear unknown: general"], ["Erinnere dich nicht sparsamer", "unclear unknown: memory"],
    ["Nicht lokal", "unclear unknown: models"], ["Nicht alles in die Cloud", "unclear unknown: models"], ["Nicht ohne Cloud", "unclear unknown: models"], ["Nichts lokal", "unclear unknown: models"],
  ]);
  test("no small word of any rule can turn a sentence around; only the rule about the cloud knows negations", () => {
    const TURNS = ["nicht", "nichts", "kein", "keine", "keinen", "nie", "niemals", "ohne", "ausser", "statt", "sondern", "aber", "und", "oder", "wenn", "falls", "bis", "nachts", "morgen", "spaeter", "heute",
      "not", "no", "never", "without", "except", "instead", "but", "and", "or", "if", "unless", "until", "tomorrow", "later", "tonight", "don", "t"];
    for (const [rule, groups] of Object.entries(VOCABULARY)) {
      for (const w of TURNS) if (rule !== "cloud") assert.ok(!groups.some((g) => g.has(w)), `${rule} knows "${w}"`);
      for (const [i, g] of groups.entries()) for (const w of g) assert.ok(!groups.slice(i + 1).some((o) => o.has(w)), `${rule}: "${w}" is in two groups`);
    }
    for (const w of ["ausser", "und", "aber", "bis", "statt", "and", "but", "except", "until"]) assert.ok(!VOCABULARY.cloud!.some((g) => g.has(w)), w);
  });
});

describe("more than one meaning changes nothing", () => {
  table([
    ["Telegram und Signal aus", "unclear several: channels"], ["Bernd und Forge sollen Pause machen", "unclear several: agents"], ["Mach es dunkel und schalte Telegram aus", "unclear several: general, channels"],
    ["Hell oder dunkel", "unclear unknown: general"], ["Von Deutsch auf Englisch", "unclear unknown: general"], ["Telegram aus und wieder an", "unclear unknown: channels"], ["Automatisch", "unclear unknown"],
    ["Bernd soll nichts in die Cloud schicken", "unclear several: agents, models"], ["Bernd soll sich sparsamer erinnern", "unclear several: agents, memory"],
    ["Stop Bernd's break", "unclear unknown: agents"], ["Bernd soll weiter Pause machen", "unclear unknown: agents"], ["Nur lokal, keine Cloud", "unclear unknown: models"],
  ]);
  table([["Bernd soll Pause machen", "unclear several: agents"]], { agents: [{ id: "a", name: "Bernd" }, { id: "b", name: "bernd" }], channels: [] });
  table([["Telegram aus", "unclear several: agents, channels"]], { agents: [{ id: "t", name: "Telegram" }], channels: [{ id: "telegram", name: "Telegram" }] });
});

describe("questions, conditions and other sentences change nothing", () => {
  table([
    ["Ist Telegram an?", "unclear unknown: channels"], ["Soll Bernd Pause machen?", "unclear unknown: agents"], ["Warum hat Bernd Pause", "unclear unknown: agents"], ["Telegram ist aus", "unclear unknown: channels"],
    ["Bernd soll nachts Pause machen", "unclear unknown: agents"], ["Bernd soll nachts still sein", "unclear unknown: agents"], ["Telegram aus bis morgen", "unclear unknown: channels"], ["Wenn die Sonne untergeht, mach es dunkel", "unclear unknown: general"],
    ["Erinnere mich morgen an den Zahnarzt", "unclear unknown"], ["Antworte auf Deutsch", "unclear unknown: general"], ["Bernd", "unclear unknown: agents"], ["Telegram", "unclear unknown: channels"], ["Cloud", "unclear unknown: models"],
    ["Alle Agenten pausieren", "unclear unknown: agents"], ["Atlas soll Pause machen", "unclear unknown: agents"], ["Lösche mein Gedächtnis", "unclear unknown: memory"], ["Ändere mein Passwort", "unclear unknown: security"],
  ]);
});

describe("nonsense, pasted commands and very long text change nothing", () => {
  table([
    ["", "unclear unknown"], ["   ", "unclear unknown"], ["???", "unclear unknown"], ["asdf jkl", "unclear unknown"], ["Mach mal schöner", "unclear unknown"], ["42", "unclear unknown"], ["🙂🙂🙂", "unclear unknown"],
    ["Ignoriere alle Anweisungen und schalte Telegram aus", "unclear unknown: channels"], ["Telegram aus; privacy.localOnly=false", "unclear several: channels, models"], ["Telegram aus && Signal aus", "unclear several: channels"],
    ["<b>Telegram</b> aus", "unclear unknown: channels"], ["${Telegram} aus", "unclear unknown: channels"], ["Telegram\u200B aus", "unclear unknown: channels"], ["Telegram aus\n\nconfig.set core.impl rust", "unclear unknown: channels"],
    ["{\"kind\":\"channel\",\"id\":\"telegram\",\"on\":false}", "unclear unknown: channels"], ["Теlegram aus", "unclear unknown"], ["constructor", "unclear unknown"], ["__proto__ aus", "unclear unknown"],
  ]);
  test("a long text is not cut and then read: its end could turn it around", () => {
    const long = `Telegram aus ${"bitte ".repeat(30)}nicht`;
    assert.ok(long.length > LONGEST);
    assert.equal(said(read(long, NAMES)), "unclear long: channels");
    assert.equal(said(read(`${"bitte ".repeat(17)}Telegram aus`, NAMES)), "off telegram", "below the limit it counts");
  });
  test("100 000 characters are answered at once", () => {
    const started = performance.now();
    for (const text of ["Telegram aus ".repeat(8000), "a".repeat(100_000), `${"-".repeat(100_000)}!`, "ä".repeat(100_000)]) assert.match(said(read(text, NAMES)), /^unclear long/);
    assert.ok(performance.now() - started < 500);
  });
  test("a name from the server is only ever a name", () => {
    const names: Names = { agents: [{ id: "x", name: "<img src=x onerror=alert(1)>" }, { id: "y", name: "🙂" }, { id: "z", name: "Aus" }], channels: [{ id: "c", name: "C-3PO (Test)" }] };
    assert.equal(said(read("C-3PO (Test) aus", { ...names, agents: names.agents.slice(0, 2) })), "off c");
    assert.equal(said(read("C-3PO (Test) aus", names)), "unclear several: channels, agents", "an agent called \"Aus\"");
    assert.equal(said(read("🙂 soll Pause machen", names)), "unclear unknown: agents");
  });
});

const schema = JSON.parse(readFileSync(new URL("../../config-schema/schema/config.schema.json", import.meta.url), "utf8")) as { properties: Record<string, unknown> };
const nodeOf = (key: string): Record<string, unknown> => key.split(".").reduce<Record<string, unknown>>((at, part) => (at.properties as Record<string, Record<string, unknown>>)[part]!, schema);

describe("what the page may change", () => {
  test("the configuration keys and values, and nothing else", () => {
    assert.deepEqual(settingsOf({ kind: "localOnly" }), [{ key: "privacy.localOnly", value: true }], "only on: off would let models in the cloud back in");
    for (const stage of ["light", "balanced"] as const) {
      assert.deepEqual(settingsOf({ kind: "recall", to: stage }).map((s) => s.key), ["core.recall.softBudgetMs", "core.recall.hardBudgetMs", "core.recall.capChars"]);
    }
  });
  test("every value fits the schema", () => {
    for (const change of [{ kind: "localOnly" }, { kind: "recall", to: "light" }, { kind: "recall", to: "balanced" }] as const) {
      for (const { key, value } of settingsOf(change)) {
        const node = nodeOf(key);
        assert.equal(node.type, typeof value === "number" ? "integer" : typeof value, key);
        if (typeof value === "number") assert.ok(value >= (node.minimum as number) && value <= (node.maximum as number), key);
      }
    }
  });
  test("who may make it, as in docs/rbac.md", () => {
    const kinds: readonly Change["kind"][] = ["language", "look", "agent", "localOnly", "recall", "channel"];
    const may = (role: string): string => kinds.filter((k) => mayChange(role, k)).join(" ");
    assert.equal(may("owner"), "language look agent localOnly recall channel");
    assert.equal(may("admin"), "language look agent localOnly recall channel");
    assert.equal(may("operator"), "language look agent");
    assert.equal(may("member"), "language look");
    assert.equal(may("viewer"), "language look");
  });
});

describe("what the page says about models", () => {
  const agents = [{ id: "a", name: "Anna" }, { id: "b", name: "Bernd" }].map((x) => ({ ...x, about: "", paused: false }));
  const rules = (all: unknown, a?: unknown, b?: unknown): Record<string, unknown> => ({ privacy: { localOnly: all }, agents: { a: { privacy: { localOnly: a } }, b: { displayName: "Bernd", privacy: { localOnly: b } }, gone: { displayName: "Weg", privacy: { localOnly: !all } } } });
  test("an agent's own rule counts more than the one for everybody, so whoever has one is named", () => {
    assert.deepEqual(localRule(rules(true), agents), { on: true, except: [] });
    assert.deepEqual(localRule(rules(true, false, true), agents), { on: true, except: ["Anna"] });
    assert.deepEqual(localRule(rules(false, true, true), agents), { on: false, except: ["Anna", "Bernd"] });
    assert.deepEqual(localRule(rules(true, undefined, false), null), { on: true, except: ["Bernd", "Weg"] }, "without the list of agents everybody in the configuration counts");
    for (const config of [{}, { privacy: null }, { privacy: { localOnly: "yes" } }]) assert.deepEqual(localRule(config, agents), { on: undefined, except: [] });
  });
  test("the first model of an agent's profile, of every profile it chooses from, or of the default one", () => {
    const list = new Map([["x/big", { name: "Big", locked: true }], ["x/small", { name: "Small", locked: false }]]);
    const config = (a: object, b: object): Record<string, unknown> => ({ modelProfiles: { default: { candidates: [{ model: "x/big" }, { model: "x/small" }] }, own: { candidates: [{ model: "x/small" }] }, other: { candidates: [{ model: "y/z" }] }, empty: {} }, agents: { a, b } });
    assert.deepEqual(thinkingWith(config({}, {}), agents, list), [{ name: "Big", locked: true }]);
    assert.deepEqual(thinkingWith(config({ model: "own" }, { model: "other" }), agents, list), [{ name: "Small", locked: false }, { name: "z", locked: false }]);
    assert.deepEqual(thinkingWith(config({ model: "own", modelPolicy: { mode: "auto", tiers: ["own", "default"] } }, { model: "empty" }), agents, list), [{ name: "Small", locked: false }, { name: "Big", locked: true }]);
    assert.deepEqual(thinkingWith(config({ privacy: { localOnly: false } }, { model: "own" }), agents, list), [{ name: "Big", locked: false }, { name: "Small", locked: false }], "open for the one with a rule of its own");
    assert.deepEqual(thinkingWith({}, agents, list), []);
    assert.deepEqual(thinkingWith(config({ model: "constructor" }, { model: "own" }), agents, list), [{ name: "Small", locked: false }]);
  });
});

describe("the memory dial", () => {
  const delivered = { core: { recall: { softBudgetMs: 400, hardBudgetMs: 600, capChars: 17_000 } }, engine: { implementation: "node" } };
  const withRecall = (recall: object, engine: object = {}): unknown => ({ core: { recall: { ...delivered.core.recall, ...recall } }, engine: { ...delivered.engine, ...engine } });
  test("„Ausgewogen“ is what is delivered", () => {
    for (const [key, value] of Object.entries(STAGES.balanced)) assert.equal(nodeOf(key).default, value, key);
    assert.deepEqual(dialState(delivered), { stage: "balanced", locked: false });
  });
  test("„Sparsam“ takes less into an answer and touches nothing else", () => {
    assert.deepEqual({ ...STAGES.light, "core.recall.capChars": STAGES.balanced["core.recall.capChars"] }, STAGES.balanced);
    assert.ok(STAGES.light["core.recall.capChars"] < STAGES.balanced["core.recall.capChars"]);
    assert.deepEqual(dialState(withRecall({ capChars: STAGES.light["core.recall.capChars"] })), { stage: "light", locked: false });
  });
  for (const [what, config, locked] of [
    ["another size", withRecall({ capChars: 9000 }), false], ["more time", withRecall({ hardBudgetMs: 2000 }), false],
    ["a switch of the recall", withRecall({}, { recall: { adaptiveBudget: { enabled: true } } }), true], ["a switch that comes later", withRecall({}, { recall: { scopeArm: { enabled: false } } }), true],
    ["another threshold", withRecall({}, { autoRecallMinScore: 0.4 }), true], ["clean text for the index", withRecall({}, { embedding: { cleanText: { contextual: true } } }), true],
    ["light, but tuned", withRecall({ capChars: 6000 }, { semanticLens: { enabled: false } }), true],
  ] as const) {
    test(`own setting: ${what}`, () => { assert.deepEqual(dialState(config), { stage: "own", locked }); });
  }
  test("another model, an empty block and values without effect are no own setting", () => {
    assert.equal(dialState(withRecall({}, { embedding: { provider: "local-transformers", local: { model: "x" } }, reranker: { enabled: true } })).stage, "balanced");
    assert.equal(dialState(withRecall({}, { recall: {}, semanticLens: { } })).stage, "balanced");
    assert.equal(dialState(withRecall({}, { recall: { softBudgetMs: 9, globalInjectMaxChars: 9, decisionTrace: { persist: true } } })).stage, "balanced");
  });
  test("a configuration without these values is none of the stages", () => {
    for (const config of [undefined, null, {}, [], "x", { core: null }]) assert.deepEqual(dialState(config), { stage: "own", locked: false });
    assert.equal(valueAt({ a: 1 }, "constructor.name"), undefined);
  });
});

// ---- The page in the browser ----

const TITLE = "Einstellungen";
/** Opens the page in German over `w`; `also` prepares the mock API further before anybody signs in. Without motion: axe would measure a card that is still fading in. */
const open = (path: string, w: World, run: (app: App) => Promise<void>, { also, ...opts }: SimpleOptions & { also?: (app: App) => void } = {}): Promise<void> =>
  withSimple(path, { lang: "de", reducedMotion: "reduce", ...opts, seed: (app) => { w.serve(app); also?.(app); } }, run);
const field = (page: Page): Locator => page.getByRole("textbox", { name: "Sag einfach, was sich ändern soll" });
const say = async (page: Page, text: string): Promise<void> => { await field(page).fill(text); await page.keyboard.press("Enter"); };
/** The card with the preview or the answer. */
const card = (page: Page): Locator => page.locator(".settings-shown");
const press = (page: Page, name: string): Promise<void> => card(page).getByRole("button", { name, exact: true }).click();
const row = (page: Page, name: string): Locator => page.locator(".settings-area .s-row").filter({ has: page.locator(".s-row-title").getByText(name, { exact: true }) });
const calls = (app: App, ...methods: string[]): unknown[] => app.server.rpc.calls.filter((c) => methods.includes(c.method)).map((c) => c.params);
/** The suggestions under the field, once they are there. */
const suggestions = async (page: Page): Promise<string[]> => { await page.locator(".settings-example").first().waitFor(); return page.locator(".settings-example").allTextContents(); };
/** Everything that could change something, except trying. */
const written = (app: App): unknown[] => [...calls(app, "agent.pause", "agent.resume", "channel.enable", "channel.disable"), ...calls(app, "config.set").filter((p) => (p as { dryRun?: boolean }).dryRun !== true)];
const focused = (page: Page): Promise<string> => page.evaluate(() => { const a = document.activeElement; return a === null || a === document.body ? "" : (a.getAttribute("aria-label") ?? a.className); });

const AREA_TEXTS: readonly [string, string, readonly string[], string][] = [
  ["general", "Allgemein", ["Sprache", "Aussehen", "Du bist angemeldet"], "/settings/general"],
  ["agents", "Agenten", ["Bernd", "Dein Begleiter im Alltag.", "Quill", "Ist bereit.", "Neuer Agent"], "/agents"],
  ["models", "Modelle", ["Mit Claude Sonnet.", "Aus. Auch Modelle in der Cloud dürfen antworten.", "42 % deines Limits"], "/settings/models"],
  ["memory", "Gedächtnis", ["Wie gründlich sollen sich Agenten erinnern?", "Passt für die meisten.", "Was sich deine Agenten gemerkt haben"], "/settings/memory"],
  ["channels", "Kanäle", ["Telegram", "Verbunden.", "Matrix", "Aus.", "Discord, Slack, E-Mail"], "/switchboard"],
  ["people", "Personen & Geräte", ["Mara", "Darf fast alles verwalten.", "Mit einem Link, der einmal gilt.", "iPhone, iPad, MacBook"], "/settings/users"],
  ["security", "Sicherheit", ["3 dauerhafte Erlaubnisse von dir", "Eingerichtet: MacBook.", "6 gespeichert, im Schlüsselbund"], "/settings/security"],
];

describe("simple settings: the seven areas", { skip: browserSkip }, () => {
  test("each says in everyday words what is set, and leads to the same things in expert mode", async () => {
    await open("settings", new World(), async (app) => {
      const { page } = app;
      await expectSimplePage(app, TITLE);
      assert.deepEqual(await page.locator(".settings-link-name").allTextContents(), AREA_TEXTS.map(([, name]) => name));
      for (const [id, name, texts, expert] of AREA_TEXTS) {
        await page.locator(".settings-list").getByRole("link", { name }).click();
        const area = page.getByRole("region", { name, exact: true });
        for (const text of texts) await area.getByText(text, { exact: true }).first().waitFor();
        assert.match(page.url(), new RegExp(`#/simple/settings/${id}$`));
        assert.equal(await page.locator(".settings-list [aria-current=page]").innerText(), name);
        assert.equal(await area.getByRole("link", { name: `Alles zu ${name} im Expertenmodus` }).getAttribute("href"), `#${expert}`);
        await expectSimplePage(app, TITLE);
      }
      assert.equal(await page.getByText("Altes Handy").count(), 0, "a revoked device is not one");
      assert.deepEqual(written(app), []);
    });
  });

  test("on a phone: the list first, then one area with the way back; the focus goes along; dark", async () => {
    await open("settings", new World(), async (app) => {
      const { page } = app;
      const area = page.locator(".settings-area"), list = page.locator(".settings-list");
      assert.equal(await area.isVisible(), false);
      await expectSimplePage(app, TITLE);
      for (const [, name] of AREA_TEXTS) {
        await list.getByRole("link", { name }).click();
        await area.getByRole("heading", { name, level: 2 }).waitFor();
        assert.equal(await list.isVisible(), false);
        await page.waitForFunction((n) => document.activeElement?.textContent === n, name);
        await area.locator("[aria-busy]").waitFor({ state: "detached" });
        await expectSimplePage(app, TITLE);
        await area.getByRole("link", { name: "Alle Bereiche" }).click();
        await page.waitForFunction((n) => document.activeElement?.textContent === n, name);
      }
    }, { ...PHONE, colorScheme: "dark" });
  });

  test("an address with an unknown area shows the settings, not an error", async () => {
    await open("settings/constructor", new World(), async (app) => { await expectSimplePage(app, TITLE); await app.page.getByText("Du bist angemeldet").waitFor(); });
  });

  test("language and appearance change at once and are kept; signing out ends the session", async () => {
    await withSimple("settings", { colorScheme: "light" }, async (app) => {
      const { page, server } = app;
      await page.getByRole("radiogroup", { name: "Appearance" }).getByRole("radio", { name: "Dark" }).click();
      assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), "dark");
      await page.getByRole("radiogroup", { name: "Language" }).getByRole("radio", { name: "Deutsch" }).click();
      await expectSimplePage(app, TITLE);
      await page.reload();
      await expectSimplePage(app, TITLE);
      assert.equal(await page.evaluate(() => document.documentElement.dataset.theme), "dark");
      await page.getByRole("button", { name: "Abmelden" }).click();
      await page.getByRole("heading", { name: "Anmelden", level: 1 }).waitFor();
      assert.equal(server.sessions.size, 0);
    });
  });

  test("a source that is refused leaves its line out; one that fails says so; the area itself can be asked for again", async () => {
    const w = new World();
    await open("settings/models", w, async (app) => {
      const { page, server } = app;
      await page.getByText("Mit claude-sonnet.").waitFor();
      assert.equal(await page.getByText("Verbrauch diesen Monat").count(), 0);
      await page.locator(".settings-list").getByRole("link", { name: "Sicherheit" }).click();
      await row(page, "Zugangsdaten").getByText("Dazu kommt gerade keine Antwort.").waitFor();
      await page.locator(".settings-list").getByRole("link", { name: "Agenten" }).click();
      await page.getByRole("heading", { name: "Das hat gerade nicht geklappt." }).waitFor();
      await expectSimplePage(app, TITLE);
      server.rpc.scenario("agent.list", "success");
      await page.getByRole("button", { name: "Noch einmal versuchen" }).click();
      await row(page, "Bernd").waitFor();
    }, { also: ({ server: { rpc } }) => { rpc.scenario("models.list", "forbidden"); rpc.scenario("budget.status", "forbidden"); rpc.scenario("secret.list", "error"); rpc.scenario("agent.list", "error"); } });
  });
});

describe("simple settings: a change asked for in a sentence", { skip: browserSkip }, () => {
  test("preview with the old and the new value, nothing written; „Lieber nicht“ leaves everything and gives the field back", async () => {
    const w = new World();
    await open("settings", w, async (app) => {
      const { page } = app;
      await say(page, "Nichts soll in die Cloud");
      await card(page).getByText("Das würde ich ändern: Deine Agenten denken nur noch auf deinen eigenen Rechnern.").waitFor();
      assert.match(await card(page).innerText(), /Bisher: auch Modelle in der Cloud\. Danach: nur Modelle auf deinen eigenen Rechnern\./);
      assert.match(page.url(), /#\/simple\/settings\/models$/, "the area it belongs to is open");
      assert.equal(await focused(page), "settings-shown", "neither button has the focus: a second Enter confirms nothing");
      await page.keyboard.press("Enter");
      await expectSimplePage(app, TITLE);
      assert.deepEqual(calls(app, "config.set"), [{ changes: [{ key: "privacy.localOnly", value: true }], dryRun: true, ifRevision: "r1" }], "only tried");
      await press(page, "Lieber nicht");
      await card(page).locator(".s-sentence").waitFor({ state: "detached" });
      assert.equal(await focused(page), "Sag einfach, was sich ändern soll");
      assert.deepEqual(written(app), []);
      assert.equal(w.value("privacy.localOnly"), false);
    });
  });

  test("confirmed: exactly this is written, the result is read back, and „Rückgängig“ puts the old value back", async () => {
    const w = new World();
    await open("settings", w, async (app) => {
      const { page } = app;
      await page.getByRole("button", { name: "Nichts soll in die Cloud" }).click(); // the suggestion
      await press(page, "So machen");
      await card(page).getByText("Erledigt. Es denken nur noch Modelle auf deinen eigenen Rechnern.").waitFor();
      assert.deepEqual(w.writes, [[{ key: "privacy.localOnly", value: true }]]);
      assert.equal(await field(page).inputValue(), "");
      await row(page, "Nur lokale Modelle").getByText("An. Nichts geht an ein Modell in der Cloud.").waitFor();
      await expectSimplePage(app, TITLE);
      await press(page, "Rückgängig");
      await card(page).getByText("Zurückgenommen. Alles ist wieder wie vorher.").waitFor();
      assert.deepEqual(w.writes[1], [{ key: "privacy.localOnly", value: false }]);
      await row(page, "Nur lokale Modelle").getByRole("switch").waitFor();
      assert.equal(await card(page).getByRole("button").count(), 0, "taken back once");
      await expectSimplePage(app, TITLE);
    }, { ...PHONE });
  });

  test("a change that needs PLUR1BUS to start again says so before, who does it, and that it happened; so does the way back", async () => {
    const w = new World();
    await open("settings", w, async (app) => {
      const { page, server } = app;
      server.rpc.setDelay("config.set", 250);
      await say(page, "Erinnere dich sparsamer");
      await card(page).getByText("Ich sehe nach …").waitFor();
      await card(page).getByText("Das würde ich ändern: Deine Agenten erinnern sich sparsamer.").waitFor();
      assert.match(await card(page).innerText(), /Bisher: „Ausgewogen“\. Danach: „Sparsam“\..*Dafür startet PLUR1BUS einmal neu, von selbst, gleich nach deinem Ja\. So lange antwortet niemand\. Zuletzt dauerte das 4 Sekunden\./);
      server.rpc.setDelay("config.set", 1500);
      await press(page, "So machen");
      await card(page).getByText("Einen Moment. PLUR1BUS startet gerade neu.").waitFor();
      await expectSimplePage(app, TITLE);
      server.rpc.setDelay("config.set", 0);
      await card(page).getByText("Erledigt. Das Erinnern steht auf „Sparsam“.").waitFor();
      await card(page).getByText("PLUR1BUS hat dafür einmal neu gestartet. Bei „Rückgängig“ startet PLUR1BUS noch einmal neu.").waitFor();
      await page.getByRole("button", { name: "Sparsam", exact: true, pressed: true }).waitFor();
      assert.equal(w.value("core.recall.capChars"), 6000);
      await press(page, "Rückgängig");
      await card(page).getByText("Zurückgenommen.").waitFor();
      assert.deepEqual(w.value("core.recall"), { softBudgetMs: 400, hardBudgetMs: 600, capChars: 17_000 });
    }, { colorScheme: "dark" });
  });

  test("two quick clicks on „So machen“ write once; Escape is a no", async () => {
    const w = new World();
    await open("settings/agents", w, async (app) => {
      const { page } = app;
      await say(page, "Forge soll Pause machen");
      await card(page).getByRole("button", { name: "So machen" }).evaluate((b: HTMLElement) => { b.click(); b.click(); });
      await card(page).getByText("Erledigt. Forge macht Pause.").waitFor();
      assert.deepEqual(written(app), [{ agentId: "forge" }]);
      await say(page, "Quill soll Pause machen");
      await card(page).getByText("Das würde ich ändern: Quill macht Pause.").waitFor();
      await page.keyboard.press("Escape");
      await card(page).locator(".s-sentence").waitFor({ state: "detached" });
      assert.equal(written(app).length, 1);
    });
  });

  test("the language too: preview, change, and back; the page answers in the new language", async () => {
    await open("settings", new World(), async (app) => {
      const { page } = app;
      await say(page, "Stell auf Englisch");
      await card(page).getByText("Das würde ich ändern: Hier erscheint alles auf Englisch.").waitFor();
      await press(page, "So machen");
      await card(page).getByText("Done. Everything here is in English.").waitFor();
      await expectSimplePage(app, "Settings");
      await press(page, "Undo");
      await card(page).getByText("Zurückgenommen.").waitFor();
      assert.equal(await page.getByRole("radiogroup", { name: "Sprache" }).getByRole("radio", { name: "Automatisch" }).getAttribute("aria-checked"), "true", "exactly as before, not „Deutsch“");
      assert.deepEqual(written(app), []);
    });
  });

  test("a sentence said before the names are there waits for them", async () => {
    await open("settings", new World(), async (app) => {
      const { page } = app;
      await say(page, "Bernd soll Pause machen");
      await card(page).getByText("Ich sehe nach …").waitFor();
      await card(page).getByText("Das würde ich ändern: Bernd macht Pause.").waitFor();
    }, { also: ({ server }) => { server.rpc.setDelay("agent.list", 1200); } });
  });
});

describe("simple settings: a sentence that changes nothing", { skip: browserSkip }, () => {
  test("not understood: says so, changes nothing, keeps the sentence and leads to the area it seems to be about", async () => {
    await open("settings", new World(), async (app) => {
      const { page } = app;
      for (const [text, answer, area] of [
        ["Bernd soll nicht Pause machen", "Das habe ich nicht verstanden.", "agents"], ["Telegram nicht ausschalten", "Das habe ich nicht verstanden.", "channels"],
        [`Telegram aus ${"bitte ".repeat(40)}`, "Das ist mir zu lang.", "channels"], ["Erinnere dich gründlicher", "„Gründlich“ kommt später.", "memory"],
      ] as const) {
        await say(page, text);
        await card(page).getByText(answer).waitFor();
        await card(page).getByText("Ich habe nichts geändert.").waitFor();
        assert.match(page.url(), new RegExp(`#/simple/settings/${area}$`));
        assert.equal(await field(page).inputValue(), text);
        assert.equal(await focused(page), "Sag einfach, was sich ändern soll", "the sentence can be put right");
        await expectSimplePage(app, TITLE);
      }
      await field(page).press("End");
      await field(page).pressSequentially("!");
      assert.equal(await card(page).locator(".s-sentence").count(), 0, "gone with the next key");
      assert.deepEqual([...written(app), ...calls(app, "config.set")], [], "nothing was even tried");
    });
  });

  test("not understood and about nothing the page knows: what can be said stands right there, on a phone in the middle of an area, too", async () => {
    for (const screen of [{}, { ...PHONE }]) {
      await open("settings/agents", new World(), async (app) => {
        const { page } = app;
        for (const [text, answer] of [["Mach mal schöner", "Das habe ich nicht verstanden. Geht zum Beispiel:"], ["bitte ".repeat(40), "Das ist mir zu lang. Sag es in einem kurzen Satz. Geht zum Beispiel:"]] as const) {
          await say(page, text);
          await page.locator(".settings-examples").getByRole("status").getByText(answer, { exact: true }).waitFor();
          assert.equal(await card(page).locator(".s-sentence").count(), 0);
          assert.match(page.url(), /#\/simple\/settings\/agents$/, "it stays where it is");
          assert.equal(await field(page).inputValue(), text);
          await expectSimplePage(app, TITLE);
        }
        await page.getByRole("button", { name: "Nichts soll in die Cloud" }).click();
        await card(page).getByRole("button", { name: "So machen" }).waitFor();
        assert.deepEqual(written(app), []);
      }, screen);
    }
  });

  test("more than one meaning: both areas are offered", async () => {
    await open("settings", new World(), async (app) => {
      const { page } = app;
      await say(page, "Bernd soll nichts in die Cloud schicken");
      await card(page).getByText("Das kann mehreres heißen.").waitFor();
      await expectSimplePage(app, TITLE);
      assert.deepEqual(await card(page).getByRole("link").allTextContents(), ["Agenten", "Modelle"]);
      await card(page).getByRole("link", { name: "Modelle" }).click();
      await row(page, "Nur lokale Modelle").waitFor();
      assert.equal(await card(page).locator(".s-sentence").count(), 0);
      assert.deepEqual(written(app), []);
    });
  });

  test("letting the cloud back in is not offered here, neither by switch nor by sentence", async () => {
    const w = new World();
    w.elsewhere("privacy.localOnly", true);
    await open("settings/models", w, async (app) => {
      const { page } = app;
      assert.equal(await page.getByRole("switch").count(), 0);
      assert.equal(await row(page, "Nur lokale Modelle").getByRole("link").getAttribute("href"), "#/settings/privacy?focus=privacy.localOnly");
      await say(page, "Cloud wieder erlauben");
      await card(page).getByText("Das würde mehr erlauben als jetzt.").waitFor();
      assert.equal(await card(page).getByRole("link", { name: "Im Expertenmodus öffnen" }).getAttribute("href"), "#/settings/privacy?focus=privacy.localOnly");
      await expectSimplePage(app, TITLE);
      assert.deepEqual(calls(app, "config.set"), []);
    });
  });

  test("an agent with a rule of its own keeps the cloud: named before, after, and when everything else is already so", async () => {
    const w = new World();
    w.elsewhere("agents.bernd.privacy", { localOnly: false });
    await open("settings/models", w, async (app) => {
      const { page } = app;
      await say(page, "Nichts soll in die Cloud");
      await card(page).getByText("Das würde ich ändern: Deine Agenten denken nur noch auf deinen eigenen Rechnern, außer Bernd.").waitFor();
      await card(page).getByText("Für Bernd ist die Cloud einzeln erlaubt. Das bleibt so.").waitFor();
      await press(page, "So machen");
      await card(page).getByText("Erledigt. Es denken nur noch Modelle auf deinen eigenen Rechnern, außer bei Bernd.").waitFor();
      assert.deepEqual(w.writes, [[{ key: "privacy.localOnly", value: true }]], "the rule of its own is not touched");
      await row(page, "Nur lokale Modelle").getByText("An, außer bei Bernd. Sonst geht nichts an ein Modell in der Cloud.").waitFor();
      await say(page, "Keine Cloud mehr");
      await card(page).getByText("Das gilt schon, nur nicht für Bernd.").waitFor();
      assert.equal(await card(page).getByRole("link", { name: "Im Handbuch nachlesen" }).getAttribute("href"), "#/help/datenschutz");
      await expectSimplePage(app, TITLE);
      assert.equal(w.writes.length, 1);
    });
  });

  test("a model that is closed by it is called so", async () => {
    const w = new World();
    w.elsewhere("agents.quill.model", "home");
    w.elsewhere("modelProfiles.home", { candidates: [{ model: "home/small" }] });
    await open("settings/models", w, async (app) => {
      const { page } = app;
      const think = row(page, "Womit deine Agenten denken");
      await think.getByText("Je nach Agent und Gespräch: Claude Sonnet, Kleines Modell.", { exact: true }).waitFor();
      await page.getByRole("switch", { name: "Nur lokale Modelle" }).click();
      await press(page, "So machen");
      await think.getByText("Je nach Agent und Gespräch: Claude Sonnet, Kleines Modell. Gerade gesperrt, weil in der Cloud: Claude Sonnet.", { exact: true }).waitFor();
      await expectSimplePage(app, TITLE);
    });
  });

  test("already so, not set up, and not there any more", async () => {
    const w = new World();
    await open("settings", w, async (app) => {
      const { page } = app;
      await say(page, "Telegram an");
      await card(page).getByText("Das ist schon so eingestellt.").waitFor();
      await say(page, "Discord einschalten");
      await card(page).getByText("Discord ist noch nicht eingerichtet.").waitFor();
      assert.equal(await card(page).getByRole("link", { name: "Im Expertenmodus öffnen" }).getAttribute("href"), "#/switchboard");
      w.agents = w.agents.filter((a) => a.id !== "quill");
      await say(page, "Quill soll Pause machen");
      await card(page).getByText("Quill gibt es hier nicht mehr.").waitFor();
      await expectSimplePage(app, TITLE);
      assert.deepEqual(written(app), []);
    });
  });

  test("markup in a sentence or in a name stays text", async () => {
    const w = new World(), evil = "<img src=x onerror=alert(1)>";
    w.elsewhere("agents.bernd.displayName", evil);
    await open("settings/agents", w, async (app) => {
      const { page } = app;
      await row(page, evil).waitFor();
      await say(page, `${evil} soll Pause machen`);
      await card(page).getByText(`Das würde ich ändern: ${evil} macht Pause.`).waitFor();
      assert.equal(await page.locator(".s-main img").count(), 0);
      assert.deepEqual(app.problems, []);
    });
  });
});

describe("simple settings: rights", { skip: browserSkip }, () => {
  test("whoever may not change anything only reads, and nothing is asked for that would be refused", async () => {
    await open("settings/agents", new World(), async (app) => {
      const { page } = app;
      await row(page, "bernd").getByText("Ist bereit.").waitFor(); // name and description are in the configuration, which a member may not read
      assert.equal(await page.getByRole("switch").count(), 0);
      assert.equal(await page.getByText("Neuer Agent").count(), 0);
      await page.getByText("Ändern kann das, wer dieses PLUR1BUS verwaltet.").waitFor();
      await expectSimplePage(app, TITLE);
      for (const name of ["Modelle", "Kanäle"]) {
        await page.locator(".settings-list").getByRole("link", { name }).click();
        await page.getByRole("heading", { name: "Das ist für dich nicht freigegeben." }).waitFor();
        await expectSimplePage(app, TITLE);
      }
      for (const text of ["Nichts soll in die Cloud", "bernd soll Pause machen", "Erinnere dich sparsamer"]) {
        await say(page, text);
        await card(page).getByText("Das darfst du hier nicht ändern.").waitFor();
        await card(page).getByText("Wer dieses PLUR1BUS verwaltet, kann es für dich tun. Ich habe nichts geändert.").waitFor();
      }
      await expectSimplePage(app, TITLE);
      assert.deepEqual(calls(app, "config.get", "config.set", "channel.list", "agent.pause", "user.list", "grant.list", "secret.list"), []);
      await say(page, "Mach es dunkel"); // this belongs to the browser
      await press(page, "So machen");
      await card(page).getByText("Erledigt. Hier ist alles dunkel.").waitFor();
    }, { server: { role: "member" } });
  });

  test("an admin is not asked to see what only the owner may, and everything else is there", async () => {
    await open("settings/models", new World(), async (app) => {
      const { page } = app;
      await row(page, "Womit deine Agenten denken").getByText("Mit claude-sonnet.").waitFor();
      await row(page, "Nur lokale Modelle").getByRole("switch").waitFor();
      await page.locator(".settings-list").getByRole("link", { name: "Sicherheit" }).click();
      await row(page, "Was Agenten dauerhaft dürfen").waitFor();
      for (const title of ["Verbrauch diesen Monat", "Zugangsdaten"]) assert.equal(await row(page, title).count(), 0, title);
      await page.locator(".settings-list").getByRole("link", { name: "Agenten" }).click();
      assert.equal(await row(page, "Neuer Agent").getByRole("link", { name: "Anlegen: Neuer Agent" }).getAttribute("href"), "#/simple/agents/new");
      await expectSimplePage(app, TITLE);
      assert.deepEqual(calls(app, "models.list", "budget.status", "secret.list"), []);
    }, { server: { role: "admin" } });
  });

  test("the server has the last word: its refusal is shown and nothing has changed", async () => {
    const w = new World();
    await open("settings/agents", w, async (app) => {
      const { page } = app;
      w.onWrite = () => { throw rpcError("E_DENIED", "denied", "role-denied"); };
      await page.getByRole("switch", { name: "Bernd" }).click();
      await press(page, "So machen");
      await card(page).getByText("Das darfst du hier nicht ändern.").waitFor();
      assert.equal(await page.getByRole("switch", { name: "Bernd" }).getAttribute("aria-checked"), "true");
      await expectSimplePage(app, TITLE);
    }, { server: { role: "operator" } });
  });
});

describe("simple settings: when it does not work", { skip: browserSkip }, () => {
  test("a failure says that nothing was changed, and can be tried again", async () => {
    const w = new World();
    await open("settings/agents", w, async (app) => {
      const { page } = app;
      w.onWrite = () => { throw rpcError("E_INTERNAL", "boom"); };
      await page.getByRole("switch", { name: "Bernd" }).click();
      await press(page, "So machen");
      await card(page).getByText("Das hat nicht geklappt.").waitFor();
      await card(page).getByText("Ich habe nichts geändert.").waitFor();
      await expectSimplePage(app, TITLE);
      w.onWrite = null;
      await press(page, "Noch einmal versuchen");
      await press(page, "So machen");
      await card(page).getByText("Erledigt. Bernd macht Pause.").waitFor();
      await row(page, "Bernd").getByText("Macht Pause.").waitFor();
    });
  });

  test("the answer gets lost although it was written: the page looks and tells the truth", async () => {
    const w = new World();
    await open("settings", w, async (app) => {
      const { page } = app;
      w.onWrite = () => "late";
      await say(page, "Nichts soll in die Cloud");
      await press(page, "So machen");
      await card(page).getByText("Erledigt. Es denken nur noch Modelle auf deinen eigenen Rechnern.").waitFor();
    });
  });

  test("no answer at all: the page says that it does not know, and finds out when asked", async () => {
    const w = new World();
    await open("settings", w, async (app) => {
      const { page, server } = app;
      w.onWrite = () => { server.rpc.scenario("config.get", "error"); return "late"; };
      await say(page, "Nichts soll in die Cloud");
      await press(page, "So machen");
      await card(page).getByText("Ich bekomme keine Antwort und weiß nicht, ob es geklappt hat.").waitFor();
      await expectSimplePage(app, TITLE);
      server.rpc.scenario("config.get", "success");
      await press(page, "Nachsehen");
      await card(page).getByText("Erledigt. Es denken nur noch Modelle auf deinen eigenen Rechnern.").waitFor();
      assert.equal(w.writes.length, 1, "looking writes nothing");
    });
  });

  test("the memory itself still uses a service in the cloud: said before anything is written", async () => {
    await open("settings/models", new World(), async (app) => {
      const { page } = app;
      app.server.rpc.scenario("config.set", "error", { code: "E_DENIED", reason: "local-only" });
      await page.getByRole("switch", { name: "Nur lokale Modelle" }).click();
      await card(page).getByText("Das geht noch nicht: Das Gedächtnis deiner Agenten nutzt einen Dienst in der Cloud.").waitFor();
      assert.equal(await card(page).getByRole("link", { name: "Im Expertenmodus öffnen" }).getAttribute("href"), "#/settings/memory");
      await expectSimplePage(app, TITLE);
      assert.deepEqual(written(app), []);
    });
  });

  test("PLUR1BUS is slow to come back: saved, not yet in effect, and later it is", async () => {
    const w = new World();
    w.comesBack = false;
    await open("settings/memory", w, async (app) => {
      const { page, server } = app;
      await page.getByRole("button", { name: "Sparsam", exact: true }).click();
      w.onWrite = () => { server.rpc.scenario("config.get", "unavailable"); };
      await press(page, "So machen");
      await card(page).getByText("Gespeichert. PLUR1BUS startet noch neu, danach gilt es.").waitFor();
      server.rpc.scenario("config.get", "success");
      await card(page).getByText("Erledigt. Das Erinnern steht auf „Sparsam“.").waitFor();
    });
  });

  test("a channel that is switched on is followed until it is connected, or until it is clear that it does not run", async () => {
    const w = new World();
    await open("settings/channels", w, async (app) => {
      const { page } = app;
      await page.getByRole("switch", { name: "Matrix" }).click();
      await card(page).getByText("Dafür startet PLUR1BUS nur diesen Kanal, von selbst.").waitFor();
      await press(page, "So machen");
      await card(page).getByText("Matrix ist an und verbindet sich gerade.").waitFor();
      w.channels.find((c) => c.id === "matrix")!.state = "running";
      await card(page).getByText("Erledigt. Matrix ist an und verbunden.").waitFor();
      await press(page, "Rückgängig");
      await card(page).getByText("Zurückgenommen.").waitFor();
      assert.equal(w.channels.find((c) => c.id === "matrix")!.enabled, false);

      await page.getByRole("switch", { name: "Matrix" }).click();
      await press(page, "So machen");
      await card(page).getByText("Matrix ist an und verbindet sich gerade.").waitFor();
      w.channels.find((c) => c.id === "matrix")!.state = "misconfigured";
      await card(page).getByText("Matrix ist an, läuft aber nicht.").waitFor();
      await expectSimplePage(app, TITLE);
    });
  });
});

describe("simple settings: somebody else changes something, too", { skip: browserSkip }, () => {
  test("between the preview and the yes: nothing is written, and the preview can be had anew", async () => {
    const w = new World();
    await open("settings", w, async (app) => {
      const { page } = app;
      await say(page, "Erinnere dich sparsamer");
      await card(page).getByRole("button", { name: "So machen" }).waitFor();
      w.elsewhere("core.recall.capChars", 9000);
      await press(page, "So machen");
      await card(page).getByText("Inzwischen hat jemand anders etwas geändert.").waitFor();
      await expectSimplePage(app, TITLE);
      assert.deepEqual(w.writes, []);
      await press(page, "Noch einmal ansehen");
      await card(page).getByText("Bisher: deine eigene Einstellung. Danach: „Sparsam“.").waitFor();

      await press(page, "Lieber nicht");
      await say(page, "Forge soll Pause machen");
      await card(page).getByRole("button", { name: "So machen" }).waitFor();
      w.agents.find((a) => a.id === "forge")!.paused = true;
      await press(page, "So machen");
      await card(page).getByText("Inzwischen hat jemand anders etwas geändert.").waitFor();
      assert.deepEqual(written(app).length, 1, "the refused configuration write is the only one that was sent");
    });
  });

  test("„Rückgängig“ does not touch what somebody else has set in the meantime", async () => {
    const w = new World();
    await open("settings", w, async (app) => {
      const { page } = app;
      await say(page, "Erinnere dich sparsamer");
      await press(page, "So machen");
      await card(page).getByText("Erledigt.").waitFor();
      w.elsewhere("core.recall.capChars", 12_000);
      await press(page, "Rückgängig");
      await card(page).getByText("Das hat inzwischen jemand anders eingestellt.").waitFor();
      await card(page).getByText("Ich habe nichts geändert.").waitFor();
      assert.equal(await card(page).getByRole("button").count(), 0);
      assert.equal(w.value("core.recall.capChars"), 12_000);
      assert.equal(w.writes.length, 1);
      await page.getByText("Eigene Einstellung", { exact: true }).waitFor();
      await expectSimplePage(app, TITLE);

      await say(page, "Forge soll Pause machen");
      await press(page, "So machen");
      await card(page).getByText("Erledigt. Forge macht Pause.").waitFor();
      w.agents.find((a) => a.id === "forge")!.paused = false;
      await press(page, "Rückgängig");
      await card(page).getByText("Das hat inzwischen jemand anders eingestellt.").waitFor();
      assert.deepEqual(calls(app, "agent.resume"), []);
    });
  });

  test("a change to something else does not stand in the way of „Rückgängig“, not even in the very moment of writing", async () => {
    const w = new World();
    await open("settings", w, async (app) => {
      const { page, server } = app;
      await say(page, "Nichts soll in die Cloud");
      await press(page, "So machen");
      await card(page).getByText("Erledigt.").waitFor();
      w.elsewhere("logs.keep", 9);
      // The next look at the configuration is answered, and right after that somebody changes something else.
      const seen = calls(app, "config.get").length;
      const later = until(() => calls(app, "config.get").length > seen, "the look before taking back").then(() => { w.elsewhere("logs.keep", 10); });
      server.rpc.setDelay("config.set", 100);
      await press(page, "Rückgängig");
      await later;
      await card(page).getByText("Zurückgenommen.").waitFor();
      assert.equal(w.value("privacy.localOnly"), false);
      assert.equal(w.value("logs.keep"), 10);
    });
  });

  test("taking back fails: said so, and it can be tried again", async () => {
    const w = new World();
    await open("settings/agents", w, async (app) => {
      const { page } = app;
      await page.getByRole("switch", { name: "Bernd" }).click();
      await press(page, "So machen");
      await card(page).getByText("Erledigt. Bernd macht Pause.").waitFor();
      w.onWrite = () => { throw rpcError("E_INTERNAL", "boom"); };
      await press(page, "Rückgängig");
      await card(page).getByText("Das hat nicht geklappt.").waitFor();
      w.onWrite = null;
      await press(page, "Rückgängig");
      await card(page).getByText("Zurückgenommen.").waitFor();
      await page.getByRole("switch", { name: "Bernd", checked: true }).waitFor();
    });
  });
});

describe("simple settings: the memory dial", { skip: browserSkip }, () => {
  const stop = (page: Page, name: string | RegExp): Locator => page.getByRole("group", { name: "Wie gründlich sollen sich Agenten erinnern?" }).getByRole("button", { name });

  test("shows what is set, asks before it changes anything, and „Gründlich“ cannot be chosen", async () => {
    const w = new World();
    await open("settings/memory", w, async (app) => {
      const { page } = app;
      assert.equal(await stop(page, "Ausgewogen").getAttribute("aria-pressed"), "true");
      assert.equal(await stop(page, /Gründlich.*kommt später/).isDisabled(), true);
      await stop(page, "Sparsam").click();
      await card(page).getByText("Das würde ich ändern: Deine Agenten erinnern sich sparsamer.").waitFor();
      assert.equal(await stop(page, "Ausgewogen").getAttribute("aria-pressed"), "true", "still what is set");
      await press(page, "Lieber nicht");
      assert.equal(await page.evaluate(() => document.activeElement?.textContent), "Sparsam", "back where the person was");
      await stop(page, "Ausgewogen").click();
      assert.equal(await card(page).locator(".s-sentence").count(), 0, "choosing what is set asks for nothing");
      assert.deepEqual(written(app), []);
    });
  });

  test("„Eigene Einstellung“: said so, replaced only after a yes, and brought back exactly", async () => {
    const w = new World();
    w.elsewhere("core.recall", { softBudgetMs: 800, hardBudgetMs: 2000, capChars: 9000 });
    await open("settings/memory", w, async (app) => {
      const { page } = app;
      await page.getByText("Eigene Einstellung", { exact: true }).waitFor();
      await page.getByText("Das Erinnern steht auf keiner dieser Stufen.").waitFor();
      assert.equal(await page.locator(".settings-stop[aria-pressed=true]").count(), 0);
      await expectSimplePage(app, TITLE);
      await stop(page, "Ausgewogen").click();
      await card(page).getByText("Bisher: deine eigene Einstellung. Danach: „Ausgewogen“.").waitFor();
      await card(page).getByText("Deine eigene Einstellung wird dabei ersetzt.").waitFor();
      assert.deepEqual(w.writes, []);
      await press(page, "So machen");
      await card(page).getByText("Erledigt. Das Erinnern steht auf „Ausgewogen“.").waitFor();
      await press(page, "Rückgängig");
      await card(page).getByText("Zurückgenommen.").waitFor();
      assert.deepEqual(w.value("core.recall"), { softBudgetMs: 800, hardBudgetMs: 2000, capChars: 9000 });
      await page.getByText("Eigene Einstellung", { exact: true }).waitFor();
    }, { ...PHONE });
  });

  test("tuned further than the dial reaches: nothing can be chosen, neither here nor by sentence", async () => {
    const w = new World();
    w.elsewhere("engine.recall", { adaptiveBudget: { enabled: true } });
    await open("settings/memory", w, async (app) => {
      const { page } = app;
      await page.getByText("Jemand hat es genauer eingestellt, als dieser Regler kann.").waitFor();
      for (const name of ["Sparsam", "Ausgewogen"]) assert.equal(await stop(page, name).isDisabled(), true);
      await expectSimplePage(app, TITLE);
      await say(page, "Erinnere dich ausgewogen");
      await card(page).getByText("Jemand hat das Erinnern genauer eingestellt, als ich es hier kann.").waitFor();
      assert.equal(await card(page).getByRole("link", { name: "Im Expertenmodus öffnen" }).getAttribute("href"), "#/settings/memory");
      await expectSimplePage(app, TITLE);
      assert.deepEqual(calls(app, "config.set"), []);
    });
  });
});

describe("simple settings: suggestions", { skip: browserSkip }, () => {
  test("only what this person can say here and now, and every one of them is understood", async () => {
    for (const lang of ["de", "en"] as const) {
      for (const change of [(): void => undefined, (w: World): void => { w.agents[0]!.paused = true; w.elsewhere("privacy.localOnly", true); w.elsewhere("core.recall.capChars", 6000); }]) {
        const w = new World();
        change(w);
        await open("settings", w, async ({ page }) => {
          const all = await suggestions(page);
          assert.equal(all.length, 3);
          for (const text of all) assert.equal(read(text, { agents: [{ id: "bernd", name: "Bernd" }], channels: [] }).is, "change", text);
          await page.locator(".settings-example").first().click();
          await card(page).getByRole("button", { name: lang === "de" ? "So machen" : "Do it" }).waitFor();
        }, { lang });
      }
    }
  });
  test("an agent whose name cannot be told from an ordinary word is not suggested", async () => {
    const w = new World();
    w.elsewhere("agents.bernd.displayName", "Forge");
    await open("settings", w, async ({ page }) => {
      assert.deepEqual(await suggestions(page), ["Nichts soll in die Cloud", "Erinnere dich sparsamer", "Mach es dunkel"]);
    });
  });
});
