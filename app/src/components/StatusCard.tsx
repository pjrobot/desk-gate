import { cx } from "@/lib/cx.ts";
import type { Tone, View } from "@/lib/describe.ts";
import { Code } from "./Card.tsx";
import { StateIcon } from "./StateIcon.tsx";

const PLATE: Readonly<Record<Tone, string>> = {
  allowed: "bg-allowed-tint",
  blocked: "bg-blocked-tint",
  safety: "bg-safety-tint",
  unknown: "bg-unknown-tint",
};

const WORD: Readonly<Record<Tone, string>> = {
  allowed: "text-allowed",
  blocked: "text-blocked",
  safety: "text-safety",
  unknown: "text-unknown",
};

/** The state at a glance: the picture, what it means, why, and since when. */
export function StatusCard({ view }: { view: View }) {
  return (
    <section
      aria-label="Current state"
      className="rounded-card border border-border bg-surface p-4"
    >
      <div className="flex items-start gap-4">
        <div className={cx("shrink-0 rounded-card p-2", PLATE[view.tone])}>
          <StateIcon state={view.icon} className="size-12" />
        </div>
        <div className="min-w-0 flex-1">
          {/* Announced when it changes. The line below it counts minutes, and is left out. */}
          <div role="status" aria-live="polite" aria-atomic="true">
            <h1 className={cx("text-lg font-semibold", WORD[view.tone])}>{view.headline}</h1>
            <p className="mt-1 text-base text-fg">{view.explanation}</p>
          </div>
          {view.duration && <p className="mt-1 text-sm text-muted tabular-nums">{view.duration}</p>}
        </div>
      </div>
      {view.help && (
        <div className="mt-4 flex flex-col gap-3 border-t border-border pt-4">
          {view.help.detail && (
            <p className="text-sm text-fg">
              <span className="text-muted">It said: </span>
              {view.help.detail}
            </p>
          )}
          {view.help.steps.length > 0 && (
            <ol className="flex flex-col gap-3">
              {view.help.steps.map((step) => (
                <li key={step.text} className="flex flex-col gap-1 text-sm text-fg">
                  {step.text}
                  {step.command && <Code>{step.command}</Code>}
                </li>
              ))}
            </ol>
          )}
        </div>
      )}
    </section>
  );
}
