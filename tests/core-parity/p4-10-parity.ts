// P4-10 acceptance, modes T and G1: the front door must add nothing. Each transcript is replayed against the stock
// TypeScript core (`core.impl: "ts"`) and against the front door with that same core behind it (`core.impl: "rust"`),
// both in child processes on the real clock, one after the other in the same home path, each once its engine warm-up has
// answered; the two replays are compared (times, pids and uuids masked; the free text of E_INVALID_PARAMS masked by the
// controller ruling). The comparison against the recording itself is reported too, for information: a recording made
// from a test with its own seams (a fake clock, fake providers, an injected RBAC) differs from a stock core on both legs.
// G1: every contract method fixture (packages/rpc-schema/fixtures/methods) is sent with its params, in one owner session,
// to both legs, and the responses are compared.
//
//   node --experimental-strip-types --conditions=source --no-warnings=ExperimentalWarning tests/core-parity/p4-10-parity.ts \
//        [--g1] [--control | --floor] [--json <out>] [transcript.ndjson ...]
// `--control` replays on two stock TypeScript cores instead (the noise floor of the real clock and of random values);
// `--floor` runs that control for every transcript (and G1) that differs and counts only the differences beyond it.
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { fileURLToPath } from "node:url";
import { isDeepStrictEqual } from "node:util";
import { rawConnect, type RawConnection } from "./raw-client.ts";
import { replayTranscript } from "./replay.ts";
import { parityHome, startProcessTarget, type CoreImpl, type ParityTarget } from "./target.ts";
import { compareTranscripts, parseTranscript, type TranscriptLine } from "./transcript.ts";

export interface PairResult { file: string; frontDoor: string[]; vsRecording: number; error?: string }

/** Waits, on a connection of its own, until the engine's recall warm-up has answered (`core.status` no longer degraded
 *  with `models-warming`). The front door is ready later than a bare core, so without this gate the first `core.status`
 *  of a replay races the warm-up differently on the two legs. */
export async function settled(target: ParityTarget, budgetMs = 30_000): Promise<void> {
  const c = await rawConnect(target.address);
  try {
    c.send({ jsonrpc: "2.0", id: 0, method: "core.auth", params: { token: target.token } });
    await c.waitFor((f) => f.id === 0, "core.auth");
    const deadline = Date.now() + budgetMs;
    for (let n = 1; ; n++) {
      c.send({ jsonrpc: "2.0", id: n, method: "core.status", params: {} });
      const r = await c.waitFor((f) => f.id === n, "core.status");
      if (r?.result?.engine?.degraded?.reason !== "models-warming") return;
      if (Date.now() > deadline) throw new Error(`the engine still reports models-warming after ${budgetMs} ms`);
      await new Promise((res) => setTimeout(res, 50));
    }
  } finally { await c.close(); }
}

/** Both legs in child processes on the real clock, one after the other in the same home path, each settled first. */
async function startLeg(impl: CoreImpl, home: string): Promise<ParityTarget> {
  const target = await startProcessTarget(impl, { home });
  try { await settled(target); } catch (e) { await target.stop(); throw e; }
  return target;
}

/** Replays one transcript on both legs and compares the replays. `legs` = `["ts", "ts"]` (`--control`) measures the
 *  noise floor: what two runs of the same stock core already disagree on. */
export async function replayBoth(file: string, legs: readonly [CoreImpl, CoreImpl] = ["ts", "rust"]): Promise<PairResult> {
  const expected = parseTranscript(readFileSync(file, "utf8"));
  const home = parityHome();
  const run = async (impl: CoreImpl) => {
    const target = await startLeg(impl, home);
    try { return await replayTranscript(expected, { address: target.address, token: target.token, responseTimeoutMs: 15_000, notificationTimeoutMs: 1500 }); }
    finally { await target.stop(); }
  };
  try {
    const ts = await run(legs[0]);
    const rust = await run(legs[1]);
    return { file, frontDoor: compareTranscripts(ts, rust).diffs, vsRecording: compareTranscripts(expected, ts).diffs.length };
  } catch (e) {
    return { file, frontDoor: [], vsRecording: 0, error: (e as Error).message };
  }
}

