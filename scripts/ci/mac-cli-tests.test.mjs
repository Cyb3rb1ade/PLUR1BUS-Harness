import assert from 'node:assert/strict';
import { test } from 'node:test';
import { EventEmitter } from 'node:events';
import { Readable } from 'node:stream';
import { auditCases, selectCases, checkRun, runGroup } from './mac-cli-tests.mjs';

const ordinary = ['commands::repair::help', 'new::supervisor::plan', 'audit::other', auditCases[0] + '_extra'];
const repair = ['repair::settings', 'repair::supervisor::settings'];
const supervisor = ['supervisor::repair::settings'];
const names = [...auditCases, ...ordinary, ...repair, ...supervisor];
const list = (rows = names) => rows.map(name => name + ': test\n').join('') + '\n' + rows.length + ' tests, 0 benchmarks\n';
const plan = { total: names.length, names: repair };
const report = [
  'running 2 tests',
  'test repair::supervisor::settings ... ignored, requires a native host',
  'test repair::settings ... ok',
  '',
  'test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; ' + (names.length - 2) + ' filtered out; finished in 0.23s',
  '',
].join('\n');

test('the full binary listing partitions by top level and exactly two previously run cases', () => {
  const parts = [auditCases];
  for (const [group, expected] of Object.entries({ general: ordinary, repair, supervisor })) {
    const selection = selectCases(list().replaceAll('\n', '\r\n'), group);
    assert.deepEqual(selection, { total: names.length, names: expected });
    parts.push(selection.names);
  }
  assert.deepEqual(parts.flat().sort(), [...names].sort());
  assert.throws(() => selectCases(list(), 'other'));
  assert.throws(() => selectCases(list(), 'constructor'));
});

test('a partial or ambiguous inventory cannot produce a passing subset', () => {
  for (const raw of [
    '', list().split('\n\n')[0], list().replace('\n\n', '\nbad separator\n'), list().replace('0 benchmarks', '1 benchmark'),
    list().replace(names.length + ' tests', '0 tests'), list().replace(': test', ': unexpected'),
    list().replace('commands::repair::help: test\n', ''), list(names.slice(1)),
    list([...names, ordinary[0]]), list([...names, '']), list([...names, '--ignored']),
    list(names.filter(name => !name.startsWith('repair::'))),
  ]) assert.throws(() => selectCases(raw, 'repair'), raw);
});

test('the observed names and all counts match the selected tests, regardless of completion order', () => {
  checkRun(report, plan);
  checkRun(report.replace('ignored, requires a native host', 'ignored'), plan);
  for (const raw of [
    '', report.replace('settings ... ok', 'different ... ok'),
    report.replace('repair::settings', 'repair::supervisor::settings'),
    report.replace('test repair::settings ... ok\n', ''), report + 'test extra ... ok\n',
    report + 'test extra ... FAILED\n', report + 'test result: FAILED. 0 passed; 1 failed;\n',
    report.replace(' ... ok', ' ... FAILED'), report.replace('running 2', 'running 0'),
    report.replace('1 passed', '2 passed'), report.replace('0 failed', '1 failed'),
    report.replace('1 ignored', '0 ignored'), report.replace('0 measured', '1 measured'),
    report.replace((names.length - 2) + ' filtered out', '0 filtered out'), report.split('test result:')[0],
    report + report,
  ]) assert.throws(() => checkRun(raw, plan), raw);
});

function cargoProcess(output, code = 0) {
  const child = new EventEmitter();
  child.stdout = Readable.from([output]);
  child.stdout.once('end', () => child.emit('close', code, code === null ? 'SIGTERM' : null));
  return child;
}

test('Cargo receives the same target twice and only exact selected names on the second run', async () => {
  const args = ['test', '--locked', '-p', 'plur1bus', '--bin', 'plur1bus', '--no-fail-fast', '--timings'];
  const calls = [];
  let transcript = '';
  const output = { write(chunk) { transcript += chunk; } };
  const launch = (name, argv) => {
    calls.push([name, ...argv]);
    return cargoProcess(calls.length === 1 ? list() : report);
  };
  await runGroup('repair', args, { launch, output });
  assert.equal(transcript, `macOS CLI repair selected 2 of ${names.length} tests\n${report}`);
  assert.deepEqual(calls, [
    ['cargo', ...args, '--', '--list'],
    ['cargo', ...args, '--', '--exact', ...repair],
  ]);
});

test('a failed or terminated Cargo process cannot pass with apparently complete output', async () => {
  for (const at of [1, 2]) for (const code of [23, null]) {
    let calls = 0;
    const launch = () => cargoProcess(++calls === 1 ? list() : report, calls === at ? code : 0);
    await assert.rejects(runGroup('repair', [], { launch, output: { write() {} } }), /CLI tests failed/);
    assert.equal(calls, at);
  }
});

