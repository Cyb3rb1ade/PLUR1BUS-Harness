import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";

const workflowDir = new URL("../../.github/workflows/", import.meta.url);

// Read the repository's block-style job steps, preserving expressions as configuration. This is deliberately
// limited to that layout; actionlint separately checks full YAML/GitHub Actions syntax.
function steps() {
  const found = [];
  for (const file of readdirSync(workflowDir).filter(file => /\.ya?ml$/.test(file))) {
    let job = "", current;
    for (const line of readFileSync(new URL(file, workflowDir), "utf8").split("\n")) {
      const heading = /^  ([\w-]+):\s*$/.exec(line);
      if (heading) { job = heading[1]; current = undefined; }
      if (/^      - /.test(line)) {
        current = { file, job, lines: [] };
        found.push(current);
      }
      if (current) current.lines.push(line);
    }
  }
  return found.map(step => ({ ...step, body: step.lines.join("\n") }));
}

function field(step, name) {
  const match = new RegExp(`^ {6}(?:- |  )${name}: (.+)$`, "m").exec(step.body);
  return match?.[1].replace(/ #.*$/, "").trim();
}

// Interpret only the atoms used by standalone cache saves. Unknown syntax fails the test instead of being skipped.
// An if expression without an explicit status function has GitHub's implicit success() guard.
function saveRuns(condition, { status, hit, populated }) {
  assert.ok(condition, "a cache save must declare its condition");
  const expression = condition.replace(/^\$\{\{\s*|\s*\}\}$/g, "");
  if (!/\b(?:always|success|failure|cancelled)\(\)/.test(expression) && status !== "success") return false;
  return expression.split(/\s*&&\s*/).map(atom => {
    if (atom === "success()") return status === "success";
    if (atom === "always()") return true;
    if (/^steps\.[\w-]+\.outputs\.cache-hit != 'true'$/.test(atom)) return !hit;
    if (atom === "hashFiles('.models-cache/**') != ''") return populated;
    assert.fail(`uninterpreted cache save condition: ${atom}`);
  }).every(Boolean);
}

test("standalone cache saves run only after success, with populated content and a cache miss", () => {
  const saves = steps().filter(step => field(step, "uses")?.startsWith("actions/cache/save@"));
  assert.ok(saves.length > 0, "exercise the standalone model-cache saves");
  for (const step of saves) {
    for (const status of ["success", "failure", "cancelled"]) {
      for (const hit of [false, true]) for (const populated of [false, true]) {
        assert.equal(saveRuns(field(step, "if"), { status, hit, populated }),
          status === "success" && !hit && populated, `${step.file}/${step.job}: ${status}, hit=${hit}, populated=${populated}`);
      }
    }
  }
});

test("Playwright cache keys isolate lockfile changes, runner OS and architecture", () => {
  const browsers = steps().filter(step => /path: (?:~\/\.cache|~\/Library\/Caches)\/ms-playwright/.test(step.body));
  assert.equal(browsers.length, 2, "exercise both Linux and macOS browser caches");
  for (const browser of browsers) {
  const template = /^          key: (.+)$/m.exec(browser.body)?.[1];
  assert.ok(template);
  const key = ({ os = "Linux", arch = "X64", lock = "lock-one" } = {}) => template.replace(/\$\{\{\s*(.*?)\s*\}\}/g, (_, expression) => {
    if (expression === "runner.os") return os;
    if (expression === "runner.arch") return arch;
    if (expression === "hashFiles('pnpm-lock.yaml')") return lock;
    assert.fail(`uninterpreted browser cache key: ${expression}`);
  });
  assert.notEqual(key(), key({ os: "macOS" }), "another operating system must miss");
  assert.notEqual(key(), key({ arch: "ARM64" }), "another architecture must miss");
  assert.notEqual(key(), key({ lock: "lock-two" }), "another Playwright/browser revision must miss");
  }
});

test("cache paths stay scoped and only workspace Rust shards can save on failure", () => {
  for (const step of steps()) {
    const action = field(step, "uses") ?? "";
    if (action.startsWith("Swatinem/rust-cache@")) {
      if (step.file === "rust-workspace-shard.yml" && step.job === "test") {
        assert.match(step.body, /^          cache-on-failure: true$/m);
        assert.match(step.body, /^          key: workspace-v2-\$\{\{ inputs\.os \}\}-\$\{\{ matrix\.shard \}\}$/m);
        assert.match(step.body, /^          cache-targets: \$\{\{ matrix\.shard == 'engine' \}\}$/m);
        assert.doesNotMatch(step.body, /^          (?:shared-key|prefix-key):/m);
      } else {
        assert.doesNotMatch(step.body, /cache-on-failure:\s*["']?true/);
      }
      assert.doesNotMatch(step.body, /add-rust-environment-hash-key:\s*["']?false/);
      assert.doesNotMatch(step.body, /cache-directories:/, "keep the reviewed Cargo dependency/target paths");
    }
    if (/^actions\/cache(?:\/save|\/restore)?@/.test(action)) {
      assert.doesNotMatch(step.body, /save-always:\s*["']?true/);
      const path = /^          path: (.+)$/m.exec(step.body)?.[1];
      assert.ok(["~/.cache/ms-playwright", "${{ github.workspace }}/.models-cache"].includes(path) ||
        (step.file === "ci.yml" && step.job === "web-browser-macos" && path === "~/Library/Caches/ms-playwright") ||
        ((step.file === "ci.yml" && step.job === "engine-parity" ||
          step.file === "rust-workspace-shard.yml" && step.job === "test") &&
          path === "${{ runner.temp }}/plur1bus-tokenizers"), `${step.file}/${step.job}: unreviewed cache path ${path}`);
      assert.doesNotMatch(step.body, /^          (?:path|key):.*secrets\./m);
    }
  }
});


// The repository has 10 GB for all caches. Every Rust cache is 0.3 to 1.4 GB: with many publishers, main's entries were
// gone within hours and pull requests missed almost every time (docs/ci.md). Publishing is therefore a short list; a new
// publisher has to earn its place against that budget.
test("only the listed jobs publish a Rust cache, and only from main", () => {
  const main = "${{ github.ref == 'refs/heads/main' }}";
  const publishers = {
    "ci.yml/unit": main,
    "ci.yml/front-door-windows": main,
    "rust-workspace-shard.yml/test":
      "${{ github.ref == 'refs/heads/main' && inputs.os == 'ubuntu-24.04' && matrix.shard == 'engine' }}",
  };
  const found = [];
  for (const step of steps()) {
    if (!step.body.includes("Swatinem/rust-cache@")) continue;
    const name = `${step.file}/${step.job}`;
    const saveIf = /^          save-if: (.+)$/m.exec(step.body)?.[1] ??
      /^        with: \{ save-if: ([^,}]+?) *[,}]/m.exec(step.body)?.[1];
    assert.equal(saveIf?.replace(/^"|"$/g, ""), publishers[name] ?? "false", name);
    if (publishers[name]) found.push(name);
  }
  assert.deepEqual(found.sort(), Object.keys(publishers).sort());
});

test("unit Rust caches restore in PRs but only successful main runs can publish", () => {
  const unitCaches = steps().filter(step => step.file === "ci.yml" && ["unit", "unit-os"].includes(step.job) &&
    field(step, "uses")?.startsWith("Swatinem/rust-cache@"));
  assert.equal(unitCaches.length, 2);
  for (const step of unitCaches) {
    assert.equal(field(step, "if"), undefined, "PR restore is not gated on the publishing policy");
    if (step.job === "unit") assert.match(step.body, /^          save-if: \$\{\{ github.ref == 'refs\/heads\/main' \}\}$/m);
    assert.match(step.body, /^          cache-on-failure: false$/m);
    assert.doesNotMatch(step.body, /^          (?:key|shared-key|prefix-key):/m, "keep reviewed key isolation");
  }
});
