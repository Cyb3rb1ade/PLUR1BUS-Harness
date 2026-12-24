import { spawn, execFileSync, type ChildProcess } from "node:child_process";
import { closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, realpathSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { modelCacheSnapshot } from "./model-cache-diagnostics.ts";

export const BIN = resolve(process.env.PLUR1BUS_BIN ?? "target/release/plur1bus");
export const CORE_JS = resolve(process.env.PLUR1BUS_CORE_JS ?? "packages/core/dist/core.js");
/** P4-02, parity mode S. Which core implementation the system suites run against. `ts` (default) is the TypeScript
 *  core behind `plur1bus core run` and the supervisor's core slot. `rust` (P4-10) is the front door `plur1bus-core` with the
 *  legacy TypeScript core behind it: the CLI and the supervisor read `PLUR1BUS_CORE_IMPL` from the environment
 *  `coreEnv` passes them. Without the binary `rust` throws: it must never fall back to `ts`, which would let a green rust
 *  leg mean nothing. */
export type CoreImpl = "ts" | "rust";
export function selectCoreImpl(env: NodeJS.ProcessEnv = process.env, exists: (path: string) => boolean = existsSync): CoreImpl {
  const v = env.PLUR1BUS_CORE_IMPL;
  if (v === undefined || v === "" || v === "ts") return "ts";
  if (v !== "rust") throw new Error(`PLUR1BUS_CORE_IMPL must be "ts" or "rust", got ${JSON.stringify(v)}`);
  const bin = coreBin(env);
  if (!exists(bin)) throw new Error(`PLUR1BUS_CORE_IMPL=rust: plur1bus-core not built (P4-03/P4-10): no binary at ${bin}; refusing to run the ts core instead`);
  return "rust";
}
/** The front door binary of the `rust` leg: `PLUR1BUS_CORE_BIN`, else beside the CLI under test. */
export function coreBin(env: NodeJS.ProcessEnv = process.env): string {
  return resolve(env.PLUR1BUS_CORE_BIN ?? join(dirname(BIN), process.platform === "win32" ? "plur1bus-core.exe" : "plur1bus-core"));
}

/** RE-08 T5 (RX8). Which engine the system suites run against: `node` (default, the in-process engine) or `rust` (the
 *  `plur1bus-engine` process that the supervisor's engine slot and `plur1bus core run` start). Without the binary
 *  `rust` throws: it must never fall back to `node`, which would let a green rust run mean nothing. */
export type EngineImpl = "node" | "rust";
export function selectEngineImpl(env: NodeJS.ProcessEnv = process.env, exists: (path: string) => boolean = existsSync): EngineImpl {
  const v = env.PLUR1BUS_ENGINE_IMPL;
  if (v === undefined || v === "" || v === "node") return "node";
  if (v !== "rust") throw new Error(`PLUR1BUS_ENGINE_IMPL must be "node" or "rust", got ${JSON.stringify(v)}`);
  const bin = engineBin(env);
  if (!exists(bin)) throw new Error(`PLUR1BUS_ENGINE_IMPL=rust: plur1bus-engine not built: no binary at ${bin}; refusing to run the node engine instead`);
  return "rust";
}
/** The engine binary of the `rust` run: `PLUR1BUS_ENGINE_BIN`, else beside the CLI under test. */
export function engineBin(env: NodeJS.ProcessEnv = process.env): string {
  return resolve(env.PLUR1BUS_ENGINE_BIN ?? join(dirname(BIN), process.platform === "win32" ? "plur1bus-engine.exe" : "plur1bus-engine"));
}
/** The engine of this run, read once. */
export const ENGINE_IMPL: EngineImpl = selectEngineImpl();
/** `{ skip: rustGap("F13", "...") }` marks a case the Rust engine cannot serve yet; with the node engine it runs. */
export const rustGap = (gap: string, why: string): string | false => ENGINE_IMPL === "rust" && `KNOWN-GAP ${gap}: ${why}`;
/** With the Rust engine selected, makes the config of `h` choose it before a core or a supervisor starts there,
 *  through `config set` (which also writes the defaults of a fresh home; a bare config.json would be invalid). A suite
 *  that wrote its own config.json keeps everything else. A no-op for the node engine and for a home that chose it. */
export function selectEngineIn(h: string, impl: EngineImpl = ENGINE_IMPL): void {
  if (impl !== "rust") return;
  const path = join(h, "config.json");
  if (existsSync(path) && JSON.parse(readFileSync(path, "utf8")).engine?.implementation === "rust") return;
  cli(h, ["config", "set", "engine.implementation", "rust", "--yes"]);
}

/** PLUR1BUS_REAL_MODELS=1: real embedder + reranker (downloads the models); otherwise the R17 flat-embedder seam. */
export const REAL = process.env.PLUR1BUS_REAL_MODELS === "1";
/** The flat seam's variant: `flat-embedder` (default) or `flat-embedder-cold` (PLUR1BUS_SYSTEM_INTERNALS; the first 2
 *  query embeddings of each core process take 350 ms, so a recall that does not wait for the warm-up overruns). */
export const FLAT_INTERNALS = process.env.PLUR1BUS_SYSTEM_INTERNALS ?? "flat-embedder";
/** Ruling H3-R26: PLUR1BUS_CI_RECALL_HARD_MS (set by every CI job that runs a recall test on shared runners), or null
 *  when unset (reference hardware: the default 600 ms hard budget and the strict targets apply). */
export const CI_RECALL_HARD_MS = ((raw) => {
  if (raw === undefined || raw === "") return null;
  if (!/^\d+$/.test(raw) || Number(raw) < 100) throw new Error(`PLUR1BUS_CI_RECALL_HARD_MS must be an integer >= 100, got ${JSON.stringify(raw)}`);
  return Number(raw);
})(process.env.PLUR1BUS_CI_RECALL_HARD_MS);
/** Whether the running core at `h` reports explicit shared memory as supported (E4, `core.status.engine.
 *  sharedMemory.supported`), read through `1staid check --json`'s `memory.shared` row (`ok` iff supported), so a system
 *  test asserts what the engine actually answered. Since engine E4.2 that is true on Linux ("fd-capability"), macOS and
 *  Windows ("verified-path", engine ADR 0001) until a verified-path check fails. */
export function sharedMemorySupported(h: string): boolean {
  const doc = cli(h, ["1staid", "check"]);
  const check = (doc.checks as Array<{ id: string; status: string }>).find((c) => c.id === "memory.shared");
  return check?.status === "ok";
}

/** A fresh temp home, with the model cache linked in ({@link linkModelCache}) unless `modelCache: false`. */
export function home(o: { modelCache?: boolean } = {}): string {
  const made = mkdtempSync(join(tmpdir(), "p1b-sys-"));
  // The Rust engine refuses a home with a symlink in its path (macOS temp: /var -> /private/var), a known gap.
  const h = ENGINE_IMPL === "rust" ? realpathSync(made) : made;
  if (o.modelCache !== false) linkModelCache(h);
  return h;
}

/** With real models and PLUR1BUS_MODELS_CACHE set, makes `<h>/models` (the core's model cacheDir) a symlink (a junction
 *  on Windows) to that directory, so a CI cache can keep the ~1 GB download across homes and runs. Otherwise a no-op. */
export function linkModelCache(h: string): void {
  const cache = process.env.PLUR1BUS_MODELS_CACHE;
  if (REAL && cache) { mkdirSync(cache, { recursive: true }); symlinkSync(resolve(cache), join(h, "models"), process.platform === "win32" ? "junction" : "dir"); }
}

/** No single CLI call in a system test may hang the run: it is killed after this long (and then fails). */
const CLI_TIMEOUT_MS = 30_000;

/** Runs the CLI against `h`; parses stdout as JSON unless `json: false`. Throws with stderr on a non-zero exit. */
export function cli(h: string, args: string[], opts: { json?: boolean; allowFail?: boolean; env?: NodeJS.ProcessEnv } = {}): any {
  const all = [...(opts.json === false ? [] : ["--json"]), "--home", h, ...args];
  try {
    const out = execFileSync(BIN, all, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], timeout: CLI_TIMEOUT_MS, ...(opts.env ? { env: opts.env } : {}) });
    return opts.json === false ? out : JSON.parse(out);
  } catch (e: any) {
    // With --json a failure is reported on stdout (a JSON error document) and stderr stays empty, so both go in.
    if (!opts.allowFail) throw new Error(`${all.join(" ")}: exit ${e.status}${e.signal ? ` (${e.signal})` : ""}\nstderr: ${e.stderr}\nstdout: ${e.stdout}`);
    return { exit: e.status, stdout: e.stdout, stderr: e.stderr };
  }
}

