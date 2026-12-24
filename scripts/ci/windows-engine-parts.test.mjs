import assert from 'node:assert/strict';
import { test } from 'node:test';
import { compareParts, listedTests, selectors } from './windows-engine-parts.mjs';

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
  const all = ['lib one', 'ops two', 'ops three'];
  assert.deepEqual(compareParts({ all, lib: ['lib one'], integration: ['ops two', 'ops three'] }),
    { all: 3, lib: 1, integration: 2 });
  assert.throws(() => compareParts({ all, lib: ['lib one'], integration: ['ops two'] }),
    /ops three: 1 in the suite, 0 in the parts/);
  assert.throws(() => compareParts({ all, lib: ['lib one', 'ops two'], integration: ['ops two', 'ops three'] }),
    /ops two: 1 in the suite, 2 in the parts/);
  assert.throws(() => compareParts({ all, lib: [], integration: all }), /lists no test/);
  assert.deepEqual(selectors.all, ['--tests']);
});
