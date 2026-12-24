#!/usr/bin/env node
// Proves on the runner that the two Windows engine jobs (rust-workspace-shard.yml) run every test of
// `cargo test -p plur1bus-engine --tests` exactly once: Cargo lists the tests of each selection, per executable.
import { spawnSync } from 'node:child_process';
import { closeSync, mkdirSync, openSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

export const selectors = {
  all: ['--tests'],
  lib: ['--lib'],
  integration: ['--bins', '--test', '*'],
};

// Cargo names each executable before the executable lists its tests; both go to one stream.
export function listedTests(output) {
  const tests = [];
  let executable;
  for (const line of output.split(/\r?\n/)) {
    const running = /^\s*Running .*\((.+)\)\s*$/.exec(line);
    if (running) executable = running[1].split(/[\\/]/).pop();
    const listed = /^(.+): test$/.exec(line);
    if (listed) {
      if (!executable) throw new Error(`test listed before any executable: ${listed[1]}`);
      tests.push(`${executable} ${listed[1]}`);
    }
  }
  return tests;
}

export function compareParts({ all, lib, integration }) {
  if (!all.length || !lib.length || !integration.length) throw new Error('a selection lists no test');
  const count = tests => tests.reduce((map, name) => map.set(name, (map.get(name) ?? 0) + 1), new Map());
  const whole = count(all);
  const parts = count([...lib, ...integration]);
  const wrong = [...new Set([...whole.keys(), ...parts.keys()])]
    .filter(name => whole.get(name) !== parts.get(name))
    .map(name => `${name}: ${whole.get(name) ?? 0} in the suite, ${parts.get(name) ?? 0} in the parts`);
  if (wrong.length) throw new Error(wrong.join('\n'));
  return { all: all.length, lib: lib.length, integration: integration.length };
}

function list(cwd, directory, name) {
  const file = join(directory, `engine-tests-${name}.log`);
  const fd = openSync(file, 'w');
  const run = spawnSync('cargo', ['test', '--locked', '-p', 'plur1bus-engine', ...selectors[name], '--', '--list'],
    { cwd, stdio: ['ignore', fd, fd] });
  closeSync(fd);
  const output = readFileSync(file, 'utf8');
  if (run.status !== 0) throw new Error(`listing ${name} failed:\n${output.slice(-4000)}`);
  const tests = listedTests(output);
  writeFileSync(join(directory, `engine-tests-${name}.txt`), tests.join('\n') + '\n');
  return tests;
}

if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const cwd = fileURLToPath(new URL('../../', import.meta.url));
  const directory = join(cwd, 'rust-build-diagnostics');
  mkdirSync(directory, { recursive: true });
  const counts = compareParts(Object.fromEntries(
    Object.keys(selectors).map(name => [name, list(cwd, directory, name)])));
  console.log(`Windows engine parts: lib ${counts.lib} + integration ${counts.integration} = ${counts.all} tests, `
    + 'none missing and none twice');
}
