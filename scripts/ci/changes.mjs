#!/usr/bin/env node
// Conservative PR impact selection. Unknown paths and empty diffs run every suite.
import { execFileSync } from 'node:child_process';
import { appendFileSync, realpathSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { changedFiles, plan, pythonMatrix } from './macos-plan.mjs';
import { rustShardMatrix, windowsShardMatrix } from './rust-workspace-shards.mjs';

// Markdown is also executable prompt/template data and a test input. Only known documentary paths qualify.
// Exception: documents and skill packages that tests read or compare. Each selects the suites that read it. Documents
// outside this list stay documentation (accepted gap: crates/plur1bus-rpc/tests/error_codes_sync.rs scans every other
// docs/**/*.md for error-code words; a push to main runs everything and catches it there).
const TEST_READ = [
  // generated or schema-mirroring: docs_consistency.rs, cli_surface.rs, error_codes_sync.rs, packages/api OpenAPI tests, check-cli-exit-codes
  [/^docs\/(?:errors|rpc|cli|api-surface)\.md$|^docs\/openapi\.json$/, ['rust', 'ts-core']],
  [/^docs\/operations\.md$/, ['rust']], // skill_freshness.rs
  [/^docs\/(?:rbac|embedding-adapters|media-adapters)\.md$|^docs\/channels\/|^docs\/ops\/zabbix\//, ['ts-core']], // package tests
  [/^docs\/user\//, ['web']], // packages/web help-markdown test
  [/^skills\//, ['rust', 'ts-core']], // bundled skills: skill_freshness.rs, setup tests, error_codes_sync.rs, tests/system/setup.test.ts
];
const testRead = file => TEST_READ.find(([re]) => re.test(file))?.[1];
// P4-10 ruling A1: what the Rust front door's Windows leg (`front-door-windows`) covers: the front door and the crates it is
// built from, the supervisor that spawns it, module-api and the TypeScript seam it runs behind.
const FRONT_DOOR = [
  /^crates\/plur1bus-(?:core|audit|tools|rpc|config)\//,
  /^crates\/plur1bus\/src\/supervisor\//,
  /^crates\/plur1bus\/src\/(?:commands\/core\.rs|repair\/)/, // the core command and 1staid, which the Windows leg tests
  /^crates\/plur1bus\/src\/paths\.rs$/, // the path rules the CLI and the front door share
  /^crates\/plur1bus\/tests\/fixtures\/fake-(?:core|legacy-hang)\.mjs$/, // fakes the front door's tests start
  /^packages\/module-api\//,
  /^packages\/core\/(?:src\/(?:core|bin|lock)\.ts|test\/(?:core-front-door|bin-entry)\.test\.ts)$/,
  // Shadow system test and launcher. Select the specific decision, peer and measurement paths they exercise.
  /^tests\/(?:system\/flip1-1-shadow\.test|core-parity\/target)\.ts$/,
  /^crates\/plur1bus\/src\/(?:main|cli)\.rs$/, // Windows pipe helper registration and dispatch
  /^packages\/core\/src\/shadow\/(?:compare|policy)\.ts$/,
  /^packages\/core\/src\/(?:tools-service\/(?:pipe-peer|environment)|attestation\/helper)\.ts$/,
  /^packages\/core\/src\/(?:composition\/index|rpc\/code-surface|coding\/sessions)\.ts$/,
  /^packages\/core\/src\/policy\/(?:decide|capabilities|effects|paths|paths-index)\.ts$/,
  /^packages\/core\/src\/(?:egress\/(?:index|service|gate|policy)|tools\/web\/guard)\.ts$/,
  /^packages\/core\/src\/metrics\/(?:index|http|token|metrics|registry)\.ts$/,
  /^packages\/core\/src\/(?:engine\/(?:host-methods|engine-principal)|tools\/web\/ip)\.ts$/,
  /^packages\/core\/src\/(?:coding\/(?:root|git)|host-tools\/(?:denylist|types|index))\.ts$/,
  /^packages\/core\/src\/(?:identity\/admin-store|rbac\/guard|paths|config-source)\.ts$/,
];
const documentary = file => (file.startsWith('docs/') && !testRead(file)) ||
  /^(?:README|AGENTS|THIRD_PARTY|CONTRIBUTING|SECURITY|CHANGELOG|CODE_OF_CONDUCT|LICENSE|NOTICE)\.(?:md|markdown)$/i.test(file) ||
  /^(?:packages|modules)\/[^/]+\/(?:README|CHANGELOG)\.(?:md|markdown)$/i.test(file);

export function classify({ event, files, enginePinChanged = false }) {
  if (!Array.isArray(files) || files.some(f => typeof f !== 'string')) throw new Error('files must be an array of paths');
  const r = { rust: false, 'ts-core': false, web: false, python: false, 'docs-only': false, 'front-door': false,
    workflows: files.some(f => f.startsWith('.github/workflows/')), 'engine-pin': enginePinChanged, documents: false };
  const all = () => { for (const k of ['rust', 'ts-core', 'web', 'python', 'documents', 'front-door']) r[k] = true; };
  if (event !== 'pull_request' || !files.length || enginePinChanged || r.workflows || files.some(f => f === 'Cargo.lock' || f.endsWith('/Cargo.lock'))) { all(); return r; }
  if (files.every(documentary)) { r['docs-only'] = true; return r; }
  for (const file of files) {
    if (documentary(file)) continue;
    if (FRONT_DOOR.some(re => re.test(file))) r['front-door'] = true;
    const families = testRead(file);
    if (families) { for (const k of families) r[k] = true; continue; }
    if (/^packages\/(?:rpc-schema|config-schema|log-schema|module-api)\//.test(file)) {
      for (const key of ['rust', 'ts-core', 'web', 'python']) r[key] = true;
    } else if (/^(?:crates\/|Cargo\.|rust-toolchain\.)/.test(file)) {
      r.rust = true;
      r.web = true; // web-browser-build compiles Core and the CLI for the served-stack tests
      // Core/system tests share Rust-owned fixtures and check the restore marker's source parity.
      if (/^crates\/(?:plur1bus-tools|plur1bus-rpc)\//.test(file) || /^crates\/.*\/fixtures\//.test(file) || file === 'crates/plur1bus/src/backup/restore.rs') r['ts-core'] = true;
    }
    else if (file.startsWith('packages/web/')) r.web = true;
    else if (file.startsWith('packages/')) {
      r['ts-core'] = true;
      r.web = true; // the served-stack browser tests run the built Core and every package it bundles
      if (file.startsWith('packages/documents/')) r.documents = true;
    } else if (/^(?:hosts\/|clients\/python\/)/.test(file)) r.python = true;
    else if (/^tests\//.test(file)) r['ts-core'] = true;
    else all(); // root config, lockfiles, scripts, new directories: fail conservative
  }
  return r;
}

function enginePin(base, cwd = process.cwd()) {
  const manifest = JSON.parse(execFileSync('git', ['show', `${base}:packages/core/package.json`], { cwd, encoding: 'utf8' }));
  const entries = Object.entries(manifest.dependencies ?? {}).filter(([name]) => name.endsWith('/plur1bus-memory'));
  if (entries.length !== 1) throw new Error('expected exactly one private Engine dependency');
  return entries[0][1];
}

function main() {
  const e = process.env;
  const event = e.EVENT_NAME ?? '';
  let files = [], enginePinChanged = false;
  if (event === 'pull_request') {
    files = changedFiles(e.BASE_SHA, e.HEAD_SHA);
    const ancestor = execFileSync('git', ['merge-base', e.BASE_SHA, e.HEAD_SHA], { encoding: 'utf8' }).trim();
    enginePinChanged = enginePin(ancestor) !== enginePin(e.HEAD_SHA);
  }
  const flags = classify({ event, files, enginePinChanged });
  const platform = plan({ event, action: e.ACTION ?? '', labelName: e.LABEL_NAME ?? '',
    labels: JSON.parse(e.LABELS || '[]'), files });
  const outputs = { ...flags, ...platform,
    python_matrix: JSON.stringify(pythonMatrix(platform.macos)), rust_shards: JSON.stringify(rustShardMatrix()),
    rust_shards_windows: JSON.stringify(windowsShardMatrix()) };
  const text = Object.entries(outputs).map(([k, v]) => `${k}=${v}`).join('\n') + '\n';
  if (e.GITHUB_OUTPUT) appendFileSync(e.GITHUB_OUTPUT, text); else process.stdout.write(text);
  console.error(`changes: ${files.length} paths, ${event}, proceed=${platform.proceed}`);
}

if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) main();
