import { cx } from "@/lib/cx.ts";
import type { TrayState } from "@/lib/tray-state.ts";

/** The shape is a mask, cut out of the state's own text colour, so it follows the theme. */
const SHAPE: Readonly<Record<TrayState, string>> = {
  allowed: "state-icon-allowed text-allowed",
  blocked: "state-icon-blocked text-blocked",
  safety: "state-icon-safety text-safety",
  override_allow: "state-icon-override-allow text-allowed",
  override_block: "state-icon-override-block text-blocked",
  unreachable: "state-icon-unreachable text-unknown",
};

/**
 * The tray's picture for a state. It is decoration here: the words beside it say what it
 * shows.
 */
export function StateIcon({ state, className }: { state: TrayState; className?: string }) {
  return <span aria-hidden="true" className={cx("state-icon", SHAPE[state], className)} />;
}
