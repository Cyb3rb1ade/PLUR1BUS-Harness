/** A cold, complete baseline for supervised imports. Engine owners must be closed before these operations. */
import { lstat, mkdir, rename, rm, rmdir } from "node:fs/promises";
import { join } from "node:path";
import { createSecurePath } from "@plur1bus/module-api";
import { maintenanceRunDirectory } from "./maintenance-journal.ts";
import {
  boundRoots, checkTargetBytes, coldDigest, inspectColdRestore, loadColdManifest, type ColdBaseline, type ColdManifest,
} from "./target-config.ts";
import {
  coldUnavailable, noLinkedSegments, preservedPaths, privateBytes,
  scanMutationRoot, streamRegular, syncDirectory, type ColdEntry, type ColdRoot, type MutationRoot,
} from "./maintenance-files.ts";
export { fingerprintMutationRoots } from "./target-fingerprint.ts";

export type { MutationRoot } from "./maintenance-files.ts";

export interface ColdSnapshotOptions {
  home: string;
  runId: string;
  roots: readonly MutationRoot[];
  config: Buffer | null;
  signal?: AbortSignal;
  maxBytes?: number;
  /** A resumed run must retain the authenticated original baseline. */
  expectedSha256?: string;
}

export interface ColdRestoreOptions extends ColdBaseline {
  restoreConfig: (sha256: string | null) => Promise<void>;
}

const sourceFile = (base: string, root: ColdRoot, entry: ColdEntry) => join(base, "roots", root.id, entry.path);

async function verifyCopies(base: string, manifest: ColdManifest): Promise<void> {
  for (const root of manifest.roots) {
    for (const entry of root.entries) {
      const path = sourceFile(base, root, entry);
      if (entry.kind === "file") {
        await streamRegular(path, { expected: { sha256: entry.sha256!, size: entry.size! } });
      } else {
        await noLinkedSegments(path);
        if (!(await lstat(path)).isDirectory()) throw coldUnavailable();
      }
    }
  }
}

/** Reopening on resume reuses the first cold baseline; it must never snapshot a partially imported target. */
export async function createColdSnapshot(options: ColdSnapshotOptions) {
  const run = maintenanceRunDirectory(options.home, options.runId);
  const roots = boundRoots(options.home, options.runId, options.roots);
  const base = join(run, "cold-snapshot");
  const pending = join(run, ".cold-snapshot.pending");
  let owned = false;
  try {
    const existing = await lstat(base).catch(error => {
      if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
      return undefined;
    });
    if (existing) {
      const result = await loadColdManifest(base, options.runId, roots, options.expectedSha256);
      await verifyCopies(base, result.manifest);
      return { sha256: result.sha256, bytes: result.bytes };
    }
    if (options.expectedSha256) throw coldUnavailable();
    const config = options.config === null ? null : Buffer.from(options.config);
    if (config) checkTargetBytes(config);
    await noLinkedSegments(pending, true);
    await rm(pending, { recursive: true, force: true });
    await mkdir(pending, { mode: 0o700 });
    owned = true;
    if (!createSecurePath()(pending, { mode: 0o700 }).applied) throw coldUnavailable();
    await mkdir(join(pending, "roots"), { mode: 0o700 });
    const maximum = options.maxBytes ?? Number.MAX_SAFE_INTEGER;
    if (!Number.isSafeInteger(maximum) || maximum < 0) throw coldUnavailable();
    let bytes = config?.length ?? 0;
    if (bytes > maximum) throw coldUnavailable();
    if (config) await privateBytes(join(pending, "config.json"), config);
    const copied: ColdRoot[] = [];
    for (const root of roots) {
      if (root.kind === "directory") await mkdir(join(pending, "roots", root.id), { mode: 0o700 });
      copied.push(await scanMutationRoot(root, { signal: options.signal, file: async (full, path) => {
        const result = await streamRegular(full, { signal: options.signal, maximum: maximum - bytes,
          destination: join(pending, "roots", root.id, path) });
        bytes += result.size;
        return result;
      } }));
      for (const entry of copied.at(-1)!.entries) {
        if (entry.kind === "directory") await mkdir(join(pending, "roots", root.id, entry.path),
          { recursive: true, mode: 0o700 });
      }
    }
    const manifest: ColdManifest = { schema: "import.cold-snapshot/1", runId: options.runId, roots: copied,
      config: { existed: config !== null, sha256: config ? coldDigest(config) : null,
        size: config?.length ?? 0 }, bytes };
    const raw = Buffer.from(JSON.stringify(manifest) + "\n");
    if (raw.length > 32 * 1024 * 1024) throw coldUnavailable();
    await privateBytes(join(pending, "manifest.json"), raw);
    options.signal?.throwIfAborted();
    await syncDirectory(pending);
    await rename(pending, base);
    owned = false;
    await syncDirectory(run);
    return { sha256: coldDigest(raw), bytes };
  } catch {
    throw coldUnavailable();
  } finally {
    if (owned) await rm(pending, { recursive: true, force: true });
  }
}

async function restoreRoot(base: string, before: ColdRoot, current: ColdRoot): Promise<void> {
  const keepPaths = preservedPaths(before);
  const wanted = new Map(before.entries.map(entry => [entry.path, entry]));
  for (const entry of [...current.entries].sort((a, b) => b.path.length - a.path.length)) {
    const baseline = wanted.get(entry.path);
    if (baseline?.kind === entry.kind) continue;
    if (keepPaths.some(keep => keep.startsWith(entry.path + "/"))) continue;
    const path = join(before.path, entry.path);
    if (entry.kind === "directory") await rmdir(path);
    else await rm(path, { force: true });
  }
  if (!before.existed) {
    if (current.existed && !keepPaths.length) {
      if (before.kind === "directory") await rmdir(before.path);
      else await rm(before.path, { force: true });
    }
    return;
  }
  if (before.kind === "directory") await mkdir(before.path, { recursive: true, mode: 0o700 });
  for (const entry of before.entries) {
    const target = join(before.path, entry.path);
    if (entry.kind === "directory") await mkdir(target, { recursive: true, mode: 0o700 });
    else await streamRegular(sourceFile(base, before, entry), {
      destination: target, expected: { sha256: entry.sha256!, size: entry.size! },
    });
  }
}

/** All backup hashes and current target path types are verified before the first restorative mutation. */
export async function restoreColdSnapshot(options: ColdRestoreOptions): Promise<void> {
  try {
    const { base, roots, manifest } = await inspectColdRestore(options);
    await verifyCopies(base, manifest);
    const current: ColdRoot[] = [];
    for (const root of roots) current.push(await scanMutationRoot(root));
    // Only the offline writer secures the run directory, after validating the baseline.
    maintenanceRunDirectory(options.home, options.runId, { create: true });
    for (let index = 0; index < roots.length; index++) await restoreRoot(base, manifest.roots[index]!, current[index]!);
    await options.restoreConfig(manifest.config.sha256);
  } catch {
    throw coldUnavailable();
  }
}