/** What the logs of `h` hold at `warn` and above: the last `perFile` such lines of every `logs/*.log`, each cut to
 *  400 characters and prefixed with its file. For a failure message only, so a red run names what the processes saw:
 *  the writers redact what they write, and the system suites store synthetic facts. A missing or unreadable
 *  directory or file yields nothing, so the failure it decorates stays the original one. */
export function logWarnings(h: string, perFile = 8): string[] {
  let files: string[];
  try { files = readdirSync(join(h, "logs")).filter((f) => f.endsWith(".log")).sort(); } catch { return []; }
  return files.flatMap((f) => {
    try {
      return readFileSync(join(h, "logs", f), "utf8").split("\n")
        .filter((line) => /"level":"(warn|error|fatal)"/.test(line))
        .slice(-perFile).map((line) => `${f}: ${line.slice(0, 400)}`);
    } catch { return []; }
  });
}

export interface RunningCore {
  child: ChildProcess; ready: { ready: boolean; address: string; pid: number }; readyMs: number;
  /** Everything the core wrote to stderr so far (also tee'd to this process's stderr). */
  stderr: () => string;
}

const STARTUP_TIMEOUT_MS = REAL ? 120_000 : 30_000;

/** The environment a core needs to start from this checkout: the built core.js, this Node, and the flat-embedder
 *  seam unless real models run. `extra` adds to it (e.g. `PLUR1BUS_SUPERVISOR_TIME_SCALE`, honoured only with
 *  `PLUR1BUS_ALLOW_TEST_INTERNALS=1`). A supervisor passes its environment on to the cores it spawns. */
