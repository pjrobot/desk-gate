#!/usr/bin/env bats
# The watcher's GPU-reset cooldown, fed by a stub journalctl.

bats_require_minimum_version 1.5.0
load helper

setup() {
    common_setup
    config 'DESK_GATE_SOURCES="192.0.2.10 192.0.2.11"' DESK_GATE_POLL_SECONDS=1 \
        DESK_GATE_MIN_MEM_AVAILABLE_MIB=1 DESK_GATE_MEM_RESUME_MARGIN_MIB=1 \
        DESK_GATE_GPU_RESET_COOLDOWN_MINUTES=30 DESK_GATE_HEARTBEAT_MINUTES=0
    echo "allow 0" >"$DESK_GATE_RUN/override"
}

@test "a burst of reset events makes one block, and status explains it" {
    export JOURNAL_MODE=storm EXPECTED_AMDGPU_EVENT="$BATS_TEST_TMPDIR/expected"
    "$GATE" watch >"$BATS_TEST_TMPDIR/watch.log" 2>&1 &
    pid=$!
    sleep 2.5
    run "$GATE" status
    kill -TERM "$pid"; wait "$pid" || true
    [[ "$output" == *"GPU reset at "*", cooling down until "* ]]
    [ "$(grep -c "clients blocked: GPU reset cooldown" "$BATS_TEST_TMPDIR/watch.log")" -eq 1 ]
    # The newest amdgpu event, not the later nouveau line.
    [ "$(cat "$DESK_GATE_RUN/gpu-reset-last-event")" = "$(cat "$EXPECTED_AMDGPU_EVENT")" ]
}

@test "without journald it warns once and honours the override" {
    export JOURNAL_MODE=fail
    echo "$(($(date +%s) - 1801))" >"$DESK_GATE_RUN/gpu-reset-last-event"
    watch_for "$BATS_TEST_TMPDIR/watch.log" 2.5
    log=$(cat "$BATS_TEST_TMPDIR/watch.log")
    [ "$(grep -c "warning: GPU reset journal reader unavailable" <<<"$log")" -eq 1 ]
    [[ "$log" != *"clients blocked: GPU reset cooldown"* ]]
    [[ "$log" == *"clients allowed: override"* ]]
}

@test "each separate journal outage warns again" {
    export JOURNAL_MODE=flap READER_COUNT="$BATS_TEST_TMPDIR/reader-count"
    watch_for "$BATS_TEST_TMPDIR/watch.log" 4.5
    [ "$(grep -c "warning: GPU reset journal reader unavailable" "$BATS_TEST_TMPDIR/watch.log")" -eq 2 ]
}
