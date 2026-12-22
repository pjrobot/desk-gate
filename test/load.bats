#!/usr/bin/env bats
# The firewall table: who is gated, on which ports, and how it is opened.

bats_require_minimum_version 1.5.0
load helper

setup() {
    common_setup
    export STUB_USERS="ci-runner:947"
    config 'DESK_GATE_SOURCES="192.0.2.10"'
}

@test "load gates existing users by uid and skips missing ones" {
    config 'DESK_GATE_USERS="ci-runner nosuchuser"'
    run "$GATE" load
    [ "$status" -eq 0 ]
    rules=$(cat "$STUB_LOG/nft")
    [[ "$rules" == *"elements = { 947 }"* ]]
    [[ "$rules" != *nosuchuser* ]]
    [[ "$rules" == *"tcp dport 11434 meta skuid @gated_uids meta skuid != @open_uids ct state new reject"* ]]
    [[ "$rules" == *"elements = { 192.0.2.10 }"* ]]
}

@test "load without users leaves the uid set empty" {
    run "$GATE" load
    [ "$status" -eq 0 ]
    rules=$(cat "$STUB_LOG/nft")
    [[ "$rules" == *"set gated_uids"* ]]
    [[ "$rules" != *947* ]]
}

@test "load gates every listed port" {
    config 'DESK_GATE_USERS="ci-runner"' 'DESK_GATE_PORTS="11434 3003"'
    run "$GATE" load
    [ "$status" -eq 0 ]
    rules=$(cat "$STUB_LOG/nft")
    [[ "$rules" == *"tcp dport { 11434,3003 } ip saddr @gated"* ]]
    [[ "$rules" == *"tcp dport { 11434,3003 } meta skuid @gated_uids"* ]]
}

@test "load replaces the table whole, so a restart starts blocked" {
    run "$GATE" load
    rules=$(cat "$STUB_LOG/nft")
    [[ "$rules" == *"delete table inet desk_gate"* ]]
    [[ "$rules" == *"set open {"* ]]
    [[ "$rules" != *"elements = { 192.0.2.10 timeout"* ]]
}

@test "close flushes both open sets" {
    run "$GATE" close
    [ "$status" -eq 0 ]
    rules=$(cat "$STUB_LOG/nft")
    [[ "$rules" == *"flush set inet desk_gate open"$'\n'* ]]
    [[ "$rules" == *"flush set inet desk_gate open_uids"* ]]
}

@test "opening re-adds every client with a fresh timeout in one batch" {
    config 'DESK_GATE_USERS="ci-runner"' 'DESK_GATE_OPEN_TTL=45'
    run bash -c '. "$1"; open_gate' _ "$GATE"
    [ "$status" -eq 0 ]
    [ "$(grep -c '^nft -f -' "$STUB_LOG/nft")" -eq 1 ]
    grep -qx 'add element inet desk_gate open { 192.0.2.10 timeout 45s }' "$STUB_LOG/nft"
    grep -qx 'delete element inet desk_gate open { 192.0.2.10 }' "$STUB_LOG/nft"
    grep -qx 'add element inet desk_gate open_uids { 947 timeout 45s }' "$STUB_LOG/nft"
}
