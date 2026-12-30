// The simple view's page "Chat" (src/simple/chat/): the chats, one conversation, a question of the agent in it, conversations held on channels.
// First the parts without a browser (what a conversation shows, the words of an answer, what waits in the box), then the page in every state.
import assert from "node:assert/strict";
import { after, afterEach, before, describe, test } from "node:test";
import type { Page } from "playwright";
import { langPref } from "../src/i18n.ts";
import type { SessionEvent } from "../src/pages/chat/rpc-types.ts";
import type { ApprovalRecord } from "../src/pages/common/surfaces-rpc.ts";
import { draftOf, failed, moveDraft, sending, setDraft, settle, taken } from "../src/simple/chat/drafts.ts";
import { endedIn, memoriesIn, rowsOf, stateOf, titleFrom, type Known } from "../src/simple/chat/turns.ts";
import { blocksOf, type Block } from "../src/simple/chat/words.ts";
import { browserSkip, setup, teardown, type App } from "./harness.ts";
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
    setDraft("d2", "eins\nund zwei");
    taken("d2");
    assert.equal(draftOf("d2"), "und zwei");
    sending("d2", "etwas anderes"); // a question asked again: it was never in the box
    taken("d2");
    assert.equal(draftOf("d2"), "und zwei");
    setDraft("d2", "");
  });

  test("a text that did not get through is in the box, also when it was not typed there", () => {
    sending("d3", "Was kannst du?");
    failed("d3");
    assert.equal(draftOf("d3"), "Was kannst du?");
    setDraft("d3", "etwas Eigenes");
    sending("d3", "Was kannst du?");
    failed("d3");
    assert.equal(draftOf("d3"), "etwas Eigenes");
    setDraft("d3", "");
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
const box = (page: Page, name = "Bernd") => page.getByRole("textbox", { name: `Message to ${name}` });
const log = (page: Page) => page.getByRole("log");
const path = (page: Page): Promise<string> => page.evaluate(() => location.hash);
const answers = (page: Page): Promise<string[]> => page.locator(".chat-s-answer .chat-s-words").allInnerTexts();
const focused = (page: Page): Promise<string | undefined> => page.evaluate(() => document.activeElement?.tagName);
/** Waits until `cond` holds in the page. */
const settled = async (page: Page, cond: () => boolean): Promise<void> => { await page.waitForFunction(cond); };
/** A mark that a page loaded again no longer has. */
const mark = (page: Page): Promise<void> => page.evaluate(() => { document.documentElement.dataset.sameLoad = "true"; });
const marked = (page: Page): Promise<boolean> => page.evaluate(() => document.documentElement.dataset.sameLoad === "true");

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
      await log(page).getByText("Wie weit bist du?").waitFor();
      assert.equal(await path(page), "#/simple/chat/c2", "a wide window opens the newest one");
      await expectSimplePage(app, "Chat");
    });
    // A chat that is not to be remembered does not open by itself, even when it is the newest.
    await open("chat", { seed: (c) => { c.sessions.find((s) => s.id === "c4")!.lastTurnAt = Date.now(); c.sessions.find((s) => s.id === "c1")!.lastTurnAt = Date.now() - 1000; } }, async ({ page }) => {
      await log(page).getByText("Mache ich. Am 2. Januar").waitFor();
      assert.equal(await path(page), "#/simple/chat/c1");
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

  test("on a phone the chats and the conversation are two views, the box stays above the keyboard", async () => {
    await open("chat", { ...PHONE, lang: "de" }, async (app) => {
      const { page } = app;
      const write = page.getByRole("textbox", { name: "Nachricht an Bernd" });
      await page.getByRole("link", { name: /Geschenk für Mara/ }).click();
      await page.getByRole("heading", { level: 1, name: "Bernd" }).waitFor();
      assert.equal(await page.getByRole("region", { name: "Deine Chats" }).count(), 0);
      assert.equal(await page.locator(".s-bar").isVisible(), false);
      await write.waitFor();
      assert.equal(await focused(page), "H1", "the keyboard does not open by itself");
      await expectSimplePage(app, "Bernd");
      // A keyboard that takes its space (460 px are left): the box and the last words stay on screen.
      await page.setViewportSize({ width: 390, height: 460 });
      await settled(page, () => { const l = document.querySelector(".chat-s-log")!; return l.scrollTop + l.clientHeight >= l.scrollHeight - 1; });
      const field = (await write.boundingBox())!, last = (await log(page).getByText("Mache ich. Am 2. Januar").boundingBox())!;
      assert.ok(field.y + field.height <= 460 && last.y >= 0 && last.y + last.height <= field.y, JSON.stringify({ field, last }));
      await page.getByRole("link", { name: "Zurück zu deinen Chats" }).click();
      await page.getByRole("heading", { level: 1, name: "Chat" }).waitFor();
      assert.equal(await focused(page), "H1");
      assert.equal(await page.locator(".s-bar").isVisible(), true);
    });
  });

  test("writing and the answer as it is written", async () => {
    await open("chat/c3", {}, async (app) => {
      const { page, chat } = app;
      const write = box(page, "Quill");
      await write.fill("Zeile eins");
      await write.press("Shift+Enter");
      await write.pressSequentially("Zeile zwei");
      // Enter that only confirms a character of an input method; Safari reports it with the key code 229 after the composition has ended.
      await write.evaluate((el) => { for (const init of [{ isComposing: true }, { keyCode: 229 }]) el.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true, ...init })); });
      assert.equal(chat.calls("session.submit").length, 0);
      await write.press("Enter");
      await log(page).getByText("Quill is thinking").waitFor();
      assert.deepEqual(chat.calls("session.submit"), [{ sessionId: "c3", text: "Zeile eins\nZeile zwei" }]);
      assert.equal(await write.inputValue(), "");
      chat.delta("c3", "Gern.");
      await log(page).getByText("Quill is writing").waitFor();
      await expectSimplePage(app, "Chat");
      chat.delta("c3", " Und **mehr**.");
      chat.complete("c3");
      await page.getByRole("status").filter({ hasText: "Quill has answered." }).waitFor();
      assert.equal((await answers(page)).at(-1), "Gern. Und mehr.");
      assert.equal(await log(page).getByText("Quill is writing").count(), 0);
      // The next words can be typed while an answer is written; the button stops it meanwhile.
      await write.press("Enter");
      assert.equal(chat.calls("session.submit").length, 1, "nothing typed, nothing sent");
    });
  });

  test("an answer that is stopped keeps what was written, also after the page was loaded again", async () => {
    await open("chat/c3", {}, async (app) => {
      const { page, chat } = app;
      await box(page, "Quill").fill("Erzähl mir etwas");
      await box(page, "Quill").press("Enter");
      await log(page).getByText("Quill is thinking").waitFor();
      chat.delta("c3", "Es war einmal");
      await log(page).getByText("Es war einmal").waitFor();
      await page.getByRole("button", { name: "Stop", exact: true }).click();
      await log(page).getByText("Stopped.").waitFor();
      assert.equal(chat.calls("session.cancel").length, 1);
      assert.equal((await answers(page)).at(-1), "Es war einmal");
      assert.equal(await box(page, "Quill").evaluate((el) => el === document.activeElement), true);
      await expectSimplePage(app, "Chat");
      await page.reload();
      await log(page).getByText("Stopped.").waitFor();
      assert.equal((await answers(page)).at(-1), "Es war einmal");
    });
  });

  test("an answer that breaks off says so; the reason stands behind the button; asking again sends the same words", async () => {
    await open("chat/c3", {}, async (app) => {
      const { page, chat } = app;
      await log(page).waitFor();
      chat.begin("c3", "Übersetze das Kapitel");
      chat.delta("c3", "Kapitel zwei");
      await log(page).getByText("Kapitel zwei", { exact: true }).waitFor();
      await log(page).getByText("Übersetze das Kapitel").waitFor(); // asked in another window: the words come from the chat itself
      chat.fail("c3", "rate-limited");
      await log(page).getByText("The answer broke off.").waitFor();
      assert.equal(await page.getByText("rate-limited").count(), 0);
      await log(page).getByRole("button", { name: "Show details" }).click();
      await page.getByText("rate-limited").waitFor();
      await expectSimplePage(app, "Chat");
      await page.getByRole("button", { name: "Ask again" }).click();
      await log(page).getByText("Quill is thinking").waitFor();
      assert.deepEqual(chat.calls("session.submit"), [{ sessionId: "c3", text: "Übersetze das Kapitel" }]);
      assert.equal(await page.getByRole("button", { name: "Ask again" }).count(), 0);
    });
  });

  test("the connection goes: the page says so, the text stays, what was missed arrives", async () => {
    await open("chat/c1", {}, async (app) => {
      const { page, context, chat } = app;
      await box(page).fill("Und noch etwas");
      await mark(page);
      await context.setOffline(true);
      chat.server.events.dropConnections();
      const gone = page.getByText("The connection is gone. This page keeps trying.");
      await gone.waitFor();
      await box(page).press("Enter");
      await page.getByRole("alert").filter({ hasText: "No connection. Your text is still in the box." }).waitFor();
      assert.equal(await box(page).inputValue(), "Und noch etwas");
      await expectSimplePage(app, "Chat");
      chat.begin("c1", "Von unterwegs gefragt");
      chat.delta("c1", "Unterwegs beantwortet.");
      chat.complete("c1");
      await context.setOffline(false);
      await log(page).getByText("Von unterwegs gefragt").waitFor();
      await log(page).getByText("Unterwegs beantwortet.").waitFor();
      await gone.waitFor({ state: "detached" });
      await page.getByRole("alert").filter({ hasText: "No connection" }).waitFor({ state: "detached" });
      assert.equal(await box(page).inputValue(), "Und noch etwas");
      assert.equal(await marked(page), true, "the page was not loaded again");
    });
  });

  test("a message that arrived although the answer to it was lost does not wait in the box to be sent twice", async () => {
    await open("chat/c1", {}, async (app) => {
      const { page, chat } = app;
      await log(page).waitFor();
      let lost = false;
      chat.server.extensions.unshift((req, _res, url, body) => {
        if (lost || req.method !== "POST" || url !== "/api/v1/chats/c1/messages") return false;
        lost = true;
        chat.begin("c1", (JSON.parse(body) as { text: string }).text);
        req.socket.destroy();
        return true;
      });
      await box(page).fill("Nur einmal bitte");
      await box(page).press("Enter");
      await log(page).getByText("Nur einmal bitte").waitFor();
      await settled(page, () => document.querySelector("textarea")!.value === "");
      assert.equal(await page.getByRole("alert").filter({ hasText: "No connection" }).count(), 0);
      chat.delta("c1", "Einmal.");
      chat.complete("c1");
      await log(page).getByText("Einmal.", { exact: true }).waitFor();
      assert.equal(await log(page).getByText("Nur einmal bitte").count(), 1);
    });
  });

  test("PLUR1BUS restarts under an answer: the page says what happened, keeps the text and is not loaded again", async () => {
    await open("chat/c3", {}, async (app) => {
      const { page, chat } = app;
      await log(page).waitFor();
      chat.begin("c3", "Lies das ganze Buch");
      chat.delta("c3", "Ich habe die ersten");
      await log(page).getByText("Ich habe die ersten").waitFor();
      await box(page, "Quill").fill("Getippt, nicht gesendet");
      await mark(page);
      chat.restart();
      await log(page).getByText("PLUR1BUS was restarted, and the answer broke off.").waitFor();
      assert.equal((await answers(page)).at(-1), "Ich habe die ersten");
      assert.equal(await box(page, "Quill").inputValue(), "Getippt, nicht gesendet");
      assert.equal(await marked(page), true);
      await expectSimplePage(app, "Chat");
      await page.getByRole("button", { name: "Ask again" }).click();
      await log(page).getByText("Quill is thinking").waitFor();
      assert.deepEqual(chat.calls("session.submit"), [{ sessionId: "c3", text: "Lies das ganze Buch" }]);
      assert.equal(await box(page, "Quill").inputValue(), "Getippt, nicht gesendet");
    });
  });

  test("a chat that is not to be remembered ends with a restart; the text goes along into a new one that is not remembered either", async () => {
    await open("chat/c4", {}, async (app) => {
      const { page, chat } = app;
      await page.locator(".chat-s-head").getByText("Not remembered").waitFor();
      await box(page).fill("Zwölf Gäste");
      chat.restart();
      await page.getByText("PLUR1BUS was restarted. This chat was not to be remembered, so it ends here.").waitFor();
      await log(page).getByText("Gern. Wie viele Gäste sollen kommen?").waitFor();
      assert.equal(await page.getByRole("textbox").count(), 0);
      await expectSimplePage(app, "Chat");
      await page.getByRole("button", { name: "Start a new chat" }).click();
      await page.getByRole("heading", { name: "What shall we talk about?" }).waitFor();
      assert.equal(await path(page), "#/simple/chat/new/bernd/quiet");
      assert.equal(await box(page).inputValue(), "Zwölf Gäste");
    });
  });

  test("PLUR1BUS does not answer when the page opens: it says that, not that it has no chats, and goes on by itself", async () => {
    await open("chat/c1", { seed: ({ server: { rpc } }) => { rpc.scenario("session.list", "unavailable"); rpc.scenario("session.resume", "unavailable"); } }, async (app) => {
      const { page, chat } = app;
      await page.getByRole("heading", { name: "PLUR1BUS isn’t answering right now." }).nth(1).waitFor();
      assert.equal(await page.getByText("Your version of PLUR1BUS").count(), 0);
      await expectSimplePage(app, "Chat");
      chat.server.rpc.scenario("session.list", "success");
      chat.server.rpc.scenario("session.resume", "success");
      await page.evaluate(() => { window.dispatchEvent(new Event("online")); }); // or four seconds later
      await log(page).getByText("Mache ich. Am 2. Januar").waitFor();
      await page.getByRole("link", { name: /Kapitel zwei/ }).waitFor();
    });
  });
});

