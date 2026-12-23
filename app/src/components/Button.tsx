import type { ButtonHTMLAttributes } from "react";
import { cx } from "@/lib/cx.ts";

const BASE =
  "inline-flex min-h-9 items-center justify-center rounded-control border px-3 py-1 text-sm font-medium transition-colors disabled:cursor-not-allowed disabled:border-border disabled:bg-sunken disabled:text-muted";

const KIND = {
  /** The one thing to do next. */
  primary: "border-accent bg-accent text-accent-fg enabled:hover:opacity-90",
  plain: "border-control-border bg-surface text-fg enabled:hover:bg-sunken",
} as const;

type Props = ButtonHTMLAttributes<HTMLButtonElement> & { kind?: keyof typeof KIND };

export function Button({ kind = "plain", className, type = "button", ...rest }: Props) {
  return <button type={type} className={cx(BASE, KIND[kind], className)} {...rest} />;
}
