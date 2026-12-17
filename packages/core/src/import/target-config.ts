// A projected import config retains only selected engine keys. Apply the same
// admission rule to the source object first, including the local rollback path.
import { createHash } from "node:crypto";
import { join, relative, sep } from "node:path";
import { INLINE_CAPTURE_PATH, inlineCaptureCredentialPath, inlineCaptureJsonPath } from "@plur1bus/config-schema";
import { connect, readRecordedPid, readRunToken, supervisorAddress, supervisorPidPath, supervisorTokenPath } from "@plur1bus/module-api";
import type { DaemonStatusResult } from "@plur1bus/rpc-schema";
import { ConfigInvalid, ConfigReadUnavailable, readConfigFile } from "../config-load.ts";
import { maintenanceRunDirectory } from "./maintenance-journal.ts";
import {
  checkedEntry, checkToolsSpelling, coldUnavailable, normalizedRoots, preservedPaths, readColdBytes,
  streamRegular, type ColdRoot, type MutationRoot,
} from "./maintenance-files.ts";
import { ImportError } from "./types.ts";

function invalid(field: string): never {
  throw new ImportError("E_CONFIG_INVALID", "config-invalid", field);
}

export function checkTargetCapture(config: unknown, parsedText?: string): void {
  const field = inlineCaptureCredentialPath(config) ?? (parsedText && inlineCaptureJsonPath(parsedText));
  if (field) invalid(field);
}

export function checkTargetBytes(bytes: Buffer): void {
  let raw: unknown;
  // Snapshots also round-trip opaque legacy files. Only a parsed field is in scope.
  const text = bytes.toString("utf8");
  try { raw = JSON.parse(text); } catch { return; }
  checkTargetCapture(raw, text);
}

/** Keep ordinary target discovery fallback, without turning a refusal into a default engine. */
export function rethrowTargetRefusal(error: unknown): void {
  if (error instanceof ConfigInvalid && error.fieldOnly) invalid(error.message);
}

// The Supervisor may have rejected an edit too large for the Core reader.
// Check its decision over the authenticated local connection without reading
// the file again or exposing unrelated status diagnostics.
async function supervisorRefusedCapture(home: string, signal?: AbortSignal): Promise<boolean> {
  const token = readRunToken(home, supervisorTokenPath(home));
  const pid = readRecordedPid(supervisorPidPath(home));
  const client = await connect({ endpoint: "supervisor", address: supervisorAddress(home), token,
    connectTimeoutMs: 1000, callTimeoutMs: 10000, ...(signal ? { signal } : {}),
    ...(pid === undefined ? {} : { expectedServerPid: pid }) });
  try {
    const status = await client.call<DaemonStatusResult>("daemon.status", {});
    const errors = status.config?.rejected?.errors;
    return Array.isArray(errors) && errors.length === 1 && errors[0] === INLINE_CAPTURE_PATH;
  } finally { await client.close(); }
}

/** Check the current file before claiming source data. Ordinary discovery
 * fallback stays in targetIdentity if no field refusal was established. */
export async function checkCurrentTarget(home: string, signal?: AbortSignal): Promise<void> {
  try { readConfigFile(join(home, "config.json")); }
  catch (error) {
    if (!(error instanceof ConfigInvalid)) throw error;
    rethrowTargetRefusal(error);
    if (error instanceof ConfigReadUnavailable) {
      const refused = await supervisorRefusedCapture(home, signal).catch(() => false);
      signal?.throwIfAborted();
      if (refused) invalid(INLINE_CAPTURE_PATH);
    }
  }
}

// The running Core and the offline worker must agree on the exact baseline.
// This module reads it. File replacement and recovery stay in the worker.
export interface ColdManifest {
  schema: "import.cold-snapshot/1";
  runId: string;
  roots: ColdRoot[];
  config: { existed: boolean; sha256: string | null; size: number };
  bytes: number;
}

export interface ColdBaseline {
  home: string;
  runId: string;
  roots: readonly MutationRoot[];
  sha256: string;
}

export const coldDigest = (bytes: Buffer) => createHash("sha256").update(bytes).digest("hex");

