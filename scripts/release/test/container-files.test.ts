// M8 container image: static invariants of the Dockerfile, .dockerignore and deploy/compose.yaml (desktop spec
// §6.15.7/§6.15.9/§6.15.11, DS18, DS19). The build and the smoke test themselves run in .github/workflows/container.yml.
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { spawnSync } from "node:child_process";

const ROOT = resolve(import.meta.dirname, "..", "..", "..");
const read = (p: string): string => readFileSync(resolve(ROOT, p), "utf8");
// Dockerfile with line continuations joined and comments dropped, one instruction per entry.
const instructions = (src: string): string[] =>
  src.replace(/\\\r?\n/g, " ").split(/\r?\n/).map((l) => l.trim()).filter((l) => l !== "" && !l.startsWith("#"));

describe("Dockerfile", () => {
  const dockerfile = read("Dockerfile").replace(/\r\n/g, "\n");
  const lines = instructions(dockerfile);
  const froms = lines.filter((l) => /^FROM\s/i.test(l));

  it("has the three stages and pins every external base image by digest", () => {
    assert.equal(froms.length, 3, froms.join("\n"));
    for (const f of froms) {
      const ref = f.split(/\s+/)[1] ?? "";
      assert.match(ref, /@sha256:[0-9a-f]{64}$/, `unpinned base image: ${f}`);
    }
  });

  it("runs as the non-root user 10001:10001", () => {
    const users = lines.filter((l) => /^USER\s/i.test(l));
    assert.equal(users.at(-1), "USER 10001:10001");
  });

  it("marks container mode and keeps state under /var/lib/plur1bus", () => {
    assert.match(dockerfile, /PLUR1BUS_CONTAINER=1/);
    assert.match(dockerfile, /PLUR1BUS_HOME=\/var\/lib\/plur1bus/);
    assert.match(dockerfile, /VOLUME\s+\[?"?\/var\/lib\/plur1bus/);
  });

  it("has a HEALTHCHECK that is not the shell form of a bare exit", () => {
    const hc = lines.find((l) => /^HEALTHCHECK\s/i.test(l));
    assert.ok(hc, "no HEALTHCHECK");
    assert.match(hc, /healthcheck\.mjs/);
  });

  it("puts no secret in an ARG, ENV or COPY, and reads the engine token only from a build secret mount", () => {
    for (const l of lines.filter((x) => /^(ARG|ENV|COPY|ADD)\s/i.test(x))) {
      assert.doesNotMatch(l, /token|secret|password|passwd|credential|\.npmrc|\.netrc|id_rsa|\.pem|\.env\b/i, l);
    }
    assert.match(dockerfile, /--mount=type=secret,id=engine_token,required=false/);
    // never echo the token
    assert.doesNotMatch(dockerfile, /echo[^\n]*engine_token/);
  });

  it("builds the Rust binary locked and installs Node dependencies from the frozen lockfile", () => {
    assert.match(dockerfile, /cargo build --release --locked -p plur1bus/);
    assert.match(dockerfile, /pnpm install --frozen-lockfile/);
  });

  it("sets lance-index codegen-units only for amd64 builds", () => {
    const rust = dockerfile.split(" AS rust-build\n")[1]?.split("\nFROM ")[0];
    assert.ok(rust, "missing Rust build stage");
    assert.match(rust, /^ARG TARGETARCH$/m);
    const build = instructions(rust).find((line) => line.includes("cargo build --release --locked"));
    assert.ok(build, "missing Cargo build command");
    assert.match(build, /set --\s+&& if \[ "\$TARGETARCH" = amd64 \]; then\s+set -- --config 'profile\.release\.package\.lance-index\.codegen-units=1';\s+fi\s+&& cargo build --release --locked -p plur1bus -p plur1bus-engine "\$@"/);
    assert.equal(dockerfile.match(/profile\.release\.package\.lance-index\.codegen-units/g)?.length, 1);
  });

  it("pins package metadata in both build stages before installing dependencies", () => {
    const firstStage = lines.findIndex((line) => /^FROM\s/i.test(line));
    const global = lines.slice(0, firstStage);
    assert.ok(global.some((line) => /^ARG DEBIAN_SNAPSHOT=\d{8}T\d{6}Z$/.test(line)));
    for (const stage of ["rust-build", "node-build"]) {
      const start = lines.findIndex((line) => line.endsWith(`AS ${stage}`) && /^FROM\s/i.test(line));
      const end = lines.findIndex((line, index) => index > start && /^FROM\s/i.test(line));
      assert.ok(start >= 0 && end > start, `${stage}: stage bounds`);
      const commands = lines.slice(start + 1, end);
      const installs = commands.filter((line) => /^RUN\s/i.test(line) && /\bapt-get.*\binstall\b/.test(line));
      assert.equal(installs.length, 1, `${stage}: package installations`);
      assert.ok(commands.slice(0, commands.indexOf(installs[0])).includes("ARG DEBIAN_SNAPSHOT"), `${stage}: snapshot scope`);
      assert.match(installs[0], /snapshot\.debian\.org\/archive\/debian-security\/\$\{DEBIAN_SNAPSHOT\}/);
      assert.match(installs[0], /snapshot\.debian\.org\/archive\/debian\/\$\{DEBIAN_SNAPSHOT\}/);
      assert.match(installs[0], /debian\.sources .*&& apt-get -o Acquire::Check-Valid-Until=false update .*&& apt-get .*install/);
    }
  });

  it("builds the Lance distance table for a fixed x86 target and checks the required CPU features", () => {
    const cargo = read("Cargo.toml");
    const localPatches = cargo.match(/^lance-linalg\s*=\s*\{\s*path\s*=\s*"vendor\/lance-linalg"\s*\}$/gm);
    assert.equal(localPatches?.length, 2, "registry and Lance Git source must use the same package");
    const build = read("vendor/lance-linalg/build.rs");
    const flags = build.match(/build_dist_table_with_flags\(\s*"avx512"\s*,\s*&\[([^\]]+)\]/)?.[1];
    assert.ok(flags, "distance-table compiler flags are missing");
    assert.match(flags, /"-march=x86-64"/);
    assert.match(flags, /"-mtune=generic"/);
    assert.match(flags, /"-mavx512bw"/);
    assert.doesNotMatch(flags, /-march=native/);
    assert.match(build, /else\s*\{\s*println!\("cargo:rustc-cfg=kernel_support=\\"avx512_dist_table\\""\)/);
    const dispatch = read("vendor/lance-linalg/src/simd/dist_table.rs");
    assert.match(dispatch, /#\[cfg\(all\(kernel_support = "avx512_dist_table", target_arch = "x86_64"\)\)\]\s*SimdSupport::Avx512 \| SimdSupport::Avx512FP16\s+if is_x86_feature_detected!\("avx512bw"\)\s*&&\s*is_x86_feature_detected!\("avx2"\)\s*&&\s*is_x86_feature_detected!\("fma"\)\s*=>/);
    assert.match(dispatch, /#\[cfg\(all\(kernel_support = "avx512_dist_table", target_arch = "x86_64"\)\)\]\s*pub fn sum_4bit_dist_table_32bytes_batch_avx512\(/);
  });

  it("normalizes the Rust binary timestamp to SOURCE_DATE_EPOCH", () => {
    const rustStart = lines.findIndex((line) => /^FROM\s.*\sAS rust-build$/i.test(line));
    assert.ok(rustStart >= 0, "Rust stage is missing");
    const rust = lines.slice(rustStart + 1, lines.findIndex((line, i) => i > rustStart && /^FROM\s/i.test(line))).join("\n");
    assert.match(rust, /^ARG SOURCE_DATE_EPOCH=0$/m);
    assert.match(rust, /touch -m -d "@\$\{SOURCE_DATE_EPOCH\}" \/out\/plur1bus/);
  });

  it("passes the source epoch to runtime account creation, independently of the Rust stage", () => {
    for (const file of ["Dockerfile", "containers/harness/Dockerfile"]) {
      const all = instructions(read(file));
      const runtimeStart = all.findIndex((line) => /^FROM\s.*\sAS runtime$/i.test(line));
      assert.ok(runtimeStart >= 0, `${file}: runtime stage is missing`);
      const nextStage = all.findIndex((line, i) => i > runtimeStart && /^FROM\s/i.test(line));
      const runtime = all.slice(runtimeStart + 1, nextStage < 0 ? undefined : nextStage);
      const accountCreation = runtime.findIndex((line) => /^RUN\s/i.test(line) && /\buseradd\b/.test(line));
      assert.ok(accountCreation >= 0, `${file}: runtime account creation is missing`);
      assert.ok(runtime.slice(0, accountCreation).some((line) => /^ARG SOURCE_DATE_EPOCH(?:=0)?$/.test(line)),
        `${file}: runtime useradd must receive SOURCE_DATE_EPOCH; rewriting file timestamps does not normalize /etc/shadow contents`);
    }
  });

  it("rejects a wall-clock day in the built account, including builds with the default epoch", () => {
    for (const file of ["Dockerfile", "containers/harness/Dockerfile"]) {
      const creation = instructions(read(file)).find((line) => /^RUN\s/i.test(line) && /\buseradd\b/.test(line));
      const check = creation?.match(/&& (expected_day=.*?)\s*&& install -d/)?.[1];
      assert.ok(check, `${file}: built account date check is missing`);
      for (const [epoch, day, status] of [[1728000000, "20000", 0], [1728000000, "20001", 1], [0, "", 0], [0, "20001", 1]] as const) {
        // Only the assertion fragment runs; account creation is never executed on the test host.
        const result = spawnSync("sh", ["-c", `getent() { printf 'plur1bus:!:%s::::::\\n' "$ACCOUNT_DAY"; }; ${check}`], {
          encoding: "utf8", env: { ...process.env, SOURCE_DATE_EPOCH: String(epoch), ACCOUNT_DAY: day },
        });
        assert.equal(result.status, status, `${file}: epoch=${epoch} day=${day}; ${result.stderr}`);
      }
    }
  });

  it("copies the Rust engine and verified ONNX Runtime into both images", () => {
    for (const file of ["Dockerfile", "containers/harness/Dockerfile"]) {
      const source = read(file);
      assert.match(source, /node --use-env-proxy scripts\/release\/onnx-runtime\.mjs/);
      assert.ok(instructions(source).includes("COPY --from=rust-build /out/plur1bus-engine /usr/local/bin/plur1bus-engine"));
      assert.ok(instructions(source).includes("COPY --from=node-build /out/ort/libonnxruntime.so.1 /usr/local/bin/libonnxruntime.so.1"));
    }
  });

  it("has a clean entrypoint", () => {
    const ep = lines.find((l) => /^ENTRYPOINT\s/i.test(l));
    assert.ok(ep);
    assert.match(ep, /^ENTRYPOINT \[".*plur1bus".*"supervise"\]$/);
  });
});

describe(".dockerignore", () => {
  const ignore = read(".dockerignore").split(/\r?\n/).map((l) => l.trim());
  it("keeps VCS data, build output, dependencies and secret-looking files out of the context", () => {
    for (const must of [".git", "target", "**/node_modules", "**/dist", ".env", "**/*.pem", "**/.npmrc", "**/.netrc"]) {
      assert.ok(ignore.includes(must), `.dockerignore lacks ${must}`);
    }
  });
  it("keeps the tracked root .npmrc (the frozen install needs auto-install-peers=false)", () => {
    assert.ok(ignore.includes("!/.npmrc"));
    assert.ok(ignore.indexOf("!/.npmrc") > ignore.indexOf("**/.npmrc"));
  });
});

describe("deploy/compose.yaml", () => {
  const compose = read("deploy/compose.yaml");
  it("hardens the harness service (spec §6.15.11)", () => {
    for (const re of [
      /^\s+read_only:\s*true/m,
      /^\s+restart:\s*unless-stopped/m,
      /^\s+stop_grace_period:\s*150s/m,
      /^\s+user:\s*"10001:10001"/m,
      /^\s+init:\s*true/m,
      /no-new-privileges:true/,
      /cap_drop:\s*\n\s+- ALL/,
      /^\s+healthcheck:/m,
      /plur1bus-state:\/var\/lib\/plur1bus/,
      /plur1bus-models:\/var\/lib\/plur1bus\/models/,
    ]) {
      assert.match(compose, re);
    }
  });
  it("grants nothing it must not: no privileged, host network, runtime socket or published port", () => {
    assert.doesNotMatch(compose, /privileged:\s*true|network_mode:\s*"?host|docker\.sock|\bcap_add:|^\s+ports:/m);
  });
  it("references the image by a digest-able variable, never :latest", () => {
    assert.doesNotMatch(compose, /:latest/);
    assert.match(compose, /image:\s*\$\{PLUR1BUS_IMAGE:-/);
  });
});
