import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync, rmSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { execFileSync } from 'node:child_process';
import { DatabaseSync } from 'node:sqlite';
import { BIN, CORE_JS, cli, home, coreEnv, startDaemon, reapHome, waitEngineReady, waitFor } from './helpers.ts';

for (const wire of ['chat_completions', 'anthropic_messages', 'codex_responses', 'gemini']) test(`${wire}: plur1bus chat --json → daemon → actual Core composition → file.read`, { timeout: 120000 }, async () => {
  const h = home();
  const env = coreEnv({ PLUR1BUS_CORE_JS: resolve('tests/system/fixtures/turn-core.mjs'), PLUR1BUS_TEST_TURN_WIRE: wire, PLUR1BUS_SECRETS_KEYRING: 'memory' });
  try {
    cli(h, ['agent', 'create', 'bernd']);
    writeFileSync(join(h, 'agents', 'bernd', 'workspace', 'fixture.txt'), 'synthetic file bytes');
    startDaemon(h, env);
    execFileSync(BIN, ['--home', h, '--json', 'secret', 'set', 'fixture.key'], { input: 'synthetic-fixture-value\n', env, timeout: 30000 });
    const turn = cli(h, ['chat', '--agent', 'bernd', 'read file fixture.txt'], { env });
    assert.deepEqual({ schema: turn.schema, state: turn.state, reply: turn.reply }, { schema: 'chat.turn/1', state: 'completed', reply: 'fixture done' });
    const sessionDb = new DatabaseSync(join(h, 'state', 'sessions.sqlite'), { readOnly: true });
    try { assert.ok(JSON.stringify(sessionDb.prepare("SELECT data FROM events WHERE type='tool.result'").all()).includes('synthetic file bytes')); } finally { sessionDb.close(); }
    const log = readFileSync(join(h, 'logs', 'core.log'), 'utf8'); assert.match(log, /tool-dispatch/); assert.match(log, /capture/); assert.ok(!log.includes('synthetic-fixture-value'));
    const audit = readFileSync(join(h, 'logs', 'audit.log'), 'utf8'); assert.match(audit, /policy.decision/);
    const db = new DatabaseSync(join(h, 'state', 'budget.sqlite'), { readOnly: true });
    try { const rows = db.prepare("SELECT COUNT(*) AS n FROM budget_call WHERE state='settled'").get() as { n: number }; assert.equal(rows.n, 2); } finally { db.close(); }
  } finally { cli(h, ['daemon', 'stop'], { env, allowFail: true }); await reapHome(h); rmSync(h, { recursive: true, force: true }); }
});

// The installation owner has a password for the browser and uses `plur1bus` in the terminal: one person, one memory. Runs with either engine.
test('the installation owner, signed in over HTTP, finds in the web chat what the terminal stored, and the other way round', { timeout: 120000 }, async () => {
  const h = home();
  // The supervisor looks for the API beside the core's entry point; the fixture has none there.
  const env = coreEnv({ PLUR1BUS_CORE_JS: resolve('tests/system/fixtures/turn-core.mjs'), PLUR1BUS_API_JS: join(dirname(CORE_JS), 'api.js'), PLUR1BUS_TEST_TURN_WIRE: 'memory', PLUR1BUS_SECRETS_KEYRING: 'memory' });
  try {
    cli(h, ['agent', 'create', 'bernd']);
    // The flat embedder gives every text the same vector; above 1 the duplicate check never matches.
    cli(h, ['config', 'set', 'engine.duplicateThreshold', '1.01', '--yes']);
    // A reminder comes up once: the recall that asks for it must not be cut off.
    for (const key of ['hardBudgetMs', 'softBudgetMs']) cli(h, ['config', 'set', `core.recall.${key}`, '5000', '--yes']);
    startDaemon(h, env);
    const api = await waitFor('the API', () => { try { return JSON.parse(readFileSync(join(h, 'run', 'api.json'), 'utf8')); } catch { return false; } }, 60_000);
    await waitEngineReady(h, 60_000);
    const url = `http://${api.address}:${api.port}`, account = { username: 'systemowner', password: 'synthetic-system-password' };
    let cookie = '';
    const post = async (path: string, body: object, status: number): Promise<any> => {
      const csrf = cookie ? (await (await fetch(`${url}/api/v1/csrf`, { headers: { cookie } })).json() as { token: string }).token : '';
      const r = await fetch(url + path, { method: 'POST', headers: { 'content-type': 'application/json', ...(cookie ? { cookie, 'x-csrf-token': csrf } : {}) }, body: JSON.stringify(body) });
      const text = await r.text(); assert.equal(r.status, status, `${path}: ${text}`);
      cookie ||= r.headers.get('set-cookie')?.split(';')[0] ?? '';
      return JSON.parse(text);
    };
    await post('/api/v1/accounts/bootstrap', { proof: readFileSync(join(h, 'run', 'api-bootstrap.token'), 'utf8').trim(), ...account }, 201);
    await post('/api/v1/session', account, 200);
    /** One message in a new web chat; the reply is what the turn remembered. */
    const web = async (text: string): Promise<string> => {
      const { session } = await post('/api/v1/chats', { agentId: 'bernd' }, 201);
      const turn = await post(`/api/v1/chats/${session.id}/messages`, { text, wait: true }, 200);
      assert.equal(turn.state, 'completed', JSON.stringify(turn));
      return turn.reply;
    };
    assert.equal(cli(h, ['memory', 'add', '--agent', 'bernd', '--session', 'notes', 'Please remember that the boiler service is on Tuesday.']).stored, 1);
    assert.match(await web('Please remember that the harbour light is green.'), /boiler service is on Tuesday/);
    await web('Please remind me in 0 minutes about the lantern.');
    const { blocks } = cli(h, ['memory', 'recall', '--agent', 'bernd', 'what colour is the light?']);
    const block = (name: string): string => blocks.find((b: { name: string }) => b.name === name)?.text ?? '';
    assert.match(block('memories'), /harbour light is green/);
    assert.match(block('reminder'), /lantern/, 'a reminder they asked for in the browser comes up in the terminal');
    assert.match(cli(h, ['chat', '--agent', 'bernd', 'what colour is the light?'], { env }).reply, /harbour light is green/);
    // Nothing of this was lost on the way, and whoever looks would be told.
    const report = await post('/rpc', { jsonrpc: '2.0', id: 1, method: 'doctor.report', params: {} }, 200);
    assert.equal(report.result?.groups[0].checks.find((c: { id: string }) => c.id === 'memory.turns')?.status, 'ok', JSON.stringify(report).slice(0, 600));
  } finally { cli(h, ['daemon', 'stop'], { env, allowFail: true }); await reapHome(h); rmSync(h, { recursive: true, force: true }); }
});
