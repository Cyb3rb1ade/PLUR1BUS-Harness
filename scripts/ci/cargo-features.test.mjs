// A Cargo feature hides code, including tests, from every build that does not turn it on. This checks that each
// feature a workspace crate declares is on in the required (Linux) Rust shard that tests the crate, or is named
// below with the reason it runs in no job, and that nothing which ships turns a test feature on.
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { groups, linuxFeatures, rustShardMatrix } from './rust-workspace-shards.mjs';

const root = fileURLToPath(new URL('../../', import.meta.url));
const read = path => readFileSync(root + path, 'utf8');
const files = (dir, keep) => readdirSync(root + dir, { withFileTypes: true }).flatMap(entry => {
  const path = `${dir}/${entry.name}`;
  if (entry.isDirectory()) return ['node_modules', 'target', '.git'].includes(entry.name) ? [] : files(path, keep);
  return keep(entry.name) ? [path] : [];
});

// Features no CI job turns on. The test targets they require are listed, so a new one cannot join unnoticed.
const NOT_IN_CI = {
  'plur1bus-engine/real-models': {
    reason: 'needs the pinned model files and ONNX Runtime (AGENTS.md, RE-03)',
    targets: ['embedding_parity', 'media_audio_reference', 'media_image_reference', 'media_model_parity'],
  },
};
// Features that exist for tests and fixtures only.
const TEST_ONLY = ['testkit'];

