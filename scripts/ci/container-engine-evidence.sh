#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C

image="$1"
prefix="$2"
scratch="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/plur1bus-engine.XXXXXX")"
trap 'rm -rf -- "$scratch"' EXIT
engine_elf="$scratch/engine"

docker run --rm --entrypoint cat "$image" /usr/local/bin/plur1bus-engine > "$engine_elf"
readelf -SW "$engine_elf" > "$prefix.sections"
readelf -n "$engine_elf" > "$prefix.notes"
# Addresses shift after a size difference, so retain symbol names, kinds and sizes.
nm --defined-only --print-size --format=posix "$engine_elf" \
  | awk 'NF >= 4 { print $1, $2, $4 }' \
  | sort > "$prefix.symbol-sizes"

(
  cd -- "$scratch"
  objcopy --dump-section .text=.text --dump-section .rodata=.rodata engine engine-copy
  sha256sum .text .rodata
) > "$prefix.section-hashes"
