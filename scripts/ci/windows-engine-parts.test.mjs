import assert from 'node:assert/strict';
import { test } from 'node:test';
import { filtersOf, libFilters, compareParts, engineSelectors, listedTests } from './windows-engine-parts.mjs';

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
  const all = ['lib one', 'lib two', 'ops three', 'lib four'];
  const parts = { 'lib-a': ['lib one'], 'lib-b': ['lib two'], 'lib-c': ['lib four'], integration: ['ops three'] };
  assert.deepEqual(compareParts({ all, ...parts }),
    { all: 4, 'lib-a': 1, 'lib-b': 1, 'lib-c': 1, integration: 1 });
  assert.throws(() => compareParts({ all, ...parts, integration: ['ops four'] }),
    /ops three: 1 in the suite, 0 in the parts/);
  assert.throws(() => compareParts({ all, ...parts, 'lib-b': ['lib one', 'lib two'] }),
    /lib one: 1 in the suite, 2 in the parts/);
  assert.throws(() => compareParts({ all, ...parts, 'lib-c': ['lib four', 'lib one'] }),
    /lib one: 1 in the suite, 2 in the parts/);
  assert.throws(() => compareParts({ all: [...all, 'lib five'], ...parts }),
    /lib five: 1 in the suite, 0 in the parts/);
  for (const part of ['lib-b', 'lib-c']) {
    assert.throws(() => compareParts({ all, ...parts, [part]: [] }), /lists no test/);
  }
  assert.throws(() => compareParts({ all }), /lists no test/);
});

// libtest takes a filter as a part of the name, wherever it stands.
test('every library test is run by exactly one part, a new one too', () => {
  const runs = (part, name) => part === 'lib-b'
    ? !filtersOf('lib-b').some(filter => name.includes(filter))
    : filtersOf(part).some(filter => name.includes(filter));
  const parts = ['lib-a', 'lib-b', 'lib-c'];
  for (const [name, part] of [
    ['rpc::engine::capture_tests::abort::card_origin::channels::a_test', 'lib-a'],
    ['rpc::engine::capture_tests::record::a_test', 'lib-a'],
    ['rpc::engine::capture_tests::forget_readers::dreams::a_test', 'lib-c'],
    ['rpc::engine::capture_tests::forget_something_new::a_test', 'lib-c'],
    ['rpc::engine::recall_tests::a_test', 'lib-c'],
    ['rpc::engine::forget_tests::a_test', 'lib-b'],
    ['rpc::engine::capture_tests::a_new_module::a_test', 'lib-b'],
    ['a_new_module::tests::a_test', 'lib-b'],
  ]) assert.deepEqual(parts.filter(it => runs(it, name)), [part], name);
  // One filter within another of a different part would run its tests twice.
  const named = Object.entries(libFilters).flatMap(([part, filters]) => filters.map(filter => [part, filter]));
  for (const [part, filter] of named) {
    assert.ok(named.every(([other, it]) => other === part || !(filter.includes(it) || it.includes(filter))), filter);
  }
  for (const part of ['integration', 'lib-d', undefined, 'toString']) assert.throws(() => filtersOf(part), /no library part/);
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
    'lib-a': ['--lib', '--', ...libFilters['lib-a']], 'lib-c': ['--lib', '--', ...libFilters['lib-c']],
    'lib-b': ['--lib', '--', ...[...libFilters['lib-a'], ...libFilters['lib-c']].flatMap(name => ['--skip', name])],
    integration: ['--bin', 'plur1bus-engine', '--test', 'capture', '--test', 'a-new-bundle'] });
  assert.deepEqual(plain.skipped, ['test models (needs real-models)']);
  const enabled = engineSelectors(engine(targets, { default: ['all'], all: ['real-models'], 'real-models': [] }));
  assert.deepEqual(enabled.selectors.integration.slice(-2), ['--test', 'models']);
  assert.deepEqual(enabled.skipped, []);
  assert.throws(() => engineSelectors(engine([target('lib', 'plur1bus_engine')])), /no engine integration target/);
});
