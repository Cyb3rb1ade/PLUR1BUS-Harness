import assert from 'node:assert/strict';
import { test } from 'node:test';
import { libFilters, compareParts, engineSelectors, listedTests } from './windows-engine-parts.mjs';

test('tests are listed per executable, so equal names in two bundles stay two tests', () => {
  const output = [
    '    Finished `test` profile',
    '     Running unittests src\\lib.rs (target\\debug\\deps\\engine-1.exe)',
    'a::b: test', '', '1 test, 0 benchmarks',
    '     Running tests/bundles/ops.rs (target/debug/deps/ops-2)',
    'a::b: test',
  ].join('\r\n');
  assert.deepEqual(listedTests(output), ['engine-1.exe a::b', 'ops-2 a::b']);
  assert.throws(() => listedTests('a: test'), /before any executable/);
});

test('the parts must be exactly the suite', () => {
  const all = ['lib one', 'lib two', 'ops three'];
  const parts = { 'lib-a': ['lib one'], 'lib-b': ['lib two'], integration: ['ops three'] };
  assert.deepEqual(compareParts({ all, ...parts }),
    { all: 3, 'lib-a': 1, 'lib-b': 1, integration: 1 });
  assert.throws(() => compareParts({ all, ...parts, integration: ['ops four'] }),
    /ops three: 1 in the suite, 0 in the parts/);
  assert.throws(() => compareParts({ all, ...parts, 'lib-b': ['lib one', 'lib two'] }),
    /lib one: 1 in the suite, 2 in the parts/);
  assert.throws(() => compareParts({ all, ...parts, 'lib-b': [] }), /lists no test/);
  assert.throws(() => compareParts({ all }), /lists no test/);
});

test('a coloured Cargo line still names its executable', () => {
  const output = '\x1b[1m\x1b[92m     Running\x1b[0m unittests src\\lib.rs (target\\debug\\deps\\engine-1.exe)\n'
    + 'a::b: test\n';
  assert.deepEqual(listedTests(output), ['engine-1.exe a::b']);
});

test('the integration part names every bin and test target whose features are enabled', () => {
  const target = (kind, name, required, test = true) =>
    ({ kind: [kind], name, test, ...(required ? { 'required-features': required } : {}) });
  const engine = (targets, features = {}) => ({ packages: [{ name: 'plur1bus-engine', targets, features }] });
  const targets = [target('lib', 'plur1bus_engine'), target('bin', 'plur1bus-engine'), target('test', 'capture'),
    target('test', 'a-new-bundle'), target('test', 'models', ['real-models']), target('test', 'off', undefined, false),
    target('example', 'measure', undefined, false)];
  const plain = engineSelectors(engine(targets, { 'real-models': [], testkit: [] }));
  assert.deepEqual(plain.selectors, { all: ['--tests'],
    'lib-a': ['--lib', '--', ...libFilters], 'lib-b': ['--lib', '--', ...libFilters.flatMap(name => ['--skip', name])],
    integration: ['--bin', 'plur1bus-engine', '--test', 'capture', '--test', 'a-new-bundle'] });
  assert.deepEqual(plain.skipped, ['test models (needs real-models)']);
  const enabled = engineSelectors(engine(targets, { default: ['all'], all: ['real-models'], 'real-models': [] }));
  assert.deepEqual(enabled.selectors.integration.slice(-2), ['--test', 'models']);
  assert.deepEqual(enabled.skipped, []);
  assert.throws(() => engineSelectors(engine([target('lib', 'plur1bus_engine')])), /no engine integration target/);
});
