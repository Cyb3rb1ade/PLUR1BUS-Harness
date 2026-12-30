import { closeSync, existsSync, fstatSync, lstatSync, mkdirSync, openSync, readSync, renameSync, rmSync, writeSync, type WriteStream } from "node:fs";
import { dirname } from "node:path";
import { createSecurePath } from "./secure-path.ts";

/** Severity levels accepted by {@link HarnessLogger}. */
export type Level = "debug" | "info" | "warn" | "error";
const ORDER: Record<Level, number> = { debug: 10, info: 20, warn: 30, error: 40 };

/** Structured JSON-lines logger used by the harness and its modules. */
export interface HarnessLogger {
  debug(msg: string, fields?: Record<string, unknown>): void;
  info(msg: string, fields?: Record<string, unknown>): void;
  warn(msg: string, fields?: Record<string, unknown>): void;
  error(msg: string, fields?: Record<string, unknown>): void;
  child(fields: Record<string, unknown>): HarnessLogger;
  setLevel(level: Level): void;
  /** `logs.maxBytes` / `logs.keep` changed (a live key): applies from the next write on. No-op for a stream sink. */
  setRotation(o: { maxBytes: number; keep: number }): void;
  close(): Promise<void>;
}

/** An Error as a plain object (name, message, stack) so it survives JSON; anything else as is. */
export function serializeError(v: unknown): unknown {
  return v instanceof Error ? { name: v.name, message: v.message, stack: v.stack } : v;
}

/** A line sink that rotates by size (S17): checked before each write, `<file>.1` newest … `<file>.<keep>` oldest.
 *  Synchronous appends, so a rotation never races a queued write and every line lands in exactly one file. */
function rotatingSink(file: string, maxBytes: number, keep: number): { write(line: string): void; close(): void; setLimits(maxBytes: number, keep: number): void } {
  let closed = false;
  let fd: number | null = null; let size = 0;
  // A crash or a full disk leaves half a line. What is written right behind it is lost with it, so it gets its end first.
  let torn = false;
  const open = () => {
    fd = openSync(file, "a+", 0o600); size = fstatSync(fd).size;
    const last = Buffer.alloc(1);
    torn = size > 0 && readSync(fd, last, 0, 1, size - 1) === 1 && last[0] !== 0x0a;
  };
  function rotate(): void {
    if (fd !== null) { closeSync(fd); fd = null; }
    try {
      rmSync(`${file}.${keep}`, { force: true });
      for (let i = keep - 1; i >= 1; i--) if (existsSync(`${file}.${i}`)) renameSync(`${file}.${i}`, `${file}.${i + 1}`);
      renameSync(file, `${file}.1`);
    } catch { /* e.g. a reader holds a file open on Windows: keep appending, retry at the next write */ }
    open();
  }
  open();
  return {
    // A logger failure never escapes into the caller (timer callbacks, stop steps): the line is dropped, and a
    // file that could not be reopened is reopened lazily on the next write.
    write(line) {
      if (closed) return;
      try {
        if (fd === null) open();
        if (size > 0 && size + Number(torn) + Buffer.byteLength(line) > maxBytes) rotate();
        const buf = Buffer.from(torn ? `\n${line}` : line, "utf8");
        torn = writeSync(fd!, buf) < buf.length; size += buf.length;
      } catch { /* dropped */ }
    },
    close() { closed = true; if (fd !== null) { try { closeSync(fd); } catch { /* already gone */ } fd = null; } },
    setLimits(m, k) { maxBytes = m; keep = Math.max(1, k); },
  };
}

/** Creates a secured logger that writes structured records to a rotating file or the supplied stream. */
export function createLogger(o: { file: string; level: Level; role: string; stream?: WriteStream; maxBytes?: number; keep?: number }): HarnessLogger {
  const logDir = dirname(o.file);
  mkdirSync(logDir, { recursive: true, mode: 0o700 });
  const dirType = lstatSync(logDir);
  if (!dirType.isDirectory()) throw new Error("logger path is not a directory");
  const secured = createSecurePath()(logDir, { mode: 0o700 });
  if (!secured.applied) throw new Error(`cannot secure logger directory: ${secured.reason ?? "unknown error"}`);
  // The file sink is synchronous even without rotation: a stream opens its file later, on its own, so a logger nobody
  // closed wrote into its directory after the owner removed it, and a write after close() raised on the stream.
  const sink = o.stream
    ? (() => {
      const stream = o.stream;
      return { write: (line: string) => { if (!stream.writableEnded) stream.write(line); }, close: () => new Promise<void>((res) => stream.end(() => res())), setLimits: () => {} };
    })()
    : rotatingSink(o.file, o.maxBytes ?? Number.POSITIVE_INFINITY, Math.max(1, o.keep ?? 5));
  let level = o.level;
  const make = (base: Record<string, unknown>): HarnessLogger => {
    const write = (lvl: Level, msg: string, fields?: Record<string, unknown>) => {
      if (ORDER[lvl] < ORDER[level]) return;
      const rec: Record<string, unknown> = { at: new Date().toISOString(), level: lvl, role: o.role, ...base, ...fields, msg };
      for (const k of Object.keys(rec)) rec[k] = serializeError(rec[k]);
      sink.write(`${JSON.stringify(rec)}\n`);
    };
    return {
      debug: (m, f) => write("debug", m, f), info: (m, f) => write("info", m, f), warn: (m, f) => write("warn", m, f), error: (m, f) => write("error", m, f),
      child: (fields) => make({ ...base, ...fields }),
      setLevel: (l) => { level = l; },
      setRotation: (r) => { sink.setLimits(r.maxBytes, r.keep); },
      close: async () => { await sink.close(); },
    };
  };
  return make({});
}

/** A logger that drops everything (a control server created without one). */
export function silentLogger(): HarnessLogger {
  const l: HarnessLogger = {
    debug: () => {}, info: () => {}, warn: () => {}, error: () => {},
    child: () => l, setLevel: () => {}, setRotation: () => {}, close: async () => {},
  };
  return l;
}
