import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { alive, coreBin, coreEnv, engineBin, killCore, killPid, logWarnings, selectCoreImpl, selectEngineImpl, selectEngineIn, windowsHomePids } from './helpers.ts';
import { modelCacheSnapshot } from './model-cache-diagnostics.ts';
import { journalDrain, journalFiles, lastReplay, slowCall } from './soak-diagnostics.ts';

test('soak failure distinguishes the outstanding files without exposing their names or contents', t => {
  const home = mkdtempSync(join(tmpdir(), 'replay-parts-'));
  t.after(() => rmSync(home, { recursive: true, force: true }));
  const dir = join(home, 'state', 'journal');
  assert.deepEqual(journalFiles(home), { ordinary: 0, replaying: 0, unreadable: 1 });
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, 'person.jsonl'), 'private text\n  \nsecond row');
  writeFileSync(join(dir, 'other.jsonl.replaying-3321'), 'private content\n');
  writeFileSync(join(dir, 'private.jsonl.replaying-later'), 'not a replay');
  writeFileSync(join(dir, 'notes.txt'), 'not a line');
  assert.deepEqual(journalFiles(home), { ordinary: 2, replaying: 1, unreadable: 0 });
  mkdirSync(join(dir, 'moved.jsonl'));
  assert.deepEqual(journalFiles(home), { ordinary: 2, replaying: 1, unreadable: 1 });
});

function replayLog(t: import('node:test').TestContext) {
  const home = mkdtempSync(join(tmpdir(), 'replay-warnings-'));
  t.after(() => rmSync(home, { recursive: true, force: true }));
  const dir = join(home, 'logs'), file = join(dir, 'core.log');
  assert.equal(lastReplay(home), null);
  mkdirSync(dir);
  const boot = JSON.stringify({ source: { kind: 'harness', id: 'core' }, event: 'core.process.started' });
  const msg = (msg: string, rest = {}) => JSON.stringify({ role: 'core', msg, id: 'private-id', ...rest });
  const finish = msg('journal: replay finished', { state: 'done', replayed: 1, kept: 1, passes: 1 });
  const entry = msg('journal: replay start');
  const unhandled = (reason: string) => msg('journal: capture not handled, line kept', { reason });
  const ready = JSON.stringify({ source: { kind: 'harness', id: 'core' }, event: 'core.process.ready' });
  const write = (...rows: string[]) => writeFileSync(file, rows.join('\n') + '\n');
  return { home, dir, file, boot, ready, msg, finish, entry, unhandled, write };
}

test('soak failure aggregates only fixed journal outcomes since the last Core start', t => {
  const { home, boot, ready, msg, finish, entry, unhandled, write } = replayLog(t);
  const rows = [
    boot, ready, entry, msg('journal: capture threw, line kept'), finish, boot, ready,
    msg('journal: capture threw, line kept', { role: 'module' }),
    msg('journal: not a recognized event'), entry, unhandled('capture-incomplete'),
    entry, msg('journal: replayed'), finish,
  ];
  write(...rows);
  const expected = { starts: 2, handled: 1, incomplete: 1, busy: 0, other: 0, threw: 0,
    skippedFile: 0, invalidLine: 0, result: { state: 'done', replayed: 1, kept: 1, passes: 1 } };
  assert.deepEqual(lastReplay(home), expected);
  // A new ready event still delimits the Core if its start message was missing.
  write(ready, entry, finish, ready, entry);
  assert.deepEqual(lastReplay(home), { ...expected, starts: 1, handled: 0, incomplete: 0, result: null });
  rows.push(entry, unhandled('engine-busy'), unhandled('private reason'),
    msg('journal: capture threw, line kept', { err: 'private details' }),
    msg('journal: torn tail kept'), msg('journal: file skipped this start'));
  write(...rows);
  assert.deepEqual(lastReplay(home), { ...expected, starts: 3, busy: 1, other: 1, threw: 1,
    skippedFile: 1, invalidLine: 1, result: null });
  const skipped = [
    'journal: oversize line kept', 'journal: torn tail kept', 'journal: unparseable line kept',
    'journal: agent not registered, line kept',
  ];
  for (const reason of [...skipped, 'journal: file skipped this start', 'journal: replay start']) {
    write(ready, finish, msg(reason));
    const sample = lastReplay(home)!;
    assert.equal(sample.result, null);
    assert.equal(sample.invalidLine, Number(skipped.includes(reason)));
    assert.equal(sample.skippedFile, Number(reason === 'journal: file skipped this start'));
  }
});

