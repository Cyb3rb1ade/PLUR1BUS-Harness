import assert from 'node:assert/strict';
import { test } from 'node:test';
import { groups, macCliRoute, rustShardMatrix, verifyEngineTargets, verifyPartition, windowsShardMatrix }
  from './rust-workspace-shards.mjs';

const names = Object.values(groups).flat();
const metadata = {
  packages: [...names, 'vendor'].map(name => ({ name, id: `path#${name}` })),
  workspace_members: names.map(name => `path#${name}`),
};

test('the matrix uses the verified package groups and one separate doctest entry', () => {
  assert.equal(verifyPartition(metadata), names.length);
  for (const { shard, packages } of rustShardMatrix().include) {
    if (shard === 'doctests') assert.equal(packages, '');
    else assert.deepEqual(packages.split(' '), groups[shard]);
  }
  assert.equal(rustShardMatrix().include.filter(leg => leg.shard === 'doctests').length, 1);
});

test('workspace drift, duplicated members and vendored packages fail the coverage check', () => {
  assert.throws(() => verifyPartition({
    packages: [...metadata.packages, { name: 'new-crate', id: 'path#new-crate' }],
    workspace_members: [...metadata.workspace_members, 'path#new-crate'],
  }), /missing workspace package: new-crate/);
  assert.throws(() => verifyPartition(metadata, { ...groups, extra: ['plur1bus'] }), /duplicate workspace package: plur1bus/);
  assert.throws(() => verifyPartition(metadata, { ...groups, extra: ['vendor'] }), /unknown workspace package: vendor/);
});

const target = (kind, name, test = true) => ({ kind: [kind], name, test });
const cliTargets = {
  plur1bus: [
    target('bin', 'plur1bus'),
    target('bin', 'plur1bus-sandbox-limits'),
    target('custom-build', 'build-script-build', false),
    target('test', 'cli-integration'),
  ],
  'plur1bus-remote-fs': [
    target('bin', 'plur1bus-remote-fs'),
    target('lib', 'plur1bus_remote_fs'),
    target('example', 'sftp', false),
  ],
  'plur1bus-tools': [
    target('bin', 'plur1bus-tools'),
    target('lib', 'plur1bus_tools'),
  ],
};
const cliMetadata = {
  ...metadata,
  packages: metadata.packages.map(pkg => ({ ...pkg, targets: cliTargets[pkg.name] })),
};

test('macOS CLI selects the measured targets and keeps new regular integrations in the split run', () => {
  assert.equal(macCliRoute(cliMetadata), 'split');
  assert.equal(macCliRoute(cliMetadata, 'plur1bus plur1bus-remote-fs plur1bus-tools'), 'split');
  const next = structuredClone(cliMetadata);
  next.packages.find(pkg => pkg.name === 'plur1bus-tools').targets.push(target('test', 'next-integration'));
  assert.equal(macCliRoute(next), 'split');
});

test('macOS CLI falls back when the requested package selection or metadata is incomplete', () => {
  assert.equal(macCliRoute(cliMetadata, ''), 'full');
  assert.equal(macCliRoute(cliMetadata, 'plur1bus plur1bus-remote-fs'), 'full');
  assert.equal(macCliRoute(cliMetadata, 'plur1bus plur1bus-remote-fs plur1bus-tools plur1bus-tools'), 'full');
  assert.equal(macCliRoute({ ...cliMetadata, workspace_members: [] }), 'full');
  assert.equal(macCliRoute(null), 'full');
});

test('macOS CLI falls back when explicit selectors no longer match Cargo --tests', () => {
  const variants = {
    'new unit binary': targets => targets.push(target('bin', 'new-cli')),
    'missing unit binary': targets => targets.shift(),
    'disabled unit binary': targets => { targets[0].test = false; },
    'duplicate unit binary': targets => targets.push(target('bin', 'plur1bus')),
    'disabled integration': targets => { targets.find(entry => entry.kind[0] === 'test').test = false; },
    'feature-gated integration': targets => targets.push({ ...target('test', 'conditional'), 'required-features': ['extra'] }),
    'testable example': targets => targets.push(target('example', 'example-test')),
    'testable benchmark': targets => targets.push(target('bench', 'benchmark-test')),
  };
  for (const [label, change] of Object.entries(variants)) {
    const next = structuredClone(cliMetadata);
    change(next.packages.find(pkg => pkg.name === 'plur1bus').targets);
    assert.equal(macCliRoute(next), 'full', label);
  }

  const next = structuredClone(cliMetadata);
  next.packages.find(pkg => pkg.name === 'plur1bus-tools').targets.push(target('bin', 'plur1bus', false));
  assert.equal(macCliRoute(next), 'full', 'explicit binary names also match across packages');
});

test('Windows runs every shard once and the engine shard as its three parts', () => {
  const windows = windowsShardMatrix().include;
  assert.deepEqual(windows.filter(leg => leg.shard !== 'engine'),
    rustShardMatrix().include.filter(leg => leg.shard !== 'engine'));
  const engine = rustShardMatrix().include.find(leg => leg.shard === 'engine');
  assert.deepEqual(windows.filter(leg => leg.shard === 'engine'),
    [{ ...engine, part: 'lib-a' }, { ...engine, part: 'lib-b' }, { ...engine, part: 'integration' }]);
});

test('an engine target that neither Windows part selects fails the check', () => {
  const engine = targets => ({ packages: [{ name: 'plur1bus-engine', targets }] });
  const covered = [target('lib', 'plur1bus_engine'), target('bin', 'plur1bus-engine'), target('test', 'capture'),
    target('test', 'a-new-bundle'), target('example', 'measure', false), target('custom-build', 'build', false)];
  verifyEngineTargets(engine(covered));
  for (const kind of ['example', 'bench']) {
    assert.throws(() => verifyEngineTargets(engine([...covered, target(kind, 'extra')])),
      new RegExp(`no Windows engine part runs: ${kind} extra`));
  }
  assert.throws(() => verifyEngineTargets({ packages: [] }), /must name the engine targets/);
});
