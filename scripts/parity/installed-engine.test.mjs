import assert from "node:assert/strict";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { useInstalledEngine } from "../../crates/plur1bus-engine/tests/fixtures/helpers/installed-engine.mjs";

test("rejects a workspace package whose facade bytes do not match its pin", () => {
  const installed = useInstalledEngine();
  const work = mkdtempSync(join(tmpdir(), "engine-receipt-"));
  try {
    const name = "@cyb3rb1ade/plur1bus-memory";
    const store = join(work, "node_modules/.pnpm");
    const slot = join(store, "fixture-slot/node_modules", name);
    const coreModules = join(work, "packages/core/node_modules");
    mkdirSync(join(slot, "engine"), { recursive: true });
    mkdirSync(join(coreModules, "@cyb3rb1ade"), { recursive: true });
    copyFileSync(join(installed.root, "package.json"), join(slot, "package.json"));
    writeFileSync(join(slot, "engine/create-engine.js"), "// Different facade bytes for this negative test.\n");
    symlinkSync(slot, join(coreModules, name), "junction");
    for (const [source, destination] of [
      ["../../packages/core/package.json", "packages/core/package.json"],
      ["../../pnpm-lock.yaml", "pnpm-lock.yaml"],
      ["../../pnpm-lock.yaml", "node_modules/.pnpm/lock.yaml"],
    ]) {
      copyFileSync(new URL(source, import.meta.url), join(work, destination));
    }
    assert.throws(() => useInstalledEngine(work), /installed Engine package and facade do not match/);
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
});
