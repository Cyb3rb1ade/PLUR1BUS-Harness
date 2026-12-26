// Real-Core archive policy keeps API accounts opt-in and preserves destination credentials when they were omitted.
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { gunzipSync, gzipSync } from "node:zlib";
import { BIN, CI_RECALL_HARD_MS, ENGINE_IMPL, REAL, cli, coreEnv, engineBin, home, logWarnings, selectEngineIn, startCore, stopCore, waitFor, type RunningCore } from "./helpers.ts";
import { defaults, validate } from "../../packages/config-schema/src/index.ts";
import { AccountStore } from "../../packages/api/src/account-store.ts";
import { createMediaOutputStore, MEDIA_OUTPUT_RETENTION_MS } from "../../packages/core/src/media-output-store.ts";
import type { ImageRequest } from "../../packages/media/src/index.ts";

const QUERIES = ["when is the roadmap review", "quarterly budget draft", "harbour tour"];
const FACTS = [
  "Please remember that the roadmap review is on Thursday at ten.",
  "Please remember that the quarterly budget draft is due in March.",
  "Please remember that the harbour tour starts at noon on Saturday.",
];

describe("M8 — backup and restore against a real core", () => {
  it("ordinary backups omit API accounts by default, preserve destination accounts, and restore an explicit opt-in", { timeout: 120_000 }, async () => {
    const h = home(), ordinary = join(h, "ordinary.tar.gz"), inclusive = join(h, "inclusive.tar.gz");
    const accountPath = join(h, "state", "api", "accounts.db");
    const sourceHash = randomBytes(32).toString("hex"), destinationHash = randomBytes(32).toString("hex");
    let core: RunningCore | undefined;
    const passwordHash = (): unknown => {
      const db = new DatabaseSync(accountPath, { readOnly: true });
      try { return db.prepare("SELECT password_hash FROM accounts WHERE person_id=?").get("backup-person")?.password_hash; }
      finally { db.close(); }
    };
    try {
      writeFileSync(join(h, "config.json"), JSON.stringify(defaults()));
      const accounts = new AccountStore({ path: accountPath, resolve: async () => null });
      try {
        await accounts.createPending("backup-person", "backup-person", sourceHash);
        await accounts.activate("backup-person");
      } finally { accounts.close(); }
      const publicDb = new DatabaseSync(join(h, "state", "public.sqlite"));
      try { publicDb.exec("CREATE TABLE public_control(value TEXT); INSERT INTO public_control VALUES ('public-value')"); }
      finally { publicDb.close(); }
      core = await startCore(h);
      const omitted = cli(h, ["backup", "create", "--out", ordinary]);
      assert.ok(!omitted.units.includes("state/api/accounts.db"));
      assert.ok(omitted.units.includes("state/public.sqlite"), "an unrelated database stays selected");
      const plain = gunzipSync(readFileSync(ordinary));
      assert.ok(!plain.includes(sourceHash), "the ordinary archive must omit API credential bytes");
      assert.ok(!plain.includes("data/sqlite/api/accounts.db"), "the account file must not be a tar entry");
      assert.ok(!cli(h, ["backup", "verify", ordinary]).units.includes("state/api/accounts.db"));
      const included = cli(h, ["backup", "create", "--out", inclusive, "--include-api-accounts"]);
      assert.ok(included.units.includes("state/api/accounts.db"));
      assert.ok(gunzipSync(readFileSync(inclusive)).includes(sourceHash));
      await stopCore(core); core = undefined;
      const destination = new AccountStore({ path: accountPath, resolve: async () => null });
      try { await destination.updatePasswordHash("backup-person", destinationHash); }
      finally { destination.close(); }
      const dry = cli(h, ["backup", "restore", "--dry-run", ordinary]);
      assert.ok(!dry.units.some((unit: { target: string }) => unit.target === "state/api/accounts.db"));
      assert.ok(!dry.removed.includes("state/api/accounts.db"));
      assert.equal(passwordHash(), destinationHash);
      assert.equal(cli(h, ["backup", "restore", "--yes", ordinary]).applied, true);
      assert.equal(passwordHash(), destinationHash, "omission preserves the destination account");
      assert.equal(cli(h, ["backup", "restore", "--yes", inclusive]).applied, true);
      assert.equal(passwordHash(), sourceHash, "opt-in restores the backed-up account");
    } finally {
      if (core) await stopCore(core);
      rmSync(h, { recursive: true, force: true });
    }
  });
  it("ordinary URL credential placeholders survive create → restore → TS validation", { timeout: 120_000 }, async () => {
    const h = home(), archive = join(h, "credential-snapshot.tar.gz");
    let core: RunningCore | undefined;
    const canary = randomBytes(32).toString("hex"), reference = "voice-elevenlabs-key";
    const config = defaults();
    config.voice.providers.elevenlabs.baseUrl = `https://user:${canary}@provider.example/public/path?token=${canary}#auth=${canary}`;
    config.voice.providers.elevenlabs.apiKeyRef = reference;
    writeFileSync(join(h, "config.json"), JSON.stringify(config));
    assert.ok(validate(config).ok);
    try {
      core = await startCore(h);
      const created = cli(h, ["backup", "create", "--out", archive]);
      assert.equal(created.schema, "backup.create/1");
      const raw = gunzipSync(readFileSync(archive));
      assert.ok(!raw.includes(canary), "a literal URL credential entered the archive");
      assert.ok(raw.includes(reference), "the reference name must survive byte-for-byte");
      await stopCore(core); core = undefined;
      writeFileSync(join(h, "config.json"), JSON.stringify(defaults()));
      assert.equal(cli(h, ["backup", "restore", "--yes", archive]).applied, true);
      const restored = JSON.parse(readFileSync(join(h, "config.json"), "utf8"));
      assert.equal(restored.voice.providers.elevenlabs.baseUrl,
        "https://REDACTED@provider.example/public/path?token=REDACTED#auth=REDACTED");
      assert.equal(restored.voice.providers.elevenlabs.apiKeyRef, reference);
      assert.ok(validate(restored).ok, "the real restored config must satisfy the TS URI validator");
    } finally {
      if (core) await stopCore(core);
      rmSync(h, { recursive: true, force: true });
    }
  });
  // The media are written by the store the core uses, so a change of its files that the backup does not know shows here.
  it("images and attachments move to another home, where the core reads them and removes the old ones", { timeout: 180_000 }, async () => {
    const h = home(), other = home(), archive = join(h, "media.tar.gz");
    let core: RunningCore | undefined;
    const png = Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), randomBytes(64)]);
    const wav = Buffer.alloc(64); wav.write("RIFF", 0); wav.writeUInt32LE(56, 4); wav.write("WAVE", 8);
    const outputs = (at: string): string[] => cli(at, ["media", "outputs"]).outputs.map((o: { id: string }) => o.id).sort();
    try {
      cli(h, ["agent", "create", "bernd"]);
      core = await startCore(h);
      const store = createMediaOutputStore(h);
      const owner = (id: string) => {
        mkdirSync(join(h, "media", "owners"), { recursive: true });
        writeFileSync(join(h, "media", "owners", `${id}.json`), JSON.stringify({ agentId: "bernd", userId: "local", connectionId: "" }));
      };
      for (const id of ["fresh", "old"]) {
        await store.put(id, { prompt: "a forest", n: 1 } as ImageRequest, { files: [{ bytes: png, format: "png" }], metadata: { adapter: "test", model: "test", durationMs: 1 } });
        owner(id);
      }
      mkdirSync(join(h, "data", "ext", "notes"), { recursive: true });
      writeFileSync(join(h, "data", "ext", "notes", "own.txt"), "text");
      const sent = (await store.putUploaded({ kind: "audio", mimeType: "audio/wav", data: wav })).manifest.id;
      owner(sent);
      const manifest = join(h, "media", "outputs", "old", "manifest.json");
      writeFileSync(manifest, JSON.stringify({ ...JSON.parse(readFileSync(manifest, "utf8")), createdAt: Date.now() - MEDIA_OUTPUT_RETENTION_MS - 1000 }));

      const without = cli(h, ["backup", "create", "--no-media", "--out", join(h, "without.tar.gz")]);
      assert.deepEqual([without.media.state, without.media.items, without.units.includes("media")], ["left-out", 3, false]);
      const created = cli(h, ["backup", "create", "--out", archive]);
      assert.deepEqual([created.media.state, created.media.items, created.media.gone, created.media.unreadable], ["included", 3, 0, 0]);
      assert.deepEqual([created.extensionData.state, created.extensionData.files], ["included", 1]);
      const verified = cli(h, ["backup", "verify", archive]);
      assert.deepEqual([verified.media, verified.extensionData], ["included", "included"]);
      assert.deepEqual(outputs(h), ["fresh", "old"], "a backup changes nothing in the home");
      await stopCore(core); core = undefined;

      assert.equal(cli(other, ["backup", "restore", "--yes", archive]).applied, true);
      assert.ok(existsSync(join(other, "media", "outputs", "old", "0.png")));
      assert.equal(readFileSync(join(other, "data", "ext", "notes", "own.txt"), "utf8"), "text");
      core = await startCore(other);
      assert.deepEqual(outputs(other), ["fresh"], "the core removes what is older than 30 days");
      assert.deepEqual(readFileSync(join(other, "media", "outputs", "fresh", "0.png")), png);
      const upload = await createMediaOutputStore(other).getUploaded(sent);
      assert.deepEqual(readFileSync(upload!.file), wav);
    } finally {
      if (core) await stopCore(core);
      for (const dir of [h, other]) rmSync(dir, { recursive: true, force: true });
    }
  });
  it("create → restore round trip gives identical recall; corrupt archives and failed restores change nothing", { skip: REAL && "flat embedder only", timeout: 300_000 }, async (t) => {
    const h = home();
    let core: RunningCore | undefined;
    const testEnv = (extra: NodeJS.ProcessEnv = {}) => ({ ...process.env, PLUR1BUS_ALLOW_TEST_INTERNALS: "1", ...extra });
    // The recalled memory records, in order: id and quoted text. The other blocks (temporal context, mood) depend on the
    // clock and on per-session recall state, not on what the store holds.
    const recallAll = () => QUERIES.map((q) => {
      const r = cli(h, ["memory", "recall", "--agent", "bernd", q]);
      assert.equal(r.degraded, null, JSON.stringify(r));
      const text = r.blocks.map((b: any) => b.text as string).join("\n");
      return [...text.matchAll(/<memory-record [^>]*\bid="([^"]+)"[^>]*><quoted-evidence>([^<]*)<\/quoted-evidence>/g)].map((m) => ({ id: m[1], text: m[2] }));
    });
    const ids = () => cli(h, ["memory", "list", "--agent", "bernd"]).items.map((i: any) => i.id as string).sort();
    const archive = join(h, "snap.tar.gz");
    try {
      cli(h, ["agent", "create", "bernd"]);
      cli(h, ["config", "set", "engine.duplicateThreshold", "1.01", "--yes"]);
      allowSlowRecall(h);
      core = await startCore(h);
      for (const f of FACTS) assert.equal(cli(h, ["memory", "add", "--agent", "bernd", "--session", "s1", f]).stored, 1);
      const recallBefore = recallAll();
      const idsBefore = ids();
      assert.equal(idsBefore.length, 3);
      assert.ok(recallBefore.every((records) => records.length > 0), `every query recalls memories: ${JSON.stringify(recallBefore)}`);

      // ── create (core running)
      const created = cli(h, ["backup", "create", "--out", archive]);
      assert.equal(created.schema, "backup.create/1");
      assert.equal(created.path, archive);
      assert.ok(created.files > 0 && created.units.includes("state/lancedb") && created.units.includes("config.json"), JSON.stringify(created));
      assert.equal(created.secrets.included, false);
      if (process.platform !== "win32") assert.equal(statSync(archive).mode & 0o077, 0, "the archive is private");
      assert.deepEqual(readdirOrEmpty(join(h, "state", "backup-staging")), [], "staging is removed");
      // No secret in the archive: the core's token (run/core.token) is nowhere in the decompressed bytes, and no run/ entry.
      const token = readFileSync(join(h, "run", "core.token"), "utf8").trim();
      const raw = gunzipSync(readFileSync(archive));
      assert.ok(token.length >= 16 && !raw.includes(token), "the token must not be archived");
      assert.ok(!raw.includes("run/core.token"), "no run/ entry");
      const verified = cli(h, ["backup", "verify", archive]);
      assert.equal(verified.schema, "backup.verify/1");
      assert.equal(verified.ok, true);

      // ── mutate: more memories, a forgotten one, another agent
      cli(h, ["memory", "add", "--agent", "bernd", "--session", "s1", "Please remember that the offsite is in June."]);
      cli(h, ["memory", "forget", "--agent", "bernd", "--yes", idsBefore[0]!]);
      cli(h, ["agent", "create", "anna"]);
      assert.notDeepEqual(ids(), idsBefore);

      // ── a running core refuses the restore and nothing changes
      const refused = cli(h, ["backup", "restore", "--yes", archive], { allowFail: true });
      assert.equal(refused.exit, 3, JSON.stringify(refused));
      assert.equal(JSON.parse(refused.stdout).reason, "core-running");
      await stopCore(core); core = undefined;

      // ── corrupt archives: verify and restore refuse, the state stays
      const flipped = join(h, "flipped.tar.gz"); const cut = join(h, "cut.tar.gz");
      const bytes = readFileSync(archive);
      const bad = Buffer.from(bytes); bad[Math.floor(bad.length / 2)]! ^= 0xff;
      writeFileSync(flipped, bad); writeFileSync(cut, bytes.subarray(0, bytes.length - 100));
      for (const f of [flipped, cut]) {
        assert.equal(cli(h, ["backup", "verify", f], { allowFail: true }).exit, 2, f); // E_INVALID_PARAMS (docs/errors.md exit table)
        assert.equal(cli(h, ["backup", "restore", "--yes", f], { allowFail: true }).exit, 2, f);
      }

      // ── a failed restore leaves the current (mutated) state: start a core and see the mutation, then stop it again
      const failed = cli(h, ["backup", "restore", "--yes", archive], { allowFail: true, env: testEnv({ PLUR1BUS_TEST_BACKUP_FAIL_AT: "swap-after:1" }) });
      assert.equal(failed.exit, 1, JSON.stringify(failed));
      assert.equal(JSON.parse(failed.stdout).reason, "restore-failed");
      core = await startCore(h);
      assert.equal(ids().length, 3, "the failed restore left the mutated store (3 = 3 + 1 added − 1 forgotten)");
      assert.ok(JSON.stringify(cli(h, ["agent", "list"])).includes("anna"), "anna still exists");
      await stopCore(core); core = undefined;

      // ── the restore
      const dry = cli(h, ["backup", "restore", "--dry-run", archive]);
      assert.equal(dry.dryRun, true);
      const restored = cli(h, ["backup", "restore", "--yes", archive]);
      assert.equal(restored.applied, true, JSON.stringify(restored));
      assert.ok(existsSync(restored.preRestore), "the replaced state is kept");
      core = await startCore(h);
      // KNOWN GAP (docs/ops/backup-restore.md): `idsBefore[0]` was forgotten after the backup and is active again in the restored
      // rows, which is what this asserts while the pinned engine has no lib/tombstone-reapply.js (the core then keeps
      // state/.restore-reapply-tombstones and warns). With an engine that has it, the start re-applies the committed
      // tombstone and the forgotten memory must stay gone: flip this assertion (and the recall one) when the pin moves; the
      // tripwire in packages/core/test/restore-reapply.test.ts turns red at that point.
      assert.ok(existsSync(join(h, "state", ".restore-reapply-tombstones")) || !ids().includes(idsBefore[0]!), "a restore leaves the re-apply marker unless the engine already settled it");
      if (ENGINE_IMPL === "rust") {
        assert.ok(!existsSync(join(h, "state", ".restore-reapply-tombstones")), "the native engine settled the restore before readiness");
      }
      const forgotten = ENGINE_IMPL === "rust" ? idsBefore[0]! : null;
      assert.deepEqual(ids(), idsBefore.filter((id: string) => id !== forgotten), "the same memories");
      assert.deepEqual(recallAll(), recallBefore.map((records) => records.filter((r) => r.id !== forgotten)), "identical recall results");
      assert.ok(!JSON.stringify(cli(h, ["agent", "list"])).includes("anna"), "the agent created after the backup is gone");
      t.diagnostic(`restored ${created.files} files; recall identical for ${QUERIES.length} queries`);
    } finally {
      if (core) await stopCore(core);
      rmSync(h, { recursive: true, force: true });
    }
  });
  // The engine files cards, shared pools and the knowledge file of a person under the workspace key of the agent, which is the
  // directory it first worked in. A restore elsewhere has to bring that key along, or what is filed under it is lost.
  for (const mode of [null, "active"]) it(`a restore into an empty home elsewhere keeps the workspace key, its note and a person's knowledge file${mode ? `, with the origin check ${mode}` : ""}`, {
    skip: ENGINE_IMPL !== "rust" || REAL, timeout: 300_000,
  }, async () => {
    const h = home(), other = home(), third = home(), archive = join(other, "snap.tar.gz");
    const store = (root: string, ...path: string[]) => join(root, "state", "lancedb", ...path);
    const keyFile = ["control", "workspace-keys.json"], note = ["_workspace-keys", "bernd.json"];
    const persons = (root: string) => Object.fromEntries(readdirOrEmpty(store(root, "_knowledge")).sort()
      .map((key) => [key, readFileSync(store(root, "_knowledge", key, "KNOWLEDGE.md"), "utf8")]));
    const recalled = (root: string, query: string): string => {
      const r = cli(root, ["memory", "recall", "--agent", "bernd", query]);
      assert.equal(r.degraded, null, JSON.stringify(r));
      return r.blocks.map((b: any) => b.text as string).join("\n");
    };
    const cards = (text: string) => [...text.matchAll(/\bid="([^"]+)"[^>]*><quoted-evidence>([^<]*)</g)].map((m) => `${m[1]} ${m[2]}`);
    const ids = (root: string) => cli(root, ["memory", "list", "--agent", "bernd"]).items.map((i: any) => i.id as string).sort();
    let core: RunningCore | undefined;
    try {
      cli(h, ["agent", "create", "bernd"]);
      selectEngineIn(h);
      allowSlowRecall(h);
      const config = JSON.parse(readFileSync(join(h, "config.json"), "utf8"));
      config.engine = { ...config.engine, duplicateThreshold: 1.01, ...(mode ? { recall: { ...config.engine.recall, contextWeighting: { mode } } } : {}) };
      writeFileSync(join(h, "config.json"), JSON.stringify(config));
      core = await startCore(h);
      for (const f of FACTS) assert.equal(cli(h, ["memory", "add", "--agent", "bernd", "--session", "s1", f]).stored, 1);
      await waitFor("the workspace key to be written down", () => existsSync(store(h, ...note)), 20_000);
      const [card] = cli(h, ["memory", "list", "--agent", "bernd"]).items;
      const { text } = cli(h, ["memory", "show", "--agent", "bernd", card.id]).card;
      assert.ok(FACTS.includes(text), text);
      await stopCore(core); core = undefined;

      // A copy as a dream wrote it before the origin check, moved to the file of its person.
      const digest = createHash("sha256").update(`bernd\0${card.id}\0${text}`).digest("hex");
      const memory = join(h, "agents", "bernd", "workspace", "memory");
      mkdirSync(memory, { recursive: true });
      writeFileSync(join(memory, "KNOWLEDGE.md"), `# Knowledge\n\n<!-- plur1bus-promotion:${digest} -->\n## 2026-01-13 · ${card.id}\n\n> ${text}\n`);
      const moved = JSON.parse(execFileSync(engineBin(), ["knowledge-to-person", "--home", h, "--apply"], { encoding: "utf8" }));
      assert.equal(moved.moved, 1, JSON.stringify(moved));
      const person = persons(h);
      assert.equal(Object.keys(person).length, 1);

      core = await startCore(h);
      const before = QUERIES.map((q) => recalled(h, q)), listed = ids(h);
      assert.ok(before.every((found) => cards(found).length > 0), JSON.stringify(before));
      assert.ok(before.some((found) => found.includes(`· ${card.id}`)), `recall reads the file of the person: ${JSON.stringify(before)}`);
      cli(h, ["backup", "create", "--out", archive]);
      const files = [keyFile, note].map((path) => readFileSync(store(h, ...path), "utf8"));
      await stopCore(core); core = undefined;
      // Nothing of the old place is left to help.
      rmSync(h, { recursive: true, force: true });

      assert.equal(cli(other, ["backup", "restore", "--yes", archive]).applied, true);
      assert.deepEqual([keyFile, note].map((path) => readFileSync(store(other, ...path), "utf8")), files);
      assert.deepEqual(persons(other), person);
      core = await startCore(other);
      assert.deepEqual(ids(other), listed, "the same cards");
      const after = QUERIES.map((q) => recalled(other, q));
      assert.deepEqual(after.map(cards), before.map(cards), "the same recall");
      assert.deepEqual(after.map((found) => found.includes(`· ${card.id}`)), before.map((found) => found.includes(`· ${card.id}`)), "and the same copy from the file of the person");
      assert.equal(cli(other, ["memory", "add", "--agent", "bernd", "--session", "s2", "Please remember that the offsite is in June."]).stored, 1);
      assert.deepEqual([keyFile, note].map((path) => readFileSync(store(other, ...path), "utf8")), files, "the agent keeps its key");
      assert.ok(!logWarnings(other).some((line) => line.includes("workspace-keys")), logWarnings(other).join("\n"));

      // An archive of a version that did not write the key down: the restore names the command, and that is all it takes.
      const lost = ids(other), found = QUERIES.map((q) => cards(recalled(other, q)));
      await stopCore(core); core = undefined;
      rmSync(store(other, "control"), { recursive: true, force: true });
      rmSync(store(other, "_workspace-keys"), { recursive: true, force: true });
      core = await startCore(other);
      const keyless = join(third, "keyless.tar.gz");
      cli(other, ["backup", "create", "--out", keyless]);
      await stopCore(core); core = undefined;
      const said = spawnSync(BIN, ["--home", third, "--json", "backup", "restore", "--yes", keyless], { encoding: "utf8", env: coreEnv() });
      assert.equal(said.status, 0, said.stdout + said.stderr);
      const command = /plur1bus --home '([^']+)' memory workspace-key (set --agent bernd --key wk-[0-9a-f]{12})$/m.exec(said.stderr);
      assert.ok(command, said.stderr);
      assert.equal(command[1], third);
      assert.equal(cli(third, ["memory", "workspace-key", ...command[2]!.split(" "), "--yes"]).applied, true);
      core = await startCore(third);
      assert.deepEqual(ids(third), lost);
      assert.deepEqual(QUERIES.map((q) => cards(recalled(third, q))), found, "what was filed elsewhere is found");
    } finally {
      if (core) await stopCore(core);
      for (const root of [h, other, third]) rmSync(root, { recursive: true, force: true });
    }
  });
  // The harness schema knows none of these settings. The backup once took each for a secret and replaced it, and the engine
  // did not start after a restore, or started and kept its cards somewhere else.
  it("the settings of the engine come back as they were, and an archive that lost one says how to set it again", {
    skip: ENGINE_IMPL !== "rust" || REAL, timeout: 300_000,
  }, async () => {
    const h = home(), other = home(), later = home(), archive = join(h, "snap.tar.gz"), old = join(h, "old.tar.gz");
    const model = "provider/org/name:free", timezone = "Europe/Berlin", cron = "0 3 * * *";
    const review = { cron, timezone };
    const settings = {
      language: "de", timezone, captureChunkingMode: "geteilt", chatModels: { bernd: model },
      namespaces: { activeWriteNamespace: "garden", activeRecallNamespaces: ["garden"], legacyReadOnlyNamespaces: ["shed"] },
      recall: { scoreScale: "legacy", contextWeighting: { mode: "active" } }, neo: { mode: "augment" },
      emotion: { tier: "t1", t3: { model } }, llmRouter: { defaultModel: model, agentModels: { bernd: { merging: model } } },
      afterthought: { timezone }, styleDirective: { timezone }, dreaming: { frequency: cron, timezone },
      morningReview: review, eveningReview: review, personaVoice: { cron, timezone },
      obsidianBridge: { morningReview: review, eveningReview: review },
      skillMiner: { cron, timezone, model }, criticalPush: { model }, captureChunkingJev: { model }, schicht15: { model },
      reranker: { model, fallbackModel: model, local: { model } },
    };
    const config = (root: string) => JSON.parse(readFileSync(join(root, "config.json"), "utf8"));
    const cards = (root: string) => cli(root, ["memory", "list", "--agent", "bernd"]).items.map((i: any) => i.id as string).sort();
    // The notice goes to stderr, which `cli` keeps only of a command that fails.
    const restore = (root: string, mode: string, from: string) => {
      const r = spawnSync(BIN, ["--home", root, "--json", "backup", "restore", mode, from], { encoding: "utf8", env: coreEnv() });
      assert.equal(r.status, 0, r.stdout + r.stderr);
      return r.stderr;
    };
    let core: RunningCore | undefined;
    try {
      cli(h, ["agent", "create", "bernd"]);
      selectEngineIn(h);
      allowSlowRecall(h);
      const before = config(h);
      const space = { revision: "v2", dtype: "float32", normalization: "l2", prefixScheme: '["query: ","passage: ","mean",512]' };
      const local = { ...before.engine.embedding?.local, revision: "614241f622f53c4eeff9890bdc4f31cfecc418b3", queryPrefix: "query: ", passagePrefix: "passage: " };
      before.engine = { ...before.engine, ...settings, duplicateThreshold: 1.01, embedding: { ...before.engine.embedding, ...space, local } };
      writeFileSync(join(h, "config.json"), JSON.stringify(before));
      core = await startCore(h);
      for (const f of FACTS) assert.equal(cli(h, ["memory", "add", "--agent", "bernd", "--session", "s1", f]).stored, 1);
      // A new process, so that nothing is still being filed: a backup in that moment can fail with `unsafe-path`.
      await stopCore(core); core = undefined;
      core = await startCore(h);
      const listed = cards(h);
      assert.equal(listed.length, 3);
      cli(h, ["backup", "create", "--out", archive]);
      await stopCore(core); core = undefined;

      assert.ok(!restore(other, "--yes", archive).includes("config set"), "nothing has to be set again");
      assert.deepEqual(config(other).engine, before.engine);
      core = await startCore(other);
      assert.deepEqual(cards(other), listed, "the same cards");
      await stopCore(core); core = undefined;

      // As an earlier version wrote it: with the placeholder in the place of the namespace.
      const key = "engine.namespaces.activeWriteNamespace", placeholder = "backup-redacted-replaced-on-restore";
      before.engine.namespaces.activeWriteNamespace = placeholder;
      writeFileSync(old, withConfig(readFileSync(archive), JSON.stringify(before), [key]));
      const command = `plur1bus config set ${key} <value> --yes`;
      for (const mode of ["--dry-run", "--yes"]) {
        const notice = restore(later, mode, old);
        assert.ok(notice.includes(command) && notice.includes("DO NOT START IT BEFORE") && !notice.includes("Re-enter secret"), notice);
      }
      core = await startCore(later);
      const refused = cli(later, ["memory", "list", "--agent", "bernd"], { allowFail: true });
      assert.ok(refused.exit > 0, `the engine must not start: ${JSON.stringify(refused)}`);
      assert.ok(core.stderr().includes(`${key} still has the placeholder of a backup`), core.stderr());
      assert.ok(!readdirOrEmpty(join(later, "state", "lancedb")).includes(placeholder), "and keeps nothing under the placeholder");
      await stopCore(core); core = undefined;
      cli(later, ["config", "set", key, "garden", "--yes"]);
      core = await startCore(later);
      assert.deepEqual(cards(later), listed, "the same cards after the command from the notice");
    } finally {
      if (core) await stopCore(core);
      for (const root of [h, other, later]) rmSync(root, { recursive: true, force: true });
    }
  });
});

