import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { beyondFloor, compareFixtureRuns, diffPath, diffPlace, g1Floor, G1_ENDS_SESSION, G1_EXCLUDED, G1_EXPECTED, G1_EXPECTED_AT, G1_UNSTABLE_AT, methodFixtures, sendFixtures, withoutExpected, withoutUnstable } from "./p4-10-parity.ts";

describe("G1 checks the owner response to the private shadow method", () => {
  const method = "bridge.shadow.compare";
  const id = method + "#104";
  const missing = { code: -32601, message: "method not found: bridge.shadow.compare",
    data: { error: "E_INTERNAL", reason: "method-not-found" } };
  const denied = { code: -32000, message: "bridge methods are for the legacy core only",
    data: { error: "E_DENIED", reason: "bridge-principal" } };
  const run = (reply: object) => ({ unanswered: [], lines: [
    { seq: 1, conn: 0, dir: "in" as const, msg: { jsonrpc: "2.0", id, method, params: {} } },
    { seq: 2, conn: 0, dir: "out" as const, msg: { jsonrpc: "2.0", id, ...reply } },
  ] });
  const ts = run({ error: missing }), rust = run({ error: denied });

  it("keeps the differences visible when the control violates the contract or drops a reply", () => {
    const diffs = ["conn 0, response to #2 core.status: $.result.x: expected 1, got 2"];
    const control = { ...compareFixtureRuns(ts, ts, ["ts", "ts"]), diffs };
    assert.deepEqual(g1Floor(diffs, control).beyondFloor, []);
    for (const failed of [
      { ...control, unanswered: ["ts: core.status#2"] },
      { ...control, contractFailures: ["ts: unexpected owner reply for " + method] },
    ]) {
      const result = g1Floor(diffs, failed);
      assert.deepEqual(result.beyondFloor, diffs);
      assert.deepEqual(result.controlUnanswered, failed.unanswered);
      assert.deepEqual(result.controlContractFailures, failed.contractFailures);
    }
  });

  it("checks raw replies through connection close even when waitFor returns the first refusal", async () => {
    const fixtures: Array<[string, string, object]> = [[method, method, {}], ["core.auth", "core.auth", {}], ["core.status", "core.status", {}]];
    const collect = (error: typeof missing, duplicate = false) => sendFixtures(fixtures, async () => {
      const received: any[] = [];
      return {
        received,
        send(frame: any) {
          received.push({ jsonrpc: "2.0", id: frame.id, ...(frame.method === method ? { error } : { result: {} }) });
        },
        waitFor: async pick => received.find(pick),
        async close() {
          if (duplicate && received.some(f => f.id === method + "#1")) {
            received.push({ jsonrpc: "2.0", id: method + "#1", result: {} });
          }
        },
      };
    }, "fixture");
    const first = await collect(missing);
    const single = compareFixtureRuns(first, await collect(denied), ["ts", "rust"]);
    assert.equal(single.shadowExpected.length, 4);
    assert.deepEqual(single.contractFailures, []);
    const doubled = compareFixtureRuns(first, await collect(denied, true), ["ts", "rust"]);
    assert.equal(doubled.contractFailures.length, 1);
    assert.deepEqual(doubled.shadowExpected, []);
  });

  it("reports only the exact method-not-found and bridge-principal pair separately", () => {
    assert.equal(methodFixtures().filter(([, name]) => name === method && !G1_EXCLUDED[name]).length, 1);
    const pair = compareFixtureRuns(ts, rust, ["ts", "rust"]);
    assert.equal(pair.diffs.length, 4);
    assert.deepEqual(pair.shadowExpected, pair.diffs);
    assert.deepEqual(pair.contractFailures, []);
    assert.deepEqual(compareFixtureRuns(ts, ts, ["ts", "ts"]).contractFailures, []);
    assert.deepEqual(withoutExpected(pair.diffs), pair.diffs, "no method-wide exemption");
  });

  it("fails on mismatched or equally wrong responses, including wrong reasons and extra fields", () => {
    for (const reply of [
      { result: {} }, { error: missing }, { error: { ...denied, message: "other" } },
      { error: { ...denied, data: { ...denied.data, reason: "other" } } },
      { error: { ...denied, code: -32601 } }, { error: denied, result: {} },
    ]) {
      const pair = compareFixtureRuns(ts, run(reply), ["ts", "rust"]);
      assert.equal(pair.contractFailures.length, 1);
      assert.deepEqual(pair.shadowExpected, []);
      assert.equal(pair.passed, false);
    }
    const equal = compareFixtureRuns(rust, rust, ["ts", "rust"]);
    assert.equal(equal.passed, false);
    assert.equal(equal.contractFailures.length, 1);
    const success = run({ result: {} });
    assert.equal(compareFixtureRuns(success, success, ["ts", "rust"]).contractFailures.length, 2);
    assert.equal(compareFixtureRuns(ts, { lines: [], unanswered: [] }, ["ts", "rust"]).contractFailures.length, 1);
    const duplicate = { ...rust, lines: [...rust.lines, rust.lines[1]!] };
    assert.equal(compareFixtureRuns(ts, duplicate, ["ts", "rust"]).contractFailures.length, 1);
  });
});

