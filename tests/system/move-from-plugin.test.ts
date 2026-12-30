// The whole move from the plugin 7.29.7 as somebody does it who has two people on one agent: the commands of the docs in their
// order, the real CLI and Rust engine, the real core with its Telegram adapter in front of a fake Bot API. What reaches a chat is
// what the provider is given as memory.
import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { test } from "node:test";
import { connect } from "@plur1bus/module-api";
import { createCore } from "../../packages/core/src/core.ts";
import { pluginInstallation } from "../../packages/core/test/import/plugin-installation.ts";
import { flatTestInternals } from "../../packages/core/test/helpers/flat-embedder.ts";
import { FAKE_TELEGRAM_TOKEN, FakeTelegram } from "../../packages/channels-telegram/test/helpers/fake-telegram.ts";
import { BIN, CI_RECALL_HARD_MS, coreEnv, engineBin, ENGINE_IMPL, home, waitFor } from "./helpers.ts";

const AGENT = "alpha", BOT = 999, GROUP = -100123456789;
const ANN = 7001, BEN = 7002, STRANGER = 7003;
const ALLOWED = [ANN, BEN, STRANGER, GROUP].map(String);
const card = (number: number, text: string, peer: number) =>
  ({ id: `00000000-0000-4000-8000-${String(number).padStart(12, "0")}`, text, sessionKey: `agent:${AGENT}:telegram:main-bot:direct:${peer}` });
const CARDS = [
  card(1, "The spare key of the boathouse hangs behind the larch.", ANN),
  card(2, "The dentist moved the appointment to Friday.", ANN),
  card(3, "The surprise party for the neighbour is in the barn.", ANN),
  card(4, "The violin lesson starts at seven.", BEN),
  card(5, "The bicycle is at the repair shop.", BEN),
  card(6, "The plumber comes at noon.", BEN),
  card(7, "The violin case is under the stairs.", BEN),
];
/** The one a person forgot, and the one the model did, of which the plugin only keeps a note. */
const FORGOTTEN = CARDS[2]!, REMOVED = CARDS[5]!;
const of = (peer: number) => CARDS.filter((c) => c !== FORGOTTEN && c !== REMOVED && c.sessionKey.endsWith(`:${peer}`)).map((c) => c.id);
const CLOSED = "native-recall-origin-unverified";

