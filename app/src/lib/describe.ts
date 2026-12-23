/**
 * What the window shows for a look at the gate. Pure: the gate, the moment and the zone in,
 * words out. The components only lay these out.
 */
import { elapsed, moment, nextTimeOfDay, remaining, type Zone } from "./format.ts";
import type { TrayState } from "./icon-art.ts";
import type { Change, Gate, Mode, Status } from "./protocol.ts";
import { isSafety, parseReason, type Reason } from "./reason.ts";

export type Tone = "allowed" | "blocked" | "safety" | "unknown";

export interface OverrideView {
  mode: Mode;
  /** `Clients are allowed until 19:30`. */
  text: string;
  /** `42 minutes left`; null when it has no end. */
  left: string | null;
  /** An allow that a safety rule is holding back. */
  waiting: boolean;
}

export interface Notice {
  title: string;
  body: string;
}

export interface Step {
  text: string;
  /** Something to type, shown as code. */
  command?: string;
}

export interface Help {
  /** What to do about it. */
  steps: Step[];
  /** The daemon's or the system's own words, shown as they are. */
  detail: string | null;
}

export interface Gated {
  addresses: string[];
  users: string[];
}

export interface View {
  icon: TrayState;
  tone: Tone;
  headline: string;
  explanation: string;
  /** `Blocked for 12 minutes, since 18:08`; null when there is no verdict. */
  duration: string | null;
  override: OverrideView | null;
  /** Shown while the memory floor or the GPU cooldown holds the gate shut. */
  safety: Notice | null;
  /** Null when the daemon has not said. */
  gated: Gated | null;
  /** Present when there is no verdict to show. */
  help: Help | null;
  canOverride: boolean;
  canGoAutomatic: boolean;
  /** The sentence `desk-gate status` prints. */
  statusLine: string;
}

/** The picture for a verdict and its reason: the same rule as the tray's, in the shell. */
export function trayState(verdict: string, reason: string): TrayState {
  const parsed = parseReason(reason);
  const allowed = verdict === "allowed";
  if (isSafety(parsed)) return "safety";
  if (parsed.kind === "override") return allowed ? "override_allow" : "override_block";
  return allowed ? "allowed" : "blocked";
}

const IPV4 = /^\d{1,3}(\.\d{1,3}){3}$/;
const IPV6 = /^[0-9a-f:.]+$/i;

/** The daemon names what it gates as one line of addresses and users. */
export function parseClients(clients: string): Gated {
  const gated: Gated = { addresses: [], users: [] };
  for (const client of clients.split(/\s+/).filter(Boolean)) {
    const address = IPV4.test(client) || (client.includes(":") && IPV6.test(client));
    (address ? gated.addresses : gated.users).push(client);
  }
  return gated;
}

function explain(reason: Reason, status: Status, now: number, zone: Zone): string {
  switch (reason.kind) {
    case "in_use":
      return `The desktop is in use (session ${reason.session}).`;
    case "locked":
      return "The session is locked.";
    case "idle":
      return `The desktop has been idle for ${reason.minutes} minutes or more.`;
    case "background":
      return `Session ${reason.session} is not the one on screen.`;
    case "no_session":
      return "Nobody is logged in to a graphical session.";
    case "session_unreadable":
      return "The daemon could not read the session's state, so it blocks to be safe.";
    case "memory_unreadable":
      return "The daemon could not read how much memory is available, so it blocks to be safe.";
    case "memory_low":
      return `Available memory is below the floor of ${reason.floorMib} MiB.`;
    case "gpu_cooldown": {
      const fault = status.gpu_fault;
      if (!fault) return "The GPU was reset recently. Clients stay out until the cooldown ends.";
      const until = Math.round(fault.at + fault.cooldown_seconds);
      return `The GPU was reset at ${moment(Math.floor(fault.at), now, zone)}. Clients stay out until ${moment(until, now, zone)} (${remaining(until - now)}), and a new fault extends that.`;
    }
    case "override":
      return status.verdict === "allowed"
        ? "An override is letting clients in, whether or not the desk is in use."
        : "An override is keeping clients out, even while the desk is free.";
    case "stopped":
      return "The daemon has stopped, and closed the gate as it went.";
    case "other":
      return reason.text;
  }
}

function overrideView(
  status: Status,
  reason: Reason,
  safety: boolean,
  now: number,
  zone: Zone,
): OverrideView | null {
  let mode: Mode;
  let until: number | null;
  if (status.override) {
    mode = status.override.mode;
    until = status.override.until ?? null;
  } else if (reason.kind === "override") {
    // An older daemon: the reason is all there is, and it gives the end as a time of day.
    mode = status.verdict === "allowed" ? "allow" : "block";
    until = reason.until ? nextTimeOfDay(reason.until, now, zone) : null;
  } else {
    return null;
  }
  const waiting = safety && mode === "allow";
  const doing = mode === "allow" ? "allowed" : "blocked";
  const end = until === null ? "until you say otherwise" : `until ${moment(until, now, zone)}`;
  return {
    mode,
    text: waiting ? `An allow is set ${end}` : `Clients are ${doing} ${end}`,
    left: until === null ? null : remaining(until - now),
    waiting,
  };
}

