// The simple view's page "Chat" (src/simple/chat/): the chats, one conversation, a question of the agent in it, conversations held on channels.
// First the parts without a browser (what a conversation shows, the words of an answer, what waits in the box), then the page in every state.
import assert from "node:assert/strict";
import { after, afterEach, before, describe, test } from "node:test";
import type { Page } from "playwright";
import { langPref } from "../src/i18n.ts";
import type { SessionEvent } from "../src/pages/chat/rpc-types.ts";
import { draftOf, moveDraft, sending, setDraft, settle, taken } from "../src/simple/chat/drafts.ts";
import { endedIn, memoriesIn, rowsOf, stateOf, titleFrom, type Known } from "../src/simple/chat/turns.ts";
import { blocksOf, type Block } from "../src/simple/chat/words.ts";
import { browserSkip, setup, teardown, until, type App } from "./harness.ts";
import { board, question, recalled, SimpleChat } from "./simple-chat-fixtures.ts";
import { expectSimplePage, PHONE, withSimple, type SimpleOptions } from "./simple-harness.ts";

before(setup);
after(teardown);
afterEach(() => { langPref.value = "en"; });

// ---- without a browser ----

const event = (type: SessionEvent["type"], turnId: string | null, data: Record<string, unknown>, seq = 1): SessionEvent => ({ sessionId: "s", seq, turnId, type, data, at: 0 });
const nothing: Known = { ended: new Map(), memories: new Map(), over: false };

describe("simple chat: what a conversation shows", () => {
  test("only the agent's own look into its memory names memories, and only when it worked", () => {
    const output = recalled([{ id: "m1", text: "Mag <b>Tee</b> & Kekse.", at: "2026-10-12T18:20:00.000Z" }, { id: "m2", text: "Wohnt in Bremen.", at: "x", status: "superseded" }]);
    assert.deepEqual(memoriesIn(event("tool.result", "t1", { output })), [
      { id: "m1", text: "Mag <b>Tee</b> & Kekse.", at: Date.parse("2026-10-12T18:20:00.000Z"), outdated: false },
      { id: "m2", text: "Wohnt in Bremen.", at: null, outdated: true }]);
    // The same text out of any other tool, out of a failed call or out of the answer itself is not a memory.
    const other = JSON.parse(output) as Record<string, unknown>;
    assert.deepEqual(memoriesIn(event("tool.result", "t1", { output: JSON.stringify({ ...other, tool: "web.fetch" }) })), []);
    assert.deepEqual(memoriesIn(event("tool.result", "t1", { output: JSON.stringify({ ...other, isError: true }) })), []);
    assert.deepEqual(memoriesIn(event("tool.result", "t1", { output: `memory-record ${output}` })), []);
    assert.deepEqual(memoriesIn(event("delta", "t1", { text: output, output })), []);
  });

  test("a question without an answer says so, and how it ended when that is known", () => {
    const asked = { id: "m1", role: "user" as const, text: "Hallo", turnId: "t1", seq: 1 };
    const states = (known: Partial<Known>, running: string | null = null): string[] => rowsOf([asked], running, { ...nothing, ...known }).map((r) => (r.kind === "answer" ? `${r.state}:${r.text}` : r.kind));
    assert.deepEqual(states({}), ["mine", "silent:"]);
    assert.deepEqual(states({}, "t1"), ["mine"]);
    assert.deepEqual(states({ ended: new Map([["t1", { text: "Ich fange", error: "core-restarted" }]]) }), ["mine", "restarted:Ich fange"]);
    assert.deepEqual(states({ over: true }, "t1"), ["mine", "silent:"]);
    assert.deepEqual(["cancelled", "core-restarted", "aborted", "rate-limited", "", null].map(stateOf), ["stopped", "restarted", "restarted", "broken", "broken", "silent"]);
  });

  test("tools, changes of the model and messages taken back stay in expert mode", () => {
    const rows = rowsOf([
      { id: "1", role: "user", text: "a", turnId: "t1" }, { id: "2", role: "tool", text: "exec.run", turnId: "t1" }, { id: "3", role: "assistant", text: "b", turnId: "t1" },
      { id: "4", role: "system", text: "", turnId: null, modelChange: { model: "x", reasoning: "default" } }, { id: "5", role: "user", text: "c", turnId: "t2", rewound: true }, { id: "6", role: "assistant", text: "d", turnId: "t2", rewound: true },
      { id: "7", role: "tool", text: "", turnId: "t1", outputId: "out_1" }], null, nothing);
    assert.deepEqual(rows.map((r) => r.kind), ["mine", "answer", "picture"]);
  });

  test("the end of a turn is read from its events; the text only when the whole turn is there", () => {
    const end = endedIn([event("delta", "t1", { text: "abgeschnitten" }), event("turn.failed", "t1", { error: "x" }), event("turn.started", "t2", {}), event("delta", "t2", { text: "Hal" }), event("delta", "t2", { text: "lo" }), event("turn.failed", "t2", {})]);
    assert.deepEqual([...end], [["t1", { text: "", error: "x" }], ["t2", { text: "Hallo", error: null }]]);
  });

  test("a chat is called after its first words", () => {
    assert.equal(titleFrom("\n  Hilf mir\tbeim   Umzug \nund noch etwas"), "Hilf mir beim Umzug");
    const long = titleFrom("Ich brauche einen Plan für den Umzug nach Hamburg im Februar mit zwei Katzen und einem Klavier");
    assert.ok(long.endsWith(" …") && [...long].length <= 62, long);
    assert.ok([...titleFrom("🐈".repeat(300))].length <= 62);
  });
});

