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

# ELF FILE entries label following local symbols in the linked symbol table.
{
  printf 'symbol\tobject\tsection\ttype\tsize\n'
  readelf -Ws "$engine_elf" | awk '
    BEGIN { OFS = "\t" }
    FILENAME != "-" {
      if (match($0, /^[[:space:]]*\[[[:space:]]*[0-9]+\]/)) {
        index_text = substr($0, RSTART, RLENGTH)
        gsub(/[^0-9]/, "", index_text)
        count = split(substr($0, RLENGTH + 1), fields)
        if (count > 0 && fields[1] ~ /^[[:alnum:]_.+-]+$/ && fields[1] != "NULL") {
          section_names[index_text] = fields[1]
        }
      }
      next
    }
    $1 == "Symbol" && $2 == "table" {
      in_symtab = ($3 == "\047.symtab\047")
      object = "unknown"
      next
    }
    in_symtab && $1 ~ /^[0-9]+:$/ && $5 == "LOCAL" {
      if ($4 == "FILE") {
        object = "unknown"
        if ($7 == "ABS" && NF == 8) {
          basename = $8
          sub(/^.*\//, "", basename)
          sub(/^.*\\/, "", basename)
          if (basename ~ /^[[:alnum:]_.+-]+$/ && basename != "." && basename != "..") {
            object = basename
          }
        }
      } else if (NF == 8 && $8 ~ /^[[:alnum:]_$@.+-]+\.llvm\.[0-9]+$/) {
        section = ($7 in section_names) ? section_names[$7] : "unknown"
        print $8, object, section, $4, $3
      }
    }
  ' "$prefix.sections" - | sort
} > "$prefix.symbol-origins"
