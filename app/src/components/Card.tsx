import type { ReactNode } from "react";

/** Something to type, or a path: set apart, and selectable. */
export function Code({ children }: { children: ReactNode }) {
  return (
    <code className="block select-all break-all rounded-control bg-sunken px-2 py-1 font-mono text-xs text-fg">
      {children}
    </code>
  );
}

/**
 * A part of the window that is not needed at a glance, folded away under its title. The parts
 * share a name, so opening one closes the others, and the window stays short.
 */
export function Fold({
  title,
  note,
  children,
}: {
  title: string;
  /** A word or two beside the title: a count. */
  note?: string;
  children: ReactNode;
}) {
  return (
    <details name="more" className="group border-t border-border first:border-t-0">
      <summary className="flex list-none min-h-9 cursor-pointer items-center justify-between gap-2 rounded-control px-3 py-1 text-sm font-medium text-fg">
        <span className="flex items-center gap-2">
          <svg
            viewBox="0 0 8 8"
            aria-hidden="true"
            focusable="false"
            className="size-2 fill-none stroke-muted transition-transform group-open:rotate-90"
          >
            <path d="M2 1l4 3-4 3" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
          {title}
        </span>
        {note && <span className="font-normal text-muted tabular-nums">{note}</span>}
      </summary>
      <div className="px-3 pb-3 pt-1">{children}</div>
    </details>
  );
}
