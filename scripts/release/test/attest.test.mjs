import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, writeFileSync, readFileSync, rmSync, mkdirSync, statSync, readdirSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { spawnSync, execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { packageArchive } from '../package.mjs';
const root = resolve(import.meta.dirname, '../../..');
const fixture = async fn => { const d = mkdtempSync(join(tmpdir(), 'attest-release-')); try { await fn(d); } finally { rmSync(d, { recursive: true, force: true }); } };

test('all release targets ship the exact helper beside the CLI with safe tar permissions', () => fixture(async d => {
  const assets = join(d, 'assets');
  mkdirSync(join(assets, 'completions'), { recursive: true }); mkdirSync(join(assets, 'man/man1'), { recursive: true });
  writeFileSync(join(d, 'cli'), 'cli'); writeFileSync(join(d, 'core'), 'core');
  writeFileSync(join(d, 'plur1bus-attest'), 'final helper bytes', { mode: 0o777 });
  writeFileSync(join(d, 'plur1bus-attest.exe'), 'final windows bytes');
  writeFileSync(join(d, 'plur1bus-tools'), 'native tools fixture'); writeFileSync(join(d, 'plur1bus-engine'), 'native engine fixture');
  writeFileSync(join(d, 'plur1bus-tools.exe'), 'native tools fixture');
  writeFileSync(join(d, 'plur1bus-engine.exe'), 'native engine fixture');
  for (const target of ['linux-x64', 'linux-arm64', 'linux-x64-musl', 'darwin-arm64', 'darwin-x64', 'darwin-universal', 'win-x64']) {
    const windows = target === 'win-x64', name = `bin/plur1bus-attest${windows ? '.exe' : ''}`;
    const archive = join(d, `${target}.${windows ? 'zip' : 'tar.gz'}`);
    await packageArchive('0.1.0', target, join(d, 'cli'), join(d, 'core'), archive, assets, { stageOnnx: async () => {} });
    const out = join(d, target); mkdirSync(out);
    if (windows) execFileSync('unzip', ['-q', archive, '-d', out]);
    else execFileSync('tar', ['-xf', archive, '-C', out]);
    assert.equal(readFileSync(join(out, name), 'utf8'), windows ? 'final windows bytes' : 'final helper bytes');
    assert.equal(readFileSync(join(out, `bin/plur1bus-tools${windows ? '.exe' : ''}`), 'utf8'), 'native tools fixture');
    assert.equal(readFileSync(join(out, `bin/plur1bus-engine${windows ? '.exe' : ''}`), 'utf8'), 'native engine fixture');
    if (!windows) {
      assert.equal(statSync(join(out, name)).mode & 0o777, 0o755);
      assert.equal(statSync(join(out, 'bin')).mode & 0o022, 0);
      assert.equal(statSync(join(out, name)).uid, process.getuid());
      if (target.startsWith('linux-')) assert.equal(readFileSync(join(out, 'share/polkit-1/actions/org.plur1bus.approve.policy'), 'utf8'), readFileSync(join(root, 'crates/plur1bus-attest/policy/org.plur1bus.approve.policy'), 'utf8'));
    }
  }
  rmSync(join(d, 'plur1bus-attest'));
  await assert.rejects(packageArchive('0.1.0', 'linux-x64', join(d, 'cli'), join(d, 'core'), join(d, 'missing.tar.gz'), assets), /ENOENT|helper/i);
}));

test('the payload for every target contains plur1bus-engine and the ONNX runtime library (except darwin-x64)', () => fixture(async d => {
  const assets = join(d, 'assets');
  mkdirSync(join(assets, 'completions'), { recursive: true });
  mkdirSync(join(assets, 'man/man1'), { recursive: true });
  for (const file of ['cli', 'core', 'plur1bus-engine', 'plur1bus-engine.exe',
    'plur1bus-tools', 'plur1bus-tools.exe', 'plur1bus-attest', 'plur1bus-attest.exe']) {
    writeFileSync(join(d, file), file);
  }
  writeFileSync(join(d, 'libonnxruntime.dylib'), 'adjacent ARM runtime fixture');
  for (const [target, pin, library] of [
    ['linux-x64', 'linux-x64', 'libonnxruntime.so.1'],
    ['linux-arm64', 'linux-arm64', 'libonnxruntime.so.1'],
    ['linux-x64-musl', 'linux-x64', 'libonnxruntime.so.1'],
    ['darwin-arm64', 'darwin-arm64', 'libonnxruntime.dylib'],
    ['darwin-universal', 'darwin-arm64', 'libonnxruntime.dylib'],
    ['darwin-x64', null, null],
    ['win-x64', 'win32-x64', 'onnxruntime.dll'],
  ]) {
    const windows = target === 'win-x64';
    const engine = windows ? 'plur1bus-engine.exe' : 'plur1bus-engine';
    const archive = join(d, `${target}.${windows ? 'zip' : 'tar.gz'}`);
    let copied = false;
    await packageArchive('0.1.0', target, join(d, 'cli'), join(d, 'core'), archive, assets, {
      async stageOnnx(source, destination, key) {
        assert.equal(source, join(d, library));
        assert.equal(key, pin);
        writeFileSync(join(destination, library), 'verified fixture');
        copied = true;
      },
    });
    assert.equal(copied, target !== 'darwin-x64', `ONNX Runtime staging on ${target}`);
    const out = join(d, target); mkdirSync(out);
    if (windows) execFileSync('unzip', ['-q', archive, '-d', out]);
    else execFileSync('tar', ['-xf', archive, '-C', out]);
    assert.equal(readFileSync(join(out, 'bin', engine), 'utf8'), engine);
    const runtimes = readdirSync(join(out, 'bin')).filter(name => /onnxruntime/i.test(name));
    assert.deepEqual(runtimes, library ? [library] : []);
    if (library) assert.equal(readFileSync(join(out, 'bin', library), 'utf8'), 'verified fixture');
  }

  writeFileSync(join(d, 'libonnxruntime.so.1'), 'corrupt library');
  await assert.rejects(packageArchive('0.1.0', 'linux-x64', join(d, 'cli'), join(d, 'core'),
    join(d, 'bad.tar.gz'), assets), /ONNX Runtime SHA-256 verification failed/);
}));

test('the Intel Mac runtime exception is reported without staging an ARM library', () => fixture(async d => {
  const output = join(d, 'bin');
  const run = spawnSync(process.execPath, [join(root, 'scripts/release/onnx-runtime.mjs'),
    '--release-target', 'darwin-x64', '--target-directory', d, '--output-directory', output], { encoding: 'utf8' });
  assert.equal(run.status, 0, run.stderr);
  assert.match(run.stderr, /distribution exception \(darwin-x64\).*Intel Macs/);
  assert.deepEqual(readdirSync(d), []);
}));

test('helper preparation hashes after signing, and missing signer pins warn without failing', () => fixture(async d => {
  const { prepareHelper } = await import('../attest.mjs');
  const helper = join(d, 'helper'); writeFileSync(helper, 'unsigned');
  const warnings = [];
  const pins = prepareHelper(helper, { platform: 'darwin', env: { PLUR1BUS_ATTEST_TEAM_ID: 'ABCDEFGHIJ', PLUR1BUS_ATTEST_SIGN_IDENTITY: 'fixture identity' }, warn: s => warnings.push(s), run: (cmd, args) => {
    if (args.includes('--sign')) writeFileSync(helper, 'signed');
  } });
  assert.equal(pins.PLUR1BUS_ATTEST_SHA256, createHash('sha256').update('signed').digest('hex'));
  assert.equal(pins.PLUR1BUS_ATTEST_TEAM_ID, 'ABCDEFGHIJ');
  const fallback = prepareHelper(helper, { platform: 'win32', env: {}, warn: s => warnings.push(s), run: () => assert.fail('no signer configured') });
  assert.deepEqual(Object.keys(fallback), ['PLUR1BUS_ATTEST_SHA256']);
  assert.ok(warnings.some(s => /hash.*permissions/i.test(s)));
  assert.throws(() => prepareHelper(helper, { platform: 'darwin', env: { PLUR1BUS_ATTEST_TEAM_ID: 'invalid', PLUR1BUS_ATTEST_SIGN_IDENTITY: 'fixture' }, run: () => assert.fail('invalid pin must fail first') }), /team/i);
  assert.throws(() => prepareHelper(helper, { platform: 'win32', env: { PLUR1BUS_ATTEST_WIN_THUMBPRINT: 'A'.repeat(40) }, run: () => { throw new Error('signing failed'); } }), /signing failed/);
}));

test('release build without hash pin warns, debug builds do not; changing pins invalidates Cargo build', () => fixture(async d => {
  const executable = join(d, 'build-script');
  const source = join(d, 'build-script.rs');
  // Compile the actual platform-independent build metadata; Cargo supplies cc for the native watchdog shim.
  writeFileSync(source, `#[path = ${JSON.stringify(join(root, 'crates/plur1bus/build/attest_pins.rs'))}]\nmod attest_pins;\nfn main() { attest_pins::emit(); }\n`);
  execFileSync('rustc', [source, '-o', executable]);
  const env = { ...process.env, PROFILE: 'release' }; delete env.PLUR1BUS_ATTEST_SHA256;
  const run = extra => spawnSync(executable, [], { env: { ...env, ...extra }, encoding: 'utf8' });
  const missing = run({}); assert.equal(missing.status, 0); assert.match(missing.stdout, /cargo:warning=.*PLUR1BUS_ATTEST_SHA256/);
  assert.doesNotMatch(run({ PROFILE: 'debug' }).stdout, /cargo:warning=/);
  assert.match(run({ PLUR1BUS_ATTEST_SHA256: '' }).stdout, /cargo:warning=/);
  const pinned = run({ PLUR1BUS_ATTEST_SHA256: 'a'.repeat(64) }); assert.doesNotMatch(pinned.stdout, /cargo:warning=/);
  for (const key of ['SHA256', 'TEAM_ID', 'WIN_THUMBPRINT']) assert.match(pinned.stdout, new RegExp(`rerun-if-env-changed=PLUR1BUS_ATTEST_${key}`));
}));

test('workflow passes final helper hash before CLI build, including the universal archive', () => {
  const workflow = readFileSync(join(root, '.github/workflows/release.yml'), 'utf8');
  assert.match(workflow, /-p plur1bus-attest/);
  assert.match(workflow, /build:\n    needs: \[meta, attest\]/);
  assert.ok(workflow.indexOf('attest.mjs --load helper') < workflow.indexOf('pnpm gen && pnpm build'));
  const cliBuild = workflow.indexOf('cargo build --locked --release -p plur1bus -p plur1bus-tools --target');
  assert.ok(cliBuild >= 0, 'the release builds both the CLI and its native tools service');
  assert.ok(workflow.indexOf('scripts/release/attest.mjs') < cliBuild);
  assert.match(workflow, /vars.PLUR1BUS_ATTEST_TEAM_ID/); assert.match(workflow, /vars.PLUR1BUS_ATTEST_WIN_THUMBPRINT/);
  assert.match(workflow, /attest-darwin-universal/);
  for (const file of ['nfpm/nfpm.yaml.in', 'scoop/plur1bus.json.in', 'homebrew/plur1bus.rb.in']) assert.match(readFileSync(join(root, 'packaging', file), 'utf8'), /plur1bus-attest/);
});

test('installed helper evidence uses the same-run portable artifacts on an explicit dry run', () => {
  const workflow = readFileSync(join(root, '.github/workflows/release.yml'), 'utf8');
  const evidence = workflow.split('\n  installed-helper-evidence:\n')[1]?.split('\n  prepare:\n')[0];
  assert.ok(evidence, 'installed helper evidence job exists');
  assert.match(evidence, /if: github.event_name == 'workflow_dispatch' && inputs.helper-evidence/);
  assert.match(evidence, /needs: \[meta, build, universal\]/);
  for (const [platform, archive, helper] of [
    ['ubuntu-24.04', 'release-linux-x64', 'attest-linux-x64'],
    ['macos-15', 'release-universal', 'attest-darwin-universal'],
    ['windows-2025', 'release-win-x64', 'attest-win-x64'],
  ]) {
    assert.ok(evidence.split('\n').some(line => [platform, archive, helper].every(value => line.includes(value))));
  }
  assert.ok(evidence.includes(
    'node scripts/ci/installed-attest-archive.mjs "attest-archive/$BUNDLE" attest-build-pin/pins.json installed-helper-evidence.json',
  ), 'the shared archive driver receives the archive and its pins from this run');
  assert.doesNotMatch(evidence, /PLUR1BUS_ATTEST_(?:WIN_THUMBPRINT|TEAM_ID):|run-id:|gh release|--attest(?:\s|$)/);

  const driver = readFileSync(join(root, 'scripts/ci/installed-attest-archive.mjs'), 'utf8');
  assert.ok(driver.includes('scripts/ci/installed-attest-evidence.ts'));
  assert.ok(driver.includes('installed_helper_probe_uses_pinned_process_host'));
  assert.match(driver, /'--exact', '--ignored'/);
  assert.ok(driver.includes('The required installed-helper probe did not run'));
});

test('Linux portable helper evidence is opt-in and builds from the same pin with the production packager', () => {
  const smoke = readFileSync(join(root, '.github/workflows/release-smoke.yml'), 'utf8');
  assert.match(smoke, /workflow_dispatch:\n    inputs:\n      linux-helper-evidence:[\s\S]*?default: false/);
  assert.ok(smoke.includes("if: github.event_name != 'workflow_dispatch' || !inputs.linux-helper-evidence"));
  const job = smoke.split('\n  linux-helper-evidence:\n')[1];
  assert.ok(job.includes("github.event_name == 'workflow_dispatch' && inputs.linux-helper-evidence"));
  assert.ok(job.includes("github.repository == 'Cyb3rb1ade/PLUR1BUS-Harness' && startsWith(github.ref, 'refs/heads/')"));
  // Every entry point must be present in this order to connect final helper bytes to the installed probe.
  const sequence = [
    'cargo build --locked --release -p plur1bus-attest --target',
    'scripts/release/attest.mjs helper/plur1bus-attest helper/pins.json',
    'scripts/release/attest.mjs --load helper',
    'pnpm install --frozen-lockfile',
    'scripts/release/assemble-payload.mjs --target',
    'cargo build --locked --release -p plur1bus -p plur1bus-tools -p plur1bus-engine --target',
    'cp helper/plur1bus-attest "$native/"',
    'scripts/release/onnx-runtime.mjs --target-directory',
    'scripts/release/package.sh "$VERSION" "$TARGET" "$native/plur1bus" "$payload" "$RUNNER_TEMP/linux-helper-portable.tar.gz"',
    'scripts/ci/installed-attest-archive.mjs "$RUNNER_TEMP/linux-helper-portable.tar.gz" helper/pins.json installed-helper-evidence.json',
    'path: installed-helper-evidence.json',
  ];
  let previous = -1;
  for (const step of sequence) {
    const next = job.indexOf(step);
    assert.ok(next > previous, step);
    previous = next;
  }
  assert.doesNotMatch(job, /continue-on-error:|gh release|git push|--attest(?:\s|$)/);
});

test('downloaded helper hash reaches the real CLI build constant; altered bytes are rejected', () => fixture(async d => {
  const { prepareHelper } = await import('../attest.mjs');
  const helper = join(d, process.platform === 'win32' ? 'plur1bus-attest.exe' : 'plur1bus-attest');
  writeFileSync(helper, 'final distributed bytes');
  const pins = prepareHelper(helper, { platform: 'linux', env: {} });
  writeFileSync(join(d, 'pins.json'), JSON.stringify(pins));
  const githubEnv = join(d, 'github-env'); writeFileSync(githubEnv, '');
  const load = () => spawnSync(process.execPath, [join(root, 'scripts/release/attest.mjs'), '--load', d], { env: { ...process.env, GITHUB_ENV: githubEnv }, encoding: 'utf8' });
  assert.equal(load().status, 0);
  const exported = Object.fromEntries(readFileSync(githubEnv, 'utf8').trim().split('\n').map(line => line.split('=')));
  assert.equal(exported.PLUR1BUS_ATTEST_SHA256, pins.PLUR1BUS_ATTEST_SHA256);
  // Compile the real CLI function without pulling in unrelated dependencies or making network calls.
  const source = readFileSync(join(root, 'crates/plur1bus/src/install/pins.rs'), 'utf8');
  const fn = source.slice(source.indexOf('pub fn attest_helper_pins()'), source.indexOf('\n/// Where a release build'));
  const src = join(d, 'pin.rs'), binary = join(d, 'pin');
  writeFileSync(src, `${fn}\nfn main() { println!("{}", attest_helper_pins().0.unwrap()); }\n`);
  execFileSync('rustc', [src, '-o', binary], { env: { ...process.env, ...exported } });
  assert.equal(execFileSync(binary, [], { encoding: 'utf8', env: { ...process.env, PLUR1BUS_ATTEST_SHA256: 'b'.repeat(64) } }).trim(), pins.PLUR1BUS_ATTEST_SHA256);
  writeFileSync(helper, 'tampered');
  assert.notEqual(load().status, 0);
  assert.match(load().stderr, /does not match/);
}));
