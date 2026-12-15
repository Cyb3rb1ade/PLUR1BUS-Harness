// Release evidence for the attestation helper shipped beside the portable CLI.
import { spawnSync } from "node:child_process";
import { lstatSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { isAbsolute, join, toNamespacedPath } from "node:path";
import { fileURLToPath } from "node:url";
import { verifyHelper, type ExecFn, type HelperPin } from "../../packages/core/src/attestation/helper.ts";

const BIN = "PLUR1BUS_ATTEST_BIN";
const SHA256 = "PLUR1BUS_ATTEST_SHA256";
const TEAM_ID = "PLUR1BUS_ATTEST_TEAM_ID";
const THUMBPRINT = "PLUR1BUS_ATTEST_WIN_THUMBPRINT";
const EXPECTED_FILE = "attest-expected.json";
const OBSERVE = "PLUR1BUS_CI_ATTEST_OBSERVE";
const BOUND = "pins-bound\n";
const MAX_OUTPUT = 4 * 1024;

type Failure = "invalid-arguments" | "invalid-build-pins" | "invalid-portable-layout"
  | "cli-pin-handoff-failed" | "helper-verification-failed" | "invalid-probe";

class CheckFailure extends Error {
  readonly status: Failure;

  constructor(status: Failure) {
    super(status);
    this.status = status;
  }
}

function check(condition: unknown, status: Failure): asserts condition {
  if (!condition) throw new CheckFailure(status);
}

function jsonObject(text: string, status: Failure): Record<string, unknown> {
  let value: unknown;
  try { value = JSON.parse(text); } catch { throw new CheckFailure(status); }
  check(value !== null && typeof value === "object" && !Array.isArray(value), status);
  return value as Record<string, unknown>;
}

function readSmallObject(path: string, status: Failure): Record<string, unknown> {
  const stat = lstatSync(path);
  check(stat.isFile() && stat.size <= MAX_OUTPUT, status);
  return jsonObject(readFileSync(path, "utf8"), status);
}

function buildPins(path: string) {
  const values = readSmallObject(path, "invalid-build-pins");
  const sha256 = values[SHA256];
  check(typeof sha256 === "string" && sha256.length === 64 && !/[^a-f0-9]/u.test(sha256), "invalid-build-pins");
  const pin: HelperPin = { sha256 };
  const names = [SHA256];
  if (process.platform === "darwin") {
    const teamId = values[TEAM_ID];
    check(typeof teamId === "string" && teamId.length === 10 && !/[^A-Z0-9]/u.test(teamId), "invalid-build-pins");
    pin.macTeamId = teamId;
    names.push(TEAM_ID);
  }
  if (process.platform === "win32") {
    const thumbprint = values[THUMBPRINT];
    check(typeof thumbprint === "string" && thumbprint.length === 40 && !/[^A-F0-9]/u.test(thumbprint), "invalid-build-pins");
    pin.winThumbprint = thumbprint;
    names.push(THUMBPRINT);
  }
  check(Object.keys(values).every(name => names.includes(name)), "invalid-build-pins");
  return { values, pin, sha256 };
}

function samePath(actual: unknown, expected: unknown): boolean {
  return typeof actual === "string" && typeof expected === "string"
    && isAbsolute(actual) && isAbsolute(expected)
    // Rust canonicalize may add the Windows extended path prefix.
    && toNamespacedPath(actual) === toNamespacedPath(expected);
}

function observe(home: string): void {
  check(process.env[OBSERVE] === "1" && samePath(home, process.env.HOME), "cli-pin-handoff-failed");
  const expected = readSmallObject(join(home, EXPECTED_FILE), "cli-pin-handoff-failed");
  const received = Object.fromEntries(Object.entries(process.env)
    .filter(([name]) => name.toUpperCase().startsWith("PLUR1BUS_ATTEST_")));
  check(Object.keys(received).length === Object.keys(expected).length, "cli-pin-handoff-failed");
  for (const [name, value] of Object.entries(expected)) {
    const actual = received[name];
    check(name === BIN ? samePath(actual, value) : actual === value, "cli-pin-handoff-failed");
  }
  process.stdout.write(BOUND);
}

function privateEnv(home: string): NodeJS.ProcessEnv {
  // Start with an allowlist, including Windows's case-insensitive system keys. No inherited PLUR1BUS or Node overrides.
  const allowed = new Set(["PATH", "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "COMSPEC", "DISPLAY", "WAYLAND_DISPLAY"]);
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => allowed.has(key.toUpperCase())));
  return { ...env, HOME: home, USERPROFILE: home, LOCALAPPDATA: home, APPDATA: home, TMPDIR: home, TMP: home, TEMP: home };
}

function runChild(program: string, args: readonly string[], home: string, env: NodeJS.ProcessEnv, timeout: number) {
  return spawnSync(program, [...args], {
    cwd: home, env, input: "", encoding: "utf8", stdio: ["pipe", "pipe", "ignore"],
    windowsHide: true, timeout, killSignal: "SIGKILL", maxBuffer: MAX_OUTPUT,
  });
}

function probeAvailability(output: string): boolean {
  check(output.endsWith("\n"), "invalid-probe");
  const line = output.slice(0, -1).replace(/\r$/u, "");
  check(!/[\r\n]/u.test(line), "invalid-probe");
  const reply = jsonObject(line, "invalid-probe");
  check(reply.v === 1 && typeof reply.available === "boolean" && Object.keys(reply).length === 3, "invalid-probe");
  const label = reply.available ? reply.method : reply.reason;
  check(typeof label === "string" && label.trim() === label && /^[a-z0-9][a-z0-9-]{0,31}$/u.test(label), "invalid-probe");
  return reply.available;
}

async function evidence(root: string, pinFile: string) {
  check(["darwin", "win32", "linux"].includes(process.platform), "invalid-arguments");
  const { values, pin, sha256 } = buildPins(pinFile);
  const suffix = process.platform === "win32" ? ".exe" : "";
  const bin = join(realpathSync.native(root), "bin");
  const cli = join(bin, `plur1bus${suffix}`);
  const sibling = join(bin, `plur1bus-attest${suffix}`);
  check(lstatSync(bin).isDirectory() && lstatSync(cli).isFile() && lstatSync(sibling).isFile(), "invalid-portable-layout");
  const helper = realpathSync.native(sibling);
  const home = mkdtempSync(join(realpathSync.native(tmpdir()), "p1b-attest-evidence-"));
  try {
    const options = { mode: 0o600, flag: "wx" };
    writeFileSync(join(home, "config.json"), JSON.stringify({ core: { impl: "ts" }, engine: { implementation: "node" } }), options);
    writeFileSync(join(home, EXPECTED_FILE), JSON.stringify({ ...values, [BIN]: helper }), options);
    const env = privateEnv(home);
    const captured = runChild(cli, ["core", "run", "--home", home], home, {
      ...env, [OBSERVE]: "1", PLUR1BUS_NODE: process.execPath, PLUR1BUS_CORE_JS: fileURLToPath(import.meta.url),
    }, 15_000);
    check(!captured.error && captured.status === 0 && captured.stdout === BOUND, "cli-pin-handoff-failed");

    // Use the real verifier, with the same bounded and private subprocess environment for signature tools.
    const exec: ExecFn = async (file, args, settings) => {
      const verifyPath = settings?.env?.PLUR1BUS_VERIFY_PATH;
      const signatureEnv = verifyPath === undefined ? env : { ...env, PLUR1BUS_VERIFY_PATH: verifyPath };
      const result = runChild(file, args, home, signatureEnv, 10_000);
      check(!result.error && result.status !== null, "helper-verification-failed");
      return { code: result.status, stdout: result.stdout };
    };
    const spec = { path: helper, pin };
    const before = await verifyHelper(spec, { exec });
    check(before.ok, "helper-verification-failed");
    const result = runChild(helper, ["--probe"], home, env, 5_000);
    check(!result.error && result.status === 0, "invalid-probe");
    const probeAvailable = probeAvailability(result.stdout);
    const after = await verifyHelper(spec, { exec });
    check(after.ok && after.fingerprint === before.fingerprint, "helper-verification-failed");
    return { status: "verified", platform: process.platform, probeAvailable, helperSha256: sha256 };
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
}

const args = process.argv.slice(2);
if (args[0] === "--home") {
  try {
    check(args.length === 2, "cli-pin-handoff-failed");
    observe(args[1]);
  } catch {
    process.exitCode = 1;
  }
} else {
  try {
    check(args.length === 2, "invalid-arguments");
    process.stdout.write(`${JSON.stringify(await evidence(args[0], args[1]))}\n`);
  } catch (error) {
    const status = error instanceof CheckFailure ? error.status : "io-failed";
    process.stdout.write(`${JSON.stringify({ status, platform: process.platform, probeAvailable: null })}\n`);
    process.exitCode = 1;
  }
}
