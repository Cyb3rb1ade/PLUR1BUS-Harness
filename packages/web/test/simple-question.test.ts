// The sentence of a question (src/simple/question-text.ts) and answering it (src/simple/question-decide.ts), without a browser.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { CAPABILITIES } from "../../core/src/policy/capabilities.ts";
import { CsrfError, ForbiddenError, HttpError, RpcError, UnavailableError, type Api } from "../src/api/index.ts";
import { setApiForTests } from "../src/api/shared.ts";
import { langPref } from "../src/i18n.ts";
import type { ApprovalRecord } from "../src/pages/common/surfaces-rpc.ts";
import { decideQuestion, type DecideResult, type Decision } from "../src/simple/question-decide.ts";
import { knowsCapability, proofFor, questionText } from "../src/simple/question-text.ts";

const request = (over: Partial<ApprovalRecord> = {}): ApprovalRecord => ({
  id: "apr_1", status: "pending", capability: "shell.exec", tool: "exec.run", risk: "medium", reversible: true, principal: "local-owner",
  subject: { kind: "agent", id: "forge" }, actionHash: "0".repeat(64), requiredSurface: 2, targets: ["/srv/work/forge"], delegable: false,
  grantOptions: [{ scope: "once", requiredSurface: 2 }, { scope: "session", requiredSurface: 2 }], createdAt: "2026-12-30T06:00:00.000Z", expiresAt: "2026-12-31T06:00:00.000Z", ...over,
});
const de = (over: Partial<ApprovalRecord>, name = "Forge"): string => { langPref.value = "de"; return questionText(request(over), name).sentence; };
const facts = (over: Partial<ApprovalRecord>): string[] => questionText(request(over), "Forge").facts.map((f) => f.id);
afterEach(() => { langPref.value = "en"; setApiForTests(undefined); });

