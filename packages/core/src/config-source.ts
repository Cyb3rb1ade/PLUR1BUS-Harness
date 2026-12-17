import { statSync, watch as watchDirectory } from "node:fs";
import { basename, dirname } from "node:path";
import { assertSharedEnginePrivacy } from "./privacy/shared-engine.ts";
import { configurationWarnings, inlineCaptureChangePath, inlineCaptureCredentialPath, restartPlan, type HarnessConfig } from "@plur1bus/config-schema";
import { RpcError } from "./rpc/errors.ts";
import { watchSupervisorConfig, type ConfigWatch, type ImportRunControl } from "@plur1bus/module-api";
import { ConfigInvalid, loadConfig, readConfigFile, validateConfig } from "./config-load.ts";
import type { HarnessLogger } from "./logger.ts";
import type { Layout } from "./paths.ts";
import { logConfigWarnings } from "./config-warnings.ts";

type Plan = ReturnType<typeof restartPlan>;
type Log = Pick<HarnessLogger, "debug" | "info" | "warn" | "error">;

/** Where the core's configuration comes from (B7): the supervisor's `config.watch` (then every `config.changed`), or
 *  config.json when no supervisor answers (at start, or after the watch was lost). */
export interface ConfigSource {
  current(): HarnessConfig;
  /** `supervisor` while a watch is live; `file` otherwise. */
  readonly source: "supervisor" | "file";
  /** The supervisor's revision of `current()`; null for the file. */
  revision(): string | null;
  /** Whether `current()` differs from the configuration the core started with in a `core`-class key. */
  restartPending(): boolean;
  /** Called after each accepted change, with the restart plan from `prev` to `next`. */
  onChange(fn: (prev: HarnessConfig, next: HarnessConfig, plan: Plan) => void): () => void;
  /** `config.watch` again now (a new supervisor adopted the core); the difference is applied like a change. When no
   *  supervisor answers, config.json is read instead and re-watching goes on with backoff. Never rejects. */
  resubscribe(): Promise<void>;
  /** `config.set` on the supervisor; null while the configuration is the file. */
  set(changes: { key: string; value: unknown }[]): Promise<void> | null;
  /** Private active-run write; unavailable/lost supervisor rejects without ordinary config.set or file fallback. */
  setDuringImport?(run: ImportRunControl, changes: readonly { key: string; value: unknown }[]): Promise<void>;
  close(): Promise<void>;
}

export interface ConfigSourceOptions {
  layout: Layout;
  /** Look the supervisor up first (the core runs with `--lifeline stdin`); otherwise read the file only. */
  supervised: boolean;
  logger?: Log;
  /** B7: `config.watch` attempts at start (default 3), each bounded by `connectTimeoutMs` (default 1000). */
  attempts?: number; connectTimeoutMs?: number;
  /** M1: re-watch backoff after a lost or missing watch (default 1000 ms doubling up to 30 000 ms). */
  rewatchMs?: { initial: number; max: number };
  /** Standalone: how often config.json is checked besides the directory watcher (default `FILE_POLL_MS`, 1000 ms). */
  filePollMs?: number;
  /** The directory watcher (default `fs.watch`); a port so a test can play an OS that reports nothing. */
  watchDirectory?: typeof watchDirectory;
  /** Prepare private disclosure metadata before publishing a candidate. A failure retains the last accepted snapshot. */
  prepareChange?: (previous: HarnessConfig, next: HarnessConfig) => void | Promise<void>;
}

/** The interval of the stat check that backs the directory watcher. `fs.watch` is best effort: on macOS (FSEvents) a change
 *  made right after the watcher was created can go unreported while the stream is still starting, and bursts are coalesced,
 *  so a listener could wait for the next admission read for ever. A change to config.json therefore reaches the listeners
 *  within this interval at the latest, whatever the OS reports. One `stat` per interval; the timer never keeps the process alive. */
export const FILE_POLL_MS = 1000;