test('soak failure rejects missing Core boundaries and untrusted summaries', t => {
  const { home, boot, ready, msg, finish, entry, write } = replayLog(t);
  for (const partial of [
    [entry], [boot, entry], [boot, ready, '{bad', entry],
    [ready, entry, finish, boot],
    [boot, entry, JSON.stringify({ source: { id: 'core' }, event: 'core.process.ready' })],
    [boot, entry, JSON.stringify({ source: { kind: 'harness', id: 'other' }, event: 'core.process.ready' })],
  ]) {
    write(...partial);
    assert.equal(lastReplay(home), null);
  }
  const ok = { state: 'done', replayed: 1, kept: 1, passes: 1 };
  for (const bad of [{ state: 'private' }, { kept: -1 }, { passes: 'private' }, { replayed: {} }, { kept: 0.5 }, { kept: Number.MAX_SAFE_INTEGER + 1 }]) {
    write(ready, entry, finish, msg('journal: replay finished', { ...ok, ...bad }));
    assert.equal(lastReplay(home)?.result, null);
  }
  write(ready, entry, msg('journal: replay failed', { message: 'private' }));
  assert.deepEqual(lastReplay(home)?.result, { state: 'failed' });
  write(ready, entry, msg('journal: replay finished', { ...ok, state: 'aborted' }));
  assert.deepEqual(lastReplay(home)?.result, { ...ok, state: 'aborted' });
});

test('soak failure reads a bounded complete tail from a regular Core log only', t => {
  const { home, dir, file, ready, entry, finish, write } = replayLog(t);
  writeFileSync(file, [ready, entry, finish].join('\n'));
  assert.equal(lastReplay(home), null);
  const large = JSON.stringify({ notes: 'x'.repeat(1024 * 1024) });
  write(ready, entry, large);
  assert.equal(lastReplay(home), null);
  write(large, ready, entry, finish);
  assert.equal(lastReplay(home)?.starts, 1);
  assert.deepEqual(lastReplay(home)?.result, { state: 'done', replayed: 1, kept: 1, passes: 1 });
  if (process.platform !== 'win32') {
    const target = join(dir, 'unrelated');
    writeFileSync(target, [ready, entry, finish].join('\n') + '\n');
    rmSync(file);
    symlinkSync(target, file);
    assert.equal(lastReplay(home), null);
  }
});

test('soak drain records the latest observation without extra polls or CLI calls', () => {
  const calls: string[] = [];
  const lines = [136, 4, 0, 0, 2, 0, 0, 0];
  const ready = [false, true, true, true, true];
  const backlog: unknown[] = ['warn', 'fail', 'private status detail', 'ok'];
  const observed = journalDrain(
    () => { calls.push('lines'); return lines.shift()!; },
    () => { calls.push('ready'); return ready.shift()!; },
    () => { calls.push('backlog'); return backlog.shift(); },
  );
  assert.deepEqual(observed.report(), { samples: 0, remaining: null, minimum: null, empty: 0, ready: 0, last: 'none' });
  const stages = ['pending', 'pending', 'not-ready', 'warn', 'pending', 'fail', 'unknown', 'ok'];
  const observations: Array<[number, number, number, number]> = [
    [136, 136, 0, 0], [4, 4, 0, 0], [0, 0, 1, 0], [0, 0, 2, 1],
    [2, 0, 2, 1], [0, 0, 3, 2], [0, 0, 4, 3], [0, 0, 5, 4],
  ];
  for (const [index, last] of stages.entries()) {
    assert.equal(observed.check(), last === 'ok');
    const [remaining, minimum, empty, ready] = observations[index]!;
    assert.deepEqual(observed.report(), { samples: index + 1, remaining, minimum, empty, ready, last });
    assert.doesNotMatch(JSON.stringify(observed.report()), /private status detail/);
  }
  assert.deepEqual(calls, ['lines', 'lines', 'lines', 'ready', 'lines', 'ready', 'backlog', 'lines',
    'lines', 'ready', 'backlog', 'lines', 'ready', 'backlog', 'lines', 'ready', 'backlog']);
});

