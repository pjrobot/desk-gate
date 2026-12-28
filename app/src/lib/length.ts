/** Which length the window shows as chosen, and what the lengths are called on a button. */
import type { OverrideView } from "./describe.ts";
import type { Mode } from "./protocol.ts";

/** Seconds; null is until I say. */
export type Length = number | null;

/** The lengths offered outright, as in the tray's menu. */
export const PRESETS: readonly { length: Length; label: string }[] = [
  { length: 30 * 60, label: "30 min" },
  { length: 60 * 60, label: "1 hour" },
  { length: 4 * 60 * 60, label: "4 hours" },
  { length: null, label: "Until I say" },
];

export interface Picked {
  length: Length;
  /** When an override asked for with it would end: how that override is known again. */
  until: number | null;
}

/** How far the daemon's clock reading may be from the window's for the same request. */
const SAME_REQUEST_SECONDS = 10;

/**
 * The length to show as chosen: what was picked, or the length of the override in force.
 * Undefined when that override was asked for elsewhere: the daemon says when it ends, not how
 * long it was.
 */
export function shownLength(override: OverrideView | null, picked: Picked): Length | undefined {
  if (!override) return picked.length;
  if (override.until === null) return null;
  if (picked.until === null) return undefined;
  return Math.abs(override.until - picked.until) <= SAME_REQUEST_SECONDS
    ? picked.length
    : undefined;
}

export function isPreset(length: Length): boolean {
  return PRESETS.some((preset) => preset.length === length);
}

/** `2h 15m`, for a button with little room. */
export function shortLength(seconds: number): string {
  const minutes = Math.round(seconds / 60);
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  if (hours === 0) return `${rest}m`;
  return rest === 0 ? `${hours}h` : `${hours}h ${rest}m`;
}

/** `Allow for 30 minutes`, `Block until I say`. */
export function request(mode: Mode, words: string | null): string {
  const verb = mode === "allow" ? "Allow" : "Block";
  return words === null ? `${verb} until I say` : `${verb} for ${words}`;
}