describe("the noise floor of P4-10's comparison", () => {
  it("names where a difference is, without its values", () => {
    assert.equal(diffPath('conn 0, response to #3 memory.recall: $.result.blocks[2].text: expected "a", got "b"'), "conn 0, response to #3 memory.recall: $.result.blocks[2].text");
    assert.equal(diffPath("conn 1, response to #2 x.y: $.result.z: missing, expected 1"), "conn 1, response to #2 x.y: $.result.z");
    assert.equal(diffPath('conn 0, notification a.b: $.params.q: unexpected, got "x\ny"'), "conn 0, notification a.b: $.params.q");
  });

  it("keeps only the front door's differences at a place where two stock cores agree", () => {
    const control = ['conn 0, response to #3 memory.recall: $.result.text: expected "a", got "b"'];
    const frontDoor = ['conn 0, response to #3 memory.recall: $.result.text: expected "c", got "d"', "conn 0, response to #4 core.status: $.result.process: expected 1, got 2"];
    assert.deepEqual(beyondFloor(frontDoor, control), ["conn 0, response to #4 core.status: $.result.process: expected 1, got 2"]);
    assert.deepEqual(beyondFloor([], control), []);
  });

  it("sets aside only the methods G1 expects to differ, each with its reason", () => {
    assert.ok(G1_EXPECTED["bridge.hello"]?.includes("bridge"));
    const diffs = ["conn 0, response to #bridge.hello#93 bridge.hello: $.error.code: expected -32601, got -32000", "conn 0, response to #core.status#94 core.status: $.result.rpc: expected 1, got 2"];
    assert.deepEqual(withoutExpected(diffs), ["conn 0, response to #core.status#94 core.status: $.result.rpc: expected 1, got 2"]);
  });

  it("names method and path of a difference in a response, and nothing for any other difference", () => {
    assert.deepEqual(diffPlace("conn 0, response to #logs.query#296 logs.query: $.result.scanned.bytes: expected 67944, got 67970"), { method: "logs.query", path: "$.result.scanned.bytes" });
    assert.equal(diffPlace('conn 0, notification a.b: $.params.q: unexpected, got "x"'), undefined);
  });

  it("sets aside a place that differs by design, and only that place of its method", () => {
    assert.ok(G1_EXPECTED_AT.every((p) => p.why.length > 40), "every place carries its reason");
    const size = "conn 0, response to #logs.query#296 logs.query: $.result.scanned.bytes: expected 67944, got 67970";
    const files = "conn 0, response to #logs.query#296 logs.query: $.result.scanned.files: expected 2, got 3";
    const other = "conn 0, response to #x.y#3 x.y: $.result.scanned.bytes: expected 1, got 2";
    assert.deepEqual(withoutExpected([size, files, other]), [files, other]);
  });

  it("sets aside the byte counts that move between two runs of one core, and nothing next to them", () => {
    assert.ok(G1_UNSTABLE_AT.every((p) => p.why.length > 40), "every place carries its reason");
    const manifest = "conn 0, response to #admin.backup.snapshot#14 admin.backup.snapshot: $.result.files[28].bytes: expected 6513, got 6512";
    const plan = ["sourceBytes", "targetBytes", "requiredFreeBytes", "freeBytes"].map((k) => `conn 0, response to #admin.reembed.plan#57 admin.reembed.plan: $.result.plan.${k}: expected 33940, got 33937`);
    const kept = [
      'conn 0, response to #admin.backup.snapshot#14 admin.backup.snapshot: $.result.files[28].path: expected "a", got "b"',
      "conn 0, response to #admin.backup.snapshot#14 admin.backup.snapshot: $.result.files: expected 30 items, got 31",
      "conn 0, response to #admin.reembed.plan#57 admin.reembed.plan: $.result.plan.rows: expected 15, got 16",
      "conn 0, response to #admin.backup.verify#15 admin.backup.verify: $.result.files[28].bytes: expected 1, got 2",
    ];
    assert.deepEqual(withoutUnstable([manifest, ...plan, ...kept]), kept);
  });
});

