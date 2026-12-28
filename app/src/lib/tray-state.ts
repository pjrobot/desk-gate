/** What the tray and the window can show, each with a picture of its own in src/icons/. */
export const TRAY_STATES = [
  "allowed",
  "blocked",
  "safety",
  "override_allow",
  "override_block",
  "unreachable",
] as const;

export type TrayState = (typeof TRAY_STATES)[number];
