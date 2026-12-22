#!/usr/bin/env bats
# The commands a person runs, and the watcher's state file that other tools read.

bats_require_minimum_version 1.5.0
load helper

setup() {
    common_setup
    config 'DESK_GATE_SOURCES="192.0.2.10"' DESK_GATE_POLL_SECONDS=1 DESK_GATE_HEARTBEAT_MINUTES=0
}

@test "--version prints the version" {
    run "$GATE" --version
    [ "$status" -eq 0 ]
    [[ "$output" =~ ^"desk-gate "[0-9]+\.[0-9]+\.[0-9]+$ ]]
}

@test "an unknown command prints usage and exits 2" {
    run "$GATE" frobnicate
    [ "$status" -eq 2 ]
    [[ "$output" == *"desk-gate status"* ]]
    [[ "$output" == *"DURATION"* ]]
}

@test "status says when the watcher isn't running" {
    export STUB_ACTIVE=3
    run "$GATE" status
    [ "$status" -eq 1 ]
    [[ "$output" == *"watcher not running; clients blocked"* ]]
}

@test "status reads the state file" {
    echo "blocked $(date +%s) session 2 in use" >"$DESK_GATE_RUN/state"
    run "$GATE" status
    [ "$status" -eq 0 ]
    [[ "$output" == "desk-gate: clients (192.0.2.10) blocked since "*" - session 2 in use" ]]
}

@test "allow with a duration writes an expiring override" {
    echo "blocked $(date +%s) session 2 in use" >"$DESK_GATE_RUN/state"
    run "$GATE" allow 2hours
    [ "$status" -eq 0 ]
    read -r mode expiry <"$DESK_GATE_RUN/override"
    [ "$mode" = allow ]
    [ "$expiry" -gt "$(($(date +%s) + 7000))" ]
}

@test "a duration date can't read is refused" {
    run "$GATE" block "not a duration"
    [ "$status" -eq 2 ]
    [ ! -e "$DESK_GATE_RUN/override" ]
}

@test "auto drops the override" {
    echo "block 0" >"$DESK_GATE_RUN/override"
    run "$GATE" auto
    [ ! -e "$DESK_GATE_RUN/override" ]
}

@test "watch refuses to run as root" {
    export STUB_UID=0
    run "$GATE" watch
    [ "$status" -eq 1 ]
    [[ "$output" == *"not root"* ]]
    [ ! -e "$DESK_GATE_RUN/pid" ]
}

# Other tools read the state file: its format is part of the interface.
@test "the state file is '<allowed|blocked> <since> <reason>'" {
    export STUB_SESSION=""
    watch_for "$BATS_TEST_TMPDIR/watch.log" 1.5
    # Stopping the watcher blocks and says so.
    read -r verdict _ reason <"$DESK_GATE_RUN/state"
    [ "$verdict" = blocked ] && [ "$reason" = "watcher stopped" ]
    grep -qx "clients allowed: no graphical session" "$BATS_TEST_TMPDIR/watch.log"
    grep -qx "clients blocked: watcher stopped" "$BATS_TEST_TMPDIR/watch.log"
}

@test "an allow override reads 'allowed <since> override' in the state file" {
    echo "allow 0" >"$DESK_GATE_RUN/override"
    "$GATE" watch >"$BATS_TEST_TMPDIR/watch.log" 2>&1 &
    pid=$!
    sleep 1.5
    state=$(cat "$DESK_GATE_RUN/state")
    kill -TERM "$pid"; wait "$pid" || true
    [[ "$state" =~ ^"allowed "[0-9]+" override"$ ]]
}
