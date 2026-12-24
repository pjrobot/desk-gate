/**
 * The daemon's reasons. They arrive as the text of the state file's third field, which is an
 * interface and does not change lightly; fixtures/reasons.json lists every one, and the shell's
 * tests fail if the daemon gains a reason that is not there.
 */

export type Reason =
  | { kind: "memory_unreadable" }
  | { kind: "memory_low"; floorMib: number }
  | { kind: "gpu_cooldown" }
  | { kind: "override"; until: string | null }
  | { kind: "session_unreadable" }
  | { kind: "no_session" }
  | { kind: "locked" }
  | { kind: "background"; session: string }
  | { kind: "idle"; minutes: number }
  | { kind: "in_use"; session: string }
  | { kind: "stopped" }
  /** A reason this version does not know. It is shown as it is. */
  | { kind: "other"; text: string };

const FIXED: Readonly<Record<string, Reason>> = {
  "unable to read available memory": { kind: "memory_unreadable" },
  "GPU reset cooldown": { kind: "gpu_cooldown" },
  override: { kind: "override", until: null },
  "unable to read session state": { kind: "session_unreadable" },
  "no graphical session": { kind: "no_session" },
  "session locked": { kind: "locked" },
  "watcher stopped": { kind: "stopped" },
};

const PATTERNS: readonly [RegExp, (match: RegExpExecArray) => Reason][] = [
  [/^available memory below (\d+) MiB$/, (m) => ({ kind: "memory_low", floorMib: Number(m[1]) })],
  [/^override until (\S+)$/, (m) => ({ kind: "override", until: m[1] ?? null })],
  [/^session (.+) not in the foreground$/, (m) => ({ kind: "background", session: m[1] ?? "" })],
  [/^idle for (\d+)\+ min$/, (m) => ({ kind: "idle", minutes: Number(m[1]) })],
  [/^session (.+) in use$/, (m) => ({ kind: "in_use", session: m[1] ?? "" })],
];

export function parseReason(text: string): Reason {
  const fixed = Object.hasOwn(FIXED, text) ? FIXED[text] : undefined;
  if (fixed) return fixed;
  for (const [pattern, build] of PATTERNS) {
    const match = pattern.exec(text);
    if (match) return build(match);
  }
  return { kind: "other", text };
}

/** The memory floor and the GPU cooldown: the rules that come before any override. */
export function isSafety(reason: Reason): boolean {
  return (
    reason.kind === "memory_unreadable" ||
    reason.kind === "memory_low" ||
    reason.kind === "gpu_cooldown"
  );
}