/** The leaves of `patch` as `config.set` changes under `prefix`; arrays and non-objects are leaves. */
export function flattenPatch(prefix: string, patch: Record<string, unknown>): { key: string; value: unknown }[] {
  // Empty objects have no leaves. Check the whole patch before extracting any sibling.
  const forbidden = inlineCaptureChangePath(prefix, patch);
  if (forbidden) throw new RpcError("E_CONFIG_INVALID", forbidden);
  // A dotted key is invalid at either level. Do not echo a descendant
  // in the segment diagnostic when the host supplies the whole engine patch.
  const checkDotted = (parent: string, object: object) => {
    for (const key of Object.keys(object)) {
      if (!key.includes(".")) continue;
      const field = inlineCaptureChangePath(`${parent}.${key}`, undefined);
      if (field) throw new RpcError("E_CONFIG_INVALID", field);
    }
  };
  checkDotted(prefix, patch);
  if (prefix === "engine") {
    const options = patch.captureChunkingJev;
    if (options && typeof options === "object" && !Array.isArray(options)) {
      checkDotted("engine.captureChunkingJev", options);
    }
  }
  const out: { key: string; value: unknown }[] = [];
  const walk = (path: string, v: unknown, depth: number) => {
    if (depth > 32) throw new Error(`configuration patch under ${prefix} is nested too deeply (or cyclic)`);
    if (v !== null && typeof v === "object" && !Array.isArray(v)) { for (const [k, x] of Object.entries(v)) walk(`${path}.${segment(k)}`, x, depth + 1); return; }
    out.push({ key: path, value: v });
  };
  // A key with a dot would address a different path than the one written; `__proto__` is never a configuration key.
  const segment = (k: string): string => {
    if (k === "" || k.includes(".") || k === "__proto__") throw new Error(`configuration patch key ${JSON.stringify(k.slice(0, 40))} is not a valid key`);
    return k;
  };
  for (const [k, v] of Object.entries(patch)) walk(`${prefix}.${segment(k)}`, v, 0);
  return out;
}

