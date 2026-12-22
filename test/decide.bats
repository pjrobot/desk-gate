#!/usr/bin/env bats
# What the watcher decides from the session, memory, GPU resets and overrides.

bats_require_minimum_version 1.5.0
load helper

setup() { common_setup; }

@test "an active, unlocked session that isn't idle blocks" {
    decide
    [ "$output" = "block session 2 in use" ]
}

@test "no graphical session allows" {
    export STUB_SESSION=""
    decide
    [ "$output" = "allow no graphical session" ]
}

@test "a locked session allows" {
    export STUB_PROPS="Active=yes LockedHint=yes"
    decide
    [ "$output" = "allow session locked" ]
}

@test "a session switched away from allows" {
    export STUB_PROPS="Active=no LockedHint=no"
    decide
    [ "$output" = "allow session 2 not in the foreground" ]
}

@test "the idle flag allows" {
    config DESK_GATE_IDLE_MINUTES=7
    touch "$DESK_GATE_RUN/idle"
    decide
    [ "$output" = "allow idle for 7+ min" ]
}

@test "an allow override wins over a session in use" {
    echo "allow 0" >"$DESK_GATE_RUN/override"
    decide
    [ "$output" = "allow override" ]
}

@test "a block override wins over a locked session, and says until when" {
    export STUB_PROPS="Active=yes LockedHint=yes"
    echo "block $(($(date +%s) + 3600))" >"$DESK_GATE_RUN/override"
    decide
    [[ "$output" =~ ^"block override until "[0-9]{2}:[0-9]{2}$ ]]
}

@test "an expired override is removed and the session decides" {
    echo "allow $(($(date +%s) - 1))" >"$DESK_GATE_RUN/override"
    run --separate-stderr bash -c '. "$1"; decide 0' _ "$GATE"
    [ "$output" = "block session 2 in use" ]
    [ "$stderr" = "override 'allow' expired" ]
    [ ! -e "$DESK_GATE_RUN/override" ]
}

@test "available memory under the floor blocks, even with an allow override" {
    config DESK_GATE_MIN_MEM_AVAILABLE_MIB=8192
    meminfo_mib 8000
    echo "allow 0" >"$DESK_GATE_RUN/override"
    decide
    [ "$output" = "block available memory below 8192 MiB" ]
}

@test "after a memory block, the gate stays shut until the floor plus the margin" {
    config DESK_GATE_MIN_MEM_AVAILABLE_MIB=8192 DESK_GATE_MEM_RESUME_MARGIN_MIB=2048
    export STUB_SESSION=""
    meminfo_mib 10000
    decide 1
    [ "$output" = "block available memory below 8192 MiB" ]
    decide 0
    [ "$output" = "allow no graphical session" ]
    meminfo_mib 10241
    decide 1
    [ "$output" = "allow no graphical session" ]
}

@test "unreadable memory fails closed" {
    rm "$DESK_GATE_MEMINFO"
    export STUB_SESSION=""
    decide
    [ "$output" = "block unable to read available memory" ]
}

@test "a recent GPU reset blocks, even with an allow override" {
    echo "$(($(date +%s) - 60)).5" >"$DESK_GATE_RUN/gpu-reset-last-event"
    echo "allow 0" >"$DESK_GATE_RUN/override"
    decide
    [ "$output" = "block GPU reset cooldown" ]
}

@test "a GPU reset older than the cooldown is ignored" {
    config DESK_GATE_GPU_RESET_COOLDOWN_MINUTES=1
    echo "$(($(date +%s) - 61))" >"$DESK_GATE_RUN/gpu-reset-last-event"
    export STUB_SESSION=""
    decide
    [ "$output" = "allow no graphical session" ]
}

@test "only amdgpu reset lines count, and only a newer one moves the cooldown" {
    run bash -c '
        . "$1"
        record_gpu_reset "100.5 kernel: nouveau ring gfx timeout"
        [ ! -e "$GPU_RESET_STATE" ] || exit 10
        record_gpu_reset "200.5 kernel: amdgpu: ring gfx_0.0.0 timeout"
        record_gpu_reset "150.0 kernel: amdgpu: GPU reset begin!"
        record_gpu_reset "300.0 kernel: amdgpu: something harmless"
        cat "$GPU_RESET_STATE"' _ "$GATE"
    [ "$status" -eq 0 ]
    [ "$output" = "200.5" ]
}
