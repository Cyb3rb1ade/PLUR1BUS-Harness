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
