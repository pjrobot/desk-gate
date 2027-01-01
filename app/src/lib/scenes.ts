/**
 * Looks at the gate for every state the window has, with invented values. The unit tests
 * describe each one, and the mocked backend serves them to a browser for the screenshots.
 */

import candidates from "../../fixtures/candidates.json" with { type: "json" };
import report from "../../fixtures/check.json" with { type: "json" };
import type {
  AppState,
  Change,
  CheckReport,
  ClientCandidates,
  DaemonSettings,
  Gate,
  Names,
  PortCandidate,
  Status,
} from "./protocol.ts";

/** Mon 21 Dec 2026, 18:20 UTC. */
export const NOW = 1_797_877_200;

const SOCKET = "/run/desk-gate/desk-gate.sock";

function status(
  verdict: "allowed" | "blocked",
  reason: string,
  more: Partial<Status> = {},
): Status {
  return {
    verdict,
    since: NOW - 12 * 60,
    reason,
    clients: "192.0.2.10 2001:db8::10 ci-runner",
    ...more,
  };
}

/** The gate as the shell would send it. The status line is the CLI's, in UTC. */
function gate(of: Status, gpuDetail: string | null = null): Extract<Gate, { kind: "status" }> {
  return {
    kind: "status",
    status: of,
    statusLine: `desk-gate: clients (${of.clients}) ${of.verdict} since Mon 18:08 - ${of.reason}`,
    gpuDetail,
  };
}

const NOT_RUNNING =
  "desk-gate: watcher not running; clients blocked (if the table is loaded: sudo nft list table inet desk_gate)";

export const GATES = {
  in_use: gate(status("blocked", "session 3 in use")),
  locked: gate(status("allowed", "session locked", { since: NOW - 45 })),
  idle: gate(status("allowed", "idle for 10+ min", { since: NOW - 95 * 60 })),
  background: gate(status("allowed", "session 3 not in the foreground")),
  no_session: gate(status("allowed", "no graphical session", { since: NOW - 3 * 86_400 })),
  session_unreadable: gate(status("blocked", "unable to read session state")),
  override_allow: gate(
    status("allowed", "override until 19:02", {
      override: { mode: "allow", until: NOW + 42 * 60 },
    }),
  ),
  override_allow_open: gate(status("allowed", "override", { override: { mode: "allow" } })),
  override_block: gate(status("blocked", "override", { override: { mode: "block" } })),
  /** As a daemon that does not report the override sends it. */
  override_legacy: gate(status("allowed", "override until 19:02")),
  memory_low: gate(status("blocked", "available memory below 8192 MiB")),
  memory_unreadable: gate(status("blocked", "unable to read available memory")),
  gpu_cooldown: gate(
    status("blocked", "GPU reset cooldown", {
      gpu_fault: { at: NOW - 12 * 60 + 0.5, cooldown_seconds: 1800 },
    }),
    "GPU reset at 18:08, cooling down until 18:38",
  ),
  /** An allow that the cooldown is holding back. */
  gpu_cooldown_waiting: gate(
    status("blocked", "GPU reset cooldown", {
      gpu_fault: { at: NOW - 12 * 60 + 0.5, cooldown_seconds: 1800 },
      override: { mode: "allow", until: NOW + 4 * 3600 },
    }),
    "GPU reset at 18:08, cooling down until 18:38",
  ),
  stopped: gate(status("blocked", "watcher stopped", { since: NOW - 5 })),
  nothing_gated: gate(status("allowed", "session locked", { clients: "" })),
  unknown_reason: gate(status("blocked", "a reason from a newer daemon")),
  starting: { kind: "refused", message: "no state yet", statusLine: "desk-gate: no state yet" },
  not_running: {
    kind: "unreachable",
    cause: "not_running",
    message: "",
    statusLine: NOT_RUNNING,
    socket: SOCKET,
  },
  not_permitted: {
    kind: "unreachable",
    cause: "not_permitted",
    message: "",
    statusLine: NOT_RUNNING,
    socket: SOCKET,
  },
  failed: {
    kind: "unreachable",
    cause: "failed",
    message: "the daemon did not answer in time",
    statusLine: "desk-gate: the daemon did not answer in time",
    socket: SOCKET,
  },
} as const satisfies Record<string, Gate>;

export const SETTINGS: DaemonSettings = {
  file: "/etc/desk-gate/desk-gate.toml",
  sources: ["192.0.2.10", "2001:db8::10"],
  users: ["ci-runner"],
  gates_users: true,
  ports: ["11434"],
  labels: { "192.0.2.10": "Build box" },
  idle_minutes: { value: 10, default: 10 },
  drain_seconds: { value: 60, default: 120 },
  min_mem_available_mib: { value: 8192, default: 8192 },
  gpu_reset_cooldown_minutes: { value: 0, default: 0 },
};

/** What the shell finds on the machine, as its tests wrote it. Ollama is gated already. */
export const PORT_CANDIDATES: PortCandidate[] = candidates.ports;
export const CLIENT_CANDIDATES: ClientCandidates = candidates.clients;
export const NAMES: Names = candidates.names;
export const REPORT = report as CheckReport;

export type SceneName = keyof typeof GATES | "checking";

/** A plausible afternoon, newest first, ending in `current`. */
function historyBefore(current: Gate): Change[] {
  const earlier: Change[] = [
    { at: NOW - 12 * 60, gate: GATES.in_use },
    { at: NOW - 71 * 60, gate: GATES.locked },
    { at: NOW - 3 * 3600, gate: GATES.in_use },
    { at: NOW - 26 * 3600, gate: GATES.idle },
  ];
  if (current === GATES.in_use) return earlier;
  return [{ at: NOW - 40, gate: current }, ...earlier];
}

export function scene(name: SceneName): AppState {
  if (name === "checking") return { gate: null, history: [], checkedAt: 0 };
  const current: Gate = GATES[name];
  return { gate: current, history: historyBefore(current), checkedAt: NOW };
}

export const SCENE_NAMES = ["checking", ...Object.keys(GATES)] as SceneName[];