test('soak drain propagates the exact error and names only the interrupted check', () => {
  for (const step of ['lines', 'core', 'backlog']) {
    const failure = new Error('private content');
    let initial = true;
    const value = <T>(name: string, result: T): T => {
      if (step === name) throw failure;
      return result;
    };
    const observed = journalDrain(() => initial ? 8 : value('lines', 0), () => value('core', true), () => value('backlog', 'ok'));
    assert.equal(observed.check(), false);
    initial = false;
    assert.throws(observed.check, error => error === failure);
    assert.deepEqual(observed.report(), {
      samples: 2, remaining: step === 'lines' ? null : 0, minimum: step === 'lines' ? 8 : 0,
      empty: step === 'lines' ? 0 : 1, ready: step === 'backlog' ? 1 : 0, last: step,
    });
    assert.doesNotMatch(JSON.stringify(observed.report()), /private content/);
  }
});

test('soak timeout identifies the planned outage and response class without response content', () => {
  const reply = { journaled: true, stored: 0, detail: 'private content' };
  assert.deepEqual(slowCall(null, { stored: 1 }), { restart: 'none', answer: 'stored' });
  assert.deepEqual(slowCall({ adopt: true }, reply), { restart: 'adopt', answer: 'journaled' });
  assert.deepEqual(slowCall({ adopt: false }, reply), { restart: 'respawn', answer: 'journaled' });
  assert.deepEqual(slowCall(null, { journaled: 1, stored: '1' }), { restart: 'none', answer: 'other' });
  assert.deepEqual(slowCall(null, { journaled: true, stored: 1 }), { restart: 'none', answer: 'journaled' });
  assert.deepEqual(slowCall({ adopt: false }, { stored: 2 }), { restart: 'respawn', answer: 'other' });
  assert.deepEqual(slowCall(null, null), { restart: 'none', answer: 'other' });
});

