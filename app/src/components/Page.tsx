import { type ReactNode, useEffect, useRef } from "react";
import type { View } from "@/lib/describe.ts";
import { Button } from "./Button.tsx";
import { StateIcon } from "./StateIcon.tsx";

/** A row that leads to a page. */
export function PageLink({
  title,
  onOpen,
}: {
  title: string;
  /** Given the row itself, to come back to. */
  onOpen: (row: HTMLElement) => void;
}) {
  return (
    <button
      type="button"
      onClick={(event) => onOpen(event.currentTarget)}
      className="frame frame-quiet flex min-h-9 items-center justify-between gap-2 bg-surface px-3 py-1 text-left text-base text-fg hover:bg-raised"
    >
      {title}
      <svg
        viewBox="0 0 5 8"
        aria-hidden="true"
        focusable="false"
        shapeRendering="crispEdges"
        className="h-3 w-2 fill-fg"
      >
        <path d="M0 0h2v1h1v1h1v1h1v2h-1v1h-1v1h-1v1h-2v-1h1v-1h1v-1h1v-2h-1v-1h-1v-1h-1z" />
      </svg>
    </button>
  );
}

/**
 * What is not needed at a glance, in place of the gate and its controls, so that opening it
 * moves nothing. Back, or Escape, returns to them. The gate's state stays in the corner.
 */
export function Page({
  title,
  view,
  onBack,
  children,
}: {
  title: string;
  view: View;
  onBack: () => void;
  children: ReactNode;
}) {
  const back = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    back.current?.focus();
    // Over a dialog, Escape closes the dialog and no more.
    const leave = (event: KeyboardEvent) =>
      event.key === "Escape" && !document.querySelector("dialog[open]") && onBack();
    window.addEventListener("keydown", leave);
    return () => window.removeEventListener("keydown", leave);
  }, [onBack]);

  return (
    <section aria-label={title} className="flex flex-1 flex-col gap-4">
      <div className="grid grid-cols-4 items-center gap-2">
        <Button ref={back} className="mx-0.5" onClick={onBack}>
          Back
        </Button>
        <h2 className="col-span-2 text-center font-display text-lg text-fg">{title}</h2>
        <span className="flex justify-end pr-1" title={view.headline}>
          <StateIcon state={view.icon} className="size-6" />
          <span className="sr-only">{view.headline}</span>
        </span>
      </div>
      <div className="frame frame-quiet flex flex-1 flex-col gap-3 bg-surface px-3 py-2">
        {children}
      </div>
    </section>
  );
}
