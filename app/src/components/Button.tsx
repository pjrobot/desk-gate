import type { ComponentProps } from "react";
import { cx } from "@/lib/cx.ts";

const BASE =
  "frame inline-flex items-center justify-center text-fg transition-colors disabled:cursor-not-allowed disabled:opacity-50 aria-disabled:cursor-not-allowed aria-disabled:opacity-50";

const SIZE = {
  /** Allow, Automatic and Block, and the dialog's two. */
  large: "min-h-10 px-2 font-display text-lg",
  small: "min-h-8 px-1 text-sm whitespace-nowrap",
} as const;

/** What a button is filled with while it is the one chosen. */
const ON = {
  picked: "bg-picked-tint",
  allow: "frame-allowed bg-allowed-tint",
  block: "frame-blocked bg-blocked-tint",
} as const;

export type On = keyof typeof ON;

type Props = ComponentProps<"button"> & {
  size?: keyof typeof SIZE;
  /** Its look when chosen; null when it is not. */
  on?: On | null;
};

export function Button({ size = "small", on, className, type = "button", ...rest }: Props) {
  const fill = on ? ON[on] : "bg-surface enabled:hover:bg-raised";
  return <button type={type} className={cx(BASE, SIZE[size], fill, className)} {...rest} />;
}