const texts = (b: readonly Block[]): string[] => b.map(({ node }) => (node.kind === "codeblock" ? node.code : "children" in node ? node.children.map((c) => c.text).join("") : node.kind === "h" ? node.text : JSON.stringify("items" in node ? node.items.map((i) => i.map((c) => c.text).join("")) : node.rows)));

describe("simple chat: the words of an answer", () => {
  test("a link leads out of the app or it is plain text; a picture is named and linked, never loaded", () => {
    const nodes = blocksOf("[a](https://example.test/x) [b](javascript:alert(1)) [c](#/settings) [d](data:text/html,x) ![Bild](https://example.test/p.png) [ ](https://example.test/leer)").flatMap((b) => ("children" in b.node ? b.node.children : []));
    assert.deepEqual(nodes.filter((n) => n.kind === "link").map((n) => ("href" in n ? [n.href, n.text] : [])), [["https://example.test/x", "a"], ["https://example.test/p.png", "Bild"], ["https://example.test/leer", "https://example.test/leer"]]);
    assert.ok(!nodes.some((n) => n.text.includes("!")), "the exclamation mark of a picture is not shown");
  });

  test("line breaks, headings, quotes, code and numbered lists look like what was written", () => {
    assert.deepEqual(texts(blocksOf("Hallo\nMara\n\nTschüss")), ["Hallo\nMara", "Tschüss"]);
    assert.deepEqual(blocksOf("# Titel\n> Zitat").map((b) => [b.look, texts([b])[0]]), [["title", "Titel"], ["quote", "Zitat"]]);
    // Two spaces of indentation set a point below another one; the second list goes on with its own number.
    assert.deepEqual(blocksOf("1. eins\n   - innen\n2. zwei\n\n```sh\nls -la\n```\n3. drei").map((b) => [b.node.kind, b.depth, b.start, texts([b])[0]]), [
      ["ol", 0, 1, '["eins"]'], ["ul", 1, undefined, '["innen"]'], ["ol", 0, 2, '["zwei"]'], ["codeblock", 0, undefined, "ls -la"], ["ol", 0, 3, '["drei"]']]);
  });

  test("while it is being written, half a piece never looks like something else", () => {
    assert.deepEqual(texts(blocksOf("Text\n-")), ["Text"]);
    assert.deepEqual(texts(blocksOf("Text\n--")), ["Text"]);
    assert.deepEqual(blocksOf("```\nnoch offen").map((b) => [b.node.kind, texts([b])[0]]), [["codeblock", "noch offen"]]);
    // The mark this page uses for a line break cannot be brought in from outside.
    assert.deepEqual(texts(blocksOf("a\uE000b")), ["ab"]);
  });
});

describe("simple chat: what waits in the box", () => {
  const mine = (id: string, text: string) => ({ id, role: "user" as const, text, turnId: "t" });

  test("a text leaves the box only when it has arrived", () => {
    setDraft("d1", "Hallo Bernd ");
    sending("d1", "Hallo Bernd", [mine("m1", "Hallo Bernd")]);
    assert.equal(draftOf("d1"), "Hallo Bernd ");
    settle("d1", [mine("m1", "Hallo Bernd")]); // an older message with the same words
    assert.equal(draftOf("d1"), "Hallo Bernd ");
    settle("d1", [mine("m1", "Hallo Bernd"), mine("m2", "Hallo Bernd")]); // the answer to the send was lost, the message was not
    assert.equal(draftOf("d1"), "");
  });

  test("what is typed while a message is on its way stays", () => {
    setDraft("d2", "eins");
    sending("d2", "eins");
    setDraft("d2", "eins und zwei");
    taken("d2");
    assert.equal(draftOf("d2"), "eins und zwei");
    setDraft("d2", "");
  });

  test("a text that moves to another chat joins what waits there", () => {
    setDraft("alt", "aus dem alten");
    setDraft("neu", "schon da");
    moveDraft("alt", "neu");
    assert.deepEqual([draftOf("alt"), draftOf("neu")], ["", "schon da\n\naus dem alten"]);
    setDraft("neu", "");
  });
});

