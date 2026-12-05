#!/bin/bash
# Keep the Cargo text stream and exit status while sampling the hosted macOS runner.
set -u

if [ "$#" -eq 0 ]; then
    printf '%s\n' 'usage: mac-cli-runner-observe.sh cargo test ...' >&2
    exit 64
fi

scratch=
observer_pid=
# ShellCheck does not follow the EXIT trap.
# shellcheck disable=SC2329
cleanup() {
    local status=$?
    exec 3>&- 4<&-
    if [ -n "$observer_pid" ]; then
        wait "$observer_pid" || printf '%s\n' 'mac-cli-observe: observer exited early' >&2
    fi
    if [ -n "$scratch" ]; then
        rm -f "$scratch/control" "$scratch/last-running" 2>/dev/null || :
        rmdir "$scratch" 2>/dev/null || :
    fi
    return "$status"
}
trap 'cleanup' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

run_without_observer() {
    printf '%s\n' 'mac-cli-observe: diagnostics unavailable' >&2
    "$@" 2>&1
    exit "$?"
}

observe_runner() {
    python3 -u - "$scratch" "$RUNNER_TEMP" 3<&0 2>/dev/null <<'PY'
import os
import re
import select
import subprocess
import sys
import time
from pathlib import Path

scratch = Path(sys.argv[1])
runner_temp = sys.argv[2]
interval_seconds = 60
notice_limit = 8
environment = dict(os.environ, LC_ALL="C")
target_name = re.compile(rb"[A-Za-z0-9_-]{1,48}")
vm_fields = {
    "Pages free": "vm_free_pages",
    "Pages active": "vm_active_pages",
    "Pages inactive": "vm_inactive_pages",
    "Pages speculative": "vm_speculative_pages",
    "Pages wired down": "vm_wired_pages",
    "Pages occupied by compressor": "vm_compressor_pages",
    "Swapins": "vm_swapins",
    "Swapouts": "vm_swapouts",
}


def read_metric(*command):
    try:
        result = subprocess.run(
            command,
            env=environment,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            errors="replace",
            timeout=2,
        )
        return result.stdout if result.returncode == 0 else ""
    except (OSError, subprocess.TimeoutExpired):
        return ""


def last_running():
    try:
        with (scratch / "last-running").open("rb") as marker:
            name = marker.read(49).rstrip(b"\n")
    except OSError:
        return "none"
    return name.decode("ascii") if target_name.fullmatch(name) else "none"


def process_metrics():
    # Total per-process RSS counts shared pages more than once.
    fields = read_metric("ps", "-axo", "rss=").split()
    rss = [int(field) for field in fields if re.fullmatch(r"[0-9]{1,15}", field)]
    if not rss:
        return ["host_processes=unavailable"]
    return [
        f"host_processes={len(rss)}",
        f"host_rss_sum_kib={sum(rss)}",
        f"host_rss_max_kib={max(rss)}",
    ]


def vm_metrics():
    counters = []
    for line in read_metric("vm_stat").splitlines():
        label, _, value = line.partition(":")
        match = re.fullmatch(r"[ \t]*([0-9]{1,15})\.?[ \t]*", value)
        if label in vm_fields and match:
            counters.append(f"{vm_fields[label]}={match[1]}")
    return counters or ["vm_stats=unavailable"]


def disk_metrics():
    for line in read_metric("df", "-kP", runner_temp).splitlines()[1:]:
        fields = line.split()
        if len(fields) >= 5 and re.fullmatch(r"[0-9]{1,15}", fields[3]):
            return [f"disk_available_kib={fields[3]}"]
    return ["disk_available_kib=unavailable"]


sample = 0
started = time.monotonic()
while True:
    sample += 1
    elapsed = int(time.monotonic() - started)
    metrics = process_metrics() + vm_metrics() + disk_metrics()
    report = " ".join(
        ["mac-cli-observe", f"sample={sample}", f"elapsed_s={elapsed}", f"last_running={last_running()}"]
        + metrics
    )
    sys.stdout.write(("::notice::" if sample <= notice_limit else "") + report + "\n")
    # The wrapper owns the only writer. End as soon as it closes the control FIFO.
    if select.select([3], [], [], interval_seconds)[0]:
        break
print(f"mac-cli-observe finished last_running={last_running()}", flush=True)
PY
}

forward_cargo_output() {
    local LC_ALL=C
    local line plain
    local cargo_running='^[[:blank:]]*Running[[:blank:]]+(unittests[[:blank:]]+src/|tests/)[^()]*[[:blank:]]+\((.*/)?([A-Za-z0-9_-]{1,48})-[0-9a-f]{16}\)[[:blank:]]*$'
    local ansi_style=$'\033\\[[0-9;]*m'

    while IFS= read -r line; do
        printf '%s\n' "$line"
        [[ $line == *Running* ]] || continue
        plain=$line
        while [[ $plain =~ $ansi_style ]]; do
            plain=${plain/"${BASH_REMATCH[0]}"/}
        done
        if [[ $plain =~ $cargo_running ]]; then
            { printf '%s\n' "${BASH_REMATCH[3]}" > "$scratch/last-running"; } 2>/dev/null || :
        fi
    done

    if [ -n "$line" ]; then
        printf '%s' "$line"
    fi
}

case "${RUNNER_TEMP:-}" in
    /*) ;;
    *) run_without_observer "$@" ;;
esac
command -v python3 >/dev/null 2>&1 || run_without_observer "$@"
scratch=$(mktemp -d "$RUNNER_TEMP/mac-cli-observe.XXXXXXXX" 2>/dev/null) || run_without_observer "$@"
mkfifo "$scratch/control" 2>/dev/null || run_without_observer "$@"

# Open the private control FIFO first. The reader inherits only the read end.
if ! { exec 3<>"$scratch/control" && exec 4<"$scratch/control"; } 2>/dev/null; then
    run_without_observer "$@"
fi
observe_runner <&4 3>&- 4<&- &
observer_pid=$!
exec 4<&-

# The sampler receives EOF through its private FIFO and cannot close the Cargo pipe.
"$@" 3>&- 2>&1 | forward_cargo_output 3>&-
cargo_status=${PIPESTATUS[0]}
exit "$cargo_status"
