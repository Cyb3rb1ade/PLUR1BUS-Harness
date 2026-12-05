#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C

image="$1"
prefix="$2"
scratch="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/plur1bus-engine.XXXXXX")"
trap 'rm -rf -- "$scratch"' EXIT
engine_elf="$scratch/engine"

docker run --rm --entrypoint cat "$image" /usr/local/bin/plur1bus-engine > "$engine_elf"
readelf -SWl "$engine_elf" > "$prefix.sections"
readelf -n "$engine_elf" > "$prefix.notes"
# Addresses shift after a size difference, so retain symbol names, kinds and sizes.
nm --defined-only --print-size --format=posix "$engine_elf" \
  | awk 'NF >= 4 { print $1, $2, $4 }' \
  | sort > "$prefix.symbol-sizes"

# The wide section table lists raw hexadecimal offsets and lengths in the file.
# Retain NOBITS sizes in the headers without hashing unrelated bytes at their offsets.
awk '
  /^[[:space:]]*\[[[:space:]]*[0-9]+\]/ {
    sub(/^[[:space:]]*\[[[:space:]]*[0-9]+\][[:space:]]+/, "")
    if ($1 == "NULL" || $2 == "NULL" || $2 == "NOBITS") next
    if ($4 !~ /^[[:xdigit:]]+$/ || $5 !~ /^[[:xdigit:]]+$/) exit 1
    print $1, $4, $5
    found = 1
  }
  END { if (!found) exit 1 }
' "$prefix.sections" > "$scratch/file-sections"

file_size=$(wc -c < "$engine_elf")
while read -r name offset size; do
  offset=$((16#$offset))
  size=$((16#$size))
  if ((offset < 0 || size < 0 || offset > file_size || size > file_size - offset)); then
    printf 'Engine ELF section %s exceeds the file length\n' "$name" >&2
    exit 1
  fi
  hash=$(dd if="$engine_elf" bs=1M iflag=skip_bytes,count_bytes skip="$offset" count="$size" status=none | sha256sum)
  printf '%s  %s\n' "${hash%% *}" "$name"
done < "$scratch/file-sections" > "$prefix.section-hashes"