export async function openConfigSource(o: ConfigSourceOptions): Promise<ConfigSource> {
  const log = o.logger;
  const backoff = o.rewatchMs ?? { initial: 1000, max: 30_000 };
  const listeners = new Set<(prev: HarnessConfig, next: HarnessConfig, plan: Plan) => void>();
  let watch: ConfigWatch | null = null; let detach: (() => void) | null = null;
  let current: HarnessConfig; let revision: string | null = null; let closed = false;
  let fileStamp = "";
  let builtWith: HarnessConfig; let pending = false; // recomputed per change, so core.status stays cheap (B11)
  let retryTimer: NodeJS.Timeout | null = null; let retryDelay = backoff.initial;
  let chain: Promise<void> = Promise.resolve(); // re-watches run one at a time

  /** A supervisor snapshot or push, or null (logged) when it fails the schema. */
  const accept = (config: Record<string, unknown>, rev: string, what: string): HarnessConfig | null => {
    const r = validateConfig(config);
    if (r.ok) {
      try { if (builtWith) assertSharedEnginePrivacy(r.config, builtWith.engine as Record<string, unknown>); return r.config; }
      catch (err) { log?.warn(`${what} requires the running engine to restart first; ignored`, { err }); return null; }
    }
    const details = inlineCaptureCredentialPath(config) ? { errors: r.errors } : { revision: rev, errors: r.errors };
    log?.warn(`${what} is invalid; ignored`, details);
    return null;
  };
  const commit = (next: HarnessConfig, rev: string | null) => {
    const prev = current; current = next; revision = rev;
    pending = restartPlan(builtWith, next).restart.core;
    const plan = restartPlan(prev, next);
    if (plan.changed.length === 0) return;
    logConfigWarnings(log, configurationWarnings(next));
    for (const fn of [...listeners]) {
      try { fn(prev, next, plan); } catch (err) { log?.error("config change listener failed", { err }); }
    }
  };
  let preparation: Promise<void> | null = null;
  let waiting: { next: HarnessConfig; revision: string | null } | null = null;
  const refusedPreparation = (): void => log?.warn(
    "configuration sensitivity metadata is unavailable; the running configuration stays; repair module manifests and retry", {});
  const apply = (next: HarnessConfig, rev: string | null): void => {
    if (closed) return;
    assertSharedEnginePrivacy(next, builtWith.engine as Record<string, unknown>);
    if (preparation) {
      // One pending candidate, not an unbounded queue of complete configurations during slow filesystem reads.
      waiting = { next, revision: rev };
      return;
    }
    let prepared: void | Promise<void>;
    try { prepared = o.prepareChange?.(current, next); }
    catch { refusedPreparation(); return; }
    if (!prepared) { commit(next, rev); return; }
    preparation = Promise.resolve(prepared)
      .then(() => { if (!closed) commit(next, rev); })
      .catch(refusedPreparation)
      .finally(() => {
        preparation = null;
        const candidate = waiting;
        waiting = null;
        if (candidate) apply(candidate.next, candidate.revision);
      });
  };
  const preparedChanges = async (): Promise<void> => {
    while (preparation) await preparation;
  };
  /** Makes `w` the live watch: its pushes are applied from now on, then whatever it holds now (the snapshot plus any
   *  push that arrived before this listener, I1) is applied if it differs from what runs. */
  const follow = (w: ConfigWatch): boolean => {
    const next = accept(w.config, w.revision, "supervisor configuration");
    if (!next) return false;
    detach?.();
    watch = w;
    const offChange = w.onChange((c) => {
      const pushed = accept(c.config, c.revision, "pushed configuration");
      if (pushed) apply(pushed, c.revision);
    });
    const offClose = w.onClose(() => { if (watch === w) lost(); });
    detach = () => { offChange(); offClose(); };
    retryDelay = backoff.initial;
    apply(next, w.revision);
    return true;
  };
  /** M1: the watch connection ended. What runs now is config.json, and re-watching starts. */
  const lost = () => {
    detach?.(); detach = null; watch = null;
    if (closed) return;
    log?.warn("supervisor configuration watch lost; reading config.json and re-watching", { revision });
    readFile();
    scheduleRetry();
  };
  /** Applies config.json (never written here); an unreadable or invalid file keeps what runs. */
  const readFile = () => {
    try { apply(readConfigFile(o.layout.configPath), null); }
    catch (err) {
      // Passing an Error to the writer also emits its stack, including local paths.
      const details = err instanceof ConfigInvalid && err.fieldOnly ? { errors: err.errors } : { err };
      log?.warn("config.json unreadable; the running configuration stays", details);
    }
  };
  const scheduleRetry = () => {
    if (closed || retryTimer || watch) return;
    const delay = retryDelay; retryDelay = Math.min(backoff.max, retryDelay * 2);
    retryTimer = setTimeout(() => { retryTimer = null; void rewatch(false); }, delay);
    retryTimer.unref();
  };
  const tryWatch = async (attempts?: number): Promise<ConfigWatch | null> => {
    try {
      return await watchSupervisorConfig({ home: o.layout.home, ...(attempts !== undefined ? { attempts } : {}), ...(o.connectTimeoutMs !== undefined ? { connectTimeoutMs: o.connectTimeoutMs } : {}) });
    } catch {
      return null;
    }
  };
  /** One re-watch. On success the new watch is followed before the old one is closed (I1); on failure config.json is
   *  read (when no watch is live) and re-watching goes on with backoff. */
  const rewatch = (explicit: boolean): Promise<void> => {
    chain = chain.then(async () => {
      if (closed) return;
      if (retryTimer) { clearTimeout(retryTimer); retryTimer = null; }
      const w = await tryWatch(1);
      if (closed) { await w?.close(); return; }
      if (w) {
        const old = watch;
        const from = revision;
        if (!follow(w)) { await w.close(); if (!watch) scheduleRetry(); return; }
        await preparedChanges();
        log?.info("configuration re-watched", { revision, previousRevision: from });
        if (old && old !== w) await old.close().catch(() => {});
        return;
      }
      if (explicit) log?.warn("supervisor configuration re-watch failed", { live: watch !== null });
      if (!watch) { readFile(); await preparedChanges(); scheduleRetry(); }
    });
    return chain;
  };

  let first: ConfigWatch | null = null;
  if (o.supervised) {
    first = await tryWatch(o.attempts);
    if (!first) log?.warn("supervisor configuration unavailable; reading config.json", {});
  }
  if (first) {
    const forbidden = inlineCaptureCredentialPath(first.config);
    if (forbidden) {
      await first.close();
      throw new ConfigInvalid(null, [forbidden]);
    }
  }
  const snapshot = first ? accept(first.config, first.revision, "supervisor configuration") : null;
  if (first && !snapshot) { await first.close(); first = null; }
  // M4: a supervised core never writes config.json (the supervisor owns it), so its fallback reads without creating
  // or migrating the file; a standalone core keeps loadConfig (defaults written, migration persisted).
  current = snapshot ?? (o.supervised ? readConfigFile(o.layout.configPath) : loadConfig(o.layout.configPath).config); // ConfigInvalid propagates: the core exits 2 (B18)
  builtWith = current;
  logConfigWarnings(log, configurationWarnings(current));
  if (first) follow(first);
  else if (o.supervised) scheduleRetry(); // M1: a supervised core that missed the start window keeps trying

  const refreshFile = () => {
    if (watch || closed) return;
    let stamp: string;
    try { const st = statSync(o.layout.configPath); stamp = `${st.ino}:${st.mtimeMs}:${st.ctimeMs}:${st.size}`; } catch { stamp = "missing"; }
    if (stamp !== fileStamp) { fileStamp = stamp; readFile(); }
  };
  // A standalone/fallback Core also invalidates idle model pickers when an accepted file edit arrives.
  // Per-admission refresh remains authoritative; the watcher makes the notice prompt, and the poll below makes it certain
  // when the OS watcher is unavailable, still starting, or coalesces events.
  let fileWatch: ReturnType<typeof watchDirectory> | undefined;
  const filePoll = setInterval(refreshFile, o.filePollMs ?? FILE_POLL_MS); filePoll.unref();
  try {
    fileWatch=(o.watchDirectory ?? watchDirectory)(dirname(o.layout.configPath),(_event,file)=>{
      if(file===null || String(file)===basename(o.layout.configPath))refreshFile();
    });
    fileWatch.unref();fileWatch.on("error",err=>log?.warn("configuration file watch unavailable; admission reads remain active",{err}));
  } catch(err) {log?.warn("configuration file watch unavailable; admission reads remain active",{err});}

  return {
    current: () => {refreshFile();return current;},
    get source() { return watch ? "supervisor" as const : "file" as const; },
    revision: () => revision,
    restartPending: () => pending,
    onChange(fn) { listeners.add(fn); return () => { listeners.delete(fn); }; },
    resubscribe: () => rewatch(true),
    set(changes) {
      if (!watch) return null;
      if (revision !== watch.revision) return Promise.reject({ error: "E_NOT_AVAILABLE", reason: "config-policy-unavailable" });
      return watch.set(changes).then(async result => {
        // The RPC reply can precede the corresponding push. Read an authoritative snapshot in that case.
        if (!closed && watch && watch.revision !== result.revision) await rewatch(true);
        await preparedChanges();
        // A rejected or superseded disclosure policy cannot authorize a follow-up operation.
        if (closed || !watch || watch.revision !== result.revision || revision !== result.revision)
          throw { error: "E_NOT_AVAILABLE", reason: "config-policy-unavailable" };
      });
    },
    async setDuringImport(run, changes) {
      if (closed || !watch?.setDuringImport) throw { error: "E_NOT_AVAILABLE", reason: "import-config-transport" };
      await watch.setDuringImport(run, changes);
    },
    async close() {
      closed = true;
      waiting = null;
      fileWatch?.close(); clearInterval(filePoll);
      if (retryTimer) { clearTimeout(retryTimer); retryTimer = null; }
      detach?.(); detach = null;
      const w = watch; watch = null;
      await w?.close().catch(() => {});
    },
  };
}