test('a successful process with a missing selected case still fails the step', async () => {
  const launch = (_, args) => cargoProcess(args.includes('--list') ? list() : report.replace('test repair::settings ... ok', ''));
  await assert.rejects(runGroup('repair', [], { launch, output: { write() {} } }), /unexpected CLI test coverage/);
});

const lock = 'engine_process::tests::only_a_missing_or_free_engine_lock_is_free';
const writer = 'engine_process::tests::a_cold_import_fence_excludes_engine_writers_until_released';
const remaining = [...ordinary, writer, lock + '_extra'];
const inventory = [...names, writer, lock, lock + '_extra'];
const cargoArgs = ['test', '--locked', '-p', 'plur1bus', '--bin', 'plur1bus', '--no-fail-fast', '--timings'];

function success(batch) {
  const count = batch.length;
  return [
    'running ' + count + (count === 1 ? ' test' : ' tests'),
    ...batch.map(name => 'test ' + name + ' ... ok'),
    '',
    'test result: ok. ' + count + ' passed; 0 failed; 0 ignored; 0 measured; '
      + (inventory.length - count) + ' filtered out; finished in 0.04s',
    '',
  ].join('\n');
}

function generalRun(rows = inventory, reports = [success([lock]), success(remaining)], codes = [0, 0]) {
  const calls = [];
  let active = false;
  const output = { text: '', write(chunk) { this.text += chunk; } };
  const launch = (program, args) => {
    assert.equal(active, false, 'a previous Cargo process is still active');
    const step = calls.length;
    calls.push([program, ...args]);
    active = true;
    const child = step === 0 ? cargoProcess(list(rows)) : cargoProcess(reports[step - 1], codes[step - 1]);
    child.once('close', () => { active = false; });
    return child;
  };
  return { calls, output, done: runGroup('general', cargoArgs, { launch, output }) };
}

test('the raw lock fixture runs alone before the other exact general names including the import writer', async () => {
  const { calls, output, done } = generalRun();
  await done;
  assert.deepEqual(calls, [
    ['cargo', ...cargoArgs, '--', '--list'],
    ['cargo', ...cargoArgs, '--', '--exact', lock],
    ['cargo', ...cargoArgs, '--', '--exact', ...remaining],
  ]);
  assert.equal(output.text, `macOS CLI general selected ${remaining.length + 1} of ${inventory.length} tests\n`
    + success([lock]) + success(remaining));
});

test('general requires the exact lock fixture and a nonempty remainder before execution', async () => {
  for (const rows of [inventory.filter(name => name !== lock), [...auditCases, ...repair, ...supervisor, lock]]) {
    const { calls, done } = generalRun(rows);
    await assert.rejects(done, /missing lock fixture|empty general remainder/);
    assert.equal(calls.length, 1);
  }
});

test('both general reports must match their own names and counts and the lock fixture must pass', async () => {
  const single = success([lock]);
  const rest = success(remaining);
  const ignored = single.replace(' ... ok', ' ... ignored').replace('1 passed', '0 passed').replace('0 ignored', '1 ignored');
  for (const reports of [
    [ignored, rest], [ignored.replace('... ignored', '... ignored, unavailable'), rest],
    [success([writer]), rest], [single + single, rest], [single.replace(/\d+ filtered/, '0 filtered'), rest],
    [single, rest.replace(writer, lock)], [single, rest.replace(writer, ordinary[0])],
    [single, rest.replace('test ' + writer + ' ... ok\n', '')], [single, rest + 'test ' + lock + ' ... ok\n'],
    [single, rest.replace(/\d+ filtered/, '0 filtered')],
  ]) {
    const { calls, done } = generalRun(inventory, reports);
    await assert.rejects(done, { code: 'ERR_ASSERTION' });
    assert.equal(calls.length, 3);
  }
});

test('general preserves failures and signals from either run and still attempts both batches', async () => {
  for (const code of [23, null]) for (const codes of [[code, 0], [0, code]]) {
    const { calls, done } = generalRun(inventory, undefined, codes);
    await assert.rejects(done, /CLI tests failed with (23|SIGTERM)/);
    assert.equal(calls.length, 3);
  }
  const { done } = generalRun(inventory, undefined, [17, null]);
  await assert.rejects(done, error => {
    assert.ok(error instanceof AggregateError);
    assert.equal(error.errors.length, 2);
    assert.match(error.errors[0].message, /CLI tests failed with 17/);
    assert.match(error.errors[1].message, /CLI tests failed with SIGTERM/);
    return true;
  });
});