const FIXTURES = fileURLToPath(new URL("../../packages/rpc-schema/fixtures/methods/", import.meta.url));
/** Methods G1 does not send, with the reason. */
export const G1_EXCLUDED: Readonly<Record<string, string>> = {
  "core.shutdown": "stops the core under test; covered by tests/system (both legs) and crates/plur1bus-core/tests/front_door.rs",
};

/** Methods whose fixture ends the owner session by contract, with the reason. The fixture after one starts a new,
 *  authenticated session; sent on the old one it would get no response on either leg and fail G1 for good. */
export const G1_ENDS_SESSION: Readonly<Record<string, string>> = {
  "core.auth": "a second core.auth with the fixture's token is refused (E_UNAUTHORIZED client-token) and the server closes the connection after its reply (module-api replyAndClose)",
};

/** The fixtures as `[file stem, method, params]`; `jobs.run.system`/`.user` are `jobs.run`. */
export function methodFixtures(): Array<[string, string, unknown]> {
  return readdirSync(FIXTURES).filter((f) => f.endsWith(".json")).sort().map((f) => {
    const stem = f.slice(0, -5);
    const method = stem.startsWith("jobs.run.") ? "jobs.run" : stem;
    return [stem, method, JSON.parse(readFileSync(join(FIXTURES, f), "utf8")).params];
  });
}

/** What one leg of G1 recorded: the transcript of requests and responses, and the fixtures that got no response (a
 *  timeout or a dropped connection). Those keep a placeholder line so the legs stay aligned, but they are counted apart
 *  and fail G1: a fixture that hangs or drops the connection on both legs is not parity (task review L7). */
export interface FixtureRun { lines: TranscriptLine[]; unanswered: string[]; shadowReplies?: number }

type FixtureConnection = Pick<RawConnection, "send" | "waitFor" | "close" | "received">;

/** One owner session that sends every fixture in order; after a fixture without a response, or one that ends the
 *  session by contract (`G1_ENDS_SESSION`), it reconnects and goes on. */
export async function sendFixtures(
  fixtures: ReadonlyArray<[string, string, unknown]>,
  connect: () => Promise<FixtureConnection>,
  token: string,
  timeoutMs = 15_000,
): Promise<FixtureRun> {
  const lines: TranscriptLine[] = [];
  const unanswered: string[] = [];
  let shadow: { connection: FixtureConnection; id: string } | undefined;
  let seq = 0;
  let c = await connect();
  const auth = async () => {
    c.send({ jsonrpc: "2.0", id: 0, method: "core.auth", params: { token } });
    await c.waitFor((f) => f.id === 0, "core.auth");
  };
  await auth();
  let id = 0;
  for (const [stem, method, params] of fixtures) {
    if (G1_EXCLUDED[method]) continue;
    const mine = `${stem}#${++id}`;
    if (method === SHADOW) shadow = { connection: c, id: mine };
    const msg = { jsonrpc: "2.0", id: mine, method, params };
    lines.push({ seq: ++seq, conn: 0, dir: "in", msg });
    c.send(msg);
    let reply: unknown;
    try { reply = await c.waitFor((f) => f.id === mine && f.method === undefined, mine, timeoutMs); }
    catch {
      unanswered.push(mine);
      reply = { jsonrpc: "2.0", id: mine, result: { "<p4-10>": `no response within ${timeoutMs} ms` } };
      await c.close();
      c = await connect();
      await auth();
    }
    lines.push({ seq: ++seq, conn: 0, dir: "out", msg: reply });
    if (G1_ENDS_SESSION[method] && !unanswered.includes(mine)) {
      await c.close();
      c = await connect();
      await auth();
    }
  }
  await c.close();
  // waitFor consumes only the first matching reply. Check the original connection after close,
  // even if a later fixture forced a reconnect. Keep only the count, never the extra payload.
  if (shadow) {
    const { connection, id } = shadow;
    const shadowReplies = connection.received.filter(frame => frame?.id === id && frame.method === undefined).length;
    return { lines, unanswered, shadowReplies };
  }
  return { lines, unanswered };
}