/** The archive with another `config.json`, and a manifest that fits it and names the `replaced` settings. */
function withConfig(archive: Buffer, config: string, replaced: string[]): Buffer {
  const tar = gunzipSync(archive), out: Buffer[] = [];
  const entry = (header: Buffer, body: Buffer) => {
    const h = Buffer.from(header);
    h.write(`${body.length.toString(8).padStart(11, "0")}\0`, 124, "latin1");
    h.write("        ", 148, "latin1");
    h.write(`${h.reduce((sum, byte) => sum + byte, 0).toString(8).padStart(6, "0")}\0 `, 148, "latin1");
    out.push(h, body, Buffer.alloc((512 - (body.length % 512)) % 512));
  };
  let at = 0, changed = 0;
  while (tar[at] !== 0) {
    const header = tar.subarray(at, at + 512), text = (from: number, to: number) => header.toString("latin1", from, to).split("\0")[0]!;
    const size = parseInt(text(124, 136).trim(), 8), body = tar.subarray(at + 512, at + 512 + size), name = text(0, 100);
    if (name === "manifest.json") {
      const manifest = JSON.parse(body.toString("utf8"));
      const file = manifest.files.find((f: { path: string }) => f.path === "config.json");
      file.bytes = Buffer.byteLength(config);
      file.sha256 = createHash("sha256").update(config).digest("hex");
      manifest.secrets.note = `${manifest.secrets.note.split("\nplur1bus.backup.config-redactions/1: ")[0]}\nplur1bus.backup.config-redactions/1: ${JSON.stringify(replaced)}`;
      entry(header, Buffer.from(JSON.stringify(manifest))); changed++;
    } else if (name === "data/config.json") { entry(header, Buffer.from(config)); changed++; }
    else out.push(tar.subarray(at, at + 512 + Math.ceil(size / 512) * 512));
    at += 512 + Math.ceil(size / 512) * 512;
  }
  assert.equal(changed, 2, "the manifest and the configuration");
  return gzipSync(Buffer.concat([...out, Buffer.alloc(1024)]));
}

/** H3-R26: a shared runner is not reference hardware. Hard first, since the soft budget may not exceed it. */
function allowSlowRecall(h: string): void {
  if (CI_RECALL_HARD_MS === null) return;
  for (const key of ["core.recall.hardBudgetMs", "core.recall.softBudgetMs"]) cli(h, ["config", "set", key, String(CI_RECALL_HARD_MS), "--yes"]);
}

function readdirOrEmpty(dir: string): string[] {
  try { return readdirSync(dir); } catch { return []; }
}