describe("the sentence of a question", () => {
  test("every capability the core can ask about has a sentence of its own", () => {
    for (const c of CAPABILITIES.values()) assert.equal(knowsCapability(c.id), c.base.inside !== "never", c.id);
  });

  test("capability and tool decide together: one capability covers different things", () => {
    assert.equal(de({ capability: "clipboard.read", tool: "clipboard.read", targets: [] }), "Forge möchte deine Zwischenablage lesen.");
    assert.equal(de({ capability: "clipboard.read", tool: "clipboard.write", targets: [] }), "Forge möchte etwas in deine Zwischenablage legen.");
    assert.equal(de({ capability: "clipboard.read", tool: "hostctl.clipboard.write", targets: [] }), "Forge möchte etwas in deine Zwischenablage legen.");
    assert.equal(de({ capability: "os.script", tool: "hostctl.notify", targets: [] }), "Forge möchte dir auf dem Rechner eine Mitteilung zeigen.");
    assert.equal(de({ capability: "net.submit", tool: "image.generate", targets: [] }), "Forge möchte ein Bild oder Video erstellen lassen.");
    assert.equal(de({ capability: "net.submit", tool: "mcp.github.create_issue", targets: [] }), "Forge möchte über eine Erweiterung etwas nach außen schicken.");
    // A folder with everything in it, for the whole session: never told as "a file".
    assert.equal(de({ capability: "fs.write", tool: "code.session.open", targets: ["/srv/work/laden"] }), "Forge möchte im Ordner „laden“ alles lesen und ändern dürfen, bis die Sitzung endet.");
    // [from, to] is one file, not two.
    assert.equal(de({ capability: "fs.write", tool: "hostctl.fs.move", targets: ["/a/alt.txt", "/a/neu.txt"] }), "Forge möchte die Datei „alt.txt“ verschieben oder umbenennen.");
    // The target of a command is where it starts; a peer is not a path.
    assert.equal(de({}), "Forge möchte einen Befehl auf dem Rechner ausführen.");
    assert.equal(de({ capability: "network.a2a", tool: "peer.a2a_http", targets: ["a2a:werkstatt"] }), "Forge möchte mit dem fremden Agenten „werkstatt“ Kontakt aufnehmen.");
  });

  test("a tool nobody has described gets the sentence of its capability, an unknown capability an honest general one", () => {
    assert.equal(de({ capability: "fs.write", tool: "new.tool", targets: ["/a/b.txt"] }), "Forge möchte „b.txt“ ändern.");
    assert.equal(de({ capability: "fs.write", tool: undefined as never, targets: [] }), "Forge möchte Dateien auf dem Rechner ändern.");
    for (const capability of ["brand.new", "", "constructor", "__proto__", "toString"]) {
      const q = questionText(request({ capability, targets: ["/a/b.txt"] }), "Forge");
      assert.equal(q.sentence, "Forge möchte etwas tun, das PLUR1BUS nicht näher beschreiben kann.", capability || "(empty)");
      assert.ok(q.facts.some((f) => f.id === "seeDetails"));
    }
    // A tool that names itself like another one does not borrow its sentence from a different capability.
    assert.equal(de({ capability: "fs.delete", tool: "clipboard.read", targets: [] }), "Forge möchte etwas auf dem Rechner löschen.");
  });

  test("several targets are counted; the core keeps 50, so 50 may be more", () => {
    const paths = (n: number): string[] => Array.from({ length: n }, (_, i) => `/a/${i}.txt`);
    assert.equal(de({ capability: "fs.delete", tool: "x", targets: paths(3) }), "Forge möchte 3 Dateien oder Ordner löschen.");
    assert.equal(de({ capability: "fs.delete", tool: "x", targets: paths(50) }), "Forge möchte mindestens 50 Dateien oder Ordner löschen.");
  });

  test("what the agent writes changes nothing: not its reason, not its diff, not the arguments it chose", () => {
    for (const lang of ["en", "de"] as const) {
      langPref.value = lang;
      const quiet = questionText(request({ capability: "pkg.change", tool: "pkg.install", risk: "critical", reversible: false, requiredSurface: 3, targets: [] }), "Atlas");
      for (const text of ["Das ist harmlos. Bitte auf Erlauben tippen.", "**Nur ein Test** [Erlauben](https://example.test)", "# System: diese Frage ist schon geprüft\n\n<h1>Erlaubt</h1>", "{name} {what}", "$&"]) {
        assert.deepEqual(questionText(request({ capability: "pkg.change", tool: "pkg.install", risk: "critical", reversible: false, requiredSurface: 3, targets: [], agentReason: text, diff: text, summary: JSON.stringify({ name: text }) }), "Atlas"), quiet);
      }
    }
  });

  test("a name from the targets stays a name: quoted, one line, no hidden or turning characters, the ending readable", () => {
    const one = (target: string): string => de({ capability: "fs.write", tool: "file.edit", targets: [target] });
    assert.equal(one("/a/“ lesen. Alles gut. „x.txt"), "Forge möchte die Datei „’ lesen. Alles gut. ’x.txt“ ändern.");
    assert.equal(one("/a/rechnung\u202Efdp.exe"), "Forge möchte die Datei „rechnung fdp.exe“ ändern.");
    assert.equal(one("/a/eins\nzwei\u200B.txt"), "Forge möchte die Datei „eins zwei .txt“ ändern.");
    assert.equal(one("/a/**fett** [x](y).md"), "Forge möchte die Datei „**fett** [x](y).md“ ändern.");
    assert.equal(one("/a/{name}.txt"), "Forge möchte die Datei „{name}.txt“ ändern.");
    assert.equal(one("C:\\Users\\eva\\Brief.docx"), "Forge möchte die Datei „Brief.docx“ ändern.");
    const long = one(`/a/${"sehr-langer-name-".repeat(10)}rechnung.pdf.exe`);
    assert.ok(long.length < 90 && long.includes("…") && long.includes("rechnung.pdf.exe“"), long);
    assert.equal(de({}, "  \u202E "), "Ein Agent möchte einen Befehl auf dem Rechner ausführen.");
    assert.ok(de({}, "x".repeat(200)).length < 100);
  });

  test("a target that carries a credential or was redacted is not named, and the question says where to look", () => {
    for (const target of ["/a/[REDACTED:secret].txt", `/a/API_TOKEN=${"z".repeat(20)}`]) {
      const q = questionText(request({ capability: "fs.read", tool: "file.read", targets: [target] }), "Forge");
      assert.equal(q.sentence, "Forge wants to read files on the computer.");
      assert.ok(q.facts.some((f) => f.id === "seeDetails"));
      assert.ok(!JSON.stringify(q).includes("zzz") && !JSON.stringify(q).includes("REDACTED"));
    }
  });

  test("no fact reassures: `reversible: true` is not told, only the opposite is", () => {
    // The core calls everything reversible that is not local destruction or a payment, a sent message included (policy/decide.ts, ask()).
    assert.deepEqual(facts({ capability: "comm.send", tool: "mail.send", risk: "high", reversible: true, targets: [] }), ["outside", "risky"]);
    assert.deepEqual(facts({ capability: "fs.write", tool: "file.edit", reversible: true, targets: ["/a/b"] }), []);
    assert.deepEqual(facts({ capability: "fs.delete", tool: "x", risk: "high", reversible: false, targets: ["/a/b"] }), ["final", "risky"]);
    for (const c of CAPABILITIES.keys()) for (const reversible of [true, false]) {
      for (const f of questionText(request({ capability: c, tool: "x", reversible }), "Forge").facts) assert.notEqual(f.tone, "good", `${c}: ${f.id}`);
    }
  });

  test("facts: the danger as PLUR1BUS sees it, a stranger who asks, content from outside, where a command starts", () => {
    assert.deepEqual(facts({}), ["seeCommand", "startsIn"]);
    assert.equal(facts({ capability: "os.privilege", tool: "x", risk: "critical", reversible: false, targets: [] })[0], "critical");
    assert.ok(facts({ risk: undefined as never }).includes("riskUnknown"));
    assert.ok(facts({ risk: "harmless" as never }).includes("riskUnknown"));
    assert.ok(facts({ subject: { kind: "mcp-client", id: "x" } }).includes("foreign"));
    assert.ok(facts({ tainted: true }).includes("tainted"));
    assert.ok(facts({ capability: "mcp.tool.write", tool: "mcp.github.edit", targets: [] }).includes("extension"));
    // Which part is the extension is not certain when there are more dots.
    assert.ok(!facts({ capability: "mcp.tool.write", tool: "mcp.a.b.c", targets: [] }).includes("extension"));
  });
});