describe("G1's bookkeeping of fixtures without a response (task review L7)", () => {
  /** A fake connection: `core.auth` and every fixture are answered, except those named in `lost`, whose wait rejects
   *  (a timeout or a dropped connection: the raw client rejects either way). */
  function fakeConnect(lost: readonly string[]) {
    let connections = 0;
    const connect = async () => {
      connections++;
      return {
        received: [],
        send: () => {},
        waitFor: async (_pick: (f: any) => boolean, what: string) => {
          if (lost.includes(what)) throw new Error(`timed out after 10 ms waiting for ${what}`);
          return { jsonrpc: "2.0", id: what === "core.auth" ? 0 : what, result: { ok: true } };
        },
        close: async () => {},
      };
    };
    return { connect, connections: () => connections };
  }
  const fixtures: Array<[string, string, unknown]> = [["a.x", "a.x", {}], ["b.y", "b.y", {}], ["c.z", "c.z", {}]];

  it("records a fixture whose wait rejects as unanswered, reconnects, and goes on", async () => {
    const fake = fakeConnect(["b.y#2"]);
    const run = await sendFixtures(fixtures, fake.connect, "token-placeholder", 10);
    assert.deepEqual(run.unanswered, ["b.y#2"]);
    assert.equal(fake.connections(), 2, "a fresh, authenticated connection after the lost one");
    assert.equal(run.lines.filter((l) => l.dir === "in").length, 3, "every fixture is sent");
    assert.equal(run.lines.filter((l) => l.dir === "out").length, 3, "every request keeps a line, so the legs stay aligned");
  });

  it("starts a new session after a fixture that ends it by contract, so the next fixture is answered", async () => {
    assert.ok(G1_ENDS_SESSION["core.auth"]?.includes("closes the connection"));
    // The server closes the connection after its reply to the core.auth fixture: on that connection nothing answers any more.
    let connections = 0;
    const connect = async () => {
      const mine = ++connections;
      let closedByServer = false;
      return {
        received: [],
        send: () => {},
        waitFor: async (_pick: (f: any) => boolean, what: string) => {
          if (closedByServer) throw new Error(`connection ${mine} closed while waiting for ${what}`);
          if (what.startsWith("core.auth#")) { closedByServer = true; return { jsonrpc: "2.0", id: what, error: { code: -32000, message: "client not approved" } }; }
          return { jsonrpc: "2.0", id: what === "core.auth" ? 0 : what, result: { ok: true } };
        },
        close: async () => {},
      };
    };
    const run = await sendFixtures([["a.x", "a.x", {}], ["core.auth", "core.auth", { token: "fixture" }], ["core.status", "core.status", {}]], connect, "token-placeholder", 10);
    assert.deepEqual(run.unanswered, []);
    assert.equal(connections, 2);
    assert.deepEqual(run.lines.filter((l) => l.dir === "out").map((l) => (l.msg as any).result ?? "refused"), [{ ok: true }, "refused", { ok: true }]);
  });

  it("never counts fixtures both legs left unanswered as parity: they fail G1 and are counted", async () => {
    const ts = await sendFixtures(fixtures, fakeConnect(["b.y#2"]).connect, "token-placeholder", 10);
    const rust = await sendFixtures(fixtures, fakeConnect(["b.y#2", "c.z#3"]).connect, "token-placeholder", 10);
    const g = compareFixtureRuns(ts, rust, ["ts", "rust"]);
    assert.deepEqual(g.unanswered, ["ts: b.y#2", "rust: b.y#2", "rust: c.z#3"]);
    assert.equal(g.sent, 3);
    assert.ok(!g.passed, "unanswered fixtures fail G1 even where the transcripts compare equal");
    const clean = compareFixtureRuns(
      await sendFixtures(fixtures, fakeConnect([]).connect, "token-placeholder", 10),
      await sendFixtures(fixtures, fakeConnect([]).connect, "token-placeholder", 10),
      ["ts", "rust"],
    );
    assert.deepEqual(clean.unanswered, []);
    assert.deepEqual(clean.diffs, []);
    assert.ok(clean.passed);
  });
});
