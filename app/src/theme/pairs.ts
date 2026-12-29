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
}

const pair =
  (minimum: 4.5 | 3) =>
  (foreground: string, background: string, note: string): Pair => ({
    foreground,
    background,
    minimum,
    note,
  });

const text = pair(4.5);
const seen = pair(3);

const TONES = ["allowed", "blocked", "safety", "unknown"] as const;
/** What a button can be filled with. */
const FILLS = ["surface", "raised", "picked-tint", "allowed-tint", "blocked-tint"] as const;

export const PAIRS: readonly Pair[] = [
  text("fg", "bg", "the explanation under the headline"),
  text("fg", "sunken", "code, and a typed length"),
  text("muted", "bg", "the label above the lengths"),
  text("muted", "surface", "small print in a section"),
  text("muted", "raised", "a setting's value, pointed at"),
  text("note", "bg", "since when, and how long an override has left"),
  ...FILLS.map((fill) => text("fg", fill, "a button's label")),
  ...TONES.map((tone) => text(tone, "bg", "the headline")),
  ...TONES.map((tone) => text(tone, "surface", "a notice's title, and a client's state")),

  seen("border", "bg", "the edge of the switch and of the sections"),
  seen("control-border", "bg", "the edge of a button"),
  seen("control-border", "surface", "the edge of a button in a notice, and of a field"),
  seen("allowed", "allowed-tint", "the edge of Allow when it is on"),
  seen("focus", "bg", "the focus ring"),
  seen("focus", "surface", "the focus ring in a section"),
  seen("focus", "sunken", "the focus ring in the switch"),
  ...TONES.map((tone) => seen(tone, "surface", "the state icon in the list of changes")),
];
