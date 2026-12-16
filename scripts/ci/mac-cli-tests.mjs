import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { realpathSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

// These two fixtures have already run by exact name in the preceding step.
export const auditCases = [
  'audit::tests::concurrent_writers_never_interleave_audit_lines',
  'audit::chain::tests::mixed_typescript_and_rust_processes_share_one_intact_chain',
];

const lockFixture = 'engine_process::tests::only_a_missing_or_free_engine_lock_is_free';

export function selectCases(listing, group) {
  const rows = listing.trimEnd().split(/\r?\n/);
  const summary = rows.pop();
  assert.equal(rows.pop(), '', 'missing libtest inventory separator');
  assert.equal(summary, rows.length + ' tests, 0 benchmarks', 'incomplete CLI inventory');
  const all = new Set();
  const groups = { general: [], repair: [], supervisor: [] };
  for (const row of rows) {
    const match = /^([^\s-]\S*): test$/.exec(row);
    assert.ok(match, 'unexpected CLI inventory row ' + row);
    const name = match[1];
    assert.ok(!all.has(name), 'duplicate CLI test ' + name);
    all.add(name);
    if (auditCases.includes(name)) continue;
    if (name.startsWith('repair::')) groups.repair.push(name);
    else if (name.startsWith('supervisor::')) groups.supervisor.push(name);
    else groups.general.push(name);
  }
  for (const name of auditCases) assert.ok(all.has(name), 'missing audit fixture ' + name);
  assert.ok(Object.hasOwn(groups, group) && groups[group].length, 'unknown or empty CLI group ' + group);
  return { total: all.size, names: groups[group] };
}

// A successful exit alone can mean that a stale filter selected no tests.
export function checkRun(output, { total, names }) {
  assert.doesNotMatch(output, /^test (?:\S+ \.\.\. FAILED|result: FAILED)/m);
  const actual = [...output.matchAll(/^test (\S+) \.\.\. (ok|ignored(?:, .*)?)$/gm)];
  assert.deepEqual(actual.map(m => m[1]).sort(), [...names].sort(), 'unexpected CLI test coverage');
  for (const [, name, outcome] of actual) {
    if (name === lockFixture) assert.equal(outcome, 'ok', 'lock fixture must run');
  }
  const ignored = actual.filter(m => m[2] !== 'ok').length;
  const count = names.length;
  assert.deepEqual([...output.matchAll(/^running (\d+) tests?$/gm)].map(m => Number(m[1])), [count]);
  const summary = 'test result: ok. ' + (count - ignored) + ' passed; 0 failed; ' + ignored
    + ' ignored; 0 measured; ' + (total - count) + ' filtered out;';
  assert.deepEqual([...output.matchAll(/^test result: .*? filtered out;/gm)].map(m => m[0]), [summary]);
}

export async function runGroup(group, args, { launch = spawn, output = process.stdout } = {}) {
  async function runCargo(filters, stream) {
    const child = launch('cargo', [...args, '--', ...filters], { stdio: ['ignore', 'pipe', 'inherit'] });
    let text = '';
    child.stdout.setEncoding('utf8');
    child.stdout.on('data', chunk => {
      text += chunk;
      if (stream) output.write(chunk);
    });
    const [code, signal] = await once(child, 'close');
    assert.equal(code, 0, 'CLI tests failed with ' + (signal ?? code));
    return text;
  }

  const plan = selectCases(await runCargo(['--list'], false), group);
  output.write(`macOS CLI ${group} selected ${plan.names.length} of ${plan.total} tests\n`);
  // A concurrent fork can retain this fixture's raw file descriptor past
  // drop(holder). Keep the import writer and all other tests in the normal run.
  let batches = [plan.names];
  if (group === 'general') {
    assert.ok(plan.names.includes(lockFixture), 'missing lock fixture ' + lockFixture);
    const rest = plan.names.filter(name => name !== lockFixture);
    assert.ok(rest.length, 'empty general remainder');
    batches = [[lockFixture], rest];
  }
  const errors = [];
  for (const names of batches) {
    try {
      const report = await runCargo(['--exact', ...names], true);
      checkRun(report, { total: plan.total, names });
    } catch (error) {
      errors.push(error); // Preserve --no-fail-fast across the two invocations.
    }
  }
  if (errors.length === 1) throw errors[0];
  if (errors.length) throw new AggregateError(errors, 'both CLI test runs failed');
}

if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [, , group, command, ...args] = process.argv;
  assert.equal(command, 'cargo');
  await runGroup(group, args);
}