// The subset of TOML the manifests use: tables, and `key = value` with one-line or bracketed multi-line values.
function manifest(text) {
  const tables = [];
  let table = { name: '', entries: {} }, pending = '';
  tables.push(table);
  for (const raw of text.split('\n')) {
    const line = raw.replace(/^((?:[^"#]|"[^"]*")*)#.*$/, '$1').trim();
    if (!line) continue;
    const header = !pending && /^\[\[?\s*(.+?)\s*\]\]?$/.exec(line);
    if (header) { tables.push(table = { name: header[1], entries: {} }); continue; }
    pending += `${line} `;
    if (pending.split(/[[{]/).length > pending.split(/[\]}]/).length) continue;
    const pair = /^([\w."-]+)\s*=\s*(.*)$/.exec(pending.trim());
    if (pair) table.entries[pair[1]] = pair[2];
    pending = '';
  }
  return tables;
}
const strings = value => [...(value ?? '').matchAll(/"([^"]*)"/g)].map(match => match[1]);

function crate(path) {
  const tables = manifest(read(path));
  const entries = name => tables.find(table => table.name === name)?.entries ?? {};
  const dependencies = [];
  for (const { name, entries: deps } of tables) {
    const kind = /^(?:target\..+\.)?(dependencies|dev-dependencies|build-dependencies)(\..+)?$/.exec(name);
    if (!kind) continue;
    assert.ok(!kind[2], `${path}: write [${name}] as an inline table, or teach this test to read it`);
    for (const [key, value] of Object.entries(deps)) {
      dependencies.push({
        key: key.split('.')[0],
        name: /\bpackage\s*=\s*"([^"]+)"/.exec(value)?.[1] ?? key.split('.')[0],
        dev: kind[1] === 'dev-dependencies',
        optional: /\boptional\s*=\s*true\b/.test(value),
        defaults: !/\bdefault-features\s*=\s*false\b/.test(value),
        features: strings(/\bfeatures\s*=\s*\[([^\]]*)\]/.exec(value)?.[1]),
      });
    }
  }
  const features = Object.fromEntries(Object.entries(entries('features')).map(([key, value]) => [key, strings(value)]));
  const implied = Object.values(features).flat();
  const named = new Set(implied.filter(item => item.startsWith('dep:')).map(item => item.slice(4)));
  for (const dep of dependencies) if (dep.optional && !named.has(dep.key)) features[dep.key] ??= [`dep:${dep.key}`];
  const targets = tables.filter(table => ['test', 'bin', 'example', 'bench'].includes(table.name))
    .map(table => ({ name: strings(table.entries.name)[0], requires: strings(table.entries['required-features']) }));
  const name = strings(entries('package').name)[0];
  return { name, dir: path.slice(0, -'/Cargo.toml'.length), features, dependencies, targets };
}

const crates = new Map(readdirSync(`${root}crates`, { withFileTypes: true })
  .filter(entry => entry.isDirectory() && entry.name !== 'vendor')
  .map(entry => crate(`crates/${entry.name}/Cargo.toml`))
  .map(item => [item.name, item]));

// Cargo's feature unification for `cargo test -p <roots> --features <extra>`, over the workspace crates.
function resolve(packages, roots, extra) {
  const on = new Map();
  const activate = (name, features) => {
    if (!packages.has(name)) return false;
    let changed = !on.has(name);
    const set = on.get(name) ?? new Set();
    on.set(name, set);
    for (const feature of features) if (!set.has(feature) && feature in packages.get(name).features) {
      set.add(feature);
      changed = true;
    }
    return changed;
  };
  for (const name of roots) activate(name, ['default']);
  for (const item of extra) activate(item.split('/')[0], [item.split('/')[1]]);
  for (let changed = true; changed;) {
    changed = false;
    for (const [name, set] of on) {
      const { features, dependencies } = packages.get(name);
      const implied = [...set].flatMap(feature => features[feature]);
      changed = activate(name, implied.filter(item => !item.includes(':') && !item.includes('/'))) || changed;
      for (const dep of dependencies) {
        if (dep.dev && !roots.includes(name)) continue;
        const through = implied.filter(item => item.startsWith(`${dep.key}/`) || item.startsWith(`${dep.key}?/`));
        if (dep.optional && !implied.includes(`dep:${dep.key}`) && !through.some(item => !item.includes('?'))) continue;
        changed = activate(dep.name, [...dep.features, ...(dep.defaults ? ['default'] : []),
          ...through.map(item => item.split('/')[1])]) || changed;
      }
    }
  }
  return on;
}

// `crate/feature` pairs no required shard turns on.
function unbuilt(packages, partition, extra) {
  return Object.entries(partition).flatMap(([shard, roots]) => {
    const on = resolve(packages, roots, extra[shard] ?? []);
    return roots.flatMap(name => Object.keys(packages.get(name).features)
      .filter(feature => feature !== 'default' && !on.get(name).has(feature))
      .map(feature => `${name}/${feature}`));
  }).sort();
}

test('every workspace feature is on in the required Linux shard that tests its crate', () => {
  assert.deepEqual(unbuilt(crates, groups, linuxFeatures), Object.keys(NOT_IN_CI).sort(),
    'turn the feature on in linuxFeatures (rust-workspace-shards.mjs), or record in NOT_IN_CI why no job can');
});

test('the check reports a feature that nothing turns on, and one the shard list no longer names', () => {
  const added = new Map(crates);
  const engine = crates.get('plur1bus-engine');
  added.set(engine.name, { ...engine, features: { ...engine.features, 'new-seam': [] } });
  assert.ok(unbuilt(added, groups, linuxFeatures).includes('plur1bus-engine/new-seam'));
  assert.ok(unbuilt(crates, groups, {}).includes('plur1bus-engine/testkit'));
});

test('a feature that no job turns on gates only the recorded targets', () => {
  for (const [pair, { reason, targets }] of Object.entries(NOT_IN_CI)) {
    const [name, feature] = pair.split('/');
    assert.ok(reason, pair);
    assert.deepEqual(crates.get(name).targets.filter(t => t.requires.includes(feature)).map(t => t.name).sort(),
      targets, pair);
  }
});

test('no test is compiled only while a CI feature is off', () => {
  for (const [shard, roots] of Object.entries(groups)) {
    const on = resolve(crates, roots, linuxFeatures[shard] ?? []);
    for (const name of roots) {
      let dir;
      try { dir = files(`${crates.get(name).dir}/tests`, file => file.endsWith('.rs')); } catch { continue; }
      for (const path of dir) {
        for (const [, feature] of read(path).matchAll(/\bnot\(\s*feature\s*=\s*"([^"]+)"/g)) {
          assert.ok(!on.get(name).has(feature), `${path}: not(feature = "${feature}") never builds in CI`);
        }
      }
    }
  }
});

test('the Linux shard passes its features to every Cargo test invocation of the packages', () => {
  const workflow = read('.github/workflows/rust-workspace-shard.yml');
  assert.match(workflow,
    /^      SHARD_FEATURES: \$\{\{ inputs\.os == 'ubuntu-24\.04' && matrix\.features \|\| '' \}\}$/m);
  const steps = workflow.split(/(?=^      - )/m);
  const passed = /\n {10}if \[ -n "\$SHARD_FEATURES" \]; then args\+=\(--features "\$SHARD_FEATURES"\); fi\n/;
  for (const name of ['Build Rust library tests', 'Build Rust tests and examples', 'Run Rust package tests']) {
    const step = steps.find(text => text.startsWith(`      - name: ${name}\n`));
    assert.match(step, passed, name);
  }
  for (const leg of rustShardMatrix().include) {
    assert.equal(leg.features, (linuxFeatures[leg.shard] ?? []).join(','), leg.shard);
  }
});

test('nothing that ships is built with a test feature', () => {
  // Manifests: a test feature is never a default, and only a dev-dependency may ask for it.
  const manifests = ['crates', 'apps/desktop', 'fuzz'].flatMap(dir => files(dir, file => file === 'Cargo.toml'))
    .filter(path => !path.startsWith('crates/vendor/'));
  assert.ok(manifests.length > crates.size);
  for (const path of manifests) {
    const item = crate(path);
    for (const feature of item.features.default ?? []) {
      assert.ok(!TEST_ONLY.includes(feature.split('/').at(-1)), `${path}: default turns on ${feature}`);
    }
    for (const dep of item.dependencies.filter(d => !d.dev)) {
      const shipped = dep.features.filter(f => TEST_ONLY.includes(f));
      assert.deepEqual(shipped, [], `${path}: ${dep.name} ships a test feature`);
    }
    for (const [feature, implied] of Object.entries(item.features)) {
      if (TEST_ONLY.includes(feature)) continue;
      assert.ok(!implied.some(i => i.includes('/') && TEST_ONLY.includes(i.split('/')[1])), `${path}: ${feature}`);
    }
  }
  // Build commands of workflows, images and release scripts.
  const sources = [
    ...files('.github/workflows', file => /\.ya?ml$/.test(file)),
    ...files('scripts/release', file => file.endsWith('.sh')),
    ...files('containers', file => file === 'Dockerfile'),
    ...files('apps/desktop/stub-image', file => file === 'Dockerfile'),
    'Dockerfile',
  ];
  let builds = 0;
  for (const path of sources) {
    for (const line of read(path).replace(/\\\r?\n\s*/g, ' ').split('\n')) {
      if (!/\bcargo(?:\s+\+\S+)?\s+(?:auditable\s+)?(?:build|zigbuild|rustc|install)\b/.test(line)) continue;
      builds += 1;
      assert.doesNotMatch(line, /--all-features|\btestkit\b|SHARD_FEATURES/, `${path}: ${line.trim()}`);
    }
  }
  assert.ok(builds >= 10, `the scan found only ${builds} build commands`);
});
