# syntax=docker/dockerfile:1
#
# plur1bus-harness (M8, desktop D1 / spec §6.15): supervisor + core + the Rust CLI in one hardened image.
#
#   docker buildx build --secret id=engine_token,env=GH_ENGINE_READ_TOKEN -t plur1bus-harness .
#
# The engine (@cyb3rb1ade/plur1bus-memory) is a pinned git dependency; when its repository is private the build needs
# the read token as the BuildKit secret `engine_token`. It is mounted for the two RUNs that fetch dependencies only: it is
# never an ARG or ENV, never copied, never written into a layer. See docs/container.md.
#
# Base images are pinned by digest (glibc: LanceDB and onnxruntime prebuilds, spec §6.15.9). To bump one, resolve the
# digest of the multi-arch index (`docker buildx imagetools inspect <tag>`) and change tag and digest together.

# ---- 1. the Rust CLI and supervisor ----------------------------------------------------------------------------------
FROM rust:1.96.1-slim-bookworm@sha256:e18a79fc84dfcfc3ab5ba72290398a644c135c97eaa881447fddc354ee4701a3 AS rust-build
ARG SOURCE_DATE_EPOCH
ENV SOURCE_DATE_EPOCH=$SOURCE_DATE_EPOCH
WORKDIR /src
COPY . .
# The image digest pins the build toolchain. Remove the workspace toolchain file so the image
# build uses the installed compiler without fetching the workspace's development components.
# protobuf-src (Lance) builds its pinned compiler from source.
# hadolint ignore=DL3008
RUN apt-get update && apt-get install -y --no-install-recommends cmake g++ make \
    && rm -rf /var/lib/apt/lists/* \
    && test "${SOURCE_DATE_EPOCH}" -gt 0 && rm -f rust-toolchain.toml
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    cargo build --release --locked -p plur1bus -p plur1bus-tools -p plur1bus-engine \
    && install -D -m 0755 target/release/plur1bus /out/plur1bus \
    && install -D -m 0755 target/release/plur1bus-tools /out/plur1bus-tools \
    && install -D -m 0755 target/release/plur1bus-engine /out/plur1bus-engine \
    && touch -m -d "@${SOURCE_DATE_EPOCH}" /out/plur1bus /out/plur1bus-tools /out/plur1bus-engine

# ---- 2. the core: build, then `pnpm deploy` a self-contained production tree -----------------------------------------
FROM node:24.21.0-bookworm-slim@sha256:d6aa754f16b3197301076f047b5def2f02ea1dbbc2ca920407d46d7ec7f87b20 AS node-build
ENV CI=true GIT_TERMINAL_PROMPT=0
ARG DEBIAN_SNAPSHOT=20261001T000000Z
# Snapshot package metadata; changing this date is an explicit supply-chain update.
# Package versions are frozen by the signed Debian snapshot, rather than duplicated here.
# hadolint ignore=DL3008
RUN sed -i "s|http://deb.debian.org/debian-security|http://snapshot.debian.org/archive/debian-security/${DEBIAN_SNAPSHOT}|; s|http://deb.debian.org/debian|http://snapshot.debian.org/archive/debian/${DEBIAN_SNAPSHOT}|" /etc/apt/sources.list.d/debian.sources \
    && apt-get -o Acquire::Check-Valid-Until=false update \
    && apt-get -o Acquire::Retries=3 install -y --no-install-recommends ca-certificates git \
    && rm -rf /var/lib/apt/lists/* /var/log/apt/* /var/log/dpkg.log \
    && npm install --global --no-fund --no-audit pnpm@10.28.0
WORKDIR /src
COPY . .
# Match the candidate image's Linux architecture and stage only the verified CPU library.
RUN --mount=type=cache,target=/var/cache/plur1bus-ort,sharing=locked \
    node --use-env-proxy scripts/release/onnx-runtime.mjs --target-directory /var/cache/plur1bus-ort --output-directory /out/ort
# The lockfile records the engine's git repository as git@github.com:...; fetch it over https, with the read token when a
# secret is supplied. The token reaches git only through this RUN's environment.
# hadolint ignore=DL3003
RUN --mount=type=secret,id=engine_token,required=false \
    --mount=type=cache,target=/root/.local/share/pnpm/store,sharing=locked \
    set -eu; \
    base="https://github.com/"; \
    if [ -s /run/secrets/engine_token ]; then base="https://x-access-token:$(cat /run/secrets/engine_token)@github.com/"; fi; \
    export GIT_CONFIG_COUNT=3 \
      GIT_CONFIG_KEY_0="url.${base}.insteadOf" GIT_CONFIG_VALUE_0="https://github.com/" \
      GIT_CONFIG_KEY_1="url.${base}.insteadOf" GIT_CONFIG_VALUE_1="git@github.com:" \
      GIT_CONFIG_KEY_2="url.${base}.insteadOf" GIT_CONFIG_VALUE_2="ssh://git@github.com/"; \
    pnpm install --frozen-lockfile --filter "@plur1bus/core..." \
    && pnpm --filter "@plur1bus/core..." --if-present run gen \
    && pnpm --filter "@plur1bus/core..." run build
# hadolint ignore=DL3003
RUN --mount=type=secret,id=engine_token,required=false \
    --mount=type=cache,target=/root/.local/share/pnpm/store,sharing=locked \
    set -eu; \
    base="https://github.com/"; \
    if [ -s /run/secrets/engine_token ]; then base="https://x-access-token:$(cat /run/secrets/engine_token)@github.com/"; fi; \
    export GIT_CONFIG_COUNT=3 \
      GIT_CONFIG_KEY_0="url.${base}.insteadOf" GIT_CONFIG_VALUE_0="https://github.com/" \
      GIT_CONFIG_KEY_1="url.${base}.insteadOf" GIT_CONFIG_VALUE_1="git@github.com:" \
      GIT_CONFIG_KEY_2="url.${base}.insteadOf" GIT_CONFIG_VALUE_2="ssh://git@github.com/"; \
    pnpm --filter @plur1bus/core deploy --legacy --prod /out/core \
    && test -f /out/core/dist/core.js \
    && test -f /out/core/dist/import.js \
    && cd /out/core \
    && node --input-type=module -e "for (const m of ['@plur1bus/module-api','@plur1bus/rpc-schema','@plur1bus/config-schema']) await import(m)" \
    && rm -rf /out/core/src /out/core/test \
    # pnpm stamps these with the install time: they would make two builds of one commit differ
    # (The default isolated layout is deliberate: the hoisted linker picks which of two versions of typical/array-back
    # (command-line-args, via apache-arrow) lands at the top of node_modules differently from run to run, #149.)
    && find /out/core -maxdepth 2 \( -name .modules.yaml -o -name '.pnpm-workspace-state*' \) -delete

# ---- 3. runtime ------------------------------------------------------------------------------------------------------
FROM node:24.21.0-bookworm-slim@sha256:d6aa754f16b3197301076f047b5def2f02ea1dbbc2ca920407d46d7ec7f87b20 AS runtime
# useradd must see the fixed epoch before recording its date inside /etc/shadow.
ARG SOURCE_DATE_EPOCH
# The image runs the core and nothing installs packages at run time: no npm, corepack or yarn.
RUN rm -rf /usr/local/lib/node_modules/npm /usr/local/lib/node_modules/corepack \
      /usr/local/bin/npm /usr/local/bin/npx /usr/local/bin/corepack /opt/yarn-* /usr/local/bin/yarn /usr/local/bin/yarnpkg \
    && groupadd --system --gid 10001 plur1bus \
    && useradd --system --uid 10001 --gid 10001 --no-create-home --home-dir /state --shell /usr/sbin/nologin plur1bus \
    && expected_day=$((SOURCE_DATE_EPOCH / 86400)) \
    && if [ "$expected_day" -eq 0 ]; then expected_day=; fi \
    && test "$(getent shadow plur1bus | cut -d: -f3)" = "$expected_day" \
    && install -d -o 10001 -g 10001 -m 0700 /state /state/models
COPY --from=rust-build /out/plur1bus /usr/local/bin/plur1bus
COPY --from=rust-build /out/plur1bus-tools /usr/local/bin/plur1bus-tools
COPY --from=rust-build /out/plur1bus-engine /usr/local/bin/plur1bus-engine
COPY --from=node-build /out/ort/libonnxruntime.so.1 /usr/local/bin/libonnxruntime.so.1
COPY --from=node-build /out/core /opt/plur1bus/core
COPY containers/harness/healthcheck.mjs /opt/plur1bus/healthcheck.mjs
ENV PLUR1BUS_CONTAINER=1 \
    PLUR1BUS_HOME=/state \
    PLUR1BUS_CORE_JS=/opt/plur1bus/core/dist/core.js \
    PLUR1BUS_NODE=/usr/local/bin/node \
    NODE_ENV=production \
    TMPDIR=/tmp
# State (config, stores, LanceDB, run files, logs, installed modules) and the model cache live on volumes; the root file
# system can be read-only (docker run --read-only --tmpfs /tmp).
VOLUME ["/state"]
USER 10001:10001
WORKDIR /state
# Healthy when the supervisor answers and its core child is `ready`; the first start loads the engine, hence the grace.
HEALTHCHECK --interval=30s --timeout=10s --start-period=90s --retries=3 \
    CMD ["node", "/opt/plur1bus/healthcheck.mjs"]
STOPSIGNAL SIGTERM
ARG VCS_REF
ARG CREATED
RUN node -e 'if (!/^[0-9a-f]{40}$/.test(process.argv[1]) || Date.parse(process.argv[2]) !== Number(process.argv[3])*1000 || Number(process.argv[3]) <= 0) process.exit(64)' "$VCS_REF" "$CREATED" "$SOURCE_DATE_EPOCH"
LABEL org.opencontainers.image.revision="$VCS_REF" \
      org.opencontainers.image.created="$CREATED" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.title="plur1bus-harness" \
      org.opencontainers.image.description="PLUR1BUS harness: supervisor, core and CLI" \
      org.opencontainers.image.source="https://github.com/Cyb3rb1ade/PLUR1BUS-Harness"
COPY --chmod=0755 containers/harness/entrypoint.sh /opt/plur1bus/entrypoint.sh
ENTRYPOINT ["/opt/plur1bus/entrypoint.sh"]