export function coreEnv(extra: NodeJS.ProcessEnv = {}): NodeJS.ProcessEnv {
  const impl = selectCoreImpl(); // every core start goes through here (startCore, startDaemon, restartSupervisor)
  return {
    ...process.env, PLUR1BUS_CORE_JS: CORE_JS, PLUR1BUS_NODE: process.execPath,
    ...(impl === "rust" ? { PLUR1BUS_CORE_IMPL: "rust", PLUR1BUS_CORE_BIN: coreBin() } : {}),
    ...(ENGINE_IMPL === "rust" ? { PLUR1BUS_ENGINE_BIN: engineBin() } : {}),
    ...(REAL ? {} : { PLUR1BUS_ALLOW_TEST_INTERNALS: "1", PLUR1BUS_TEST_INTERNALS: FLAT_INTERNALS }),
    ...extra,
  };
}

/** `plur1bus core run` (execs node on POSIX); resolves on the core's one-line JSON ready message on stdout.
 *  On a failed start (exit before ready, a bad ready line, a spawn error or the startup timeout) the child
 *  is killed and awaited before the promise rejects, so nothing leaks. */
export async function startCore(h: string, extra: NodeJS.ProcessEnv = {}): Promise<RunningCore> {
  const env = coreEnv(extra);
  selectEngineIn(h);
  const t0 = performance.now();
  const child = spawn(BIN, ["--home", h, "core", "run"], { env, stdio: ["ignore", "pipe", "pipe"] });
  let err = "";
  child.stderr!.on("data", (d: Buffer) => { err += String(d); process.stderr.write(d); });
  let ready: RunningCore["ready"];
  try {
    ready = await new Promise<RunningCore["ready"]>((res, rej) => {
      let buf = "";
      const timer = setTimeout(() => done(new Error(`core not ready within ${STARTUP_TIMEOUT_MS} ms`)), STARTUP_TIMEOUT_MS);
      const done = (e: Error | null, v?: RunningCore["ready"]) => {
        clearTimeout(timer);
        child.stdout!.off("data", onData); child.off("exit", onExit); child.off("error", onError);
        if (e) rej(e); else res(v!);
      };
      const onData = (d: Buffer) => {
        buf += String(d);
        const nl = buf.indexOf("\n");
        if (nl < 0) return;
        const line = buf.slice(0, nl);
        let v: RunningCore["ready"];
        try { v = JSON.parse(line); } catch (e) { done(new Error(`bad ready line: ${line} (${String(e)})`)); return; }
        if (v?.ready !== true || typeof v.address !== "string") { done(new Error(`bad ready line: ${line}`)); return; }
        done(null, v);
      };
      const onExit = (c: number | null, s: string | null) => done(new Error(`core exited before ready: code ${c} signal ${s}`));
      const onError = (e: Error) => done(new Error(`core spawn failed: ${e.message}`));
      child.stdout!.on("data", onData); child.once("exit", onExit); child.once("error", onError);
    });
  } catch (e) {
    await killChild(child, "SIGKILL");
    throw e;
  }
  child.stdout!.resume(); // keep draining anything written after the ready line
  return { child, ready, readyMs: performance.now() - t0, stderr: () => err };
}