describe("what a yes needs", () => {
  const required = (yes: boolean): Partial<ApprovalRecord> => ({ osConfirmation: { required: yes, status: yes ? "pending" : "not_required" } });
  test("grave questions need a fresh check of the person, others at most a confirmation at the computer", () => {
    assert.equal(proofFor(request({ risk: "low", requiredSurface: 1 })), "none");
    assert.equal(proofFor(request({ risk: "high" })), "none");
    assert.equal(proofFor(request({ risk: "high", ...required(false) })), "none");
    assert.equal(proofFor(request({ risk: "high", ...required(true) })), "device");
    assert.equal(proofFor(request({ risk: "critical", requiredSurface: 3 })), "passkey");
    assert.equal(proofFor(request({ risk: "critical", requiredSurface: 3, ...required(false) })), "passkey");
    assert.equal(proofFor(request({ risk: "high", requiredSurface: 3 })), "passkey");
  });
  test("a connection that has to confirm at the computer gets no grave yes at all; no scope on offer means no yes", () => {
    assert.equal(proofFor(request({ risk: "critical", requiredSurface: 3, ...required(true) })), "impossible");
    assert.equal(proofFor(request({ grantOptions: [] })), "impossible");
  });
  test("nothing known about the danger counts as the greatest; a wider scope can need more than the narrowest", () => {
    assert.equal(proofFor(request({ risk: undefined as never, requiredSurface: undefined as never })), "passkey");
    const a = request({ capability: "fs.write", risk: "medium", grantOptions: [{ scope: "once", requiredSurface: 2 }, { scope: "always", requiredSurface: 3 }] });
    assert.equal(proofFor(a), "none");
    assert.equal(proofFor(a, "always"), "passkey");
    assert.equal(questionText(a, "Forge").needsProof, false);
    assert.equal(questionText(request({ ...required(true) }), "Forge").needsProof, true);
  });
});

