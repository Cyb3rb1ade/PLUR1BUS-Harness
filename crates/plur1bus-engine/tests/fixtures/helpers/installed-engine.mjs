// Source for recorders that use the Harness's frozen Engine dependency.
import { createHash } from "node:crypto";
import { readFileSync, readdirSync, realpathSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

const enginePackage = "@cyb3rb1ade/plur1bus-memory";
const repo = fileURLToPath(new URL("../../../../../", import.meta.url));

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
  // The actual package-store slot must match the locked Core importer, not
  // merely any package with the same name somewhere in the virtual store.
  const link = join(workspace, "packages/core/node_modules", enginePackage);
  const localManifest = realpathSync(join(link, "package.json"));
  if (localManifest !== packageFile || JSON.parse(readFileSync(packageFile, "utf8")).name !== enginePackage) {
    throw new Error("the Core Engine link does not match package resolution");
  }
  return { pin, root: dirname(packageFile), require: createRequire(packageFile) };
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