// ---- the page ----

/** Opens the page with the chats of the board (or what `seed` makes of them). */
async function open(path: string, opts: Omit<SimpleOptions, "seed"> & { seed?: (chat: SimpleChat) => void; empty?: boolean }, run: (app: App & { chat: SimpleChat }) => Promise<void>): Promise<void> {
  const { seed, empty = false, ...rest } = opts;
  let chat: SimpleChat | undefined;
  await withSimple(path, { reducedMotion: "reduce", ...rest, seed: (app) => {
    if (empty) { chat = new SimpleChat(app); chat.install(); } else chat = board(app);
    seed?.(chat);
  } }, async (app) => { await run({ ...app, chat: chat! }); });
}
/** Texts of the board that come from the person, the agent or a file: they may hold what the page itself never says. */
const FROM_DATA = ["exec.run"];
const box = (page: Page, name = "Bernd") => page.getByRole("textbox", { name: `Message to ${name}` });
const log = (page: Page) => page.getByRole("log");
const path = (page: Page): Promise<string> => page.evaluate(() => location.hash);
const answers = (page: Page): Promise<string[]> => page.locator(".chat-s-answer .chat-s-words").allInnerTexts();

describe("simple: chat", { skip: browserSkip }, () => {
  test("no chats yet: the page says so and starts one right away", async () => {
    await open("chat", { empty: true }, async (app) => {
      await app.page.getByRole("heading", { name: "No chats yet" }).waitFor();
      await app.page.getByRole("heading", { name: "Who would you like to talk to?" }).waitFor();
      await expectSimplePage(app, "Chat");
    });
  });

  test("the chats, newest first: who, when, where, what waits for an answer, what is not remembered", async () => {
    await open("chat", { timezoneId: "Europe/Berlin" }, async (app) => {
      const { page } = app;
      const rows = page.getByRole("region", { name: "Your chats" }).getByRole("listitem");
      await rows.nth(4).waitFor();
      const said = await rows.allInnerTexts();
      assert.deepEqual(said.map((s) => s.split("\n")[1]), ["Umbau der Startseite", "Geschenk für Mara", "Kapitel zwei der Anleitung", "Eine Überraschung", "Einkaufsliste"]);
      assert.match(said[0]!, /Forge, waiting for you/);
      assert.match(said[3]!, /Not remembered/);
      assert.match(said[4]!, /Bernd, .+ on Telegram/);
      assert.deepEqual(await rows.getByRole("link").evaluateAll((l) => l.map((a) => a.getAttribute("href"))), ["#/simple/chat/c2", "#/simple/chat/c1", "#/simple/chat/c3", "#/simple/chat/c4", "#/simple/chat/channel/tg"]);
      await expectSimplePage(app, "Chat", FROM_DATA);
    });
  });

  test("a chat: what was said, and the memories the agent looked up behind a button", async () => {
    await open("chat/c1", {}, async (app) => {
      const { page } = app;
      await log(page).getByText("Mache ich. Am 2. Januar um 9 Uhr melde ich mich bei dir.").waitFor();
      assert.equal(await page.getByRole("link", { name: /Geschenk für Mara/ }).getAttribute("aria-current"), "page");
      const chip = page.getByRole("button", { name: "Looked up 2 memories" });
      await chip.waitFor();
      assert.equal(await page.getByText("Mara möchte töpfern lernen.").count(), 0);
      await chip.click();
      await page.getByText("Mara möchte töpfern lernen.").waitFor();
      await page.getByText("Remembered on October 12, 2026").waitFor();
      assert.equal(await page.getByRole("link", { name: "See in memories" }).getAttribute("href"), "#/simple/memories");
      assert.equal(await page.getByRole("button", { name: /Looked up/ }).count(), 1, "the second answer looked nothing up");
      await expectSimplePage(app, "Chat");
    });
  });
});
