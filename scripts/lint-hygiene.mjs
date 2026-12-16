// Hygiene lint (spec criterion 6): no OpenClaw idiom anywhere in the harness's own source —
// crates, packages, tests, scripts, apps (desktop shell), and the host clients and adapters under clients/ and hosts/ (HM2) — except the few lines explicitly allow-listed below (the
// engine dependency line, a documented parity import, and the lines in this file and the
// import-hygiene test that name the very patterns being checked for).
import { openaiWorkflowFindings } from "./openai-workflow-gate.mjs";
import { workflowPinFindings } from "./workflow-pin-gate.mjs";
import { foreignClientFindings } from "./foreign-client-fingerprints.mjs";
import { lstatSync, readFileSync, readdirSync, statSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { fileURLToPath } from "node:url";
import { join, relative } from "node:path";

if (process.argv.includes("--self-test")) {
  const result = spawnSync(process.execPath, ["--test", "--test-timeout=120000", fileURLToPath(new URL("./lint-hygiene.test.mjs", import.meta.url))], { stdio: "inherit" });
  process.exit(result.status ?? 1);
}

const ROOTS = ["packages", "crates", "tests", "scripts", "apps", "clients", "hosts", "desktop"];
const SKIP_DIRS = new Set(["node_modules", "dist", "target", "generated", ".git", "__pycache__", ".venv", "venv"]);
const EXT = new Set([".ts", ".mjs", ".js", ".rs", ".json", ".md", ".toml", ".yaml", ".yml", ".py", ".tsx", ".jsx", ".swift", ".html", ".vue", ".svelte", ".c", ".h", ".cpp", ".kt"]);
const PATTERNS = [
  { id: "HYG-001", re: /openclaw/i, why: "no OpenClaw idiom in the harness (spec D9)" },
  { id: "HYG-002", re: /OPENCLAW_/, why: "no host env names" },
  { id: "HYG-003", re: /["'`]\/(state|forget)["'`]/, why: "no slash-command emulation" },
  { id: "HYG-004", re: /adapter\/openclaw|host-services\.js|plugin-runtime/, why: "no adapter or host-services import" },
];
// The ext files the supervisor can reach (X1-R2) and the ones that only the worker process runs. Every file under
// crates/plur1bus/src/ext/ must be in exactly one list, so a new file cannot slip past the rule unclassified.
const EXT_SAFE = ["mod", "paths", "state", "index", "overlays", "host", "worker", "commit", "bundle_commit", "bundle_transaction", "bundle_lifecycle", "bundle_members", "bundle_restore", "bundle_update", "lifecycle", "remove", "list", "record", "runtime", "packages", "imported"];
const EXT_WORKER = ["inspect", "stage", "package_worker", "source_fetch", "imported_worker"];
// Path prefix (or `files`) -> patterns checked only under it.
const SCOPED = [
  {
    paths: /^(?:crates\/[^/]+|apps\/desktop(?:\/[^/]+)?)\/(?:src\/.*|build)\.rs$/,
    except: "crates/plur1bus-wire-log/src/lib.rs",
    patterns: [
      { id: "HYG-018", re: /\bset_(?:boxed_)?logger(?:_racy)?\b/, why: "register through plur1bus_wire_log::install (R-W-11)" },
    ],
  },
  {
    // Spec §4: the supervisor's dependency budget. Downloads, archives and signatures belong to the installer
    // (`crate::install::{fetch,archive}`, reached from setup/update/repair), never to the supervisor.
    prefix: "crates/plur1bus/src/supervisor/",
    patterns: [
      { id: "HYG-005", re: /\b(ureq|flate2|tar::|zip::|minisign_verify|install::fetch|install::archive)\b/, why: "supervisor dependency budget (spec §4)" },
      { id: "HYG-006", re: /\b(tar|zip)::[{*]/, why: "supervisor dependency budget (spec §4)" },
    ],
  },
  {
    // X1-R2: the supervisor never parses package bytes. `ext.inspect` and the staging half of `ext.install` run in a
    // child process (`plur1bus ext __worker`, the EXT_WORKER files below, which are not listed here); every other ext
    // file is reachable from the supervisor and must not name the parser, verifier, packer, extractor or the crates
    // they stand on. The `multi` patterns catch grouped imports (`use plur1bus_ext::{compat, verify};`), also when
    // rustfmt spreads them over several lines.
    files: EXT_SAFE.map((n) => `crates/plur1bus/src/ext/${n}.rs`),
    patterns: [
      {
        id: "HYG-007",
        re: /\b(plur1bus_ext::(zipaudit|verify|pack|normalise)|install::archive|zip::|flate2|minisign_verify)\b/,
        why: "supervisor must not parse package bytes (X1-R2)",
      },
      // `zip::` ends in a non-word character, so `\b` after it does not match before `{` or `*`.
      { id: "HYG-008", re: /\bzip::[{*]/, why: "supervisor must not parse package bytes (X1-R2)" },
      {
        id: "HYG-009",
        multi: true,
        re: /\bplur1bus_ext::\{[^;]*?\b(zipaudit|verify|pack|normalise)\b/,
        why: "supervisor must not parse package bytes (X1-R2)",
      },
      {
        id: "HYG-010",
        multi: true,
        re: /\binstall::\{[^;]*?\barchive\b/,
        why: "supervisor must not parse package bytes (X1-R2)",
      },
    ],
  },
  {
    // External-agent discovery may lstat and access a login path. It must not read the file.
    files: ["packages/core/src/external-agents/discovery.ts"],
    patterns: [
      {
        id: "HYG-017",
        re: /\b(readFileSync|readFile|createReadStream)\s*\(/,
        why: "discovery must not read credential contents",
      },
    ],
  },
];
// Path -> the whole file is exempt (never scanned).
const ALLOW_FILES = new Set([
  "scripts/lint-hygiene.mjs",
  // The importer (docs/import.md §8, §9) exists to read an OpenClaw installation, so naming OpenClaw's paths, env
  // variables and plugin id is its job, not an idiom leaking into the harness. It is a separate entry (dist/import.js)
  // the core process never loads (packages/core/test/import-hygiene.test.ts checks dist/core.js carries none of it).
  "packages/core/src/import-bin.ts",
  "crates/plur1bus/src/commands/import.rs",
  "crates/plur1bus/tests/import.rs",
  // The coexistence guard (spec §A.7) must name the other host's paths.
  "crates/plur1bus/src/coexistence.rs",
  "crates/plur1bus/tests/coexistence.rs",
]);
// Directory prefixes exempt as a whole, for the same reason as the importer files above.
const ALLOW_DIRS = ["packages/core/src/import/", "packages/core/test/import/"];
// Path -> regexes; a matching line is allowed only if it also matches one of these.
const ALLOW = new Map([
  // Exact path metadata for the existing importer. No code or other file is covered.
  ["scripts/ci/phase4-freeze-exceptions.json", [/^      "packages\/core\/src\/import\/importers\/openclaw\.ts",$/]],
  ["scripts/ci/phase4-freeze.test.mjs", [/^    'packages\/core\/src\/import\/importers\/openclaw\.ts',$/]],
  // RE-05/T1's hash-verified Node oracle constructs the pinned public engine with its stub host.
  // Only this exact recorder import and the golden's source-path metadata are exempt; runtime
  // Harness imports and other adapter imports in the recorder remain forbidden.
  ["crates/plur1bus-engine/tests/fixtures/capture/record-accept.mjs", [
    /^\s*load\("engine\/create-engine\.js"\), load\("lib\/host-services\.js"\),\s*$/,
  ]],
  ["crates/plur1bus-engine/tests/fixtures/capture/golden/accept.json", [
    /^\s*"lib\/(?:host-services\.js|setup\/(?:control-ui|feature-cron|obsidian-vault|reembedding|selftest|skill-workshop|workspace-policy)-plugin-runtime\.js)"\s*$/,
  ]],
  // The reembedding recorder uses the installed Engine's stub HostServices.
  ["crates/plur1bus-engine/tests/fixtures/ops/record-reembedding-validation.mjs", [
    /^\s*load\("lib\/host-services\.js"\),\s*$/,
  ]],
  // RX6 row/classifier/merge recorders: exact verified test-host import and source provenance, never runtime imports.
  ...["record-rows", "record-pipeline-boundaries", "record-classifier", "record-durable-merge", "record-normal-store-merge", "record-normal-store-candidates", "record-normal-store-new", "record-normal-store-effects"].map(name => [`crates/plur1bus-engine/tests/fixtures/capture/${name}.mjs`, [
    /^\s*load\("engine\/create-engine\.js"\), load\("engine\/internals\.js"\), load\("lib\/host-services\.js"\),\s*$/,
  ]]),
  ...["chunk-decider", "chunk-expansions", "chunk-plans", "dedupe", "rows", "schema-seed", "classifier", "durable-merge", "normal-store-merge", "normal-store-candidates", "normal-store-new", "normal-store-effects", "knowledge-pending"].map(name => [
    `crates/plur1bus-engine/tests/fixtures/capture/golden/${name}.json`, [
      /^\s*"lib\/(?:host-services\.js|setup\/(?:control-ui|feature-cron|obsidian-vault|reembedding|selftest|skill-workshop|workspace-policy)-plugin-runtime\.js)"\s*$/,
    ],
  ]),
  // A1 assembler reference: exact verified source-path metadata, never executable imports.
  ...["recall/golden/recall-stats-render", "ops/golden/knowledge-promotion", "ops/golden/curation-list"].map(name => [`crates/plur1bus-engine/tests/fixtures/${name}.json`, [
    /^\s*"path": "lib\/(?:host-services\.js|providers\/openclaw-memory-embedding-adapters\.js|setup\/(?:control-ui|feature-cron|obsidian-vault|reembedding|selftest|skill-workshop|workspace-policy)-plugin-runtime\.js)",\s*$/,
  ]]),
  // Preserve this exact frozen Node error in its recorded parity fixture only.
  ["crates/plur1bus-engine/tests/fixtures/ops/golden/reembedding-runtime-probe.json", [/^\s*"error": "active generation selection drift after OpenClaw config mutation",?\s*$/]],
  // The frozen Node temporal-context block is prompt data. Permit only its recorded line.
  ["tests/engine-parity/golden/recall/temporal.json", [{
    test: line => createHash("sha256").update(line).digest("hex") === "f58aa1525513014b6a7829c8d9c485b996f708547cece98062d6373212fba9e9",
  }]],
  ["packages/core/test/principal.test.ts", [/lib\/memory-request-context\.js/]],
  [
    "packages/core/package.json",
    [/git\+https:\/\/github\.com\/Cyb3rb1ade\/openclaw-plur1bus-memory\.git#[0-9a-f]{40}/],
  ],
  // The one line in the import-gate test that names the forbidden path fragments themselves.
  ["packages/core/test/import-hygiene.test.ts", [/const offenders = urls\.filter/]],
  // scripts/gen-engine-keys.mjs (Task 16, written concurrently) names openclaw.plugin.json —
  // allow by path + regex even though the file does not exist yet at lint time.
  ["scripts/gen-engine-keys.mjs", [/openclaw\.plugin\.json/]],
  ["pnpm-lock.yaml", [/.*/]],
  // `plur1bus import <openclaw|hermes>` (docs/import.md): the importer's clap definitions — its help text, the source
  // enum and the documented source-root defaults — a capability the harness itself offers, not an OpenClaw idiom.
  ["crates/plur1bus/src/cli.rs", [/OpenClaw\/Hermes/, /^\s*Openclaw,$/, /\$OPENCLAW_STATE_DIR \/ \$OPENCLAW_PROFILE \/ ~\/\.openclaw/]],
  // The CLI-surface test runs the same `import openclaw --detect` command tests/import.rs runs (the importer's source enum),
  // so this one argv literal names the importer source, not an OpenClaw idiom.
  ["crates/plur1bus/tests/cli_surface.rs", [/vec!\["import", "--detect", "openclaw"\]/]],
]);

// The scan is relative to the repository root (of the current repository), whatever subdirectory the caller is in: from a subdirectory the
// ROOTS would all be "absent" and the lint would report "hygiene ok" without having looked at anything.
const top = spawnSync("git", ["rev-parse", "--show-toplevel"], { encoding: "utf8" });
if (top.status === 0 && top.stdout.trim()) process.chdir(top.stdout.trim());

let bad = 0;
// Check all tracked paths, including documentation, independently of source exemptions.
// Read index blobs: a staged secret must fail even if the working copy was cleaned.
const tracked = spawnSync("git", ["ls-files", "--stage", "-z"], { encoding: "utf8", maxBuffer: 256 * 1024 * 1024 });
if (tracked.status !== 0) {
  console.error("hygiene: cannot inspect tracked files");
  process.exit(1);
}

// One `git cat-file --batch` process per chunk instead of one process per tracked file (a spawn costs ~13 ms, which
// made the lint take minutes on a checkout with thousands of files). Returns Map<hash, string | null>; null = unreadable.
function readBlobs(hashes) {
  const out = new Map();
  const CHUNK = 256;
  for (let i = 0; i < hashes.length; i += CHUNK) {
    const part = hashes.slice(i, i + CHUNK);
    const r = spawnSync("git", ["cat-file", "--batch"], { input: part.join("\n") + "\n", maxBuffer: 2 * 1024 * 1024 * 1024 });
    if (r.status !== 0 || !r.stdout) {
      for (const h of part) out.set(h, null);
      continue;
    }
    const buf = r.stdout;
    let pos = 0;
    for (const h of part) {
      const nl = buf.indexOf(10, pos);
      if (nl < 0) {
        out.set(h, null);
        continue;
      }
      const header = buf.toString("utf8", pos, nl).split(" ");
      pos = nl + 1;
      if (header[1] !== "blob") {
        out.set(h, null); // "missing", or not a blob
        continue;
      }
      const size = Number(header[2]);
      out.set(h, buf.toString("utf8", pos, pos + size));
      pos += size + 1; // trailing LF after each object
    }
  }
  return out;
}

const entries = [];
for (const entry of tracked.stdout.split("\0").filter(Boolean)) {
  const [metadata, ...parts] = entry.split("\t");
  const path = parts.join("\t");
  const [mode, hash] = metadata.split(" ");
  entries.push({ path, mode, hash });
}
const blobs = readBlobs([...new Set(entries.filter((e) => e.mode !== "160000").map((e) => e.hash))]);
for (const { path, mode, hash } of entries) {
  if (/\.(p12|p8|pfx|key|pem|keystore|oci\.tar)$/i.test(path)) {
    console.error(`[HYG-012] ${path}: forbidden tracked file`);
    bad += 1;
  }
  if (mode === "160000") continue; // A submodule has no blob in this repository.
  const blob = blobs.get(hash);
  if (blob == null) {
    console.error(`${path}: cannot inspect tracked blob`);
    bad += 1;
    continue;
  }
  for (const finding of foreignClientFindings(path, blob)) {
    console.error(`[HYG-014] ${path}:${finding.line}: staged ${finding.rule} (${finding.source})`);
    bad += 1;
  }
  // The binding plan quotes this header to specify this very check. Exempt only
  // that quoted literal in that one document; an actual header there still fails.
  const text = path === "docs/superpowers/plans/2026-09-27-desktop-app-d1.md"
    ? blob.replaceAll("`untrusted comment: " + "minisign secret key`", "[documented header]")
    : blob;
  if (/-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY-----|untrusted comment: minisign (?:encrypted )?secret key/i.test(text)) {
    console.error(`[HYG-013] ${path}: private key header`);
    bad += 1;
  }
}

function walk(dir) {
  for (const name of readdirSync(dir).sort()) {
    if (SKIP_DIRS.has(name)) continue;
    const p = join(dir, name);
    let st;
    try {
      st = statSync(p);
    } catch (err) {
      // A dangling symlink has nothing to scan; any other failure must not silently end the walk (it used to abort
      // the whole root and still print "hygiene ok").
      if (err.code !== "ENOENT") {
        console.error(`${p.replaceAll("\\", "/")}: cannot inspect (${err.code ?? err.message})`);
        bad += 1;
      }
      continue;
    }
    if (lstatSync(p).isSymbolicLink() && st.isDirectory()) continue; // a link cycle would never end; the target is walked under its own path
    if (st.isDirectory()) {
      walk(p);
      continue;
    }
    if (![...EXT].some((e) => name.endsWith(e))) continue;
    const rel = relative(process.cwd(), p).replaceAll("\\", "/");
    // D110 scan is independent of legacy source exemptions (including importer directories).
    for (const finding of foreignClientFindings(rel, readFileSync(p, "utf8"))) {
      console.error(`[HYG-014] ${rel}:${finding.line}: ${finding.rule} (${finding.source})`);
      bad += 1;
    }
    if (ALLOW_FILES.has(rel) || ALLOW_DIRS.some((d) => rel.startsWith(d))) continue;
    const allow = ALLOW.get(rel) ?? [];
    const patterns = [...PATTERNS, ...SCOPED.filter((s) =>
      s.except !== rel && (s.paths?.test(rel) || s.files?.includes(rel) || (s.prefix && rel.startsWith(s.prefix)))
    ).flatMap((s) => s.patterns)];
    const text = readFileSync(p, "utf8");
    for (const { id, re, why, multi } of patterns) {
      const m = multi ? re.exec(text) : null;
      if (m) {
        const at = text.slice(0, m.index).split(/\r?\n/).length;
        console.error(`[${id}] ${rel}:${at}: ${why}: ${m[0].replace(/\s+/g, " ").slice(0, 120)}`);
        bad += 1;
      }
    }
    text
      .split(/\r?\n/) // a Windows checkout (core.autocrlf) has CRLF; anchored allow-list regexes must still match
      .forEach((line, i) => {
        for (const { id, re, why, multi } of patterns) {
          // Remove only recognised mount literals from this rule's input; other commands on the same line still fail.
          let commandLine = line;
          if (id === "HYG-003" && /(?:^|\/)tests\/.*\.rs$/.test(rel)) {
            const mounts = [
              /\b(?:volumes|mounts)\b[^;\n]*?\b(?:p|path|target|destination)\s*==\s*"\/state"/g,
              /"PLUR1BUS_HOME"[^;\n]*?\bvalue\s*==\s*"\/state"/g,
              /\(\s*"[^"\n]+"\.into\(\),\s*"\/state"\.into\(\),\s*(?:true|false)\s*\)/g,
            ];
            for (const mount of mounts) commandLine = commandLine.replace(mount, match => match.replaceAll('"/state"', '"/container-state"'));
          }
          if (!multi && re.test(commandLine) && !allow.some((a) => a.test(line))) {
            console.error(`[${id}] ${rel}:${i + 1}: ${why}: ${line.trim().slice(0, 120)}`);
            bad += 1;
          }
        }
      });
  }
}
const EXT_DIR = "crates/plur1bus/src/ext";
try {
  for (const name of readdirSync(EXT_DIR).sort()) {
    const stem = name.replace(/\.rs$/, "");
    if (name.endsWith(".rs") && !EXT_SAFE.includes(stem) && !EXT_WORKER.includes(stem)) {
      console.error(`[HYG-011] ${EXT_DIR}/${name}:1: ext file is in neither EXT_SAFE nor EXT_WORKER (scripts/lint-hygiene.mjs, X1-R2)`);
      bad += 1;
    }
  }
} catch {
  /* no ext directory */
}
for (const r of ROOTS) {
  try {
    walk(r);
  } catch (err) {
    if (err.code !== "ENOENT") {
      console.error(`${r}: cannot scan (${err.code ?? err.message})`);
      bad += 1;
    }
  }
}
try {
  for (const file of readdirSync(".github/workflows")) {
    if (!/\.ya?ml$/.test(file)) continue;
    const path = `.github/workflows/${file}`;
    for (const f of openaiWorkflowFindings(path, readFileSync(path, "utf8"))) {
      console.error(`[HYG-015] ${path}:${f.line}: OpenAI credential outside owner-gated live job`);
      bad += 1;
    }
    for (const f of workflowPinFindings(readFileSync(path, "utf8"))) {
      console.error(`[HYG-016] ${path}:${f.line}: action not pinned to a full commit SHA (docs/ci.md): ${f.ref.slice(0, 120)}`);
      bad += 1;
    }
  }
} catch (e) { if (e.code !== "ENOENT") throw e; }
if (bad) {
  console.error(`hygiene: ${bad} violation(s)`);
  process.exit(1);
}
console.log("hygiene ok");
