#!/usr/bin/env node
// Proves on the runner that the four Windows engine jobs (rust-workspace-shard.yml) run every test of
// `cargo test -p plur1bus-engine --tests` exactly once: Cargo lists the tests of each selection, per executable.
import { execFileSync, spawnSync } from 'node:child_process';
import { closeSync, mkdirSync, openSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { stripVTControlCharacters } from 'node:util';

// The library tests are too long for one job. `lib-a` and `lib-c` run those their filters name, `lib-b` skips exactly
// these, so a new test lands in one of the three by itself. Chosen for equal duration (docs/ci.md).
export const libFilters = {
  'lib-a': [
    'rpc::engine::capture_tests::abort::',
    'rpc::engine::capture_tests::drain::',
    'rpc::engine::capture_tests::record::',
  ],
  'lib-c': [
    'rpc::engine::capture_tests::forget_',
    'rpc::engine::recall_tests::',
  ],
};

// What `part` runs, or for `lib-b` what it skips: everything the other two name.
export function filtersOf(part) {
  if (part === 'lib-b') return Object.values(libFilters).flat();
  if (!Object.hasOwn(libFilters, part)) throw new Error(`no library part: ${part}`);
  return libFilters[part];
}

// The one source of what each job runs: the workflow takes the library filters from `--lib-filters` and the
// integration targets from `--select`, the proof lists the same selections. Targets are named one by one, because `--test '*'` aborts on a target whose
// `required-features` this run does not have, where `--tests` leaves it out. New targets join by themselves.
export function engineSelectors(metadata) {
  const engine = metadata.packages.find(pkg => pkg.name === 'plur1bus-engine');
  if (!Array.isArray(engine?.targets)) throw new Error('Cargo metadata must name the engine targets');
  // These runs pass no `--features`, so only the default features and what they turn on are enabled.
  const enabled = new Set();
  const enable = feature => {
    if (enabled.has(feature) || !engine.features?.[feature]) return;
    enabled.add(feature);
    engine.features[feature].forEach(enable);
  };
  enable('default');
  const integration = [];
  const skipped = [];
  for (const target of engine.targets) {
    const kind = target.kind.join(',');
    if (!target.test || (kind !== 'bin' && kind !== 'test')) continue;
    const missing = (target['required-features'] ?? []).filter(feature => !enabled.has(feature));
    if (missing.length) skipped.push(`${kind} ${target.name} (needs ${missing.join(', ')})`);
    else integration.push(`--${kind}`, target.name);
  }
  // Without a selector Cargo would run everything, the library tests a second time.
  if (!integration.length) throw new Error('no engine integration target is selected');
  const selectors = {
    all: ['--tests'],
    'lib-a': ['--lib', '--', ...filtersOf('lib-a')],
    'lib-b': ['--lib', '--', ...filtersOf('lib-b').flatMap(filter => ['--skip', filter])],
    'lib-c': ['--lib', '--', ...filtersOf('lib-c')],
    integration,
  };
  return { selectors, skipped };
}

// Cargo names each executable before the executable lists its tests; both go to one stream.
export function listedTests(output) {
  const tests = [];
  let executable;
  for (const line of stripVTControlCharacters(output).split(/\r?\n/)) {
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

export function compareParts({ all, ...selected }) {
  const names = Object.keys(selected);
  if (!names.length || [all, ...Object.values(selected)].some(tests => !tests.length)) {
    throw new Error('a selection lists no test');
  }
  const count = tests => tests.reduce((map, name) => map.set(name, (map.get(name) ?? 0) + 1), new Map());
  const whole = count(all);
  const parts = count(Object.values(selected).flat());
  const wrong = [...new Set([...whole.keys(), ...parts.keys()])]
    .filter(name => whole.get(name) !== parts.get(name))
    .map(name => `${name}: ${whole.get(name) ?? 0} in the suite, ${parts.get(name) ?? 0} in the parts`);
  if (wrong.length) throw new Error(wrong.join('\n'));
  return Object.fromEntries(Object.entries({ all, ...selected }).map(([name, tests]) => [name, tests.length]));
}

function list(cwd, directory, name, selector) {
  const file = join(directory, `engine-tests-${name}.log`);
  const fd = openSync(file, 'w');
  const run = spawnSync('cargo',
    ['test', '--color', 'never', '--locked', '-p', 'plur1bus-engine', ...selector,
      ...(selector.includes('--') ? [] : ['--']), '--list'],
    { cwd, stdio: ['ignore', fd, fd], env: { ...process.env, CARGO_TERM_COLOR: 'never' } });
  closeSync(fd);
  const output = readFileSync(file, 'utf8');
  if (run.status !== 0) throw new Error(`listing ${name} failed:\n${output.slice(-4000)}`);
  const tests = listedTests(output);
  writeFileSync(join(directory, `engine-tests-${name}.txt`), tests.join('\n') + '\n');
  return tests;
}

if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv[2] === '--lib-filters') {
    console.log(filtersOf(process.argv[3]).join(' '));
  } else {
    const cwd = fileURLToPath(new URL('../../', import.meta.url));
    const metadata = JSON.parse(execFileSync('cargo', ['metadata', '--locked', '--format-version', '1', '--no-deps'],
      { cwd, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 }));
    const { selectors, skipped } = engineSelectors(metadata);
    for (const target of skipped) console.error(`not run without its features: ${target}`);
    if (process.argv[2] === '--select') {
      console.log(selectors.integration.join(' '));
    } else {
      const directory = join(cwd, 'rust-build-diagnostics');
      mkdirSync(directory, { recursive: true });
      const counts = compareParts(Object.fromEntries(
        Object.entries(selectors).map(([name, selector]) => [name, list(cwd, directory, name, selector)])));
      console.log(`Windows engine parts: lib-a ${counts['lib-a']} + lib-b ${counts['lib-b']} `
        + `+ lib-c ${counts['lib-c']} + integration ${counts.integration} = ${counts.all} tests, none missing and none twice`);
    }
  }
}
