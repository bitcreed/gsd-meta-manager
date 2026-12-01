#!/usr/bin/env bash
# Parallel stress for tests/launcher_bridge.rs (quick task 261201-aow).
#
# Usage: 261201-aow-stress.sh <label> <mode> <workers> <iterations> <test-binary>
#   mode target: only the_bridge_pumps_tcp_to_the_egress_socket (--exact)
#   mode file:   the whole file, all tests in one process (cross-test interference)
#
# Runs <workers> background loops, each running the binary <iterations> times under
# `timeout 60` (a hang is exit 124 and counts as a failure). Appends one tally line plus
# per-test and per-panic-signature counts to stress-results.txt next to this script.
set -u

if [ "$#" -ne 5 ]; then
    echo "usage: $0 <label> <mode> <workers> <iterations> <test-binary>" >&2
    exit 2
fi
label=$1
mode=$2
workers=$3
iters=$4
bin=$5

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
results="$here/stress-results.txt"
target=the_bridge_pumps_tcp_to_the_egress_socket

case "$mode" in
target) args=("$target" --exact) ;;
file) args=() ;;
*)
    echo "unknown mode: $mode" >&2
    exit 2
    ;;
esac

logdir=$(mktemp -d)

loop() {
    local w=$1 i rc
    for ((i = 0; i < iters; i++)); do
        timeout 60 "$bin" "${args[@]}" >"$logdir/w${w}-i${i}.log" 2>&1
        rc=$?
        if [ "$rc" -ne 0 ]; then
            echo "$rc" >"$logdir/w${w}-i${i}.rc"
        fi
    done
}

for ((w = 0; w < workers; w++)); do
    loop "$w" &
done
wait

runs=$((workers * iters))
failed=$(find "$logdir" -name '*.rc' | wc -l)
timeouts=$(grep -l '^124$' "$logdir"/*.rc 2>/dev/null | wc -l)
tfail=$(grep -l "^test $target \.\.\. FAILED" "$logdir"/*.log 2>/dev/null | wc -l)

tree=$(git rev-parse --short HEAD)
if ! git diff --quiet HEAD -- tests src; then
    tree="${tree}-dirty"
fi
load=$(cut -d' ' -f1 /proc/loadavg)

{
    echo "$label mode=$mode workers=$workers iters=$iters runs=$runs failed_runs=$failed target_failures=$tfail timeouts=$timeouts tree=$tree nproc=$(nproc) load=$load date=$(date -Is)"
    echo "  failed tests:"
    cat "$logdir"/*.log 2>/dev/null | grep -E '^test .* \.\.\. FAILED' | sort | uniq -c | sed 's/^/    /'
    echo "  panic signatures:"
    # The location line is `thread '<name>' (<tid>) panicked at tests/launcher_bridge.rs:L:C:`
    # and the message follows on the next line.
    for f in "$logdir"/*.log; do
        grep -A1 'panicked at tests/launcher_bridge.rs' "$f" 2>/dev/null |
            grep -v '^--$' |
            sed -E "s/^thread '[^']*' (\([0-9]+\) )?//" |
            paste -d" " - - 2>/dev/null
    done | sed -E 's/[0-9]{4,5}/N/g' | sort | uniq -c | sort -rn | sed 's/^/    /'
} >>"$results"

tail -n +1 "$results" | grep -E "^$label mode=$mode " | tail -n 1
echo "logs: $logdir"
exit 0
