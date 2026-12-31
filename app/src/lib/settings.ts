/** The daemon's settings in words, and what someone types about them read. Pure. */
import { isAddress } from "./describe.ts";
import type {
  ClientCandidates,
  DaemonSettings,
  List,
  Names,
  NumberName,
  PortCandidate,
} from "./protocol.ts";

/** One line of a list the person can change. */
export interface Listed {
  list: List;
  value: string;
  /** What the person calls it. */
  label?: string | undefined;
}

/** Machines first, then accounts, each in the daemon's order. */
export function clientsIn(settings: DaemonSettings): Listed[] {
  return [...listed(settings, "sources"), ...listed(settings, "users")].map((entry) => {
    const label = settings.labels?.[entry.value];
    return label === undefined ? entry : { ...entry, label };
  });
}

export function listed(settings: DaemonSettings, list: List): Listed[] {
  return settings[list].map((value) => ({ list, value }));
}

/** An entry the person may want, and why it is offered. */
export interface Suggestion extends Listed {
  says?: string | undefined;
}

/** Suggestions of one kind. */
export interface Suggestions {
  title: string;
  /** Shown only once asked for: there may be many, and few of them wanted. */
  folded?: boolean;
  note?: string;
  entries: Suggestion[];
}

/** The ports worth offering: those not gated yet. */
export function suggestedPorts(
  settings: DaemonSettings,
  candidates: PortCandidate[],
): Suggestions[] {
  const entries = candidates
    .map(({ port, services }) => ({
      list: "ports" as const,
      value: String(port),
      // From the port alone, so it is not said to be that service.
      says: `Usual for ${eitherOf(services)}`,
    }))
    .filter(({ value }) => !settings.ports.includes(value));
  return filled([{ title: "In use on this machine", entries }]);
}

/** The clients worth offering: those not gated yet, whoever is connected now first. */
export function suggestedClients(
  settings: DaemonSettings,
  { machines, accounts }: ClientCandidates,
  names: Names,
): Suggestions[] {
  const found = [
    ...machines.map(({ address, connected }) => ({
      connected,
      service: false,
      entry: { list: "sources" as const, value: address, says: names[address] },
    })),
    ...(settings.gates_users ? accounts : []).map(({ name, connected, service }) => ({
      connected,
      service,
      entry: { list: "users" as const, value: name },
    })),
  ].filter(({ entry: { list, value } }) => !settings[list].includes(value));
  const pick = (want: (one: (typeof found)[number]) => boolean): Suggestion[] =>
    found.filter(want).map(({ entry }) => entry);
  const rest = (list: List, service: boolean) =>
    pick((one) => !one.connected && one.entry.list === list && one.service === service);
  return filled([
    { title: "Using a gated port now", entries: pick((one) => one.connected) },
    {
      title: "Machines on the network",
      folded: true,
      note: "Your router can give an address to another machine later, unless you reserve it there.",
      entries: rest("sources", false),
    },
    { title: "Users of this machine", folded: true, entries: rest("users", false) },
    { title: "Service accounts", folded: true, entries: rest("users", true) },
  ]);
}

function filled(groups: Suggestions[]): Suggestions[] {
  return groups.filter(({ entries }) => entries.length > 0);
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
