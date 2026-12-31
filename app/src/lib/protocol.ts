/**
 * What crosses from the shell to the window, as the shell serialises it. The daemon's own types
 * (`Status` and what it holds) are Rust, in the desk-gate crate; these describe their JSON.
 * fixtures/app-state.json is written by the shell's tests and read by the window's, so a field
 * renamed on one side fails on the other.
 */
import type { TrayState } from "./tray-state.ts";

export type Mode = "allow" | "block";

export interface GpuFault {
  /** Epoch seconds of the fault. */
  at: number;
  cooldown_seconds: number;
}

export interface OverrideStatus {
  mode: Mode;
  /** Epoch seconds; absent when it lasts until it is dropped, or a reboot. */
  until?: number;
}

/** The daemon's verdict. Field names are the protocol's. */
export interface Status {
  verdict: string;
  /** Epoch seconds since when the verdict has held. */
  since: number;
  reason: string;
  /** The gated addresses and users, space-separated. */
  clients: string;
  gpu_fault?: GpuFault;
  /** Reported by daemons that know how; older ones show an override only in the reason. */
  override?: OverrideStatus;
}

export type Cause = "not_running" | "not_permitted" | "failed";

export type Gate =
  | { kind: "status"; status: Status; statusLine: string; gpuDetail: string | null }
  | { kind: "refused"; message: string; statusLine: string }
  | { kind: "unreachable"; cause: Cause; message: string; statusLine: string; socket: string };

export interface Change {
  /** Epoch seconds at which the app noticed. */
  at: number;
  gate: Gate;
}

export interface AppState {
  /** Null until the daemon has been asked once. */
  gate: Gate | null;
  /** Newest first. */
  history: Change[];
  checkedAt: number;
}

export type Action =
  { action: "override"; mode: Mode; seconds: number | null } | { action: "auto" };

export interface Outcome {
  /** Why it was not done, in the daemon's words where it answered. */
  error: string | null;
  state: AppState;
}

/** The settings that are lists: machines, accounts on this one, and the gated ports. */
export type List = "sources" | "users" | "ports";

/** The settings that are one number. */
export type NumberName =
  "idle_minutes" | "drain_seconds" | "min_mem_available_mib" | "gpu_reset_cooldown_minutes";

export interface NumberValue {
  value: number;
  /** What it is when the file says nothing of it. */
  default: number;
}

export type DaemonSettings = {
  file: string;
  /** Whether `users` are gated here, or only kept from overriding the gate. */
  gates_users: boolean;
  /** What the gated clients are called, by address or name. Absent from a daemon without labels. */
  labels?: Record<string, string>;
} & Record<List, string[]> &
  Record<NumberName, NumberValue>;

export type SettingsChange =
  | { change: "add" | "remove"; list: List; value: string }
  | { change: "label"; list: List; value: string; label: string | null }
  | { change: "set"; setting: NumberName; value: number | null };

export interface SettingsAnswer {
  /** Why it was not done, in the daemon's words where it answered. */
  error: string | null;
  settings: DaemonSettings | null;
}

/** A port something is listening on here, and the known services whose usual port it is. */
export interface PortCandidate {
  port: number;
  /** Never empty. */
  services: string[];
}

/** Another machine that might be worth gating. */
export interface Machine {
  address: string;
  /** Whether it has a connection open to a gated port. */
  connected: boolean;
}

/** An account on this machine that might be. */
export interface Account {
  name: string;
  connected: boolean;
  /** Whether it is a service's and not a person's. */
  service: boolean;
}

export interface ClientCandidates {
  machines: Machine[];
  /** Empty where accounts can't be gated. */
  accounts: Account[];
}

/** By address; an address nobody has a name for is not in it. */
export type Names = Record<string, string>;

/** One thing the connection check found. */
export interface Finding {
  /** Null for what is true of the gate as a whole. */
  port: number | null;
  outcome: "fine" | "note" | "problem";
  says: string;
  /** What to do about it. */
  advice?: string;
}

export interface CheckReport {
  /** Why there are no findings. */
  error: string | null;
  /** In order, those of one port together. */
  findings: Finding[];
}

export interface AppInfo {
  version: string;
  socket: string;
}

export type { TrayState };
