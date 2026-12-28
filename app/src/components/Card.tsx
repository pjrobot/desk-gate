import type { ReactNode } from "react";

/** Something to type, or a path: set apart, and selectable. */
export function Code({ children }: { children: ReactNode }) {
  return (
    <code className="block select-all break-all bg-sunken px-2 py-1 font-mono text-xs text-fg">
      {children}
    </code>
  );
}

/**
 * A part of the window that is not needed at a glance, folded away under its title. The parts
 * share a name, so opening one closes the others, and the window stays short.
 */
export function Fold({ title, children }: { title: string; children: ReactNode }) {
  return (
    <details name="more" className="frame frame-quiet group bg-surface">
      <summary className="flex min-h-9 cursor-pointer list-none items-center justify-between gap-2 px-3 py-1 text-base text-fg hover:bg-raised">
        {title}
        <svg
          viewBox="0 0 5 8"
          aria-hidden="true"
          focusable="false"
          shapeRendering="crispEdges"
          className="h-3 w-2 fill-fg transition-transform group-open:rotate-90"
        >
          <path d="M0 0h2v1h1v1h1v1h1v2h-1v1h-1v1h-1v1h-2v-1h1v-1h1v-1h1v-2h-1v-1h-1v-1h-1z" />
        </svg>
      </summary>
      <div className="border-t border-border px-3 py-2">{children}</div>
    </details>
  );
}