describe("simple: a question of the agent in its chat", { skip: browserSkip }, () => {
  const card = (page: Page, name = "Question from Forge") => page.getByRole("region", { name });

  test("one sentence of PLUR1BUS; the agent's words and the command stand behind the button; one tap sends one answer", async () => {
    await open("chat/c2", {}, async (app) => {
      const { page, chat } = app;
      await card(page).getByText("Forge wants to run a command on the computer.").waitFor();
      const before = await card(page).innerText();
      assert.ok(!before.includes("pnpm") && !before.includes("Vor dem Zeigen"), before);
      assert.equal(await log(page).getByText("Forge is writing").count(), 0, "it waits, it does not write");
      await card(page).getByRole("button", { name: "Show details" }).click();
      for (const s of ["pnpm test --filter web", "/srv/work/forge", "shell.exec", "Forge gives this reason:", "Vor dem Zeigen will ich sicher sein"]) await card(page).getByText(s).waitFor();
      await expectSimplePage(app, "Chat");
      await card(page).getByRole("button", { name: "Allow" }).dblclick();
      await log(page).getByText("You allowed it.").waitFor();
      assert.deepEqual(chat.calls("approval.decide"), [{ id: "apr_1", decision: "approve", scope: "once" }]);
      assert.equal(await card(page).count(), 0);
      assert.equal(await page.evaluate(() => document.activeElement?.getAttribute("role")), "log", "the focus is not lost with the buttons");
      chat.delta("c2", "\n\nDanke.");
      chat.complete("c2");
      await log(page).getByText("Danke.").waitFor();
      assert.equal(await page.getByText("You allowed it.").count(), 0);
    });
  });

  test("declining, in German, on a phone", async () => {
    await open("chat/c2", { ...PHONE, lang: "de", colorScheme: "dark" }, async (app) => {
      const { page, chat } = app;
      await card(page, "Frage von Forge").getByText("Forge möchte einen Befehl auf dem Rechner ausführen.").waitFor();
      await expectSimplePage(app, "Forge");
      await card(page, "Frage von Forge").getByRole("button", { name: "Ablehnen" }).click();
      await log(page).getByText("Du hast abgelehnt.").waitFor();
      assert.deepEqual(chat.calls("approval.decide"), [{ id: "apr_1", decision: "deny" }]);
    });
  });

  test("a grave question is not allowed here: it leads to its own page; declining works", async () => {
    const grave: Partial<ApprovalRecord> = { sessionId: "c2", risk: "critical", requiredSurface: 3, grantOptions: [{ scope: "once", requiredSurface: 3 }] };
    await open("chat/c2", { seed: (c) => { c.questions[0] = question(grave); } }, async (app) => {
      const { page, chat } = app;
      await card(page).getByText("A click here isn’t enough to allow this.").waitFor();
      assert.equal(await card(page).getByRole("button", { name: "Allow" }).count(), 0);
      assert.equal(await card(page).getByRole("link", { name: "Open the question" }).getAttribute("href"), "#/simple/approvals/apr_1");
      await expectSimplePage(app, "Chat");
      await card(page).getByRole("button", { name: "Decline" }).click();
      await log(page).getByText("You declined.").waitFor();
      assert.deepEqual(chat.calls("approval.decide"), [{ id: "apr_1", decision: "deny" }]);
    });
  });

  test("the server wants more than a tap although the question did not say so: the yes moves to the page of the question", async () => {
    await open("chat/c2", { seed: ({ server: { rpc } }) => { rpc.scenario("approval.decide", "error", { code: "E_APPROVAL_REQUIRED", reason: "attestation-required" }); } }, async (app) => {
      const { page } = app;
      await card(page).getByRole("button", { name: "Allow" }).click();
      await card(page).getByRole("alert").filter({ hasText: /./ }).waitFor();
      assert.equal(await card(page).getByRole("button", { name: "Allow" }).count(), 0);
      assert.equal(await card(page).getByRole("link", { name: "Open the question" }).getAttribute("href"), "#/simple/approvals/apr_1");
      assert.equal(await log(page).getByText("You allowed it.").count(), 0);
      await expectSimplePage(app, "Chat");
    });
  });

  test("a question answered elsewhere goes away; one that has run out says so; another chat's question is not shown here", async () => {
    await open("chat/c2", {}, async (app) => {
      const { page, chat } = app;
      await card(page).waitFor();
      chat.questions[0]!.status = "denied";
      chat.server.events.push({ event: "approval.resolved", data: { id: "apr_1" } });
      await card(page).waitFor({ state: "detached" });
      await log(page).getByText("Forge is writing").waitFor();
      chat.ask(question({ id: "apr_2", sessionId: "c2" }));
      await card(page).waitFor();
      chat.questions[1]!.status = "expired";
      chat.server.rpc.scenario("approval.decide", "error", { code: "E_CONFLICT", reason: "approval-expired" });
      await card(page).getByRole("button", { name: "Allow" }).click();
      await card(page).waitFor({ state: "detached" });
      assert.equal(await log(page).getByText("You allowed it.").count(), 0);
      chat.ask(question({ id: "apr_3", sessionId: "c1", subject: { kind: "agent", id: "bernd" } }));
      await page.getByRole("link", { name: /Geschenk für Mara/ }).filter({ hasText: "waiting for you" }).waitFor();
      assert.equal(await page.getByRole("region", { name: /^Question from/ }).count(), 0);
    });
  });

  test("who may see a question but not decide it gets no buttons", async () => {
    await open("chat/c2", { server: { role: "operator" }, seed: ({ server: { rpc } }) => { rpc.scenario("config.get", "forbidden"); } }, async (app) => {
      const { page } = app;
      const own = card(page, "Question from forge");
      await own.getByText("You may not decide this yourself.").waitFor();
      assert.deepEqual(await own.getByRole("button").allInnerTexts(), ["Show details"]);
      assert.equal(await own.getByRole("link").count(), 0);
      await expectSimplePage(app, "Chat");
    });
  });
});