async function killChild(child: ChildProcess, signal: NodeJS.Signals): Promise<void> {
  if (child.exitCode !== null || child.signalCode !== null || child.pid === undefined) return;
  const exited = new Promise((r) => child.once("exit", r));
  child.kill(signal);
  await exited;
}

/** On Windows `core run` waits in a Rust wrapper instead of exec'ing Node. Kill
 *  the actual ready.pid first, then reap the wrapper, so "core down" is real. */
export async function killCore(core: RunningCore, signal: NodeJS.Signals): Promise<void> {
  if (core.ready.pid !== core.child.pid) await killPid(core.ready.pid, signal);
  await killChild(core.child, signal);
}

/** The engine's own warnings when a rerank did not succeed (verbatim prefixes from the pinned engine):
 *  lib/recall-pipeline.js — `recall-pipeline: rerank failed/timeout, falling back to unreranked: …` (throw or timeout);
 *  lib/providers/reranker-chained.js — `reranker primary (<id>) failed: …` (provider error, with or without a fallback). */
export const RERANK_FAILURE = /recall-pipeline: rerank failed\/timeout, falling back to unreranked|reranker primary \([^)]*\) failed:/;

export const stopCore = (core: RunningCore): Promise<void> => killCore(core, "SIGTERM");

export const sleep = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));

/** Polls `probe` every `everyMs` until it returns a value other than `undefined`/`false`; throws `what` after `timeoutMs`. */
export async function waitFor<T>(what: string, probe: () => T | undefined | false, timeoutMs: number, everyMs = 100): Promise<T> {
  const t0 = performance.now();
  for (;;) {
    const v = probe();
    if (v !== undefined && v !== false) return v;
    if (performance.now() - t0 > timeoutMs) throw new Error(`timed out after ${timeoutMs} ms waiting for ${what}`);
    await sleep(everyMs);
  }
}

/** Spec §6.3: polls `1staid check --json` every 250 ms until its `models.warm` check is `ok` (the engine's models
 *  are loaded, `core.status.engine.degraded === null`). Throws when the check is `fail` (a model failed to load) or
 *  after `timeoutMs`. Resolves with the time waited, in ms. */
export async function waitEngineReady(h: string, timeoutMs: number): Promise<number> {
  const t0 = performance.now(); let last: unknown = null;
  for (;;) {
    const r = cli(h, ["1staid", "check"], { allowFail: true });
    // `1staid check` exits 1 when any check fails; its JSON document is on stdout either way.
    const doc = "exit" in r ? JSON.parse(r.stdout) : r;
    const check = (doc.checks as Array<{ id: string; status: string }>).find((c) => c.id === "models.warm");
    last = check;
    if (check?.status === "ok") return performance.now() - t0;
    if (check?.status === "fail") throw new Error(`models failed to warm: ${JSON.stringify(check)}; cache metadata: ${JSON.stringify(modelCacheSnapshot(h))}`);
    if (performance.now() - t0 > timeoutMs) throw new Error(`models not warm within ${timeoutMs} ms: ${JSON.stringify(last)}; cache metadata: ${JSON.stringify(modelCacheSnapshot(h))}`);
    await sleep(250);
  }
}

/** B2: the core replays its journal in the background after `ready`. Polls `1staid check --json` every 250 ms until
 *  its `journal.backlog` check is `ok` (nothing journaled, no replay running). Resolves with the time waited, in ms. */