function rootBinding(root: MutationRoot) {
  return { id: root.id, path: root.path, kind: root.kind, preserve: root.preserve ?? [] };
}

export function boundRoots(home: string, runId: string, roots: readonly MutationRoot[]): MutationRoot[] {
  const result = normalizedRoots(roots);
  const run = join(home, "imports", runId);
  for (const root of result) {
    // Never recursively back up the rollback copy, its ancestors, or overlapping mutation authorities.
    const toRun = relative(root.path, run);
    if (!toRun.startsWith(".." + sep) && toRun !== ".." && !toRun.startsWith(sep)) throw coldUnavailable();
    for (const child of result) {
      if (root === child) continue;
      const rel = relative(root.path, child.path).split(sep).join("/");
      if (rel === "" || !rel.startsWith("../") && rel !== ".." && !rel.startsWith("/")) {
        if (!root.preserve?.some(keep => rel === keep || rel.startsWith(keep + "/"))) throw coldUnavailable();
      }
    }
  }
  return result;
}

export async function loadColdManifest(base: string, runId: string, roots: readonly MutationRoot[], sha256?: string) {
  const bytes = await readColdBytes(join(base, "manifest.json"), 32 * 1024 * 1024);
  if (sha256 !== undefined && coldDigest(bytes) !== sha256) throw coldUnavailable();
  const value: unknown = JSON.parse(bytes.toString("utf8"));
  if (!value || typeof value !== "object") throw coldUnavailable();
  const manifest = value as ColdManifest;
  if (manifest.schema !== "import.cold-snapshot/1" || manifest.runId !== runId || !Array.isArray(manifest.roots)
    || manifest.roots.length !== roots.length || !manifest.config || typeof manifest.config.existed !== "boolean"
    || !Number.isSafeInteger(manifest.config.size) || manifest.config.size < 0
    || !Number.isSafeInteger(manifest.bytes) || manifest.bytes < 0) throw coldUnavailable();
  for (let index = 0; index < roots.length; index++) {
    const root = manifest.roots[index]!;
    if (JSON.stringify(rootBinding(root)) !== JSON.stringify(rootBinding(roots[index]!))
      || typeof root.existed !== "boolean" || !Array.isArray(root.entries) || root.entries.length > 100_000) {
      throw coldUnavailable();
    }
    const keepPaths = preservedPaths(root);
    const seen = new Set<string>();
    for (const entry of root.entries) {
      if (!checkedEntry(entry, root) || seen.has(entry.path)
        || keepPaths.some(keep => entry.path === keep || entry.path.startsWith(keep + "/")
          || entry.kind === "file" && keep.startsWith(entry.path + "/"))) throw coldUnavailable();
      await checkToolsSpelling(root, entry.path);
      seen.add(entry.path);
    }
    if (!root.existed && root.entries.length) throw coldUnavailable();
  }
  if (manifest.config.existed) {
    if (typeof manifest.config.sha256 !== "string") throw coldUnavailable();
    const path = join(base, "config.json");
    await streamRegular(path, { maximum: 4 * 1024 * 1024, expected: {
      sha256: manifest.config.sha256, size: manifest.config.size,
    } });
    // The Supervisor validates these bytes again at config.restore. Refuse an
    // inadmissible baseline before reusing it or replacing the first root.
    const config = await readColdBytes(path, 4 * 1024 * 1024);
    if (config.length !== manifest.config.size || coldDigest(config) !== manifest.config.sha256) throw coldUnavailable();
    checkTargetBytes(config);
  } else if (manifest.config.sha256 !== null || manifest.config.size !== 0) {
    throw coldUnavailable();
  }
  return { manifest, sha256: coldDigest(bytes), bytes: manifest.bytes };
}

/** Use the journal's authenticated baseline at preflight and again after Core stops. */
export async function inspectColdRestore(options: ColdBaseline) {
  const roots = boundRoots(options.home, options.runId, options.roots);
  const base = join(maintenanceRunDirectory(options.home, options.runId, { create: false }), "cold-snapshot");
  const { manifest } = await loadColdManifest(base, options.runId, roots, options.sha256);
  return { base, roots, manifest };
}