/** G1 on one leg: a stock or front-door core in a child process, settled first. */
async function fixturesOn(impl: CoreImpl, home: string): Promise<FixtureRun> {
  const target = await startLeg(impl, home);
  try { return await sendFixtures(methodFixtures(), () => rawConnect(target.address), target.token); }
  finally { await target.stop(); }
}

/** Methods whose G1 answer differs by design, with the reason; their differences are reported apart, not as failures. */
export const G1_EXPECTED: Readonly<Record<string, string>> = {
  "bridge.hello": "x-server bridge: only the front door serves it, and only to the legacy core (E_DENIED bridge-principal for an owner); a bare TypeScript core has no such method (docs/phase4/bridge.md)",
  // P4-20 flip B1: the store behind the bridge. As `bridge.hello`: the front door refuses an owner, a bare TypeScript core has no such method.
  ...Object.fromEntries(["preload", "status", "list", "set", "describe", "meta", "reveal", "delete", "lease"].map((op) => [`bridge.secret.${op}`,
    "x-server bridge: the front door serves it on its bridge endpoint, to the legacy core only (E_DENIED bridge-principal for an owner); a bare TypeScript core has no such method (docs/phase4/bridge.md)"])),
};

/** One place in a method's G1 response (a JSON path) that is set aside, with the reason. */
export interface G1Place { method: string; path: RegExp; why: string }

/** Places whose G1 value differs between the legs by design; reported with `G1_EXPECTED`, not as failures. */
export const G1_EXPECTED_AT: readonly G1Place[] = [
  {
    method: "logs.query",
    path: /^\$\.result\.scanned\.bytes$/,
    why: "the size of the core's own log file: behind the front door the TypeScript core logs its legacy socket (run/core-legacy.sock for run/core.sock) and, for a call the front door completes itself, the front door's request id (fd-…) for the client's",
  },
];

/** Places that two runs of the same stock core disagree on only some of the time. The measured floor (`--floor`) is one
 *  control run: it covers such a place in one run and misses it in the next, so these are set aside by name. */
export const G1_UNSTABLE_AT: readonly G1Place[] = [
  {
    method: "admin.backup.snapshot",
    path: /^\$\.result\.files\[\d+\]\.bytes$/,
    why: "a Lance version manifest is one byte longer or shorter from run to run (619 and 618 bytes for the same manifest on two stock cores); a file whose content is equal on both legs is still held to that by its sha256",
  },
  {
    method: "admin.reembed.plan",
    path: /^\$\.result\.plan\.(?:sourceBytes|targetBytes|requiredFreeBytes)$/,
    why: "sums over the same store files as admin.backup.snapshot, manifests included",
  },
  {
    method: "admin.reembed.plan",
    path: /^\$\.result\.plan\.freeBytes$/,
    why: "the free space of the volume at the moment of the call: the legs run one after the other while other processes write (87593938944 and 87593947136 bytes in the nightly run of 15 November)",
  },
];

/** Where a difference is (`conn 0, response to #3 memory.recall: $.result.x`), without its values. */
export function diffPath(d: string): string {
  return d.replace(/: (?:expected|missing|unexpected)[\s\S]*$/, "");
}

/** Method and JSON path of a difference in a response; undefined for any other difference (a notification, a count). */
export function diffPlace(d: string): { method: string; path: string } | undefined {
  const m = /^conn \d+, response to #\S+ (\S+): (\$.*)$/.exec(diffPath(d));
  return m ? { method: m[1]!, path: m[2]! } : undefined;
}

function isAt(places: readonly G1Place[], d: string): boolean {
  const place = diffPlace(d);
  return place !== undefined && places.some((p) => p.method === place.method && p.path.test(place.path));
}

/** `diffs` without those of a method in `G1_EXPECTED` and those at a place in `G1_EXPECTED_AT`. */
export function withoutExpected(diffs: readonly string[]): string[] {
  return diffs.filter((d) => !Object.keys(G1_EXPECTED).some((m) => d.includes(` ${m}: $`)) && !isAt(G1_EXPECTED_AT, d));
}