export async function waitJournalDrained(h: string, timeoutMs: number): Promise<number> {
  const t0 = performance.now(); let last: unknown = null;
  for (;;) {
    const r = cli(h, ["1staid", "check"], { allowFail: true });
    const doc = "exit" in r ? JSON.parse(r.stdout) : r;
    const check = (doc.checks as Array<{ id: string; status: string }>).find((c) => c.id === "journal.backlog");
    last = check;
    if (check?.status === "ok") return performance.now() - t0;
    if (performance.now() - t0 > timeoutMs) throw new Error(`journal not drained within ${timeoutMs} ms: ${JSON.stringify(last)}`);
    await sleep(250);
  }
}

/** `daemon start` (spawns `supervise` detached, waits for the core to be ready) with `coreEnv(extra)`. */
export const startDaemon = (h: string, extra: NodeJS.ProcessEnv = {}): any => { selectEngineIn(h); return cli(h, ["daemon", "start"], { env: coreEnv(extra) }); };

/** `daemon stop`; throws unless it exits 0. */
export const stopDaemon = (h: string): any => cli(h, ["daemon", "stop"]);

/** `daemon status --json` (H3-R25): `{ supervisor: { process, instanceId?, pid?, uptimeMs? }, children: ChildStatus[], service }`. */
export const daemonStatus = (h: string): any => cli(h, ["daemon", "status"]);

/** The answering supervisor's pid, or null when none answers. */
export function supervisorPid(h: string): number | null {
  return daemonStatus(h).supervisor?.pid ?? null;
}

/** The supervised core's status entry (`$defs/ChildStatus`), or null when no supervisor answers. The supervisor also
 *  monitors the loopback API (role `api`) and modules, so the core is found by its role, never by position. */
export function coreChild(h: string): any | null {
  return daemonStatus(h).children?.find((c: any) => c.role === "core") ?? null;
}

/** The supervised core's pid as the supervisor reports it, or null (no supervisor, or no core process right now). */
export function corePid(h: string): number | null {
  return coreChild(h)?.pid ?? null;
}

/** P4-10: on the `rust` leg the core is two processes, the front door (the supervisor's core child) and the TypeScript
 *  core behind it, which records itself in run/core-legacy.pid. Its pid there; null on the `ts` leg. */
export function coreLegacyPid(h: string): number | null {
  if (selectCoreImpl() !== "rust") return null;
  const pid = Number(readFileSync(join(h, "run", "core-legacy.pid"), "utf8").trim().split(/\s+/)[0]);
  if (!Number.isSafeInteger(pid) || pid <= 0) throw new Error("run/core-legacy.pid names no process");
  return pid;
}

/** Whether `pid` names a live process. A zombie (exited, not yet reaped by its parent) counts as gone. */
export function alive(pid: number): boolean {
  try { process.kill(pid, 0); } catch (e: any) { return e.code === "EPERM"; }
  if (process.platform === "linux") {
    try { return readFileSync(`/proc/${pid}/stat`, "utf8").replace(/^.*\) /s, "")[0] !== "Z"; } catch { return false; }
  }
  if (process.platform === "win32") return true;
  try { return !execFileSync("ps", ["-o", "stat=", "-p", String(pid)], { encoding: "utf8" }).trim().startsWith("Z"); } catch { return false; }
}

/** Sends `signal` to `pid` and waits (≤ 10 s) until the process is gone. */
export async function killPid(pid: number, signal: NodeJS.Signals): Promise<void> {
  try { process.kill(pid, signal); } catch (e: any) { if (e.code !== "ESRCH") throw e; }
  await waitFor(`pid ${pid} to exit after ${signal}`, () => !alive(pid), 10_000, 20);
}

/** Plays the OS service manager: spawns `plur1bus --home h supervise` detached, with the same environment as
 *  `startCore` (plus `extra`), and waits (≤ 10 s) until that new supervisor answers `daemon status`. */