test('logWarnings keeps the last warnings and errors of every log file, cut short, and nothing else', () => {
  const root = mkdtempSync(join(tmpdir(), 'p1b-log-warnings-'));
  try {
    assert.deepEqual(logWarnings(root), [], 'a home without logs');
    mkdirSync(join(root, 'logs'));
    const line = (level: string, msg: string) => JSON.stringify({ ts: '2026-01-01T00:00:00.000Z', level, source: 'core', msg });
    writeFileSync(join(root, 'logs', 'core.log'), [
      line('info', 'ready'), line('warn', 'first'), line('error', 'second'), line('debug', 'noise'), 'not json', line('warn', 'x'.repeat(900)), '',
    ].join('\n'));
    writeFileSync(join(root, 'logs', 'audit.log'), `${JSON.stringify({ action: 'rbac.denied', msg: 'no level here' })}\n`);
    writeFileSync(join(root, 'logs', 'notes.txt'), `${line('error', 'not a log file')}\n`);
    mkdirSync(join(root, 'logs', 'engine.log'));
    const all = logWarnings(root);
    assert.equal(all.length, 3);
    assert.match(all[0]!, /^core\.log: .*"msg":"first"/);
    assert.match(all[1]!, /^core\.log: .*"msg":"second"/);
    assert.equal(all[2]!.length, 'core.log: '.length + 400);
    assert.deepEqual(logWarnings(root, 1), [all[2]]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('model-cache diagnostics count partial bytes without exposing names or following nested aliases', () => {
  const root = mkdtempSync(join(tmpdir(), 'p1b-cache-diagnostic-'));
  try {
    const cache = join(root, 'cache');
    const home = join(root, 'home');
    const outside = join(root, 'private-outside');
    for (const dir of [cache, home, outside]) mkdirSync(dir);
    symlinkSync(cache, join(home, 'models'), process.platform === 'win32' ? 'junction' : 'dir');
    symlinkSync(outside, join(cache, 'nested-alias'), process.platform === 'win32' ? 'junction' : 'dir');
    writeFileSync(join(cache, 'private-complete-name'), Buffer.alloc(11));
    writeFileSync(join(cache, 'private-download.part-123-test'), Buffer.alloc(7));
    writeFileSync(join(outside, 'private-external-name'), Buffer.alloc(10_000));
    const result = modelCacheSnapshot(home);
    assert.deepEqual(result, { files: 2, bytes: 18, partialFiles: 1, partialBytes: 7, truncated: false, unavailable: false });
    assert.doesNotMatch(JSON.stringify(result), /private|cache-diagnostic|models|123/);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('model-cache diagnostics stop at a fixed entry budget and report missing caches without paths', () => {
  const home = mkdtempSync(join(tmpdir(), 'p1b-cache-diagnostic-'));
  try {
    assert.deepEqual(modelCacheSnapshot(home), { files: 0, bytes: 0, partialFiles: 0, partialBytes: 0, truncated: false, unavailable: true });
    const cache = join(home, 'models'); mkdirSync(cache);
    for (let i = 0; i < 300; i += 1) writeFileSync(join(cache, `entry-${i}`), 'x');
    const result = modelCacheSnapshot(home);
    assert.equal(result.truncated, true);
    assert.equal(result.unavailable, false);
    assert.ok(result.files > 0 && result.files <= 256);
    assert.equal(result.bytes, result.files);
  } finally {
    rmSync(home, { recursive: true, force: true });
  }
});

test('Windows reaper selects only the complete home argument, including spaces and regex characters', () => {
  const h = 'C:\\temp\\home (test).1';
  const row = (ProcessId: number, CommandLine: string | null) => ({ ProcessId, CommandLine });
  assert.deepEqual(windowsHomePids([
    row(1001, `node core.js --home "${h}" --test-internals flat-embedder`),
    row(1002, `plur1bus --home "${h}" supervise`),
    row(1003, `node core.js --home "${h}-other"`),
    row(1004, `node core.js --other "${h}"`),
    row(1005, null),
    row(process.pid, `node --home "${h}"`),
  ], h), [1001, 1002]);
  assert.deepEqual(windowsHomePids([row(1006, 'node --home C:\\temp\\h')], 'C:\\temp\\h'), [1006]);
});

for (const signal of ['SIGTERM', 'SIGKILL'] as const) {
  test(`killCore ${signal} terminates the announced runtime when a wrapper has a different pid`, { timeout: 20_000 }, async () => {
    // Windows `core run` waits in a Rust wrapper; unlike POSIX exec, its pid is
    // different from the Node core's ready.pid. Reproduce that topology on every OS.
    const wrapper = spawn(process.execPath, ['--input-type=module', '-e', `
      import { spawn } from 'node:child_process';
      const runtime = spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], { stdio: 'ignore' });
      console.log(runtime.pid);
      runtime.on('exit', () => process.exit());
    `], { stdio: ['ignore', 'pipe', 'pipe'] });
    const [line] = await once(wrapper.stdout!, 'data');
    const runtimePid = Number(String(line).trim());
    assert.ok(Number.isSafeInteger(runtimePid) && runtimePid > 0);
    try {
      assert.notEqual(runtimePid, wrapper.pid);
      assert.ok(alive(runtimePid));
      await killCore({ child: wrapper, ready: { ready: true, address: 'fixture', pid: runtimePid }, readyMs: 0, stderr: () => '' }, signal);
      assert.equal(alive(runtimePid), false, 'the core runtime must be down before degraded recall is tested');
      assert.ok(wrapper.exitCode !== null || wrapper.signalCode !== null, 'the launcher must also be reaped');
    } finally {
      // The red regression leaves the runtime alive; clean it up even on failure.
      await killPid(runtimePid, 'SIGKILL');
      if (wrapper.exitCode === null && wrapper.signalCode === null) {
        const exited = once(wrapper, 'exit');
        wrapper.kill('SIGKILL');
        await exited;
      }
    }
  });
}

test('killCore reaps a directly started runtime with the same pid', { timeout: 20_000 }, async () => {
  const child = spawn(process.execPath, ['-e', 'console.log(process.pid); setInterval(() => {}, 1000)'], { stdio: ['ignore', 'pipe', 'pipe'] });
  const [line] = await once(child.stdout!, 'data');
  const runtimePid = Number(String(line).trim());
  assert.equal(runtimePid, child.pid);
  try {
    await killCore({ child, ready: { ready: true, address: 'fixture', pid: runtimePid }, readyMs: 0, stderr: () => '' }, 'SIGKILL');
    assert.equal(alive(runtimePid), false);
    assert.ok(child.exitCode !== null || child.signalCode !== null);
  } finally {
    if (child.exitCode === null && child.signalCode === null) {
      const exited = once(child, 'exit');
      child.kill('SIGKILL');
      await exited;
    }
  }
});

// P4-02, mode S: PLUR1BUS_CORE_IMPL=ts|rust. `ts` is the current behaviour and the default. `rust` (P4-10) runs the front
// door and fails with a clear error when its binary is missing; it never falls back to `ts`.
test('PLUR1BUS_CORE_IMPL defaults to ts and accepts ts explicitly', () => {
  assert.equal(selectCoreImpl({}), 'ts');
  assert.equal(selectCoreImpl({ PLUR1BUS_CORE_IMPL: '' }), 'ts');
  assert.equal(selectCoreImpl({ PLUR1BUS_CORE_IMPL: 'ts' }), 'ts');
});

test('PLUR1BUS_CORE_IMPL rejects unknown values', () => {
  assert.throws(() => selectCoreImpl({ PLUR1BUS_CORE_IMPL: 'node' }), /PLUR1BUS_CORE_IMPL must be "ts" or "rust"/);
});

test('PLUR1BUS_CORE_IMPL=rust fails clearly when plur1bus-core is not built, never falls back to ts, and runs the front door when it is', () => {
  assert.throws(() => selectCoreImpl({ PLUR1BUS_CORE_IMPL: 'rust' }, () => false), /plur1bus-core not built \(P4-03\/P4-10\)/);
  assert.equal(selectCoreImpl({ PLUR1BUS_CORE_IMPL: 'rust' }, () => true), 'rust');
  assert.equal(coreBin({ PLUR1BUS_CORE_BIN: '/x/plur1bus-core' }), resolve('/x/plur1bus-core'));
});


test('every core start goes through the selection', () => {
  const saved = { impl: process.env.PLUR1BUS_CORE_IMPL, bin: process.env.PLUR1BUS_CORE_BIN };
  const dir = mkdtempSync(join(tmpdir(), 'p1b-core-bin-'));
  try {
    process.env.PLUR1BUS_CORE_IMPL = 'rust';
    process.env.PLUR1BUS_CORE_BIN = join(dir, 'missing');
    assert.throws(() => coreEnv(), /plur1bus-core/);
    process.env.PLUR1BUS_CORE_BIN = join(dir, 'plur1bus-core');
    writeFileSync(process.env.PLUR1BUS_CORE_BIN, '');
    const env = coreEnv();
    assert.equal(env.PLUR1BUS_CORE_IMPL, 'rust', 'the CLI and the supervisor run the front door');
    assert.equal(env.PLUR1BUS_CORE_BIN, join(dir, 'plur1bus-core'));
    process.env.PLUR1BUS_CORE_IMPL = 'ts';
    assert.equal(coreEnv().PLUR1BUS_ALLOW_TEST_INTERNALS, '1');
  } finally {
    for (const [k, v] of [['PLUR1BUS_CORE_IMPL', saved.impl], ['PLUR1BUS_CORE_BIN', saved.bin]] as const) { if (v === undefined) delete process.env[k]; else process.env[k] = v; }
    rmSync(dir, { recursive: true, force: true });
  }
});

test('PLUR1BUS_ENGINE_IMPL defaults to node, accepts node explicitly and rejects unknown values', () => {
  assert.equal(selectEngineImpl({}), 'node');
  assert.equal(selectEngineImpl({ PLUR1BUS_ENGINE_IMPL: '' }), 'node');
  assert.equal(selectEngineImpl({ PLUR1BUS_ENGINE_IMPL: 'node' }), 'node');
  assert.throws(() => selectEngineImpl({ PLUR1BUS_ENGINE_IMPL: 'ts' }), /PLUR1BUS_ENGINE_IMPL must be "node" or "rust"/);
});

test('PLUR1BUS_ENGINE_IMPL=rust fails clearly without the binary and never falls back to node', () => {
  assert.throws(() => selectEngineImpl({ PLUR1BUS_ENGINE_IMPL: 'rust' }, () => false), /plur1bus-engine not built/);
  assert.equal(selectEngineImpl({ PLUR1BUS_ENGINE_IMPL: 'rust' }, () => true), 'rust');
  assert.equal(engineBin({ PLUR1BUS_ENGINE_BIN: '/opt/x/plur1bus-engine' }), resolve('/opt/x/plur1bus-engine'));
});

test('selecting the engine in a home is a no-op for node and for a home that already chose rust', () => {
  const h = mkdtempSync(join(tmpdir(), 'p1b-engine-impl-'));
  try {
    selectEngineIn(h, 'node');
    assert.equal(existsSync(join(h, 'config.json')), false);
    // A home that already chose the Rust engine is left byte-identical (no CLI call; the CLI path runs in the suites).
    const chosen = JSON.stringify({ schemaVersion: 1, engine: { implementation: 'rust', neo: { enabled: false } } });
    writeFileSync(join(h, 'config.json'), chosen);
    selectEngineIn(h, 'rust');
    assert.equal(readFileSync(join(h, 'config.json'), 'utf8'), chosen);
  } finally { rmSync(h, { recursive: true, force: true }); }
});
