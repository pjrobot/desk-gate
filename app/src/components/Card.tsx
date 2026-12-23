import { type ReactNode, useId } from "react";
import { cx } from "@/lib/cx.ts";

/** A titled part of the window. */
export function Card({
  title,
  children,
  className,
}: {
  title: string;
  children: ReactNode;
  className?: string;
}) {
  const id = useId();
  return (
    <section
      aria-labelledby={id}
      className={cx("rounded-card border border-border bg-surface p-4", className)}
    >
      <h2 id={id} className="mb-3 text-sm font-semibold text-muted">
        {title}
      </h2>
      {children}
    </section>
  );
}

/** Something to type, or a path: set apart, and selectable. */
export function Code({ children }: { children: ReactNode }) {
  return (
    <code className="block select-all break-all rounded-control bg-sunken px-2 py-1 font-mono text-xs text-fg">
      {children}
    </code>
  );
}