describe("simple: more about chats", { skip: browserSkip }, () => {
  test("a conversation on Telegram is there to read along and says why there is no box; new words arrive", async () => {
    await open("chat/channel/tg", {}, async (app) => {
      const { page, chat } = app;
      await log(page).getByText("Steht drauf. Damit sind es sieben Sachen.").waitFor();
      await page.getByText("You’re having this conversation on Telegram. You can read along here.").waitFor();
      assert.equal(await page.getByRole("textbox").count(), 0);
      assert.equal(await page.getByText("list.add").count(), 0);
      assert.equal(await page.getByRole("link", { name: /Einkaufsliste/ }).getAttribute("aria-current"), "page");
      await expectSimplePage(app, "Chat");
      chat.channels[0]!.messages.push({ role: "user", text: "Und Brot.", createdAt: Date.now() });
      chat.server.events.push({ event: "session.event", data: { agentId: "bernd", event: { sessionId: "tg", seq: 9, turnId: "t9", type: "turn.started", data: {}, at: Date.now() } } });
      await log(page).getByText("Und Brot.").waitFor();
    });
  });

  test("who may only read sees no box, no new chat and nothing to put away", async () => {
    const role = { server: { role: "viewer" }, seed: (c: SimpleChat) => { for (const m of ["config.get", "approval.list"]) c.server.rpc.scenario(m, "forbidden"); } } as const;
    await open("chat/c1", role, async (app) => {
      const { page } = app;
      await page.getByText("You can read here, but not write.").waitFor();
      assert.equal(await page.getByRole("textbox").count(), 0);
      assert.equal(await page.getByRole("link", { name: "New chat" }).count(), 0);
      await page.getByRole("button", { name: "More about this chat" }).click();
      assert.equal(await page.getByRole("button", { name: "Archive" }).count(), 0);
      await expectSimplePage(app, "Chat");
    });
    await open("chat/new/bernd", role, async (app) => {
      await app.page.getByRole("heading", { name: "You can read here, but not write." }).waitFor();
      assert.equal(await app.page.getByRole("textbox").count(), 0);
      await expectSimplePage(app, "Chat");
    });
  });

  test("without the right to see chats the page says that", async () => {
    await open("chat", { seed: ({ server: { rpc } }) => { rpc.scenario("session.list", "forbidden"); } }, async (app) => {
      await app.page.getByRole("heading", { name: "This isn’t open to you." }).waitFor();
      await expectSimplePage(app, "Chat");
    });
  });

  test("a chat that is not there, or not mine, says so without its name", async () => {
    await open("chat/fremd", { ...PHONE }, async (app) => {
      await app.page.getByRole("heading", { name: "This chat isn’t there." }).waitFor();
      await expectSimplePage(app, "Chat");
      await app.page.getByRole("button", { name: "Start a new chat" }).click();
      await app.page.getByRole("heading", { name: "Who would you like to talk to?", level: 1 }).waitFor();
    });
  });

  test("a message that is too long is not cut: the page says so, sends nothing and keeps every letter", async () => {
    await open("chat/c1", {}, async (app) => {
      const { page, chat } = app;
      const long = "Wort ".repeat(13_000);
      await box(page).fill(long);
      await page.getByRole("alert").filter({ hasText: "That is too long for one message." }).waitFor();
      await box(page).press("Enter");
      assert.equal(chat.calls("session.submit").length, 0);
      assert.equal((await box(page).inputValue()).length, long.length);
      assert.ok((await box(page).boundingBox())!.height <= 241, "the box grows to a limit and scrolls then");
      await expectSimplePage(app, "Chat");
      await box(page).fill(long.slice(0, 60_000));
      await box(page).press("Enter");
      await log(page).getByText("Bernd is thinking").waitFor();
      assert.equal((chat.calls("session.submit")[0] as { text: string }).text.length, 59_999);
    });
  });

  test("long words, Arabic, code, tables and HTML keep their shape and their place", async () => {
    const answer = ["# Überschrift", "Ein langer Absatz. ".repeat(60), "هذا نص باللغة العربية مع English داخله.", "```ts", `const lang = ${"1 + ".repeat(90)}1;`, "```", `| a | b |\n|---|---|\n| ${"Wort".repeat(50)} | 2 |`,
      "<img src=x onerror=alert(1)> <b>nicht fett</b> ![Bild](https://example.test/p.png) [weg](#/settings) [raus](https://example.test/x)", "x".repeat(500)].join("\n\n").replace("```ts\n\n", "```ts\n").replace("\n\n```\n", "\n```\n");
    await open("chat/lang", { ...PHONE, seed: (c) => { c.seed({ id: "lang", agentId: "quill", title: "T".repeat(200), messages: [["user", "y".repeat(400)], ["assistant", answer], ["user", "مرحبا"], ["assistant", "Ende."]] }); } }, async (app) => {
      const { page } = app;
      await log(page).getByText("Ende.").waitFor();
      const words = page.locator(".chat-s-words").first();
      assert.equal(await log(page).evaluate((l) => l.scrollWidth <= l.clientWidth), true, "only code and tables scroll sideways");
      assert.equal(await words.locator("pre").evaluate((p) => p.scrollWidth > p.clientWidth), true);
      const direction = (text: string) => page.locator(".chat-s-block, .chat-s-mine").filter({ hasText: text }).last().evaluate((e) => getComputedStyle(e).direction);
      assert.deepEqual([await direction("العربية"), await direction("const lang"), await direction("مرحبا"), await direction("Ein langer")], ["rtl", "ltr", "rtl", "ltr"]);
      // HTML stays text, a picture is a link, an address inside the app is not a link.
      assert.equal(await words.locator("img, b, script, iframe").count(), 0);
      assert.ok((await words.innerText()).includes("<b>nicht fett</b>"));
      assert.deepEqual(await words.getByRole("link").evaluateAll((l) => l.map((a) => [a.getAttribute("href"), a.getAttribute("target"), a.getAttribute("rel")])), [["https://example.test/p.png", "_blank", "noopener noreferrer"], ["https://example.test/x", "_blank", "noopener noreferrer"]]);
      assert.equal(await log(page).evaluate((l) => l.scrollTop + l.clientHeight >= l.scrollHeight - 1), true, "it opens at the end");
      await expectSimplePage(app, "Quill");
    });
  });

  test("a long chat opens with its newest messages; what was said before comes on request and nothing jumps", async () => {
    const said = Array.from({ length: 130 }, (_, i): [["user", string], ["assistant", string]] => [["user", `Frage ${i + 1}.`], ["assistant", `Antwort ${i + 1}.`]]).flat();
    await open("chat/viel", { seed: (c) => { c.seed({ id: "viel", agentId: "bernd", title: "Viel", messages: said }); } }, async (app) => {
      const { page } = app;
      const asked = (n: number) => log(page).locator(".chat-s-mine").filter({ hasText: new RegExp(`Frage ${n}\\.$`) });
      await log(page).getByText("Antwort 130.").waitFor();
      assert.deepEqual([await asked(1).count(), await asked(30).count(), await asked(31).count()], [0, 0, 1]);
      await log(page).evaluate((l) => { l.scrollTop = 0; });
      const top = asked(31);
      const before = (await top.boundingBox())!.y;
      await page.getByRole("button", { name: "Show earlier messages" }).click();
      await asked(1).waitFor();
      assert.ok(Math.abs((await top.boundingBox())!.y - before) < 80, "what was on screen stays on screen");
      assert.equal(await page.getByRole("button", { name: "Show earlier messages" }).count(), 0);
      assert.equal(await log(page).locator(".chat-s-mine").count(), 130);
    });
  });

  test("a new chat begins with its first message and is called after it; who is paused cannot be chosen", async () => {
    await open("chat/new", {}, async (app) => {
      const { page, chat } = app;
      await page.getByRole("link", { name: "Bernd", exact: true }).waitFor();
      await page.getByText("Is paused right now.").waitFor();
      assert.equal(await page.getByRole("link", { name: /Sentinel/ }).count(), 0);
      await page.getByRole("link", { name: "Bernd", exact: true }).click();
      await page.getByRole("heading", { name: "What shall we talk about?" }).waitFor();
      await expectSimplePage(app, "Chat");
      assert.equal(chat.calls("session.create").length, 0, "looking leaves nothing behind");
      await box(page).fill("Hilf mir beim Umzug\nim Februar");
      await box(page).press("Enter");
      await log(page).getByText("Bernd is thinking").waitFor();
      assert.deepEqual(chat.calls("session.create"), [{ agentId: "bernd", memoryMode: "remember", title: "Hilf mir beim Umzug", kind: "direct" }]);
      assert.deepEqual(chat.calls("session.submit"), [{ sessionId: "auto_1", text: "Hilf mir beim Umzug\nim Februar" }]);
      assert.equal(await path(page), "#/simple/chat/auto_1");
      assert.equal(await box(page).inputValue(), "");
      await page.getByRole("link", { name: /^Hilf mir beim Umzug/ }).waitFor();
    });
  });

  test("“don’t remember this chat”: not a word goes out before the server has agreed", async () => {
    await open("chat/new", {}, async (app) => {
      const { page, chat } = app;
      await page.getByRole("switch", { name: "Don’t remember this chat" }).click();
      await page.getByRole("link", { name: "Bernd", exact: true }).click();
      await page.getByText("Nothing from this chat will be remembered.").waitFor();
      assert.equal(await path(page), "#/simple/chat/new/bernd/quiet");
      await expectSimplePage(app, "Chat");
      await box(page).fill("Das bleibt unter uns");
      await box(page).press("Enter");
      await log(page).getByText("Das bleibt unter uns").waitFor();
      assert.deepEqual(chat.calls("session.create"), [{ agentId: "bernd", memoryMode: "incognito", kind: "direct" }]);
      assert.equal(chat.sessions.at(-1)!.title, "Das bleibt unter uns");
      await page.locator(".chat-s-head").getByText("Not remembered").waitFor();
    });
    await open("chat/new/bernd/quiet", { seed: (c) => { c.ignoresQuiet = true; } }, async (app) => {
      const { page, chat } = app;
      await box(page).fill("Das bleibt unter uns");
      await box(page).press("Enter");
      await page.getByRole("alert").filter({ hasText: "This chat would have been remembered after all. Nothing was sent." }).waitFor();
      assert.equal(chat.calls("session.submit").length, 0);
      assert.ok(!JSON.stringify(chat.server.rpc.calls).includes("unter uns") && chat.sessions.at(-1)!.title === "");
      assert.equal(await box(page).inputValue(), "Das bleibt unter uns");
      await expectSimplePage(app, "Chat");
    });
  });

  test("a first message that does not get through waits in the box of its chat, with the reason", async () => {
    await open("chat/new/bernd", { seed: (c) => { c.submitFailure = { code: "E_NOT_AVAILABLE", message: "no provider", reason: "no-provider" }; } }, async (app) => {
      const { page } = app;
      await page.getByRole("button", { name: "What can you do?" }).click();
      const why = page.getByRole("alert").filter({ hasText: "Bernd can’t think yet, something is still missing for that." });
      await why.waitFor();
      assert.equal(await why.getByRole("link", { name: "Go to the settings" }).getAttribute("href"), "#/simple/settings");
      assert.equal(await box(page).inputValue(), "What can you do?");
      await expectSimplePage(app, "Chat");
      await box(page).press("Enter");
      await log(page).getByText("Bernd is thinking").waitFor();
      assert.equal(await why.count(), 0);
    });
  });

  test("putting a chat away asks first; it can still be read and taken out again", async () => {
    // The newest one: it must not be the one that opens next.
    await open("chat/c1", { seed: (c) => { c.sessions.find((s) => s.id === "c1")!.lastTurnAt = Date.now(); } }, async (app) => {
      const { page, chat } = app;
      const menu = page.getByRole("button", { name: "More about this chat" });
      await menu.click();
      assert.equal(await page.getByRole("link", { name: "Open in expert mode" }).getAttribute("href"), "#/chat/c1");
      await page.keyboard.press("Escape");
      assert.equal(await menu.evaluate((b) => b === document.activeElement && b.getAttribute("aria-expanded") === "false"), true);
      await menu.click();
      await page.getByRole("button", { name: "Archive", exact: true }).click();
      await page.getByText("You can still read it, but not continue it.").waitFor();
      await expectSimplePage(app, "Chat");
      chat.failArchive = { status: 409, error: "E_CONFLICT", reason: "turn-running" };
      const yes = page.getByRole("group", { name: "Archive this chat?" }).getByRole("button", { name: "Archive" });
      await yes.click();
      await page.getByRole("alert").filter({ hasText: "Bernd is still writing." }).waitFor();
      await yes.click();
      await page.getByRole("status").filter({ hasText: "Archived: Geschenk für Mara" }).waitFor();
      await log(page).getByText("Wie weit bist du?").waitFor(); // the newest chat takes its place
      assert.equal(await path(page), "#/simple/chat/c2");
      await page.getByRole("status").filter({ hasText: "Archived: Geschenk für Mara" }).waitFor();
      await page.getByRole("link", { name: /Geschenk für Mara/ }).waitFor({ state: "detached" });
      await page.getByRole("link", { name: "Archived chats" }).click();
      await page.getByRole("link", { name: /Geschenk für Mara/ }).click();
      await page.getByText("This chat is archived. You can read it, but not continue it.").waitFor();
      await log(page).getByText("Mache ich. Am 2. Januar").waitFor();
      assert.equal(await page.getByRole("textbox").count(), 0);
      await expectSimplePage(app, "Chat");
      await page.getByRole("button", { name: "Take it out again" }).click();
      await box(page).waitFor();
      assert.equal(chat.sessions.find((s) => s.id === "c1")!.archivedAt, null);
    });
  });

  test("a text that was typed survives a look at another page and at another chat", async () => {
    await open("chat/c1", {}, async (app) => {
      const { page } = app;
      await box(page).fill("Halb fertig");
      await page.getByRole("link", { name: /Kapitel zwei/ }).click();
      await box(page, "Quill").waitFor();
      assert.equal(await box(page, "Quill").inputValue(), "");
      await page.getByRole("link", { name: "Memories" }).click();
      await page.getByRole("heading", { level: 1, name: "Memories" }).waitFor();
      await page.goBack();
      await page.getByRole("link", { name: /Geschenk für Mara/ }).click();
      await box(page).waitFor();
      assert.equal(await box(page).inputValue(), "Halb fertig");
      assert.ok(!JSON.stringify(await page.evaluate(() => [{ ...localStorage }, { ...sessionStorage }])).includes("Halb fertig"), "nothing of it goes into the storage of the browser");
    });
  });

  for (const [where, heading] of [["chat", "Chat"], ["chat/new", "Mit wem willst du reden?"], ["chat/new/bernd/quiet", "Bernd"], ["chat/c1", "Bernd"], ["chat/channel/tg", "Bernd"], ["chat/archive", "Archivierte Chats"]] as const) {
    test(`German, dark, on a phone: ${where}`, async () => {
      await open(where, { ...PHONE, lang: "de", colorScheme: "dark" }, async (app) => {
        await app.page.locator(".chat-s-app .s-state[data-state=loading]").waitFor({ state: "detached" });
        await expectSimplePage(app, heading);
      });
    });
  }
});