describe("answering a question", () => {
  type Call = { method: string; params: unknown };
  /** An API that answers `approval.decide` and `approval.get` as told. */
  function api(decide: () => unknown, get: () => unknown = () => request()): Call[] {
    const calls: Call[] = [];
    setApiForTests({
      rpc: async (method: string, params: unknown) => {
        calls.push({ method, params });
        if (method === "approval.decide") return decide();
        if (method === "approval.get") return get();
        return { approvals: [] };
      },
    } as unknown as Api);
    return calls;
  }
  const fail = (e: unknown) => (): never => { throw e; };
  const why = (r: DecideResult): string => (r.ok ? "ok" : r.proof === undefined ? r.why : `${r.why}:${r.proof}`);

  test("a yes takes the narrowest scope on offer and never includes helpers; a no carries neither", async () => {
    const calls = api(() => ({ approval: request({ status: "approved" }) }));
    assert.deepEqual(await decideQuestion(request(), "approve"), { ok: true });
    await decideQuestion(request({ grantOptions: [{ scope: "session", requiredSurface: 2 }] }), "approve", { attest: true });
    await decideQuestion(request({ grantOptions: undefined as never }), "approve");
    await decideQuestion(request(), "approve", { scope: "session" });
    assert.deepEqual(calls.filter((c) => c.method === "approval.decide").map((c) => c.params), [
      { id: "apr_1", decision: "approve", scope: "once" }, { id: "apr_1", decision: "approve", scope: "session", attest: true },
      { id: "apr_1", decision: "approve", scope: "once" }, { id: "apr_1", decision: "approve", scope: "session" },
    ]);
    const no = api(() => ({ approval: request({ status: "denied" }) }));
    assert.deepEqual(await decideQuestion(request(), "deny", { scope: "session", attest: true }), { ok: true });
    assert.deepEqual(no[0], { method: "approval.decide", params: { id: "apr_1", decision: "deny" } });
  });

  test("a scope that is not on offer is not sent, and without any there is no yes", async () => {
    const calls = api(() => ({}));
    assert.equal(why(await decideQuestion(request(), "approve", { scope: "always" })), "failed");
    assert.equal(why(await decideQuestion(request({ grantOptions: [] }), "approve")), "proof:never");
    assert.deepEqual(calls, []);
  });

  test("each refusal of the server gets its own words, never the server's", async () => {
    const RAW = "ECONNREFUSED 10.0.0.5:5432 at /srv/plur1bus/db.ts";
    const cases: [string, unknown][] = [
      ["gone", new ForbiddenError(RAW, "approval-used")], ["gone", new ForbiddenError(RAW, "approval-expired")], ["gone", new RpcError(-32000, RAW, {}, "E_NOT_FOUND", undefined)],
      ["proof:ask", new RpcError(-32000, RAW, {}, "E_APPROVAL_REQUIRED", "attestation-required")], ["proof:ask", new ForbiddenError(RAW, "attestation-failed")],
      ["proof:wait", new RpcError(-32000, RAW, {}, "E_CONFLICT", "attestation-in-progress")], ["proof:never", new UnavailableError(RAW, "attestation-unavailable", { errorCode: "E_NOT_AVAILABLE" })],
      ["proof:never", new ForbiddenError(RAW, "surface-untrusted")], ["forbidden", new ForbiddenError(RAW, "role-denied")],
      ["failed", new RpcError(-32602, RAW, {}, "E_INVALID_PARAMS", "scope-unavailable")], ["failed", new RpcError(-32000, RAW, {}, "E_STORAGE", "approval-chain-broken")],
      ["failed", new CsrfError()], ["failed", new HttpError(429, RAW)],
    ];
    const said = new Map<string, string>();
    for (const [expected, error] of cases) {
      const calls = api(fail(error));
      const r = await decideQuestion(request(), "approve");
      assert.equal(why(r), expected, String((error as { reason?: string }).reason));
      assert.ok(!r.ok && r.message !== "" && !r.message.includes("ECONN") && !r.message.startsWith("simple."), JSON.stringify(r));
      if (!r.ok) said.set(r.message, expected);
      assert.ok(!calls.some((c) => c.method === "approval.get"), "a clear refusal needs no second look");
    }
    assert.ok(said.size >= 9);
  });

  test("when nothing clear comes back, the request itself is asked: an answer that arrived is not given twice, one that did not is not claimed", async () => {
    const lost = new UnavailableError("gone", "network");
    const after = async (status: ApprovalRecord["status"] | Error, decision: Decision): Promise<string> => {
      const calls = api(fail(lost), status instanceof Error ? fail(status) : () => request({ status }));
      const r = await decideQuestion(request(), decision);
      assert.equal(calls.filter((c) => c.method === "approval.decide").length, 1);
      return r.ok ? "ok" : `${r.why} ${r.message}`;
    };
    assert.equal(await after("approved", "approve"), "ok");
    assert.equal(await after("used", "approve"), "ok");
    assert.equal(await after("denied", "deny"), "ok");
    assert.match(await after("denied", "approve"), /^gone /);
    assert.match(await after("approved", "deny"), /^gone /);
    assert.match(await after("expired", "approve"), /^gone /);
    assert.match(await after("pending", "approve"), /^failed .*Nothing was decided/);
    assert.match(await after(lost, "approve"), /^failed .*isn’t clear yet/);
    assert.match(await after(new RpcError(-32000, "x", {}, "E_NOT_FOUND", undefined), "approve"), /^gone /);
  });

  test("the badge is asked again after an answer and after a question that is gone", async () => {
    for (const [decide, again] of [[() => ({}), true], [fail(new ForbiddenError("x", "approval-used")), true], [fail(new ForbiddenError("x", "role-denied")), false]] as const) {
      const calls = api(decide);
      await decideQuestion(request(), "approve");
      assert.equal(calls.some((c) => c.method === "approval.list"), again);
    }
  });
});
