#!/usr/bin/env node
// Re-record fixtures that use only the installed Engine and Harness test helpers.
// Compare reference bytes after removing receipts for the unpublished Engine test-helper tree.
// All receipts for installed Engine sources are compared.
import { spawnSync } from "node:child_process";
import { copyFileSync, cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { useInstalledEngine } from "../../crates/plur1bus-engine/tests/fixtures/helpers/installed-engine.mjs";

const workspace = fileURLToPath(new URL("../../", import.meta.url));
const fixtures = "crates/plur1bus-engine/tests/fixtures";
const captureRecordings = [
  ["accept", ["golden/accept.json"]],
  ["classifier", ["golden/classifier.json"]],
  ["durable-merge", ["golden/durable-merge.json"]],
  ["normal-store-candidates", ["golden/normal-store-candidates.json"]],
  ["normal-store-effects", ["golden/normal-store-effects.json"]],
  ["normal-store-merge", ["golden/normal-store-merge.json"]],
  ["normal-store-new", ["golden/normal-store-new.json"]],
  ["pipeline-boundaries", ["golden/pipeline-boundaries.json"]],
  ["reminder-store", ["golden/reminder-store.json"]],
  ["rows", ["golden/rows.json", "golden/chunk-plans.json", "golden/dedupe.json",
    "golden/chunk-decider.json", "golden/schema-seed.json", "golden/chunk-expansions.json", "llm/rows.json"]],
];

const recordings = [
  ...captureRecordings.map(([recorder, outputs]) => [
    `capture/record-${recorder}.mjs`,
    outputs.map(output => `capture/${output}`),
  ]),
  ["ops/record-reembedding-validation.mjs", ["ops/golden/reembedding-validation.json"]],
];

function baseline(file) {
  const bytes = readFileSync(file, "utf8");
  const document = JSON.parse(bytes);
  const receipts = [document, document.provenance, document.metadata].find(value => Array.isArray(value?.sourceHashes));
  if (!receipts) return bytes;
  const filtered = receipts.sourceHashes.filter(receipt => !receipt.pathParts.join("").startsWith("tests/helpers/"));
  if (filtered.length === receipts.sourceHashes.length) return bytes;
  receipts.sourceHashes = filtered;
  return JSON.stringify(document, null, 2) + "\n";
}

function check(work) {
  const copies = join(work, fixtures);
  cpSync(join(workspace, fixtures), join(work, fixtures), { recursive: true });
  mkdirSync(join(work, "packages/core"), { recursive: true });
  for (const dir of ["node_modules", "packages/core/node_modules"]) {
    symlinkSync(join(workspace, dir), join(work, dir), "junction");
  }
  copyFileSync(join(workspace, "pnpm-lock.yaml"), join(work, "pnpm-lock.yaml"));
  copyFileSync(join(workspace, "packages/core/package.json"), join(work, "packages/core/package.json"));
  const scratch = join(work, "tmp");
  mkdirSync(scratch, { mode: 0o700 });
  const deniedFetch = "data:text/javascript,globalThis.fetch=async()=>{throw new Error('network is disabled during Engine recording')}";
  for (const [recorder, outputs] of recordings) {
    for (const file of outputs) rmSync(join(copies, file));
    const result = spawnSync(process.execPath, ["--import", deniedFetch, join(copies, recorder)], {
      cwd: work, timeout: 120_000,
      env: { PATH: process.env.PATH, TMPDIR: scratch, TZ: "UTC", PLUR1BUS_SECRETS_KEYRING: "memory", PLUR1BUS_ALLOW_TEST_INTERNALS: "1" },
    });
    if (result.status !== 0) throw new Error(`${recorder}: recorder failed (${result.error?.code ?? result.signal ?? result.status})`);
    for (const file of outputs) {
      const expected = baseline(join(workspace, fixtures, file));
      if (readFileSync(join(copies, file), "utf8") !== expected) {
        throw new Error(`${recorder}: ${file} differs from its checked-in recording`);
      }
    }
    console.log(`${recorder}: ${outputs.length} recording(s) reproduced`);
  }
}

const { pin } = useInstalledEngine(workspace);
const work = mkdtempSync(join(tmpdir(), "engine-recordings-"));
try {
  console.log(`Checking Engine recordings at ${pin}`);
  check(work);
} finally {
  rmSync(work, { recursive: true, force: true });
}
