# Shared setup: a private config, runtime dir and stub log per test, with the
# stubs in test/stub first on PATH.
# shellcheck shell=bash

GATE="$BATS_TEST_DIRNAME/../desk-gate"

common_setup() {
    export PATH="$BATS_TEST_DIRNAME/stub:$PATH"
    export STUB_LOG="$BATS_TEST_TMPDIR/log"
    export DESK_GATE_RUN="$BATS_TEST_TMPDIR/run"
    export DESK_GATE_CONFIG="$BATS_TEST_TMPDIR/desk-gate.conf"
    export DESK_GATE_MEMINFO="$BATS_TEST_TMPDIR/meminfo"
    export XDG_RUNTIME_DIR="$BATS_TEST_TMPDIR"
    mkdir -p "$STUB_LOG" "$DESK_GATE_RUN"
    : >"$DESK_GATE_CONFIG"
    meminfo_mib 32768
    unset STUB_SESSION STUB_PROPS STUB_USERS STUB_UID STUB_ACTIVE JOURNAL_MODE
}

config() { printf '%s\n' "$@" >>"$DESK_GATE_CONFIG"; }

meminfo_mib() { printf 'MemTotal: 50000000 kB\nMemAvailable: %d kB\n' "$(($1 * 1024))" >"$DESK_GATE_MEMINFO"; }

# What the watcher would decide now: "allow <reason>" or "block <reason>".
# $1 is whether the previous verdict was a low-memory block.
decide() { run bash -c '. "$1"; decide "$2"' _ "$GATE" "${1:-0}"; }

# Starts the watcher in the background, logging to $1, and stops it after $2
# seconds.
watch_for() {
    local log=$1 seconds=$2 pid
    "$GATE" watch >"$log" 2>&1 &
    pid=$!
    sleep "$seconds"
    kill -TERM "$pid" 2>/dev/null || true
    wait "$pid" || true
}
