import assert from 'node:assert/strict';
import { test } from 'node:test';
import { groups, rustShardMatrix, verifyPartition } from './rust-workspace-shards.mjs';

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