const RULES = "The memory floor and the GPU cooldown come before any override";

function safetyNotice(override: OverrideView | null): Notice {
  if (override?.waiting) {
    return {
      title: "Your allow is waiting",
      body: `${RULES}. Clients are let in when this clears, if the allow has not run out by then.`,
    };
  }
  return {
    title: "Safety rules come first",
    body: `${RULES}, so an allow will not open the gate while this lasts.`,
  };
}

function unreachable(gate: Extract<Gate, { kind: "unreachable" | "refused" }>): View {
  const base = {
    icon: "unreachable",
    tone: "unknown",
    duration: null,
    override: null,
    safety: null,
    gated: null,
    canOverride: false,
    canGoAutomatic: false,
    statusLine: gate.statusLine,
  } as const;
  if (gate.kind === "refused") {
    const starting = gate.message === "no state yet";
    return {
      ...base,
      headline: starting ? "The daemon is starting" : "The daemon gave no verdict",
      explanation: starting
        ? "It is running and has not decided yet. This lasts a moment."
        : "It answered, but not with a verdict. It is asked again every few seconds.",
      help: { steps: [], detail: gate.message },
    };
  }
  switch (gate.cause) {
    case "not_running":
      return {
        ...base,
        headline: "The desk-gate daemon is not running",
        explanation:
          "This app only shows and steers the daemon. Without it nobody is let in: if its firewall table is loaded, clients stay blocked.",
        help: {
          steps: [
            { text: "Start it:", command: "sudo systemctl start desk-gate" },
            { text: "If it does not stay up, read why:", command: "journalctl -u desk-gate -e" },
            { text: "It is looked for at:", command: gate.socket },
          ],
          detail: null,
        },
      };
    case "not_permitted":
      return {
        ...base,
        headline: "This account may not reach the daemon",
        explanation:
          "The daemon's socket is there, but this account is not allowed to open it. The daemon makes it open to every local user, so something else is in the way: changed permissions, or a sandbox around this app.",
        help: {
          steps: [
            { text: "Check the socket's permissions:", command: `ls -l ${gate.socket}` },
            { text: "The command line reaches it the same way:", command: "desk-gate status" },
          ],
          detail: null,
        },
      };
    case "failed":
      return {
        ...base,
        headline: "The daemon is not answering",
        explanation:
          "It was reached, but gave no usable answer. It is asked again every few seconds.",
        help: {
          steps: [{ text: "See what it is doing:", command: "journalctl -u desk-gate -e" }],
          detail: gate.message,
        },
      };
  }
}

/** What to show before the daemon has been asked at all. */
const CHECKING: View = {
  icon: "unreachable",
  tone: "unknown",
  headline: "Asking the daemon…",
  explanation: "",
  duration: null,
  override: null,
  safety: null,
  gated: null,
  help: null,
  canOverride: false,
  canGoAutomatic: false,
  statusLine: "",
};

export function describe(gate: Gate | null, now: number, zone: Zone): View {
  if (!gate) return CHECKING;
  if (gate.kind !== "status") return unreachable(gate);

  const { status } = gate;
  const reason = parseReason(status.reason);
  const allowed = status.verdict === "allowed";
  const safety = isSafety(reason);
  const override = overrideView(status, reason, safety, now, zone);
  const verdict = allowed ? "Allowed" : "Blocked";
  return {
    icon: trayState(status.verdict, status.reason),
    tone: safety ? "safety" : allowed ? "allowed" : "blocked",
    headline: safety
      ? "Clients are blocked by a safety rule"
      : `Clients are ${allowed ? "allowed" : "blocked"}`,
    explanation: explain(reason, status, now, zone),
    duration: `${verdict} for ${elapsed(now - status.since)}, since ${moment(status.since, now, zone)}`,
    override,
    safety: safety ? safetyNotice(override) : null,
    gated: parseClients(status.clients),
    help: null,
    canOverride: true,
    // A daemon that does not report overrides may hold one behind a safety rule, so the way
    // back stays open there.
    canGoAutomatic: override !== null || safety,
    statusLine: gate.statusLine,
  };
}

export interface ChangeView {
  /** When the app noticed. */
  at: string;
  icon: TrayState;
  text: string;
}

export function describeChange(change: Change, now: number, zone: Zone): ChangeView {
  const at = moment(change.at, now, zone);
  const { gate } = change;
  if (gate.kind === "status") {
    const { verdict, reason } = gate.status;
    return {
      at,
      icon: trayState(verdict, reason),
      text: `${verdict === "allowed" ? "Allowed" : "Blocked"}: ${reason}`,
    };
  }
  const text =
    gate.kind === "refused"
      ? `No verdict: ${gate.message}`
      : gate.cause === "not_running"
        ? "Daemon not running"
        : gate.cause === "not_permitted"
          ? "Daemon not reachable from this account"
          : `Daemon not answering: ${gate.message}`;
  return { at, icon: "unreachable", text };
}