/** `diffs` without those at a place in `G1_UNSTABLE_AT`. */
export function withoutUnstable(diffs: readonly string[]): string[] {
  return diffs.filter((d) => !isAt(G1_UNSTABLE_AT, d));
}

/** The differences in `frontDoor` at a place where two stock TypeScript cores (`control`) differ too are the noise of the
 *  real clock and of random values (keys, codes, file names); what is left is the front door's. */
export function beyondFloor(frontDoor: readonly string[], control: readonly string[]): string[] {
  const floor = new Set(control.map(diffPath));
  return frontDoor.filter((d) => !floor.has(diffPath(d)));
}

const SHADOW = "bridge.shadow.compare";
// docs/phase4/bridge.md reserves the comparison for the legacy core. An owner never gets a result.
const SHADOW_REFUSAL = {
  ts: { code: -32601, message: `method not found: ${SHADOW}`, data: { error: "E_INTERNAL", reason: "method-not-found" } },
  rust: { code: -32000, message: "bridge methods are for the legacy core only", data: { error: "E_DENIED", reason: "bridge-principal" } },
};

function shadowRequests(run: FixtureRun): TranscriptLine[] {
  return run.lines.filter(l => l.dir === "in" && (l.msg as { method?: string })?.method === SHADOW);
}

function shadowRefused(run: FixtureRun, impl: CoreImpl): boolean {
  if (run.shadowReplies !== undefined && run.shadowReplies !== 1) return false;
  const requests = shadowRequests(run);
  if (requests.length !== 1) return false;
  const { conn, msg } = requests[0]!;
  const id = (msg as { id?: unknown }).id;
  const replies = run.lines.filter(l => l.dir === "out" && l.conn === conn && (l.msg as { id?: unknown })?.id === id);
  return typeof id === "string" && replies.length === 1 &&
    isDeepStrictEqual(replies[0]!.msg, { jsonrpc: "2.0", id, error: SHADOW_REFUSAL[impl] });
}

export interface G1Result {
  sent: number; excluded: string[]; diffs: string[]; unanswered: string[]; passed: boolean;
  shadowExpected: string[]; contractFailures: string[];
}

/** Compares the legs' transcripts; the fixtures either leg left unanswered are listed (`<leg>: <fixture>`) and fail G1
 *  whatever the comparison says. `passed` is before `G1_EXPECTED` and the noise floor are set aside. */
export function compareFixtureRuns(first: FixtureRun, second: FixtureRun, legs: readonly [CoreImpl, CoreImpl]): G1Result {
  const diffs = compareTranscripts(first.lines, second.lines).diffs;
  // Check each raw envelope even when both replies are identical. The noise floor cannot excuse a wrong refusal.
  const contractFailures: string[] = [];
  const hasShadow = shadowRequests(first).length > 0 || shadowRequests(second).length > 0;
  if (hasShadow) {
    for (const [run, impl] of [[first, legs[0]], [second, legs[1]]] as const) {
      if (!shadowRefused(run, impl)) contractFailures.push(`${impl}: unexpected owner reply for ${SHADOW}`);
    }
  }
  const shadowExpected = hasShadow && !contractFailures.length ? diffs.filter(d => {
    const place = diffPlace(d);
    return place?.method === SHADOW && /^\$\.error\.(?:code|message|data\.(?:error|reason))$/.test(place.path);
  }) : [];
  const unanswered = [...first.unanswered.map((f) => `${legs[0]}: ${f}`), ...second.unanswered.map((f) => `${legs[1]}: ${f}`)];
  return {
    sent: first.lines.filter((l) => l.dir === "in").length,
    excluded: Object.keys(G1_EXCLUDED),
    diffs,
    shadowExpected,
    contractFailures,
    unanswered,
    passed: diffs.length === 0 && unanswered.length === 0 && contractFailures.length === 0,
  };
}

export function g1Floor(diffs: readonly string[], control: G1Result) {
  // A control with an unanswered call or a wrong owner reply cannot establish the noise floor.
  const valid = !control.unanswered.length && !control.contractFailures.length;
  return { control: control.diffs, controlUnanswered: control.unanswered, controlContractFailures: control.contractFailures,
    beyondFloor: valid ? beyondFloor(diffs, control.diffs) : [...diffs] };
}