test("a move from the plugin 7.29.7 gives each person their own cards back", { skip: ENGINE_IMPL !== "rust", timeout: 110_000 }, async (t) => {
  const env = coreEnv({ PLUR1BUS_SECRETS_KEYRING: "off", PLUR1BUS_IMPORT_JS: resolve("tests/system/fixtures/import-flat.mjs"), NODE_OPTIONS: "--conditions=source" });
  Object.assign(process.env, { PLUR1BUS_ALLOW_TEST_INTERNALS: "1", PLUR1BUS_SECRETS_KEYRING: "off" }); // the core runs in this process
  const [h, other, source] = [0, 1, 2].map(() => realpathSync(home({ modelCache: false }))) as [string, string, string];
  // Never waited for in a blocking way: the core that answers runs in this process.
  const call = (root: string, args: string[], input?: string) => new Promise<{ code: number; stdout: string; stderr: string }>((done) => {
    const child = execFile(BIN, ["--home", root, ...args], { env, timeout: 30_000 }, (error, stdout, stderr) => done({ code: error ? Number(error.code ?? -1) : 0, stdout, stderr }));
    child.stdin!.end(input);
  });
  const run = async (root: string, ...args: string[]) => {
    const { code, stdout, stderr } = await call(root, ["--json", ...args]);
    assert.equal(code, 0, `${args.join(" ")}: ${stdout}${stderr}`);
    return JSON.parse(stdout);
  };
  const refusal = async (root: string, ...args: string[]): Promise<{ reason: string; message: string }> => {
    const { code, stdout } = await call(root, ["--json", ...args]);
    assert.ok(code > 0, `${args.join(" ")} must be refused: ${stdout}`);
    return JSON.parse(stdout);
  };
  const telegram = new FakeTelegram();
  await telegram.listen();
  let stop: (() => Promise<void>) | undefined;
  t.after(async () => {
    try { await stop?.(); } finally {
      await telegram.close();
      for (const root of [h, other, source]) rmSync(root, { recursive: true, force: true });
    }
  });

  let update = 100;
  const turns: { text: string; memory: string }[] = [];
  const start = async (root: string) => {
    const engine = spawn(engineBin(), ["serve", "--home", root, "--test-internals", "flat-embedder"], { env, stdio: ["ignore", "pipe", "inherit"] });
    const exited = new Promise<void>((done) => engine.once("exit", () => done()));
    let startup = "";
    engine.stdout.setEncoding("utf8").on("data", (data) => { startup += data; });
    const provider = { id: "fixture", async *stream(request: any) {
      turns.push({ text: request.messages.at(-1).text, memory: request.memory });
      yield { type: "delta" as const, text: "Noted." };
    } };
    const core = createCore({ home: root, testInternals: flatTestInternals(), chatProvider: provider as any,
      channels: { recheckMs: 200, adapterDeps: { telegram: { baseUrl: telegram.baseUrl } } }, dreams: { scheduler: false }, discovery: { scheduler: false } });
    stop = async () => { stop = undefined; try { await core.stop(); } finally { engine.kill("SIGTERM"); await exited; } };
    await waitFor("the engine", () => { assert.equal(engine.exitCode, null, startup); return startup.includes('"ready":true'); }, 20_000);
    await core.start();
    return core;
  };
  const message = (from: number, chat: number, text: string) => {
    const id = ++update, group = chat === GROUP;
    return { update_id: id, message: { message_id: id, date: Math.floor(Date.now() / 1000), text, from: { id: from },
      chat: { id: chat, type: group ? "supergroup" : "private" }, ...(group ? { entities: [{ type: "mention", offset: 0, length: 8 }] } : {}) } };
  };
  /** What a message in a Telegram chat brings up. */
  const asked = async (from: number, chat = from): Promise<string> => {
    const text = `${chat === GROUP ? "@testbot " : ""}What do you know, question ${update}?`;
    telegram.push(message(from, chat, text));
    return (await waitFor(`an answer to ${from} in ${chat}`, () => turns.find((turn) => turn.text === text), 20_000)).memory;
  };
  /** Which cards of the plugin a text has, by id or by what they say. */
  const cards = (text: string) => CARDS.filter((c) => text.includes(c.id) || text.includes(c.text)).map((c) => c.id);

  const set = (root: string, key: string, value: string) => run(root, "config", "set", key, value, "--yes");
  const edit = (root: string, change: (config: any) => void) => {
    const file = join(root, "config.json"), config = JSON.parse(readFileSync(file, "utf8"));
    change(config);
    writeFileSync(file, JSON.stringify(config));
  };
  const recallSetting = "engine.recall.contextWeighting.recall";
  /** Starts the core of this home, with the bot token a user has to give anew after a restore. */
  const open = async (root: string, prepare?: () => Promise<void>) => {
    telegram.reset();
    const core = await start(root);
    const secret = await call(root, ["secret", "set", "channels.telegram.botToken"], FAKE_TELEGRAM_TOKEN);
    assert.equal(secret.code, 0, secret.stdout + secret.stderr);
    await prepare?.();
    await waitFor("the Telegram channel", () => telegram.callsOf("getUpdates").length > 0, 20_000);
    return core;
  };
  /** Recall as the core is asked for it by a caller who proves nothing. */
  const unproved = async (core: Awaited<ReturnType<typeof start>>) => {
    const local = await connect({ address: core.address, token: core.token, expectedServerPid: process.pid });
    try {
      await local.call("memory.recall", { agentId: AGENT, caller: { channel: "cli", accountId: "no\u0007name", userId: String(ANN) }, query: "What do you know?" });
    } catch (error) { return error as { reason?: string; message: string }; } finally { await local.close(); }
    return assert.fail("an unproved chat is refused");
  };
  const closedInTheCli = async (root: string) => {
    for (const args of [["list"], ["list", "--topic", "key"], ["show", CARDS[0]!.id]]) {
      const refused = await refusal(root, "memory", args[0]!, "--agent", AGENT, ...args.slice(1));
      assert.equal(refused.reason, CLOSED);
      assert.match(refused.message, /a plugin wrote/, "a sentence, not the code alone");
    }
  };

  // The commands in the order of docs/import.md 10.8, with nothing running.
  const command = await pluginInstallation(join(source, "plugin"), AGENT, CARDS, [FORGOTTEN.id], [REMOVED.id]);
  const said = await call(h, [...command, "--apply"]);
  assert.equal(said.code, 0, said.stdout + said.stderr);
  assert.match(said.stdout, /import deletions --apply[^]*chat-account set[^]*contextWeighting\.recall imported/, "the next steps");
  const verify = async () => (await call(h, ["import", "verify", "--store", join(h, "state/lancedb")])).stdout;
  assert.match(await verify(), /NOT taken over[^]*import deletions --apply[^]*NOT take over:\n    tombstones/);
  const deletions = await run(h, "import", "deletions", "--apply");
  assert.equal(deletions.forgotten, 1, JSON.stringify(deletions));
  assert.equal(deletions.removed.cards, 1, JSON.stringify(deletions));
  const verified = await verify();
  assert.match(verified, /: taken over[^]*contextWeighting\.recall imported[^]*NOT take over:\n    proposals/);
  assert.doesNotMatch(verified, /import deletions/);
  assert.match((await refusal(h, "config", "set", recallSetting, "imported", "--yes")).message, /only the Rust engine/);
  await run(h, "memory", "chat-account", "set", "--name", "main-bot", "--bot", String(BOT), "--apply");
  await set(h, "engine.implementation", "rust");
  assert.match((await refusal(h, "config", "set", recallSetting, "improted", "--yes")).message, /one of shadow, active, imported/);
  await set(h, recallSetting, "imported");
  // What a user has set up anyway, and what only this test needs.
  edit(h, (config) => {
    config.channels.telegram = { ...config.channels.telegram, enabled: true, tokenSecret: "channels.telegram.botToken",
      allowlist: ALLOWED, botId: BOT, botUsername: "testbot" };
    config.engine.duplicateThreshold = 1.01;
    config.secrets.fileFallback.enabled = true;
    if (CI_RECALL_HARD_MS !== null) Object.assign(config.core.recall, { hardBudgetMs: CI_RECALL_HARD_MS, softBudgetMs: CI_RECALL_HARD_MS });
  });

  const core = await open(h, async () => {
    for (const [name, id] of [["Ann", ANN], ["Ben", BEN]] as const) {
      const person = await run(h, "user", "add", name);
      await run(h, "user", "link", person.id, "--channel", "telegram", "--account", String(BOT), "--user-id", String(id));
    }
  });
  const answers = [await asked(ANN), await asked(BEN)].map(cards);
  assert.deepEqual(answers, [of(ANN), of(BEN)]);
  assert.equal(await asked(ANN, GROUP), "", "a group gets nothing from memory");
  // Who is linked to nobody is told so, and nothing is asked for them.
  telegram.push(message(STRANGER, STRANGER, "What do you know?"));
  await waitFor("the notice", () => telegram.callsOf("sendMessage").some((sent) => String(sent.body.chat_id) === String(STRANGER) && /not paired/.test(String(sent.body.text))), 20_000);
  const refused = await unproved(core);
  assert.equal(refused.reason, CLOSED);
  assert.match(refused.message, /a plugin wrote/);
  await closedInTheCli(h);
  // The terminal is a direct chat of its own, in which none of the cards was made.
  assert.deepEqual(cards(JSON.stringify(await run(h, "memory", "recall", "--agent", AGENT, "What do you know?"))), []);

  const archive = join(source, "backup.tar.gz");
  await run(h, "backup", "create", "--out", archive);
  const keys = ["approvals.chain-key.v1", "approvals.signing-key.v1"];
  const values = await Promise.all(keys.map(async (name) => {
    const { code, stdout, stderr } = await call(h, ["secret", "get", name, "--reveal"]);
    assert.equal(code, 0, name + stderr);
    return stdout;
  }));
  await stop!();
  // Nothing is to be set again, and what no archive has is named with the command that gives it.
  const restored = await call(other, ["backup", "restore", "--yes", archive]);
  assert.equal(restored.code, 0, restored.stderr);
  assert.doesNotMatch(restored.stderr, /config set|Re-enter secret/);
  for (const name of ["channels.telegram.botToken", ...keys]) assert.ok(restored.stderr.includes(name), restored.stderr);
  // It starts as it is. The keys that prove the approvals count from the next start on.
  await open(other, async () => {
    for (const [at, name] of keys.entries()) assert.equal((await call(other, ["secret", "set", name], values[at])).code, 0, name);
  });
  await stop!();
  await open(other);
  assert.equal((await call(other, ["approval", "verify"])).code, 0, "the approvals are proved again");
  assert.deepEqual([await asked(ANN), await asked(BEN)].map(cards), answers, "the same answers in another home");
  await closedInTheCli(other);
  await stop!();

  // Back: the lock is shut again, in a direct chat as well.
  await set(other, recallSetting, "shadow");
  await open(other);
  assert.equal(await asked(ANN), "");
  assert.equal((await refusal(other, "memory", "recall", "--agent", AGENT, "What do you know?")).reason, CLOSED);
});
