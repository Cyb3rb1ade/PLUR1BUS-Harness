#!/usr/bin/env bash
# Compare the ordinary and one-CGU root images on the same hosted runner.
set -euo pipefail

candidate_image="${1:?usage: container-lance-runtime-compare.sh <candidate-image>}"
scratch="$(mktemp -d "${RUNNER_TEMP:?RUNNER_TEMP must name the hosted runner temp directory}/plur1bus-lance-runtime.XXXXXXXX")"
reference_dockerfile="$scratch/Dockerfile"
trap 'rm -f -- "$reference_dockerfile"; rmdir -- "$scratch"' EXIT

# Keep the checkout as the build context. Remove exactly the one experiment flag.
override=" --config 'profile.release.package.lance-index.codegen-units=1'"
if ! awk -v flag="$override" '
    {
        line = $0
        while ((start = index(line, flag)) != 0) {
            count++
            line = substr(line, 1, start - 1) substr(line, start + length(flag))
            if ($0 !~ /^    cargo build --release --locked -p plur1bus -p plur1bus-engine /) invalid = 1
        }
        print line
    }
    END { if (count != 1 || invalid) exit 1 }
' Dockerfile > "$reference_dockerfile"; then
    echo "Expected exactly one lance-index codegen-units override in the root Cargo build command" >&2
    exit 1
fi

export SOURCE_DATE_EPOCH
SOURCE_DATE_EPOCH="$(git log -1 --format=%ct)"
reference_image="plur1bus-harness:lance-baseline-${scratch##*.}"
if docker image inspect "$reference_image" >/dev/null 2>&1; then
    echo "Diagnostic image name already exists: $reference_image" >&2
    exit 1
fi

build_start=$SECONDS
docker buildx build \
    --file "$reference_dockerfile" \
    --secret id=engine_token,env=GH_ENGINE_READ_TOKEN \
    --build-arg SOURCE_DATE_EPOCH="$SOURCE_DATE_EPOCH" \
    --output "type=docker,name=${reference_image},rewrite-timestamp=true" \
    --provenance=false --sbom=false \
    .
printf 'Baseline build wall time: %s s\n' "$((SECONDS - build_start))"

probe_runtime() {
    local arm="$1" image="$2" started="$SECONDS" status=0
    printf '\n%s image\n' "$arm"
    docker image inspect --format '{{.Os}}/{{.Architecture}}, {{.Size}} raw bytes' "$image" || return
    docker run --rm --init --pull=never --network none --no-healthcheck --read-only \
        --tmpfs /tmp:rw,size=64m,mode=0700,uid=10001,gid=10001,noexec,nosuid,nodev \
        --user 10001:10001 --cap-drop ALL --security-opt no-new-privileges:true \
        --pids-limit 1024 --memory 3g --stop-timeout 150 --workdir /tmp \
        --mount "type=bind,source=$PWD/tests/system,target=/tests/system,readonly" \
        --env PLUR1BUS_BIN=/usr/local/bin/plur1bus \
        --env PLUR1BUS_ENGINE_BIN=/usr/local/bin/plur1bus-engine \
        --env PLUR1BUS_CORE_JS=/opt/plur1bus/core/dist/core.js \
        --env PLUR1BUS_ENGINE_IMPL=rust \
        --env PLUR1BUS_REAL_MODELS=0 \
        --env PLUR1BUS_CI_RECALL_HARD_MS=3000 \
        --entrypoint /bin/sh "$image" -ec '
            stat -c "Engine bytes: %s" "$PLUR1BUS_ENGINE_BIN"
            exec /usr/local/bin/node --experimental-strip-types --test --test-timeout=120000 \
                /tests/system/two-session-recall.test.ts
        ' || status=$?
    printf '%s probe wall time: %s s (exit %s)\n' "$arm" "$((SECONDS - started))" "$status"
    return "$status"
}

status=0
probe_runtime Baseline "$reference_image" || status=1
probe_runtime Candidate "$candidate_image" || status=1
exit "$status"