export async function restartSupervisor(h: string, extra: NodeJS.ProcessEnv = {}): Promise<number> {
  selectEngineIn(h);
  // A file, not a pipe: the supervisor outlives this call and must keep a stderr it can write to.
  const errFile = join(h, "supervise.stderr"), err = openSync(errFile, "w");
  let child: ChildProcess;
  try { child = spawn(BIN, ["--home", h, "supervise"], { env: coreEnv(extra), stdio: ["ignore", "ignore", err], detached: true }); }
  finally { closeSync(err); }
  let ended: string | undefined;
  child.once("exit", (code, signal) => { ended ??= signal ? `ended by ${signal}` : `exited with code ${code}`; });
  child.once("error", (e) => { ended ??= `did not start: ${e.message}`; });
  child.unref();
  const pid = child.pid;
  const stderr = () => readFileSync(errFile, "utf8").trim() || "(empty)";
  try {
    return await waitFor(`supervisor ${pid} to answer`, () => {
      if (ended !== undefined) throw new Error(`supervisor ${pid} ${ended} before it answered`);
      return pid !== undefined && supervisorPid(h) === pid && pid;
    }, 10_000);
  } catch (e) {
    if (ended === undefined && pid !== undefined) { try { process.kill(pid, "SIGKILL"); } catch { /* already gone */ } }
    throw new Error(`${(e as Error).message}; its stderr: ${stderr()}`, { cause: e });
  }
}

/** Pure matching half of Windows cleanup, also tested on POSIX runners. */
export function windowsHomePids(processes: Array<{ ProcessId: number; CommandLine: string | null }>, h: string): number[] {
  const escaped = h.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const argument = new RegExp(`(?:^|\\s)--home\\s+(?:"${escaped}"|${escaped})(?=\\s|$)`);
  return processes.filter(p => p.ProcessId !== process.pid && p.CommandLine && argument.test(p.CommandLine)).map(p => p.ProcessId);
}

/** Every process whose command line names `--home <h>` (supervisor, cores, stray CLI calls). */
export function homePids(h: string): number[] {
  if (process.platform === "win32") {
    // Read command lines, then match the complete home argument. Never interpolate
    // a filesystem path into PowerShell or kill every Node process on the machine.
    const raw = execFileSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", "@(Get-CimInstance Win32_Process | Select-Object ProcessId,CommandLine) | ConvertTo-Json -Compress"], { encoding: "utf8" });
    const processes = JSON.parse(raw) as Array<{ ProcessId: number; CommandLine: string | null }>;
    return windowsHomePids(processes, h);
  }
  try {
    return execFileSync("pgrep", ["-f", "--", `--home ${h}`], { encoding: "utf8" }).trim().split("\n").filter(Boolean).map(Number);
  } catch { return []; } // pgrep exits 1 when nothing matches
}

/** Cleanup for a test's `finally`: SIGKILLs whatever still runs against `h`, so a failed test never leaves a
 *  supervisor or core behind. Windows uses exact home arguments from the process inventory. */
export async function reapHome(h: string): Promise<void> {
  const left = homePids(h);
  for (const pid of left) { try { process.kill(pid, "SIGKILL"); } catch { /* gone */ } }
  for (const pid of left) { try { await waitFor(`pid ${pid} to exit`, () => !alive(pid), 5000, 20); } catch { /* reported by the test itself */ } }
}

/** The directory `cargo run -p plur1bus-ext --features testkit --example make-fixtures -- <dir>` wrote (X1 Task 14):
 *  PLUR1BUS_EXT_FIXTURES, and the environment that makes the code under test trust the throwaway key in its
 *  `pubkeys.env` (`PLUR1BUS_TEST_EXT_PUBKEYS=test=<base64>`, honoured only with PLUR1BUS_ALLOW_TEST_INTERNALS=1). No key
 *  is committed: the generator makes a new one per run. Lazy: it throws when called, never at import. */
export function fixtures(): { dir: string; path: (name: string) => string; env: NodeJS.ProcessEnv } {
  const dir = process.env.PLUR1BUS_EXT_FIXTURES;
  if (!dir) throw new Error("PLUR1BUS_EXT_FIXTURES is not set: run the make-fixtures example first (see .github/workflows/ci.yml)");
  const root = resolve(dir);
  const line = readFileSync(join(root, "pubkeys.env"), "utf8").split(/\r?\n/).find((l) => l.startsWith("PLUR1BUS_TEST_EXT_PUBKEYS="));
  if (!line) throw new Error(`${join(root, "pubkeys.env")} has no PLUR1BUS_TEST_EXT_PUBKEYS line`);
  return {
    dir: root,
    path: (name) => join(root, name),
    env: { ...process.env, PLUR1BUS_ALLOW_TEST_INTERNALS: "1", PLUR1BUS_TEST_EXT_PUBKEYS: line.slice("PLUR1BUS_TEST_EXT_PUBKEYS=".length).trim() },
  };
}
