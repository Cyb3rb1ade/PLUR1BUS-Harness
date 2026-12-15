import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { isAbsolute, join } from 'node:path';

const [archive, pinsPath, evidencePath] = process.argv.slice(2);
if (process.argv.length !== 5 || !archive || !pinsPath || !evidencePath) {
  throw new Error('Usage: node scripts/ci/installed-attest-archive.mjs ARCHIVE PINS EVIDENCE_FILE');
}
const { RUNNER_TEMP: runnerTemp, GITHUB_SHA: sourceCommit } = process.env;
if (!runnerTemp || !isAbsolute(runnerTemp) || !/^[0-9a-f]{40}$/u.test(sourceCommit ?? '')) {
  throw new Error('The installed-helper check requires an absolute runner temp directory and a source commit');
}

const installed = mkdtempSync(join(runnerTemp, 'attest-install-'));
const windows = process.platform === 'win32';
try {
  const tar = windows ? join(process.env.SystemRoot, 'System32', 'tar.exe') : 'tar';
  const extract = spawnSync(tar, ['-xf', archive, '-C', installed], { stdio: 'ignore', timeout: 120_000 });
  if (extract.error || extract.status !== 0) throw new Error('Unable to install the portable attestation bundle');

  const check = spawnSync(process.execPath, ['scripts/ci/installed-attest-evidence.ts', installed, pinsPath], {
    encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'], timeout: 60_000, maxBuffer: 4096,
  });
  let evidence;
  try {
    evidence = JSON.parse(check.stdout);
  } catch {
    throw new Error('The installed helper did not produce an evidence report');
  }
  if (check.error || check.status !== 0 || evidence?.status !== 'verified') {
    const status = typeof evidence?.status === 'string' && /^[a-z-]{1,48}$/.test(evidence.status)
      ? evidence.status : 'unreported';
    throw new Error(`The installed-helper evidence check failed: ${status}`);
  }
  const { status, platform, probeAvailable, helperSha256 } = evidence;
  if (platform !== process.platform || typeof probeAvailable !== 'boolean'
      || typeof helperSha256 !== 'string' || !/^[0-9a-f]{64}$/u.test(helperSha256)) {
    throw new Error('The installed helper produced an invalid evidence report');
  }

  if (!windows) {
    const pins = JSON.parse(readFileSync(pinsPath, 'utf8'));
    if (pins.PLUR1BUS_ATTEST_SHA256 !== helperSha256) {
      throw new Error('The installed-helper build pin changed after verification');
    }
    const test = 'attestation::process::tests::installed_helper_probe_uses_pinned_process_host';
    const env = {
      ...process.env,
      CARGO_TERM_COLOR: 'never',
      PLUR1BUS_CI_INSTALLED_ATTEST_BIN: join(installed, 'bin', 'plur1bus-attest'),
      PLUR1BUS_CI_INSTALLED_ATTEST_SHA256: pins.PLUR1BUS_ATTEST_SHA256,
      PLUR1BUS_CI_INSTALLED_ATTEST_TEAM_ID: pins.PLUR1BUS_ATTEST_TEAM_ID ?? '',
    };
    const result = execFileSync('cargo', ['test', '--locked', '-p', 'plur1bus-core', '--lib', test, '--', '--exact', '--ignored'],
      { env, encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] });
    process.stdout.write(result);
    if (!result.split('\n').includes(`test ${test} ... ok`)) {
      throw new Error('The required installed-helper probe did not run');
    }
  }

  writeFileSync(evidencePath, JSON.stringify({
    status, platform, probeAvailable, helperSha256, sourceCommit,
    ...(windows ? {} : { nativeProcessHostVerified: true }),
  }, null, 2) + '\n');
} finally {
  rmSync(installed, { recursive: true, force: true });
}
