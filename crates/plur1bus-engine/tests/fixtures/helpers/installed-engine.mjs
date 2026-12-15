// Source for recorders that use the Harness's frozen Engine dependency.
import { createHash } from "node:crypto";
import { readFileSync, readdirSync, realpathSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

const enginePackage = "@cyb3rb1ade/plur1bus-memory";
const repo = fileURLToPath(new URL("../../../../../", import.meta.url));

// Independently recorded from the two frozen Harness installations. This
// attests the selected package and facade even when a pnpm link is stale.
const installedSources = new Map([
  ["9f34008c143c5da87b2194b5a28442b407ff8ba7", [
    "a9410bb3358de13e6de90824d7236ae7586323aa22887f0ff3a6d978de09cea0",
    "616601790f1859fee2a61494bfd2ed8cd82874bdc759c37b8e5295c183028ed6",
  ]],
  ["371d1da321000a5b596a7edf45b1f292059a4711", [
    "527529bd5fd393242c0004d991bbcb286fe677c6698f9f46de0aeede3c261973",
    "0410db25c192fc05d4d50c8c74c95ae8e3096ff45e66d9ceb5e2cde98226acde",
  ]],
]);


export function useInstalledEngine(workspace = repo) {
  if (process.version !== "v24.21.0") throw new Error("recording requires Node 24.21.0");
  const manifest = join(workspace, "packages/core/package.json");
  const spec = JSON.parse(readFileSync(manifest, "utf8")).dependencies?.[enginePackage];
  const pin = /^git\+https:\/\/github\.com\/[^/#]+\/[^/#]+\.git#([a-f0-9]{40})$/.exec(spec)?.[1];
  if (!pin) throw new Error("the Engine dependency must be pinned to an exact Git commit");

  const modules = realpathSync(join(workspace, "node_modules"));
  const packageFile = realpathSync(createRequire(manifest).resolve(enginePackage + "/package.json"));
  if (!relative(modules, packageFile).startsWith(".pnpm" + sep)) {
    throw new Error("the Engine must resolve from the workspace pnpm install");
  }
  const lock = readFileSync(join(workspace, "pnpm-lock.yaml"), "utf8");
  const installed = readFileSync(join(modules, ".pnpm/lock.yaml"), "utf8");
  if (lock !== installed || !lock.includes("specifier: " + spec)) {
    throw new Error("the Engine install does not match the pinned workspace lockfile");
  }
  // Require the Core importer to resolve through its own installation link.
  const link = join(workspace, "packages/core/node_modules", enginePackage);
  const localManifest = realpathSync(join(link, "package.json"));
  if (localManifest !== packageFile || JSON.parse(readFileSync(packageFile, "utf8")).name !== enginePackage) {
    throw new Error("the Core Engine link does not match package resolution");
  }
  const root = dirname(packageFile);
  const expected = installedSources.get(pin);
  if (!expected || digest(packageFile) !== expected[0] || digest(join(root, "engine/create-engine.js")) !== expected[1]) {
    throw new Error("the installed Engine package and facade do not match the recorded pin");
  }
  return { pin, root, require: createRequire(packageFile) };
}

const digest = file => createHash("sha256").update(readFileSync(file)).digest("hex");

export function engineSourceHashes(root) {
  function list(folder) {
    return readdirSync(join(root, folder), { withFileTypes: true }).flatMap(entry => {
      const file = folder + "/" + entry.name;
      if (entry.isDirectory()) return list(file);
      if (entry.isFile() && /\.(?:js|json)$/.test(file)) return [file];
      return [];
    });
  }
  const marker = ["open", "claw"].join("");
  const files = [...list("engine"), ...list("lib"), "package.json", marker + ".plugin.json"].sort();
  return files.map(file => ({ pathParts: file.split(marker), sha256: digest(join(root, file)) }));
}
