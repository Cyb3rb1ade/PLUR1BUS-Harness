import { createHash } from "node:crypto";
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { classify } from './changes.mjs';
import { auditCases } from './mac-cli-tests.mjs';
import { selections, evaluateGate, UNGATED } from './gate.mjs';
import { listTestFiles, selectShard } from './test-shards.mjs';
import { windowsEngineParts } from './rust-workspace-shards.mjs';
import { filtersOf } from './windows-engine-parts.mjs';
import { fileURLToPath } from 'node:url';

// Execute the narrow boolean expression subset used at the actual job boundaries.
function condition(expression, outputs) {
  const replaced = expression.replaceAll('always()', 'true').replace(/needs\.changes\.outputs\.([\w-]+)/g,
    (_, key) => { assert(key in outputs, key); return JSON.stringify(outputs[key]); });
  assert.match(replaced, /^[\s()"'a-z=|&]+$/);
  return Function(`return (${replaced});`)();
}

const workflow = () => readFileSync(new URL('../../.github/workflows/ci.yml', import.meta.url), 'utf8');
const jobBlocks = yaml => Object.fromEntries(yaml.slice(yaml.indexOf('\njobs:\n')).split(/(?=^  [a-z][\w-]*:\n)/m).slice(1)
  .map(block => [/^  ([\w-]+):/.exec(block)[1], block]));
// A job's block also carries the comment lines written above the next job; they are not steps.
const stepsOf = block => block.slice(block.indexOf('\n    steps:\n')).replace(/(?:^  #.*\n)+$/m, '');

test('B1 fixture selftests prepare the pinned Go and Python toolchains before execution', () => {
  for (const name of ['unit', 'unit-os']) {
    const block = jobBlocks(workflow())[name];
    const fixture = block.indexOf('      - name: B1 coding checker selftest');
    const go = block.indexOf('uses: actions/setup-go@');
    const python = block.indexOf('uses: actions/setup-python@');
    assert.ok(fixture >= 0 && go >= 0 && go < fixture, `${name}: prepare Go before B1`);
    assert.ok(python >= 0 && python < fixture, `${name}: prepare Python before B1`);
    assert.match(block.slice(go, fixture), /go-version: "1\.27\.1"/);
    assert.match(block.slice(python, fixture), /python-version: "3\.13"/);
  }
});

test('media capability acceptance runs in a required browser shard behind the web merge gate', () => {
  const jobs = jobBlocks(workflow()), shard = jobs['web-browser-shard'];
  assert.match(shard, /^      PLUR1BUS_WEB_E2E_REQUIRED: "1"$/m);
  assert.doesNotMatch(shard, /PLUR1BUS_WEB_BROWSER:\s*["']?off/);
  const steps = stepsOf(shard);
  const install = steps.indexOf('pnpm --filter @plur1bus/web exec playwright install --with-deps chromium');
  const run = steps.indexOf('run: pnpm --filter @plur1bus/web test');
  assert.ok(install >= 0 && run > install, 'lockfile-matched browser installation precedes the suite');
  assert.match(shard, /^      PLUR1BUS_TEST_SHARD: \$\{\{ matrix.shard \}\}\/\$\{\{ matrix.total \}\}$/m);
  const total = Number(/^        total: \[(\d+)\]$/m.exec(shard)?.[1]);
  assert.ok(Number.isInteger(total) && total > 0, 'the browser job defines its shard count');
  const files = listTestFiles(fileURLToPath(new URL('../../packages/web', import.meta.url)));
  const target = 'test/media-capabilities.test.ts';
  assert.ok(files.includes(target), 'media acceptance is in the production package runner list');
  const owners = Array.from({ length: total }, (_, i) => i + 1)
    .filter(index => selectShard(files, { index, total }).includes(target));
  assert.equal(owners.length, 1, 'exactly one required browser shard runs media acceptance');
  assert.match(jobs['web-browser'], /^    needs: \[changes, web-browser-build, web-browser-shard\]$/m);
  assert.match(jobs['ci-gate'], /^    needs: \[[^\]\n]*\bweb-browser\b[^\]\n]*\]$/m);
  const outputs = Object.fromEntries(Object.entries({ proceed: true, macos: false,
    ...classify({ event: 'pull_request', files: ['packages/web/test/media-capabilities.test.ts'] }) })
    .map(([key, value]) => [key, String(value)]));
  assert.equal(selections(outputs)['web-browser'], true, 'media acceptance changes require the browser gate');
});

test('WSL setup attempts cannot consume the job budget before retries and real tests', () => {
  const wsl = jobBlocks(workflow()).wsl;
  assert.match(wsl, /^    timeout-minutes: 20$/m);
  const steps = stepsOf(wsl).split(/(?=^      - )/m);
  let totalSetupMinutes = 0;
  for (let attempt = 1; attempt <= 3; attempt++) {
    const step = steps.find(block => block.includes(`id: wsl_setup_${attempt}\n`));
    assert.ok(step, `setup attempt ${attempt} missing`);
    const minutes = Number(/^        timeout-minutes: (\d+)$/m.exec(step)?.[1]);
    assert.ok(minutes > 0 && minutes <= 4, `attempt ${attempt} must have its own bounded deadline`);
    totalSetupMinutes += minutes;
    assert.match(step, /continue-on-error: true/);
    if (attempt > 1) assert.ok(step.includes(`if: steps.wsl_setup_${attempt - 1}.outcome == 'failure'`));
  }
  assert.ok(totalSetupMinutes <= 12, 'leave the remaining job budget for preparation and actual WSL assertions');
  const status = steps.find(block => block.includes('id: wsl_setup_status\n'));
  assert.match(status, /if: always\(\)/);
  assert.match(status, /echo "ready=false"/);
  assert.match(status, /exit 1/);
  assert.ok(steps.some(block => block.includes('name: synthetic WSL source and import detect')));
});

test('every job running Core builds the native sandbox launcher before its assertions', () => {
  const jobs = jobBlocks(workflow());
  for (const name of ['unit', 'unit-os', 'core-unit-shard', 'core-unit-shard-windows', 'core-unit-shard-macos']) {
    const block = jobs[name];
    const build = block.indexOf('cargo build --locked -p plur1bus --bin plur1bus-sandbox-limits');
    const tests = block.indexOf(name.startsWith('core-unit') ? '      - name: measured Core shard' : '      - name: unit tests with file timings');
    assert.ok(build >= 0 && build < tests, `${name}: native launcher must exist before Core starts`);
    const toolchain = block.indexOf('uses: dtolnay/rust-toolchain@');
    assert.ok(toolchain >= 0 && toolchain < build, name);
    const step = block.slice(0, build).split(/(?=^      - )/m).at(-1);
    assert.doesNotMatch(step, /outputs\.rust/, `${name}: a TS-only change still needs the launcher`);
  }
});

test('release smoke prepares the verified real-model cache before the unchanged acceptance deadline', () => {
  const yaml = readFileSync(new URL('../../.github/workflows/release-smoke.yml', import.meta.url), 'utf8');
  const prepare = yaml.indexOf('node scripts/ci/prepare-real-models.mjs');
  const acceptance = yaml.indexOf('tests/system/two-session-recall.test.ts');
  assert(prepare > 0 && prepare < acceptance, 'real artifacts must be prepared before timed model startup');
  assert.equal((yaml.match(/PLUR1BUS_MODELS_CACHE: \$\{\{ runner.temp \}\}\/release-real-models/g) ?? []).length, 3);
  const source = readFileSync(new URL('../../tests/system/two-session-recall.test.ts', import.meta.url), 'utf8');
  assert(source.includes('waitEngineReady(h, 60_000)'));
  assert(yaml.includes('--test-timeout=300000 tests/system/two-session-recall.test.ts'));
});

test('nightly verifies the Rust model cache after restore and before timed startup, even on a cache hit', () => {
  const yaml = readFileSync(new URL('../../.github/workflows/nightly.yml', import.meta.url), 'utf8');
  const job = jobBlocks(yaml)['system-real-models'];
  assert.match(job, /^        engine: \[node, rust\]$/m);
  assert.match(job, /^      PLUR1BUS_MODELS_CACHE: \$\{\{ github.workspace \}\}\/\.models-cache$/m);
  const steps = stepsOf(job).split(/(?=^      - )/m);
  const restore = steps.findIndex(s => s.includes('uses: actions/cache/restore@'));
  const install = steps.findIndex(s => s.includes('pnpm install --frozen-lockfile'));
  const prepare = steps.findIndex(s => /^        run: node scripts\/ci\/prepare-real-models\.mjs$/m.test(s));
  const recall = steps.findIndex(s => s.includes('tests/system/two-session-recall.test.ts'));
  assert.ok(restore >= 0 && install >= 0 && prepare > Math.max(restore, install) && prepare < recall,
    'the native reader needs verified artifacts in the restored cache before startup');
  assert.match(steps[restore], /path: \$\{\{ github.workspace \}\}\/\.models-cache/);
  assert.match(steps[prepare], /^        if: matrix\.engine == 'rust'$/m);
  assert.doesNotMatch(steps[prepare], /continue-on-error|cache-hit/);
  assert.doesNotMatch(steps[prepare] + steps[recall], /PLUR1BUS_MODELS_CACHE/);
  assert.match(steps[recall], /--test-timeout=300000 tests\/system\/two-session-recall\.test\.ts/);
  assert.match(steps[recall], /PLUR1BUS_REAL_MODELS: "1", PLUR1BUS_CI_RECALL_HARD_MS: "2000"/);
});

test('every workflow job is either in the gate or deliberately ungated, and job conditions match the skip policy', () => {
  const jobs = jobBlocks(workflow());
  const gated = Object.keys(selections({})).sort();
  assert.deepEqual(Object.keys(jobs).filter(k => !['changes', 'ci-gate'].includes(k)).sort(), [...gated, ...UNGATED].sort());
  const dependencies = /^    needs: \[([^\]]+)\]/m.exec(jobs['ci-gate'])[1].split(',').map(s => s.trim()).sort();
  assert.deepEqual(dependencies, ['changes', ...gated].sort());
  for (const files of [['docs/a.md'], ['packages/web/src/app.tsx'], ['crates/x/src/lib.rs'],
    ['packages/core/src/core.ts'], ['crates/plur1bus/tests/fixtures/fake-api.mjs'], ['clients/python/client.py'], ['packages/rpc-schema/schema/rpc.schema.json'],
    ['docs/errors.md'], ['.github/workflows/ci.yml'], ['pnpm-lock.yaml']]) {
    const outputs = Object.fromEntries(Object.entries({ proceed: true, macos: true, ...classify({ event: 'pull_request', files }) }).map(([k, v]) => [k, String(v)]));
    const expected = selections(outputs);
    const needs = { changes: { result: 'success', outputs } };
    for (const job of gated) {
      const scheduled = condition(/^    if: (.*)$/m.exec(jobs[job])[1], outputs);
      assert.equal(scheduled, expected[job], `${files}:${job}`);
      needs[job] = { result: scheduled ? 'success' : 'skipped' };
    }
    assert.deepEqual(evaluateGate(needs), []);
  }
});

test('the ungated jobs can neither delay nor fail the gate', () => {
  const jobs = jobBlocks(workflow());
  const gateNeeds = /^    needs: \[([^\]]+)\]/m.exec(jobs['ci-gate'])[1];
  for (const job of UNGATED) assert(!new RegExp(`\\b${job}\\b`).test(gateNeeds), job);
  // A failing leg of an ungated job must not change the verdict, and a failing gated job must.
  const outputs = Object.fromEntries(Object.entries({ proceed: true, macos: true, ...classify({ event: 'push', files: [] }) }).map(([k, v]) => [k, String(v)]));
  const needs = { changes: { result: 'success', outputs }, ...Object.fromEntries(Object.keys(selections(outputs)).map(job => [job, { result: 'success' }])) };
  assert.deepEqual(evaluateGate(needs), []);
  assert(evaluateGate({ ...needs, unit: { result: 'failure' } }).length > 0);
  assert(evaluateGate({ ...needs, 'unit-os': { result: 'failure' } }).some(e => e.includes('unrecognized job: unit-os')),
    'an ungated job in needs is a contract error, never a silent pass');
});

test('the advisory hop budget runs the same release measurement on Linux and Windows', () => {
  const jobs = jobBlocks(workflow());
  const job = jobs['engine-hop-budget'];
  assert.ok(UNGATED.includes('engine-hop-budget'));
  assert.match(job, /os: \[ubuntu-24\.04, windows-2025\]/);
  assert.match(job, /cargo test --locked --release -p plur1bus-engine --test hop_budget -- --ignored --nocapture/);
  assert.match(job, /if: \$\{\{ !cancelled\(\) \}\}[\s\S]*name: engine-hop-budget-\$\{\{ matrix.os \}\}/);
});

test('engine parity is advisory and runs for Rust, Core, parity fixtures or a new engine pin', () => {
  const jobs = jobBlocks(workflow());
  const job = jobs['engine-parity'];
  assert.ok(job, 'missing engine-parity job');
  assert.ok(UNGATED.includes('engine-parity'));
  assert.match(job, /^    needs: changes$/m);
  const jobIf = /^    if: (.*)$/m.exec(job)[1];
  for (const [files, enginePinChanged, proceed, expected] of [
    [['crates/plur1bus-engine/src/lib.rs'], false, true, true],
    [['packages/core/src/engine/client.ts'], false, true, true],
    [['tests/engine-parity/scenarios/recall/plain.json'], false, true, true],
    [['docs/engine-stores.md'], true, true, true],
    [['docs/engine-stores.md'], false, true, false],
    [['packages/web/src/example.ts'], false, true, false],
    [['crates/plur1bus-engine/src/lib.rs'], false, false, false],
  ]) {
    const flags = classify({ event: 'pull_request', files, enginePinChanged });
    const outputs = Object.fromEntries(Object.entries({ ...flags, proceed }).map(([key, value]) => [key, String(value)]));
    assert.equal(condition(jobIf, outputs), expected, files.join(', '));
  }
  assert.match(job, /pnpm parity --check tests\/engine-parity\/scenarios --report /);
  assert.doesNotMatch(job, /--node-only|continue-on-error/);
  assert.match(job, /if: \$\{\{ !cancelled\(\) \}\}[\s\S]*name: engine-parity-report/);
});

test('the advisory Rust engine runs the same Linux system suites as Node', () => {
  const jobs = jobBlocks(workflow());
  const system = jobs.system;
  assert.ok(UNGATED.includes('system'));
  assert.match(system, /^        engine: \[node\]$/m);
  assert.match(system, /include:\n +\- os: ubuntu-24\.04\n +engine: rust/);
  assert.match(system, /^    continue-on-error: \$\{\{ matrix\.engine == 'rust' \}\}$/m);
  assert.match(system, /^      PLUR1BUS_ENGINE_IMPL: \$\{\{ matrix\.engine \}\}$/m);
  assert.match(system, /if: matrix\.engine == 'rust'\n +run: cargo build --locked --release -p plur1bus-engine/);
  const runs = system.split(/(?=^      - )/m).filter(step =>
    /^      - (?:run|name):/m.test(step) && /node .*tests\/(?:system|e2e)\//.test(step));
  const native = ['rust-job-ownership', 'backup', 'move-from-plugin'].map(suite => {
    const steps = runs.filter(step => step.includes(`tests/system/${suite}.test.ts`));
    assert.equal(steps.length, 1, suite);
    assert.match(steps[0], /if: matrix\.engine == 'rust'/);
    return steps[0];
  });
  // A test that takes longer than the step may would end without a name in the log.
  assert.match(native[1], /--test-timeout=600000 tests\/system\/backup\.test\.ts\n        timeout-minutes: 10\n/);
  assert.match(native[2], /--test-timeout=110000 tests\/system\/move-from-plugin\.test\.ts\n        timeout-minutes: 2\n/);
  for (const step of native.slice(1)) assert.match(step, /PLUR1BUS_CI_RECALL_HARD_MS: "3000"/);
  const shared = runs.filter(step => !native.includes(step));
  assert.equal(shared.length, 4);
  assert.ok(shared.some(step => step.includes('tests/system/flip1-1-shadow.test.ts')));
  for (const step of shared) assert.doesNotMatch(step, /matrix\.engine/, step);
});

test('every Desktop platform builds test executables before the unchanged execution deadline', () => {
  const yaml = readFileSync(new URL('../../.github/workflows/desktop.yml', import.meta.url), 'utf8');
  const desktop = jobBlocks(yaml).desktop;
  const steps = desktop.split(/(?=^      - )/m);
  const build = steps.find(step => /run: cargo test --locked --workspace --no-run\n/.test(step));
  const execute = steps.find(step => /id: desktop-rust-tests\n/.test(step));
  assert(build, 'cold compilation must have its own bounded step');
  assert.doesNotMatch(build, /^        if:/m, 'Linux and macOS must not charge compilation to test execution');
  assert.match(build, /^        timeout-minutes: 15$/m);
  assert.match(execute, /^        timeout-minutes: 15$/m);
  assert.match(execute, /cargo test --locked --workspace --no-fail-fast -- --test-threads=1 --nocapture/);
  assert(steps.indexOf(build) < steps.indexOf(execute));
  assert.match(desktop, /^    timeout-minutes: 60$/m);
});

test('macOS runs Core on three native runners within the existing deadline and verifies its own manifests', () => {
  const jobs = jobBlocks(workflow());
  const shard = jobs['core-unit-shard-macos'];
  const verify = jobs['core-unit-macos'];
  assert.ok(shard && verify, 'macOS needs separate shard and partition jobs');
  const field = (job, key) => job.split('\n').find(line => line.trimStart().startsWith(key + ':'))?.trim();
  for (const key of ['if', 'shard', 'PLUR1BUS_TEST_SHARD', 'PLUR1BUS_TEST_SHARD_TIMINGS']) {
    assert.equal(field(shard, key), field(jobs['core-unit-shard-windows'], key), key);
  }
  assert.equal(field(verify, 'if'), field(jobs['core-unit-windows'], 'if'));
  assert.match(shard, /^    runs-on: macos-15$/m);
  const measure = shard.split('      - name: measured Core shard')[1].split('      - ')[0];
  assert.match(measure, /^        timeout-minutes: 25$/m);
  assert.match(shard, /PLUR1BUS_CORE_TEST_CONCURRENCY: bounded/);
  assert.match(measure, /pnpm --filter @plur1bus\/core test/);
  assert.match(shard, /name: macos-core-unit-manifest-\$\{\{ matrix.shard \}\}/);
  assert.match(verify, /pattern: macos-core-unit-manifest-\*/);
  assert.match(verify, /test-shards.mjs verify --cwd=packages\/core --dir=macos-core-unit-manifests/);
  assert.match(verify, /SHARDS: \$\{\{ needs.core-unit-shard-macos.result \}\}/);
  assert.match(verify, /test "\$SHARDS" = success/);
  for (const id of ['core-unit-shard-macos', 'core-unit-macos']) assert.ok(UNGATED.includes(id));
  assert.match(jobs['unit-os'], /node scripts\/run-ts-tests.mjs --filter=!@plur1bus\/core/);
  assert.doesNotMatch(jobs['unit-os'], /--filter=@plur1bus\/core/);
});

test('unit-os preserves unit steps outside the separately scheduled Core and Rust execution', () => {
  const jobs = jobBlocks(workflow());
  assert.match(stepsOf(jobs.unit), /^          node scripts\/run-ts-tests\.mjs --filter=!@plur1bus\/core$/m);
  const rustToolchain =
    '      - uses: dtolnay/rust-toolchain@89b12181fb390509a0842a86cc55eeb8eb928c1d # stable (toolchain fixed by with)\n' +
    '        with: { toolchain: "1.96.1", components: "clippy, rustfmt" }\n';
  const macToolchains =
    '      - uses: actions/setup-go@d8cbb8045d7f43706b9177cceb36c1f91a6644d5 # v7.1.0\n' +
    "        if: matrix.os == 'macos-15'\n" +
    '        with: { go-version: "1.27.1", cache: false }\n' +
    '      - uses: actions/setup-python@6d4fd22b20465ccc0f7354476588e8df7c9ca0e0 # v7.1.0\n' +
    "        if: matrix.os == 'macos-15'\n" +
    '        with: { python-version: "3.13" }\n';
  assert.ok(stepsOf(jobs.unit).includes(rustToolchain));
  // The one other difference: unit (Ubuntu) publishes its Rust cache from main, unit-os only restores (cache budget).
  const publish = "          save-if: ${{ github.ref == 'refs/heads/main' }}\n";
  assert.equal(stepsOf(jobs.unit).split(publish).length, 2);
  const expected = stepsOf(jobs.unit).replace(rustToolchain, rustToolchain + macToolchains)
    .replace(publish, () => '          save-if: false\n');
  assert.equal(stepsOf(jobs['unit-os']), expected);
  const windowsEngine = jobs['engine-tests-windows'];
  assert.doesNotMatch(/^    needs: \[.*\]$/m.exec(jobs["ci-gate"])[0], /\bengine-tests-windows\b/);
  const workflowPath = new URL("../../.github/workflows/ci.yml", import.meta.url);
  const hashPath = new URL("../../packages/rpc-schema/fixtures/team/ci-workflow.json", import.meta.url);
  const actualHash = createHash("sha256").update(readFileSync(workflowPath)).digest("hex");
  assert.equal(JSON.parse(readFileSync(hashPath, "utf8")).sha256, actualHash);
  assert.match(windowsEngine, /^    runs-on: windows-2025$/m);
  assert.match(windowsEngine, /cargo test --locked -p plur1bus-engine --no-run --timings\n        timeout-minutes: 55\n/);
  const windowsExecution = stepsOf(windowsEngine).split(/(?=^      - )/m)
    .find(step => step.includes('name: Test the native engine on Windows'));
  assert.match(windowsExecution, /isolation=\(\n +['"]rpc::engine::capture_tests::isolation::['"]\n +['"]rpc::engine::capture_tests::a_slow_owners_startup_recovery_never_refuses_another_owners_turn['"]\n +\)/);
  assert.match(windowsExecution, /for filter in "\$\{isolation\[@\]\}"; do remainder\+=\(--skip "\$filter"\); done/);
  assert.match(windowsExecution, /cargo test --locked -p plur1bus-engine --lib -- "\$\{isolation\[@\]\}" --test-threads=1 \|\| status=\$\?/);
  assert.match(windowsExecution, /cargo test --locked -p plur1bus-engine --no-fail-fast -- "\$\{remainder\[@\]\}" \|\| status=\$\?/);
  assert.match(windowsExecution, /exit "\$status"\n        timeout-minutes: 50\n/);
  assert.match(jobs['core-unit-shard'], /pnpm --filter @plur1bus\/core test/);
  assert.match(jobs['core-unit'], /core-unit-shard/);
  const field = (block, re) => re.exec(block)[0];
  // Same condition as `unit`, plus the full-platform policy: every leg of this job is non-Linux (see the next test).
  assert.equal(field(jobs['unit-os'], /^    if: .*$/m), `${field(jobs.unit, /^    if: .*$/m)} && needs.changes.outputs.macos == 'true'`);
  assert.equal(field(jobs['unit-os'], /^    timeout-minutes: .*$/m), field(jobs.unit, /^    timeout-minutes: .*$/m));
  const matrix = block => /^        os: \[([^\]]+)\]/m.exec(block)[1].split(',').map(x => x.trim());
  assert.deepEqual(matrix(jobs.unit), ['ubuntu-24.04']);
  assert.deepEqual(matrix(jobs['unit-os']), ['macos-15', 'windows-2025']);
  // Hosted check names stay stable; the separately tested trusted VM route declares its actual environment.
  assert.doesNotMatch(jobs.unit, /^    name:/m, 'Linux keeps the default unit matrix check name');
  assert.match(jobs['unit-os'], /^    name: unit \(\$\{\{ .* && 'macOS VM' \|\| matrix\.os \}\}\)$/m);
});

test('Rust shards share a matrix across platforms, with only Ubuntu required', () => {
  const jobs = jobBlocks(workflow());
  const ubuntu = jobs['rust-workspace-shard'];
  const advisory = jobs['rust-workspace-shard-os'];
  const aggregate = jobs['rust-workspace'];
  assert.match(ubuntu, /^      os: ubuntu-24\.04$/m);
  assert.match(advisory, /^        os: \[macos-15, windows-2025\]$/m);
  assert.match(advisory, /^      os: \$\{\{ matrix\.os \}\}$/m);
  for (const caller of [ubuntu, advisory]) {
    assert.match(caller, /^    uses: \.\/\.github\/workflows\/rust-workspace-shard\.yml$/m);
  }
  assert.match(ubuntu, /^      shards: \$\{\{ needs\.changes\.outputs\.rust_shards \}\}$/m);
  assert.match(advisory, /^      shards: \$\{\{ matrix\.os == 'windows-2025' && needs\.changes\.outputs\.rust_shards_windows \|\| needs\.changes\.outputs\.rust_shards \}\}$/m);
  assert.match(jobs.changes, /^      rust_shards_windows: \$\{\{ steps\.plan\.outputs\.rust_shards_windows \}\}$/m);
  assert.match(aggregate, /^    needs: \[changes, rust-workspace-shard\]$/m);
  assert.match(aggregate, /SHARDS: \$\{\{ needs\.rust-workspace-shard\.result \}\}\n        run: test "\$SHARDS" = success/);
  const output = { proceed: 'true', rust: 'true', macos: 'true' };
  const selectsAdvisory = flags => condition(/^    if: (.*)$/m.exec(advisory)[1], flags);
  assert.equal(selectsAdvisory(output), true);
  for (const key of Object.keys(output)) assert.equal(selectsAdvisory({ ...output, [key]: 'false' }), false);
  assert.match(readFileSync(new URL('../../.github/workflows/release-quality.yml', import.meta.url), 'utf8'),
    /run: node scripts\/ci\/rust-workspace-shards\.mjs/);
});

test('Rust shard execution keeps the test targets, native checks and deadlines', () => {
  const yaml = readFileSync(new URL('../../.github/workflows/rust-workspace-shard.yml', import.meta.url), 'utf8');
  const job = jobBlocks(yaml).test;
  assert.match(job, /^      fail-fast: false$/m);
  assert.match(job, /^      matrix: \$\{\{ fromJSON\(inputs\.shards\) \}\}$/m);
  assert.match(job, /^    timeout-minutes: \$\{\{ inputs\.os == 'ubuntu-24\.04' && matrix\.shard == 'engine' && 75 \|\| 65 \}\}$/m);
  const steps = stepsOf(job).split(/(?=^      - )/m);
  const find = name => steps.find(step => step.startsWith(`      - name: ${name}\n`));
  for (const name of ['Build Rust library tests', 'Build Rust tests and examples']) {
    assert.match(find(name), /cargo test --locked "\$\{args\[@\]\}" (?:--lib )?--no-run\b/);
    assert.match(find(name), /^        timeout-minutes: 25$/m);
    assert.match(find(name), /--message-format=json-render-diagnostics > rust-build-diagnostics\/[^ ]+\.log 2>&1/);
    assert.match(find(name), /tail -n 120 rust-build-diagnostics\/[^ ]+\.log >&2\n            exit "\$status"/);
  }
  const engine = find('Test the native engine on Windows');
  assert.match(engine, /^          ENGINE_PART: \$\{\{ matrix\.part \}\}$/m);
  const arm = part => new RegExp(`\n            ${part.replace('|', '\\|')}\\)\n([\\s\\S]*?)\n              ;;`).exec(engine)[1]
    .split('\n').map(line => line.trim());
  // The isolation tests run alone, one at a time, before the rest of the library tests on the same runner.
  assert.deepEqual(arm('lib-a|lib-c'), [
    'selection=$(node scripts/ci/windows-engine-parts.mjs --lib-filters "$ENGINE_PART")',
    'read -r -a filters <<< "$selection"',
    'cargo test --locked -p plur1bus-engine --lib --no-fail-fast --timings -- "${filters[@]}" "${remainder[@]}" || status=$?',
  ]);
  // `lib-b` skips exactly what the other two name, and runs the isolation filters, which these must not name.
  assert.deepEqual(arm('lib-b'), [
    'selection=$(node scripts/ci/windows-engine-parts.mjs --lib-filters lib-b)',
    'read -r -a filters <<< "$selection"',
    'skips=()',
    'for filter in "${filters[@]}"; do skips+=(--skip "$filter"); done',
    'cargo test --locked -p plur1bus-engine --lib -- "${isolation[@]}" --test-threads=1 || status=$?',
    'cargo test --locked -p plur1bus-engine --lib --no-fail-fast --timings -- "${skips[@]}" "${remainder[@]}" || status=$?',
  ]);
  const isolation = [.../isolation=\(\n([\s\S]*?)\n +\)/.exec(engine)[1].matchAll(/'([^']+)'/g)].map(match => match[1]);
  assert.equal(isolation.length, 2);
  assert.ok(isolation.every(name => filtersOf('lib-b').every(filter => !name.includes(filter))));
  assert.deepEqual(arm('integration'), [
    'selection=$(node scripts/ci/windows-engine-parts.mjs --select)',
    'read -r -a targets <<< "$selection"',
    'cargo test --locked -p plur1bus-engine "${targets[@]}" --no-fail-fast --timings -- "${remainder[@]}" || status=$?',
  ]);
  assert.deepEqual([...engine.matchAll(/^            ([\w|-]+)\)$/gm)].flatMap(match => match[1].split('|')).sort(),
    [...windowsEngineParts].sort());
  assert.match(engine, /echo "unknown Windows engine part: '\$ENGINE_PART'" >&2\n              exit 1\n/);
  const proof = find('Prove the Windows engine parts cover every test exactly once');
  assert.match(proof, /matrix\.part == 'integration'/);
  assert.match(proof, /run: node scripts\/ci\/windows-engine-parts\.mjs\n/);
  const packages = find('Run Rust package tests');
  const docs = find('Run Rust workspace doctests');
  const windows = find('Test the native engine on Windows');
  // Only the engine on Ubuntu, one runner for its whole suite, has more than 30 minutes.
  assert.match(packages, /^        timeout-minutes: \$\{\{ inputs\.os == 'ubuntu-24\.04' && matrix\.shard == 'engine' && 40 \|\| 30 \}\}$/m);
  for (const step of [docs, windows]) assert.match(step, /^        timeout-minutes: 30$/m);
  for (const step of [packages, docs, windows]) assert.match(step, /--no-fail-fast/);
  assert.match(packages, /matrix\.shard != 'doctests'/);
  const macPlan = find('Select complete macOS CLI test targets');
  assert.match(macPlan, /inputs\.os == 'macos-15' && runner\.os == 'macOS' && matrix\.shard == 'cli'/);
  assert.match(macPlan, /^        id: mac-cli-plan$/m);
  assert.match(macPlan, /rust-workspace-shards\.mjs --mac-cli-route/);
  assert.match(packages, /steps\.mac-cli-plan\.outputs\.route != 'split'/);
  for (const [phase, targets, minutes] of [
    ['Remote FS and Tools binaries unit targets', '--bin plur1bus-remote-fs --bin plur1bus-tools', 1],
    ['Remote FS and Tools libraries unit targets', '--lib', 3],
    ['plur1bus CLI binary audit fixtures', '--bin plur1bus', 1],
    ['plur1bus CLI binary general unit tests', '--bin plur1bus', 1],
    ['plur1bus CLI binary repair unit tests', '--bin plur1bus', 1],
    ['plur1bus CLI binary supervisor unit tests', '--bin plur1bus', 1],
    ['plur1bus sandbox binary unit targets', '--bin plur1bus-sandbox-limits', 2],
    ['integration targets', "--test '*'", 20],
  ]) {
    const step = find(`Run Rust ${phase} (macOS CLI)`);
    assert.match(step, /!cancelled\(\) && steps\.mac-cli-plan\.outputs\.route == 'split'/);
    assert.ok(step.includes(`timeout-minutes: ${minutes}\n`));
    assert.ok(step.includes(`cargo test --locked "\${args[@]}" ${targets} --no-fail-fast --timings`));
  }
  const audit = find('Run Rust plur1bus CLI binary audit fixtures (macOS CLI)');
  assert.match(audit, /--timings -- --exact "\$\{audit_tests\[@\]\}"/);
  const selected = [...audit.matchAll(/^ {12}'(audit::[^']+)'$/gm)].map(([, name]) => name);
  assert.equal(new Set(selected).size, 2);
  assert.deepEqual(selected.sort(), [...auditCases].sort(), 'only the two separately run cases leave the inventory');
  for (const group of ['general', 'repair', 'supervisor']) {
    const step = find(`Run Rust plur1bus CLI binary ${group} unit tests (macOS CLI)`);
    assert.ok(step.includes('read -r -a packages <<< "$SHARD_PACKAGES"'));
    assert.ok(step.includes('for package in "${packages[@]}"; do args+=(-p "$package"); done'));
    assert.ok(step.includes(`node scripts/ci/mac-cli-tests.mjs ${group} cargo test --locked "\${args[@]}" --bin plur1bus --no-fail-fast --timings \\`));
    assert.match(step, /set -euo pipefail/);
    assert.ok(step.includes(`test-run-unit-cli-${group}.log`));
  }
  assert.match(packages, /cargo test --locked "\$\{args\[@\]\}" --tests\b/);
  assert.match(docs, /matrix\.shard == 'doctests'/);
  assert.match(docs, /cargo test --locked --workspace --doc\b/);
  assert.match(windows, /cargo test --locked -p plur1bus-engine --lib -- "\$\{isolation\[@\]\}" --test-threads=1/);
  assert.match(windows, /cargo test --locked -p plur1bus-engine --lib --no-fail-fast --timings -- "\$\{filters\[@\]\}" "\$\{remainder\[@\]\}"/);
  assert.match(windows, /cargo test --locked -p plur1bus-engine --lib --no-fail-fast --timings -- "\$\{skips\[@\]\}" "\$\{remainder\[@\]\}"/);
  assert.match(windows, /cargo test --locked -p plur1bus-engine "\$\{targets\[@\]\}" --no-fail-fast --timings -- "\$\{remainder\[@\]\}"/);
  assert.match(windows, /for filter in "\$\{isolation\[@\]\}"; do remainder\+=\(--skip "\$filter"\); done/);
  const redirect = find('Linux media authenticated HTTPS redirect');
  assert.match(redirect, /runner\.os == 'Linux' && matrix\.shard == 'wire'/);
  assert.match(redirect, /cargo test --locked -p plur1bus-media --test http --no-run --message-format=json/);
  assert.match(redirect, /python3 crates\/plur1bus-media\/tests\/fixtures\/media_redirect_tls\.py "\$binary"/);
  const browser = find('Windows native document browser');
  assert.match(browser, /runner\.os == 'Windows' && matrix\.shard == 'wire'/);
  assert.match(browser, /run: \.\/scripts\/ci\/test-windows-wire\.ps1/);
  assert.match(readFileSync(new URL('./test-windows-wire.ps1', import.meta.url), 'utf8'),
    /cargo test --locked -p plur1bus-documents --test native_browser -- --ignored --test-threads=1/);
});

test('unit retains Rust fmt, clippy and tokenizer regressions, without executing the workspace', () => {
  const jobs = jobBlocks(workflow());
  for (const name of ['unit', 'unit-os']) {
    const job = jobs[name];
    for (const command of ['cargo fmt --all -- --check', 'cargo clippy --workspace --all-targets',
      'node --test scripts/tokens/*.test.mjs']) {
      const step = stepsOf(job).split(/(?=^      - )/m).find(text => text.includes(command));
      assert.ok(step, `${name}: missing ${command}`);
      assert.match(step, /if: \$\{\{ !cancelled\(\) && needs\.changes\.outputs\.rust == 'true' \}\}/);
    }
    assert.doesNotMatch(job, /cargo test --workspace/);
  }
});

test("unit builds omit debug information without changing assertions or timeout budgets", () => {
  // On every platform since #903: each integration test executable of the engine links the whole store stack, and with
  // debug information the workspace test build did not fit the hosted Linux runner's disk.
  const mode = '"0"';
  for (const name of ["unit", "unit-os"]) {
    const job = jobBlocks(workflow())[name];
    for (const profile of ["DEV", "TEST"]) {
      assert.ok(job.includes(`      CARGO_PROFILE_${profile}_DEBUG: ${mode}\n`));
    }
    assert.doesNotMatch(job, /CARGO_PROFILE_(?:DEV|TEST)_(?:DEBUG_ASSERTIONS|OVERFLOW_CHECKS):/);
    assert.match(job, /timeout-minutes: \$\{\{ matrix\.os == 'windows-2025' && 90 \|\| 65 \}\}/);
  }
});

test('the Windows Core shards run the Ubuntu partition under the full-platform policy, outside the gate', () => {
  const jobs = jobBlocks(workflow());
  const ubuntu = jobs['core-unit-shard'], windows = jobs['core-unit-shard-windows'], check = jobs['core-unit-windows'];
  const field = (block, re) => re.exec(block)?.[1];
  for (const re of [/^        shard: (.*)$/m, /^      PLUR1BUS_TEST_SHARD: (.*)$/m, /^      PLUR1BUS_TEST_SHARD_TIMINGS: (.*)$/m]) {
    assert.ok(field(ubuntu, re), String(re));
    assert.equal(field(windows, re), field(ubuntu, re), `same partition: ${re}`);
  }
  assert.equal(field(windows, /^    runs-on: (.*)$/m), 'windows-2025');
  assert.equal(field(windows, /^    name: (.*)$/m), 'core unit shard ${{ matrix.shard }}/3 (windows-2025)');
  assert.match(windows, /^          pnpm --filter @plur1bus\/core test$/m);
  // Selected like the Ubuntu shards and their check, plus the full-platform policy that also selects unit-os.
  const ifOf = block => field(block, /^    if: (.*)$/m);
  assert.equal(ifOf(windows), `${ifOf(ubuntu)} && needs.changes.outputs.macos == 'true'`);
  assert.equal(ifOf(check), `${ifOf(jobs['core-unit'])} && needs.changes.outputs.macos == 'true'`);
  for (const macos of [true, false]) {
    for (const block of [windows, check]) {
      assert.equal(condition(ifOf(block), { proceed: 'true', 'ts-core': 'true', macos: String(macos) }), macos);
      assert.equal(condition(ifOf(block), { proceed: 'true', 'ts-core': 'false', macos: String(macos) }), false);
    }
  }
  assert.equal(field(check, /^    needs: (.*)$/m), '[changes, core-unit-shard-windows]');
  // The Windows manifests reach only the Windows check: the gated Ubuntu `core-unit` download pattern cannot match them.
  const glob = pattern => new RegExp('^' + pattern.replace(/[.+?^${}()|[\]\\]/g, '\\$&').replaceAll('*', '.*') + '$');
  const pattern = block => field(block, /^          pattern: (.*)$/m);
  const uploads = [...windows.matchAll(/^          name: (.*)$/gm)].map(m => m[1].replace('${{ matrix.shard }}', '1'));
  assert.deepEqual(uploads, ['windows-core-unit-manifest-1', 'core-test-timings-windows-2025-1']);
  assert.ok(glob(pattern(check)).test(uploads[0]));
  for (const name of uploads) assert.ok(!glob(pattern(jobs['core-unit'])).test(name), name);
  assert.match(check, /test-shards\.mjs verify --cwd=packages\/core --dir=windows-core-unit-manifests/);
  assert.match(check, /SHARDS: \$\{\{ needs\.core-unit-shard-windows\.result \}\}/);
  for (const job of ['core-unit-shard-windows', 'core-unit-windows']) assert.ok(UNGATED.includes(job), job);
});

test('Windows Service and release smoke share one Rust cache key, which neither publishes', () => {
  const service = jobBlocks(workflow()).service;
  const smokeWorkflow = readFileSync(new URL('../../.github/workflows/release-smoke.yml', import.meta.url), 'utf8');
  const smoke = jobBlocks(smokeWorkflow).smoke;
  const rustCache = job => stepsOf(job).split(/(?=^      - )/m)
    .find(step => step.startsWith('      - uses: Swatinem/rust-cache@'));
  const serviceCache = rustCache(service);
  const smokeCache = rustCache(smoke);
  const key = "          shared-key: ${{ matrix.os == 'windows-2025' && 'windows-release-service' || '' }}";
  assert.ok(serviceCache.includes(key));
  assert.ok(smokeCache.includes(key));
  assert.match(serviceCache, /save-if: false/);
  assert.match(smokeCache, /save-if: false/);
  for (const [job, cache] of [[service, serviceCache], [smoke, smokeCache]]) {
    assert.match(cache, /cache-on-failure: false/);
    assert.ok(job.indexOf(cache) < job.indexOf('run: cargo build --release -p plur1bus -p plur1bus-tools'));
    assert.match(job, /cargo test --release -p plur1bus --test service_real -- --test-threads=1/);
  }
  assert.match(service, /^    timeout-minutes: 20$/m);
  assert.match(service, /cargo test --release -p plur1bus --test service\n        timeout-minutes: 5/);
  assert.match(service, /cargo test --release -p plur1bus --test service_real -- --test-threads=1\n        timeout-minutes: 10/);
});

test('a label run for another label cannot report a check named ci-gate', () => {
  const yaml = workflow();
  const gate = jobBlocks(yaml)['ci-gate'];
  const expression = /^    name: \$\{\{ (.*) \}\}$/m.exec(gate)[1];
  const nameFor = (action, label) => {
    const replaced = expression.replace('github.event.action', JSON.stringify(action)).replace('github.event.label.name', JSON.stringify(label));
    assert.match(replaced, /^[\s()"'\w:=!|&-]+$/);
    return Function(`return (${replaced});`)();
  };
  assert.equal(nameFor('opened', ''), 'ci-gate');
  assert.equal(nameFor('synchronize', ''), 'ci-gate');
  assert.equal(nameFor('', ''), 'ci-gate'); // push, schedule, workflow_dispatch
  assert.equal(nameFor('labeled', 'ci:macos'), 'ci-gate'); // a real run: every job runs, nothing else is the gate for it
  assert.notEqual(nameFor('labeled', 'documentation'), 'ci-gate');
  assert.notEqual(nameFor('labeled', ''), 'ci-gate');
  // The same predicate decides the no-op concurrency group, so the no-op run never cancels the real one.
  const predicate = "github.event.action == 'labeled' && github.event.label.name != 'ci:macos'";
  assert(/^concurrency:\n  group: .*$/m.test(yaml) && yaml.slice(yaml.indexOf('\nconcurrency:'), yaml.indexOf('\njobs:')).includes(predicate));
  assert(gate.includes(predicate));
});

test('docs-hygiene uses the verified pnpm v6 commit', () => {
  const yaml = readFileSync(new URL('../../.github/workflows/ci.yml', import.meta.url), 'utf8');
  const block = yaml.split('  docs-hygiene:\n')[1].split(/\n  [a-z][\w-]*:\n/)[0];
  assert.match(block, /pnpm\/action-setup@73e46992e05b19abd31f2f3c20e0e7370d762115 # v6\.1\.1/);
});

// #621's added macOS browser job used a renamed planning dependency. Catch this even when YAML merges cleanly.
function unknownNeeds(yaml) {
  const declared = new Set([...yaml.matchAll(/^  ([a-z][\w-]*):$/gm)].map(match => match[1]));
  return [...yaml.matchAll(/needs\.([\w-]+)\./g)].map(match => match[1]).filter(name => !declared.has(name));
}
test('workflow dependency references resolve, including a regression for the #621 planning-job rename', () => {
  const yaml = readFileSync(new URL('../../.github/workflows/ci.yml', import.meta.url), 'utf8');
  assert.deepEqual(unknownNeeds(yaml), []);
  const macosJob = "  web-browser-macos:\n    needs: plan\n    if: needs.plan.outputs.proceed == 'true' && needs.plan.outputs.macos == 'true'\n";
  assert.deepEqual(unknownNeeds(yaml + macosJob), ['plan', 'plan']);
  assert.deepEqual(unknownNeeds(yaml + macosJob.replaceAll('needs: plan', 'needs: changes').replaceAll('needs.plan.', 'needs.changes.')), []);
});

test('CI runner jobs, including the reusable Rust shards, have bounded timeouts', () => {
  const jobs = jobBlocks(workflow());
  const reusable = new Set();
  for (const [name, job] of Object.entries(jobs)) {
    const called = /^    uses: \.\/\.github\/workflows\/([\w-]+\.yml)$/m.exec(job)?.[1];
    if (called) {
      reusable.add(called);
      delete jobs[name];
    }
  }
  for (const called of reusable) {
    const yaml = readFileSync(new URL(`../../.github/workflows/${called}`, import.meta.url), 'utf8');
    const calledJobs = Object.entries(jobBlocks(yaml));
    assert.ok(calledJobs.length > 0, called);
    for (const [name, job] of calledJobs) jobs[`${called}/${name}`] = job;
  }
  for (const [name, job] of Object.entries(jobs)) {
    const timeout = /^    timeout-minutes: (.+)$/m.exec(job)?.[1];
    assert.ok(timeout, `${name}: explicit job timeout required`);
    const minutes = timeout.startsWith('${{') ? [...timeout.matchAll(/(?:&&|\|\|)\s*(\d+)/g)].map(m => Number(m[1])) : [Number(timeout)];
    assert.ok(minutes.length > 0 && minutes.every(n => Number.isInteger(n) && n >= 1 && n <= 120), `${name}: unreasonable job budget ${timeout}`);
  }
});

// The non-deciding non-Linux legs (macOS, Windows, Windows ARM) follow the full-platform policy (`changes.macos`: push to main,
// schedule, dispatch, label `ci:macos`, platform-sensitive paths). Linux legs run on every selected PR push. The decision lives in
// the job conditions and matrices, so they are evaluated here the way the runner would: `exclude` entries drop matching
// combinations of the `os` list, and a dynamic `include` list is the matrix itself.
const isLinux = os => os.startsWith('ubuntu-');
const matrixOs = block => /^\s+os: \[([^\]]+)\]/m.exec(block)[1].split(',').map(x => x.trim());
const macosExpression = /fromJSON\(needs\.changes\.outputs\.macos == 'true' && '(\[.*?\])' \|\| '(\[.*?\])'\)/;
const policy = (block, key) => {
  const line = new RegExp(`^\\s+${key}: \\$\\{\\{ (.*) \\}\\}$`, 'm').exec(block);
  assert(line, `${key} must be a fromJSON(macos ...) expression`);
  const m = macosExpression.exec(line[1]);
  assert(m, `${key} must use the macos policy expression`);
  return { full: JSON.parse(m[1]), selected: JSON.parse(m[2]) };
};
/** The os values a job runs on for a given policy output, from its own matrix. */
function legsOf(block, macos) {
  if (/^\s+include: \$\{\{/m.test(block)) {
    const { full, selected } = policy(block, 'include');
    return (macos ? full : selected).map(e => e.os);
  }
  const excluded = new Set(policy(block, 'exclude')[macos ? 'full' : 'selected'].map(e => e.os));
  return matrixOs(block).filter(os => !excluded.has(os));
}

test('non-deciding non-Linux legs run only under the full-platform policy; every Linux leg runs on every selected push', () => {
  const jobs = jobBlocks(workflow());
  const expected = {
    service: { all: ['ubuntu-24.04', 'macos-15', 'windows-2025'], linux: ['ubuntu-24.04'] },
    sandbox: { all: ['macos-15', 'ubuntu-24.04', 'ubuntu-24.04-arm', 'windows-2025', 'windows-11-arm'], linux: ['ubuntu-24.04', 'ubuntu-24.04-arm'] },
    'perf-budgets': { all: ['macos-15', 'windows-2025', 'windows-11-arm', 'ubuntu-24.04', 'ubuntu-24.04-arm'], linux: ['ubuntu-24.04', 'ubuntu-24.04-arm'] },
    'perf-startup': { all: ['macos-15', 'windows-2025', 'windows-11-arm', 'ubuntu-24.04', 'ubuntu-24.04-arm'], linux: ['ubuntu-24.04', 'ubuntu-24.04-arm'] },
    system: { all: ['ubuntu-24.04', 'macos-15'], linux: ['ubuntu-24.04'] },
  };
  for (const [job, want] of Object.entries(expected)) {
    assert.deepEqual([...legsOf(jobs[job], true)].sort(), [...want.all].sort(), `${job}: policy on`);
    assert.deepEqual([...legsOf(jobs[job], false)].sort(), [...want.linux].sort(), `${job}: policy off`);
    assert(legsOf(jobs[job], false).every(isLinux), `${job}: no non-Linux leg without the policy`);
  }
  // perf-startup keeps the target that goes with each runner.
  const targets = Object.fromEntries(policy(jobs['perf-startup'], 'include').full.map(e => [e.os, e.target]));
  assert.deepEqual(targets, { 'macos-15': 'darwin-arm64', 'windows-2025': 'win32-x64', 'windows-11-arm': 'win32-arm64', 'ubuntu-24.04': 'linux-x64', 'ubuntu-24.04-arm': 'linux-arm64' });
  assert.deepEqual(policy(jobs['perf-startup'], 'include').selected.map(e => e.target), ['linux-x64', 'linux-arm64']);

  // unit-os has no Linux leg, so the whole job is conditional instead of excluding every matrix entry.
  assert(matrixOs(jobs['unit-os']).every(os => !isLinux(os)));
  assert(!/^\s+exclude:/m.test(jobs['unit-os']));
  const unitOsIf = /^    if: (.*)$/m.exec(jobs['unit-os'])[1];
  const outputs = (macos, kind) => ({ proceed: 'true', macos: String(macos), rust: String(kind === 'rust'), 'ts-core': String(kind === 'ts-core') });
  for (const kind of ['rust', 'ts-core']) {
    assert.equal(condition(unitOsIf, outputs(true, kind)), true, `unit-os runs under the policy (${kind})`);
    assert.equal(condition(unitOsIf, outputs(false, kind)), false, `unit-os is skipped without the policy (${kind})`);
  }
  assert.equal(condition(unitOsIf, outputs(true, 'none')), false);

  // The Linux jobs and the gate are not conditional on the policy; the gate neither needs nor waits for the gated legs.
  assert(!/macos/.test(/^    if: (.*)$/m.exec(jobs.unit)[1]));
  assert(!/macos/.test(/^    if: (.*)$/m.exec(jobs.wsl)[1]));
  assert(!/macos/.test(matrixOs(jobs.unit).join()));
});

test('a PR without the platform policy still gets a passing gate when the gated non-Linux legs are skipped', () => {
  const outputs = Object.fromEntries(Object.entries({ proceed: true, macos: false, ...classify({ event: 'pull_request', files: ['packages/core/src/core.ts'] }) }).map(([k, v]) => [k, String(v)]));
  const needs = { changes: { result: 'success', outputs } };
  for (const [job, required] of Object.entries(selections(outputs))) needs[job] = { result: required ? 'success' : 'skipped' };
  assert(!('web-browser-macos' in selections(outputs)), 'the macOS browser shards are outside the gate');
  assert.deepEqual(evaluateGate(needs), []);
  assert(!('unit-os' in needs), 'the gated non-Linux jobs are not part of the gate');
});

test("Core shards prepare the pinned Rust toolchain and protected cache before native integration builds", () => {
  const jobs = jobBlocks(workflow());
  for (const job of ["core-unit-shard", "core-unit-shard-windows", "core-unit-shard-macos"]) {
    const block = jobs[job];
    const build = block.indexOf(
      "run: cargo build --locked -p plur1bus-tools -p plur1bus",
    );
    const toolchain = block.indexOf(
      "uses: dtolnay/rust-toolchain@89b12181fb390509a0842a86cc55eeb8eb928c1d",
    );
    const cache = block.indexOf(
      "uses: Swatinem/rust-cache@49a0bdc70d2e1b713ca9e2869b211fcce03d3c1c",
    );
    assert.ok(
      toolchain >= 0 && toolchain < build,
      `${job}: pinned toolchain before native build`,
    );
    assert.ok(
      cache > toolchain && cache < build,
      `${job}: pinned cache after toolchain and before build`,
    );
    assert.match(block.slice(toolchain, cache), /toolchain: "1\.96\.1"/);
    // No Core shard publishes: a hit saves 3 to 4 minutes on jobs that are not the longest (cache budget).
    assert.match(block.slice(cache, build), /save-if: false/);
    assert.match(block.slice(cache, build), /cache-on-failure: false/);
  }
});

test('native installation and served-stack acceptance carry the required CLI and tools release pair', () => {
  const jobs = jobBlocks(workflow());
  const build = jobs['web-browser-build'];
  assert.match(build, /path: \|\n\s+target\/debug\/plur1bus\n\s+target\/debug\/plur1bus-tools/);
  assert.match(jobs['web-browser-shard'], /chmod \+x.*plur1bus-tools/);
  for (const workflowName of ['release-smoke.yml', 'hermes-host.yml', 'nightly.yml']) {
    const text = readFileSync(new URL(`../../.github/workflows/${workflowName}`, import.meta.url), 'utf8');
    const commands = text.split('\n').filter(line => /cargo build (?:--locked )?--release -p plur1bus(?: |$)/.test(line));
    assert.ok(commands.length > 0, workflowName);
    for (const command of commands) assert.match(command, /-p plur1bus-tools(?: |$)/, workflowName);
  }
  const release = readFileSync(new URL('../../.github/workflows/harness-release.yml', import.meta.url), 'utf8');
  for (const command of release.split('\n').filter(line => /cargo (?:zigbuild|build) --locked --release -p plur1bus(?: |$)/.test(line))) {
    assert.match(command, /-p plur1bus-tools(?: |$)/);
  }
  assert.match(release, /cp "target\/\$TRIPLE\/release\/plur1bus-tools\$ext" "out\/plur1bus-tools-\$TARGET\$ext"/);
  assert.match(release, /for binary in out\/plur1bus-darwin-arm64 out\/plur1bus-tools-darwin-arm64; do/);
  assert.match(release, /name: signed-darwin-arm64\n\s+path: \|\n\s+out\/plur1bus-darwin-arm64\n\s+out\/plur1bus-tools-darwin-arm64/);
});

test('the Windows prebuild covers the exact front door package set inside the existing budgets', () => {
  const job = jobBlocks(workflow())['front-door-windows'];
  assert.match(job, /^    timeout-minutes: 75$/m);
  const steps = stepsOf(job).split(/(?=^      - )/m);
  const index = steps.findIndex(step => step.startsWith('      - name: build the Rust test binaries\n'));
  assert.ok(index >= 0);
  // Additional packages can change Cargo's unified features. The last build
  // has to match the actual test command, including the selected packages.
  const command = 'cargo test --locked --no-fail-fast -p plur1bus-core -p plur1bus-audit -p plur1bus-rpc';
  const lines = step => step.split('\n').map(line => line.trim()).filter(line => line && !line.startsWith('#'));
  assert.deepEqual(lines(steps[index]).slice(1), [
    'timeout-minutes: 30',
    'shell: bash',
    'run: |',
    'set -euo pipefail',
    'cargo test --locked -p plur1bus-core -p plur1bus-audit -p plur1bus-tools -p plur1bus-rpc -p plur1bus --no-run',
    `${command} --no-run`,
  ]);
  assert.deepEqual(lines(steps[index + 1]), [
    '- name: front door, lock and transport (Rust)',
    'if: ${{ !cancelled() }}',
    'timeout-minutes: 20',
    `run: ${command}`,
  ]);
});

test('the front door Windows leg runs the front door suites on windows-2025 under its own selection (P4-10 A1)', () => {
  const job = jobBlocks(workflow())['front-door-windows'];
  assert.match(job, /^    runs-on: windows-2025$/m);
  assert.match(job, /^    if: needs\.changes\.outputs\.proceed == 'true' && needs\.changes\.outputs\.front-door == 'true'$/m);
  const steps = stepsOf(job);
  assert.match(steps, /cargo test --locked --no-fail-fast -p plur1bus-core -p plur1bus-audit -p plur1bus-rpc\n/);
  assert.match(steps, /cargo test --locked --no-fail-fast -p plur1bus-tools --lib --bins --test service\n/);
  // The leg proves the front door: of plur1bus-tools only the service (lib, binary, `service`), never its TK team suites,
  // which `unit` runs, so a failure there cannot stop the leg before its Windows proof. Every test step runs even when an
  // earlier one failed (the job still fails then: it stays gating).
  for (const line of steps.split('\n').filter(l => /cargo test /.test(l) && !/--no-run/.test(l) && /-p plur1bus-tools\b/.test(l))) {
    assert.match(line, /-p plur1bus-tools --lib --bins --test service$/, line);
  }
  const testSteps = steps.split(/(?=^      - )/m).filter(step => /cargo test (?![^\n]*--no-run)|node "\$\{flags\[@\]\}"|node .*tests\/system\/flip1-1-shadow\.test\.ts/.test(step));
  assert.equal(testSteps.length, 6, 'core/audit/rpc, tools service, RPC server half, supervisor slot, TypeScript seam, shadow');
  for (const step of testSteps) assert.match(step, /^        if: \$\{\{ !cancelled\(\) \}\}$/m, step);
  assert.match(steps, /cargo test --locked -p plur1bus --bin plur1bus -- supervisor::child::tests::the_rust_core_spec_runs_the_front_door_with_the_lifeline_and_instance /);
  for (const file of ['test/front-door-link.test.ts', 'test/core-front-door.test.ts', 'test/bin-entry.test.ts']) assert(steps.includes(file), file);
  // A gate job must never run a test with the core binaries swapped (the core spec test returns early with them set).
  assert.doesNotMatch(job, /PLUR1BUS_CORE_(?:JS|BIN)/);
  for (const files of [['crates/plur1bus-core/src/lib.rs'], ['packages/module-api/src/rpc-server.ts'], ['packages/core/src/bin.ts']]) {
    assert.equal(classify({ event: 'pull_request', files })['front-door'], true, String(files));
  }
  assert.equal(classify({ event: 'pull_request', files: ['packages/web/src/app.tsx'] })['front-door'], false);
});

test('core-parity checks the module map and suite owners on pull requests', () => {
  const job = jobBlocks(workflow())['core-parity'];
  const expression = /^    if: (.+)$/m.exec(job)[1];
  for (const file of ['tests/system/flip1-1-shadow.test.ts', 'scripts/parity/module-map.mjs']) {
    const flags = classify({ event: 'pull_request', files: [file] });
    assert.equal(condition(expression, { proceed: 'true', 'ts-core': String(flags['ts-core']) }), true, file);
  }
  // A step may start with any property, including run or if. Match the whole
  // check, allowing a display name and comments in either order.
  const steps = stepsOf(job).split(/(?=^      - )/m).map(step =>
    step.replace(/^      - +/, '        ').split('\n').filter(line => !/^\s*(?:#|$)/.test(line)));
  for (const command of ['node scripts/parity/module-map.mjs --check', 'node --test scripts/parity/module-map.test.mjs']) {
    const matches = steps.filter(lines => lines.some(line => line.includes(command)));
    assert.equal(matches.length, 1, command);
    const execution = matches[0].filter(line => !line.startsWith('        name: '));
    assert.deepEqual(execution, ['        run: ' + command], command);
  }
});

test('the P4-10 parity run is advisory and nightly or manual only, never on a pull request (P4-10 A3)', () => {
  const jobs = jobBlocks(workflow());
  const job = jobs['core-parity'];
  assert(UNGATED.includes('core-parity') && !/\bcore-parity\b/.test(/^    needs: \[([^\]]+)\]/m.exec(jobs['ci-gate'])[1]));
  const steps = stepsOf(job).split(/(?=^      - )/m);
  const parity = steps.filter(step => /p4-10-parity|p4-11-log-writers|p4-12-native|p4-20-redaction|p4-20-secrets|plur1bus-core|P4-10 parity/.test(step));
  assert(parity.some(step => step.includes('tests/core-parity/p4-10-parity.ts --g1 --floor')), 'the run itself');
  // P4D-7: the two writers of logs/core.log need the same built pair, so they run under the same condition.
  assert(parity.some(step => step.includes('tests/core-parity/p4-11-log-writers.ts')), 'the two-writer run');
  // P4-12 flip A1: the native methods against the TypeScript core and the relay, same pair, same condition.
  assert(parity.some(step => step.includes('tests/core-parity/p4-12-native.ts')), 'the native-methods run');
  // P4-20 flip A: the redaction mirror and the native logs.query, same pair, same condition.
  assert(parity.some(step => step.includes('tests/core-parity/p4-20-redaction.ts')), 'the redaction run');
  // P4-20 flips B1 and B2: the secret store on four legs, same pair, same condition.
  assert(parity.some(step => step.includes('tests/core-parity/p4-20-secrets.ts')), 'the secret-store run');
  for (const step of parity) {
    assert.match(step, /^        if: (?:always\(\) && )?\(?github\.event_name == 'schedule' \|\| github\.event_name == 'workflow_dispatch'\)?$/m, step);
  }
  assert.doesNotMatch(job, /pull_request/);
});
