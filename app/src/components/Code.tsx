import type { ReactNode } from "react";

/** Something to type, or a path: set apart, and selectable. */
export function Code({ children }: { children: ReactNode }) {
  return (
    <code className="block select-all break-all bg-sunken px-2 py-1 font-mono text-xs text-fg">
      {children}
    </code>
  );
}