export async function g1(legs: readonly [CoreImpl, CoreImpl] = ["ts", "rust"]): Promise<G1Result> {
  const home = parityHome();
  const first = await fixturesOn(legs[0], home);
  const second = await fixturesOn(legs[1], home);
  return compareFixtureRuns(first, second, legs);
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const args = process.argv.slice(2);
  const out = args.includes("--json") ? args[args.indexOf("--json") + 1] : undefined;
  const files = args.filter((a, i) => !a.startsWith("--") && args[i - 1] !== "--json");
  type Floored = { control?: string[]; beyondFloor?: string[] };
  const report: { transcripts: Array<PairResult & Floored>; g1?: G1Result & Partial<ReturnType<typeof g1Floor>> & { expected: string[]; unstable: string[] } } = { transcripts: [] };
  let failed = 0;
  const control = args.includes("--control"), floor = args.includes("--floor");
  const legs: [CoreImpl, CoreImpl] = control ? ["ts", "ts"] : ["ts", "rust"];
  // `--floor`: a transcript (or G1) with differences is replayed on two stock TypeScript cores as well, and only the
  // differences at places where those two agree count (`beyondFloor`).
  for (const file of files) {
    const r: PairResult & Floored = await replayBoth(file, legs);
    if (floor && !control && !r.error && r.frontDoor.length) {
      r.control = (await replayBoth(file, ["ts", "ts"])).frontDoor;
      r.beyondFloor = beyondFloor(r.frontDoor, r.control);
    }
    report.transcripts.push(r);
    const counted = r.beyondFloor ?? r.frontDoor;
    const ok = !r.error && counted.length === 0;
    if (!ok) failed++;
    const noise = r.beyondFloor ? `, ${r.frontDoor.length - r.beyondFloor.length} at the noise floor` : "";
    console.log(`${ok ? "ok  " : "FAIL"} ${basename(file)}${r.error ? ` (${r.error})` : ""} [vs recording: ${r.vsRecording} diffs${noise}]`);
    for (const d of counted.slice(0, 20)) console.log(`       ${d}`);
  }
  if (args.includes("--g1")) {
    const g = await g1(legs);
    const kept = withoutExpected(g.diffs).filter(d => !g.shadowExpected.includes(d));
    const diffs = withoutUnstable(kept);
    const result: NonNullable<typeof report.g1> = { ...g, diffs, expected: g.diffs.filter((d) => !kept.includes(d)), unstable: kept.filter((d) => !diffs.includes(d)) };
    if (floor && !control && diffs.length) Object.assign(result, g1Floor(diffs, await g1(["ts", "ts"])));
    report.g1 = result;
    const counted = result.beyondFloor ?? diffs;
    const noise = result.beyondFloor ? `, ${diffs.length - result.beyondFloor.length} at the noise floor` : "";
    const expectedAt = [...Object.keys(G1_EXPECTED), SHADOW, ...G1_EXPECTED_AT.map((p) => `${p.method} ${p.path.source}`)].join(", ");
    console.log(`G1: ${g.sent} method fixtures through both legs, excluded ${g.excluded.join(", ")}; ${counted.length} diffs${noise}; ${g.unanswered.length} unanswered (timeouts or dropped connections); expected (${expectedAt}): ${result.expected.length}; at places unstable between runs: ${result.unstable.length}`);
    for (const d of counted) console.log(`       ${d}`);
    for (const u of g.unanswered) console.log(`       unanswered ${u}`);
    for (const failure of g.contractFailures) console.log(`       ${failure}`);
    for (const u of result.controlUnanswered ?? []) console.log(`       control unanswered: ${u}`);
    for (const failure of result.controlContractFailures ?? []) console.log(`       control: ${failure}`);
    if (counted.length || g.unanswered.length || g.contractFailures.length ||
        result.controlUnanswered?.length || result.controlContractFailures?.length) failed++;
  }
  if (out) writeFileSync(out, JSON.stringify(report, null, 2));
  process.exit(failed ? 1 : 0);
}
