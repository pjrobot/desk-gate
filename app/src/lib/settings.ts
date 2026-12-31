/** The daemon's settings in words, and what someone types about them read. Pure. */
import { isAddress } from "./describe.ts";
import type { DaemonSettings, List, NumberName, PortCandidate } from "./protocol.ts";

/** One line of a list the person can change. */
export interface Listed {
  list: List;
  value: string;
}

/** Machines first, then accounts, each in the daemon's order. */
export function clientsIn(settings: DaemonSettings): Listed[] {
  return [...listed(settings, "sources"), ...listed(settings, "users")];
}

export function listed(settings: DaemonSettings, list: List): Listed[] {
  return settings[list].map((value) => ({ list, value }));
}

/** An entry the person may want, and why it is offered. */
export interface Suggestion extends Listed {
  says: string;
}

/** The ports worth offering: those not gated yet. */
export function suggestedPorts(
  settings: DaemonSettings,
  candidates: PortCandidate[],
): Suggestion[] {
  return candidates
    .map(({ port, services }) => ({
      list: "ports" as const,
      value: String(port),
      // From the port alone, so it is not said to be that service.
      says: `Usual for ${eitherOf(services)}`,
    }))
    .filter(({ value }) => !settings.ports.includes(value));
}

function eitherOf(names: string[]): string {
  const last = names.at(-1) ?? "";
  return names.length > 1 ? `${names.slice(0, -1).join(", ")} or ${last}` : last;
}

export type Typed = { list: List; value: string } | { error: string };

/** A client as typed: an address is a machine, anything else an account on this one. */
export function typedClient(text: string): Typed {
  const value = text.trim();
  if (value === "") return { error: "Type an address or a user name first." };
  return { list: isAddress(value) ? "sources" : "users", value };
}

export function typedPort(text: string): Typed {
  const value = text.trim();
  if (!/^\d+$/.test(value) || Number(value) < 1 || Number(value) > 65535) {
    return { error: "A port is a number from 1 to 65535." };
  }
  return { list: "ports", value: String(Number(value)) };
}

/** A whole number as typed. Which ones the daemon takes is its own business. */
export function typedNumber(text: string): { value: number } | { error: string } {
  const value = text.trim();
  return /^\d{1,9}$/.test(value)
    ? { value: Number(value) }
    : { error: "Type a whole number, such as 10." };
}

interface Wording {
  label: string;
  unit: string;
  explains: string;
  /** What 0 means, where it switches something off. */
  zero?: string;
}

export const NUMBERS: Record<NumberName, Wording> = {
  idle_minutes: {
    label: "Idle after",
    unit: "minutes",
    explains: "With no key or mouse used for this long, clients are let in.",
  },
  drain_seconds: {
    label: "Time to finish",
    unit: "seconds",
    explains: "When the gate shuts, connections already open get this long before they are cut.",
    zero: "none",
  },
  min_mem_available_mib: {
    label: "Memory to keep free",
    unit: "MiB",
    explains: "With less memory available than this, nobody is let in. 0 turns this off.",
    zero: "off",
  },
  gpu_reset_cooldown_minutes: {
    label: "Wait after a GPU reset",
    unit: "minutes",
    explains: "After the graphics driver resets, nobody is let in for this long.",
    zero: "off",
  },
};

export const NUMBER_NAMES = Object.keys(NUMBERS) as NumberName[];

/** `10 minutes`, `1 minute`, or `off`. */
export function numberSays(name: NumberName, value: number): string {
  const { unit, zero } = NUMBERS[name];
  if (value === 0 && zero) return zero;
  return `${value} ${value === 1 && unit.endsWith("s") ? unit.slice(0, -1) : unit}`;
}
