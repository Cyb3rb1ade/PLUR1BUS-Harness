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

export function rustShardMatrix() {
  const include = Object.entries(groups).map(([shard, packages]) => ({ shard, packages: packages.join(' ') }));
  include.push({ shard: 'doctests', packages: '' });
  return { include };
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
  const metadata = JSON.parse(execFileSync('cargo', ['metadata', '--locked', '--format-version', '1', '--no-deps'],
    { cwd, encoding: 'utf8' }));
  const count = verifyPartition(metadata);
  console.log(`Rust test shards cover all ${count} workspace packages exactly once; doctests run separately`);
}
