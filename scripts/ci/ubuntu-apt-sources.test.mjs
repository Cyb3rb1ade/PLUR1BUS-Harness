import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../', import.meta.url));
const workflow = name => readFileSync(join(root, '.github/workflows', name + '.yml'), 'utf8');
const script = 'scripts/ci/ubuntu-apt-sources.sh';
const list = '/etc/apt/sources.list.d/ubuntu.sources';
const opts = '"${ubuntu_apt[@]}"';
const install = 'sudo apt-get install -y -q bubblewrap ' + opts;
const setup = [
  '          source ' + script,
  '          sudo apt-get update -q --no-list-cleanup ' + opts,
  '          ' + install,
].join('\n');

for (const [name, count] of [['ci', 4], ['rust-workspace-shard', 1]]) {
  test(name + ' limits both bubblewrap operations to the Ubuntu archive', () => {
    const yml = workflow(name);
    assert.equal(yml.split(setup).length - 1, count);
    assert.equal(yml.match(/sudo apt-get (?:update|install) /g)?.length, 2 * count);
    assert.equal(yml.match(/^          bwrap --ro-bind \/ \/ --unshare-all true$/gm)?.length ?? 0, name === 'ci' ? 1 : 0);
    assert.equal(yml.match(/^          bwrap --ro-bind \/ \/ --unshare-all true && echo "bwrap ok"$/gm)?.length, name === 'ci' ? 3 : 1);
  });
}

test('container setup scopes the base packages and retains its separate Docker source', () => {
  const yml = workflow('container-shell');
  const packages = 'podman uidmap dbus-user-session slirp4netns libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libsecret-1-dev';
  assert.ok(yml.includes(setup.replace(install, 'sudo apt-get install -y ' + packages + ' ' + opts)));
  assert.ok(yml.includes('sudo apt-get update\n            sudo apt-get install -y docker-ce docker-ce-cli docker-ce-rootless-extras uidmap'));
  assert.equal(yml.split('source ' + script).length - 1, 1);
});

test('the APT options name only the existing Ubuntu list and an empty private directory', t => {
  const content = readFileSync(join(root, script), 'utf8');
  assert.equal(content.split(list).length, 2);
  const dir = mkdtempSync(join(tmpdir(), 'ubuntu sources '));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const primary = join(dir, 'ubuntu.sources');
  const options = join(dir, 'options.sh');
  writeFileSync(options, content.replace(list, primary));
  writeFileSync(join(dir, 'unrelated.list'), 'unused source');
  // Only the option builder runs. Nothing executes an APT or privileged command.
  const read = () => spawnSync('bash', ['--noprofile', '--norc', '-euc',
    'source "$1"; printf "%s\\n" "${ubuntu_apt[@]}"', 'test', options],
    { encoding: 'utf8', env: { PATH: process.env.PATH, RUNNER_TEMP: dir } });
  for (const state of ['absent', 'empty']) {
    if (state === 'empty') writeFileSync(primary, '');
    const missing = read();
    assert.equal(missing.status, 1, missing.stderr);
    assert.match(missing.stderr, /Ubuntu.*sources/);
  }
  writeFileSync(primary, 'Ubuntu archive fixture');
  const first = read();
  assert.equal(first.status, 0, first.stderr);
  const args = first.stdout.trimEnd().split('\n');
  assert.deepEqual(args.slice(0, 3), ['-o', 'Dir::Etc::SourceList=' + primary, '-o']);
  assert.equal(args.length, 4);
  const parts = args[3].replace(/^Dir::Etc::SourceParts=/, '');
  assert.equal(args[3], 'Dir::Etc::SourceParts=' + parts);
  assert.ok(parts.startsWith(join(dir, 'ubuntu-parts.')));
  assert.deepEqual(readdirSync(parts), []);
  assert.equal(readFileSync(primary, 'utf8'), 'Ubuntu archive fixture');
  assert.equal(readFileSync(join(dir, 'unrelated.list'), 'utf8'), 'unused source');
  const second = read();
  assert.equal(second.status, 0, second.stderr);
  assert.notEqual(second.stdout, first.stdout);
});
