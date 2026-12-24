/**
 * The colour pairs the components put together, and how much contrast each needs: 4.5:1 for
 * text (WCAG 2.2, 1.4.3) and 3:1 for what must be seen but is not text (1.4.11). A component
 * that pairs two tokens in a new way adds the pair here; tests/contrast.test.ts checks every
 * one in every theme.
 */

export interface Pair {
  /** Token names, without the leading `--`. */
  foreground: string;
  background: string;
  minimum: 4.5 | 3;
  /** Where the pairing is used, for the failure message. */
  note: string;
  /** Left out to mean every theme. */
  only?: "light" | "dark";
}

const text = (foreground: string, background: string, note: string): Pair => ({
  foreground,
  background,
  minimum: 4.5,
  note,
});

const seen = (
  foreground: string,
  background: string,
  note: string,
  only?: "light" | "dark",
): Pair => ({
  foreground,
  background,
  minimum: 3,
  note,
  ...(only ? { only } : {}),
});

const TINTS = ["allowed-tint", "blocked-tint", "safety-tint", "unknown-tint"] as const;
/** What a notice can be set on. */
const NOTICE_TINTS = ["allowed-tint", "blocked-tint", "safety-tint"] as const;

export const PAIRS: readonly Pair[] = [
  text("fg", "bg", "the footer's checkbox label"),
  text("fg", "surface", "body text in a card"),
  text("fg", "sunken", "code, and the names of what is gated"),
  text("muted", "bg", "the footer"),
  text("muted", "surface", "card titles, durations and small print"),
  text("allowed", "surface", "the headline when clients are allowed"),
  text("blocked", "surface", "the headline when clients are blocked, and a field's error"),
  text("safety", "surface", "the headline under a safety rule"),
  text("unknown", "surface", "the headline when the daemon is out of reach"),
  text("accent-fg", "accent", "the primary button's label"),
  text("safety", "safety-tint", "the safety notice's title"),
  text("blocked", "blocked-tint", "the title of an override that was not applied"),
  ...NOTICE_TINTS.map((tint) => text("fg", tint, "a notice's text")),
  ...NOTICE_TINTS.map((tint) => text("muted", tint, "the time an override has left")),

  seen("control-border", "surface", "the edge of a button, a field or a select"),
  seen("control-border", "blocked-tint", "the edge of the Dismiss button"),
  seen("accent", "bg", "the checked checkbox in the footer"),
  ...NOTICE_TINTS.map((tint) => seen("accent", tint, "the primary button on a notice")),
  seen("focus", "bg", "the focus ring in the footer"),
  seen("focus", "surface", "the focus ring in a card"),
  ...NOTICE_TINTS.map((tint) => seen("focus", tint, "the focus ring on a notice")),
  seen("safety", "safety-tint", "the safety notice's edge"),
  seen("allowed", "allowed-tint", "the edge of an allow override's notice"),
  seen("blocked", "blocked-tint", "the edge of a block override's notice"),

  // The state icon is drawn with a dark outline around pale stone, so that one of the two
  // stands out from whatever is behind it: the outline in the light theme, the stone in the dark.
  ...TINTS.map((tint) => seen("icon-outline", tint, "the state icon on its plate", "light")),
  ...TINTS.map((tint) => seen("icon-stone", tint, "the state icon on its plate", "dark")),
  seen("icon-outline", "surface", "the state icon in the list of changes", "light"),
  seen("icon-stone", "surface", "the state icon in the list of changes", "dark"),
];
