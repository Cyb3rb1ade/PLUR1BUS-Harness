import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { lstat, readFile, readdir } from "node:fs/promises";
import { join } from "node:path";
import { promisify } from "node:util";

type Inspect = (text: string) => void;
const execute = promisify(execFile);

export async function scanFiles(root: string, check: Inspect, maxBytes = 16 * 1024 * 1024) {
  let bytes = 0;
  const visit = async (path: string): Promise<void> => {
    for (const entry of await readdir(path, { withFileTypes: true })) {
      const file = join(path, entry.name);
      if (entry.isDirectory()) await visit(file);
      else if (entry.isFile()) {
        const info = await lstat(file);
        bytes += info.size;
        assert.ok(bytes <= maxBytes, "bounded source/log leak scan");
        check((await readFile(file)).toString("utf8"));
      }
    }
  };
  await visit(root);
}

type Run = (file: string, args: string[]) => Promise<string>;

export async function inspectFinalLogs(
  cli: string, home: string, check: Inspect,
  run: Run = async (file, args) => (await execute(file, args, { encoding: "utf8" })).stdout,
): Promise<true> {
  const result = JSON.parse(await run(cli, ["--json", "--home", home, "daemon", "stop", "--budget-ms", "5000"]));
  assert.ok(result?.wasRunning === true && result.stopped === true, "SSH log inspection requires a confirmed supervisor stop");
  await scanFiles(join(home, "logs"), check);
  return result.stopped;
}
