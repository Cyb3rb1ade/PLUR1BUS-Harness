import { execFileSync } from 'node:child_process';
import { realpathSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

// Keep cross-package test artifacts together. In particular, CLI tests start the
// tools binary and the remote-fs example, and Core enables the RPC server tests.
export const groups = {
  cli: ['plur1bus', 'plur1bus-remote-fs', 'plur1bus-tools'],
  core: [
    'plur1bus-attest', 'plur1bus-audit', 'plur1bus-config', 'plur1bus-containers',
    'plur1bus-core', 'plur1bus-ext', 'plur1bus-log-schema', 'plur1bus-rpc',
    'plur1bus-store', 'plur1bus-tokens',
  ],
  engine: ['plur1bus-engine'],
  wire: [
    'plur1bus-a2a', 'plur1bus-canon', 'plur1bus-channels', 'plur1bus-discovery',
    'plur1bus-documents', 'plur1bus-mcp', 'plur1bus-media', 'plur1bus-providers',
    'plur1bus-voice-providers', 'plur1bus-webtools', 'plur1bus-wire-fixtures', 'plur1bus-wire-log',
  ],
};

// Cargo features the Linux (required) leg of a shard builds and tests with. A test behind such a feature runs
// nowhere else; cargo-features.test.mjs fails for a workspace feature that no Linux leg turns on.
export const linuxFeatures = {
  engine: ['plur1bus-engine/testkit'],
};

const macCliUnitTargets = [
  ['plur1bus', 'bin', 'plur1bus'],
  ['plur1bus', 'bin', 'plur1bus-sandbox-limits'],
  ['plur1bus-remote-fs', 'bin', 'plur1bus-remote-fs'],
  ['plur1bus-remote-fs', 'lib', 'plur1bus_remote_fs'],
  ['plur1bus-tools', 'bin', 'plur1bus-tools'],
  ['plur1bus-tools', 'lib', 'plur1bus_tools'],
];
const macCliBinaryNames = new Set(macCliUnitTargets.filter(([, kind]) => kind === 'bin').map(([, , name]) => name));

export function macCliRoute(metadata, shardPackages) {
  if (shardPackages !== undefined && shardPackages !== groups.cli.join(' ')) return 'full';
  if (!Array.isArray(metadata?.packages) || !Array.isArray(metadata.workspace_members)) return 'full';
  const members = new Set(metadata.workspace_members);
  const packages = metadata.packages.filter(pkg => members.has(pkg.id) && groups.cli.includes(pkg.name));
  if (packages.length !== groups.cli.length || new Set(packages.map(pkg => pkg.name)).size !== groups.cli.length) return 'full';

  const remaining = new Set(macCliUnitTargets.map(target => target.join('/')));
  const integrations = new Set();
  for (const pkg of packages) {
    if (!Array.isArray(pkg.targets)) return 'full';
    for (const target of pkg.targets) {
      if (!Array.isArray(target.kind) || target.kind.length !== 1 || typeof target.name !== 'string'
          || typeof target.test !== 'boolean') return 'full';
      const requiredFeatures = target['required-features'];
      if (requiredFeatures !== undefined && (!Array.isArray(requiredFeatures) || requiredFeatures.length)) return 'full';

      const [kind] = target.kind;
      if (!target.test) {
        // Explicit selectors can include targets Cargo would omit from --tests.
        if (kind === 'bin' && !macCliBinaryNames.has(target.name)) continue;
        if (['example', 'bench', 'custom-build'].includes(kind)) continue;
        return 'full';
      }

      const key = [pkg.name, kind, target.name].join('/');
      if (kind === 'test') {
        if (integrations.has(key)) return 'full';
        integrations.add(key);
      } else if (!remaining.delete(key)) {
        return 'full';
      }
    }
  }
  return remaining.size === 0 && integrations.size > 0 ? 'split' : 'full';
}

export function rustShardMatrix() {
  const include = Object.entries(groups).map(([shard, packages]) =>
    ({ shard, packages: packages.join(' '), features: (linuxFeatures[shard] ?? []).join(',') }));
  include.push({ shard: 'doctests', packages: '', features: '' });
  return { include };
}

// The Windows engine tests take far more than 30 minutes, so Windows runs them as four jobs on four runners:
// the library tests in three parts, `lib-a`, `lib-b` (the isolation filters alone first) and `lib-c`, and
// `integration` with every binary and test target.
export const windowsEngineParts = ['lib-a', 'lib-b', 'lib-c', 'integration'];

export function windowsShardMatrix() {
  const include = rustShardMatrix().include.flatMap(leg => leg.shard === 'engine'
    ? windowsEngineParts.map(part => ({ ...leg, part }))
    : [leg]);
  return { include };
}

// The parts select `--lib` and the binary and test targets. A new test bundle is a `test` target and lands in
// `integration` by itself; a testable target of another kind would be run by no part, so it fails here.
export function verifyEngineTargets(metadata) {
  const engine = metadata.packages.find(pkg => pkg.name === 'plur1bus-engine');
  if (!Array.isArray(engine?.targets)) throw new Error('Cargo metadata must name the engine targets');
  const stray = engine.targets
    .filter(target => target.test && !['lib', 'bin', 'test'].includes(target.kind.join(',')))
    .map(target => `${target.kind.join(',')} ${target.name}`);
  if (stray.length) throw new Error(`engine targets no Windows engine part runs: ${stray.join('; ')}`);
}

export function verifyPartition(metadata, partition = groups) {
  const members = new Set(metadata.workspace_members);
  const known = new Set(metadata.packages.filter(pkg => members.has(pkg.id)).map(pkg => pkg.name));
  const owner = new Map();
  const errors = [];
  if (known.size !== members.size || members.size === 0) errors.push('Cargo metadata must name every workspace member');
  for (const [shard, packages] of Object.entries(partition)) {
    if (shard === 'doctests' || packages.length === 0) errors.push(`invalid package shard: ${shard}`);
    for (const pkg of packages) {
      if (!known.has(pkg)) errors.push(`unknown workspace package: ${pkg} in ${shard}`);
      if (owner.has(pkg)) errors.push(`duplicate workspace package: ${pkg} in ${owner.get(pkg)} and ${shard}`);
      owner.set(pkg, shard);
    }
  }
  for (const pkg of known) {
    if (!owner.has(pkg)) errors.push(`missing workspace package: ${pkg}`);
  }
  if (errors.length) throw new Error(errors.join('\n'));
  return known.size;
}

if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const cwd = fileURLToPath(new URL('../../', import.meta.url));
  const args = ['metadata', '--locked', '--format-version', '1', '--no-deps'];
  if (process.argv[2] === '--mac-cli-route') {
    let route = 'full';
    try {
      const metadata = JSON.parse(execFileSync('cargo', [...args, '--offline'],
        { cwd, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'], timeout: 30_000 }));
      route = macCliRoute(metadata, process.env.SHARD_PACKAGES);
    } catch {
      // The unfiltered Cargo invocation remains available if metadata cannot be read.
    }
    console.log(route);
  } else {
    const metadata = JSON.parse(execFileSync('cargo', args, { cwd, encoding: 'utf8' }));
    const count = verifyPartition(metadata);
    verifyEngineTargets(metadata);
    console.log(`Rust test shards cover all ${count} workspace packages exactly once; doctests run separately`);
  }
}
