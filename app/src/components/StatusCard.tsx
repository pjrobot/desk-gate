import { cx } from "@/lib/cx.ts";
import type { Tone, View } from "@/lib/describe.ts";
import { Code } from "./Card.tsx";

const WORD: Readonly<Record<Tone, string>> = {
  allowed: "text-allowed",
  blocked: "text-blocked",
  safety: "text-safety",
  unknown: "text-unknown",
};

/** The gate itself, open or shut. It is decoration: the words below it say the same. */
function GateArt({ tone }: { tone: Tone }) {
  return (
    <div aria-hidden="true" className="relative">
      <div
        className={cx(
          "gate-art",
          tone === "allowed" && "gate-art-open",
          tone === "unknown" && "gate-art-unknown",
        )}
      />
      {tone === "unknown" && (
        <span className="absolute inset-0 flex items-center justify-center font-display text-xl text-fg">
          ?
        </span>
      )}
    </div>
  );
}

/** The state at a glance: the picture, what it means, why, and since when or until when. */
export function StatusCard({ view }: { view: View }) {
  const { override, help } = view;
  const times = override
    ? [override.text, override.left].filter(Boolean).join(", ")
    : view.duration;
  return (
    <section aria-label="Current state" className="flex flex-col items-center gap-1 text-center">
      <GateArt tone={view.tone} />
      {/* Announced when it changes. The line below it counts minutes, and is left out. */}
      <div role="status" aria-live="polite" aria-atomic="true">
        <h1 className={cx("font-display text-xl", WORD[view.tone])}>{view.headline}</h1>
        <p className="text-base text-fg">{view.explanation}</p>
      </div>
      {times && <p className="text-sm text-note tabular-nums">{times}</p>}
      {help && (help.detail || help.steps.length > 0) && (
        <div className="frame frame-quiet mt-2 flex w-full flex-col gap-2 bg-surface px-3 py-2 text-left">
          {help.detail && (
            <p className="text-sm text-fg">
              <span className="text-muted">It said: </span>
              {help.detail}
            </p>
          )}
          {help.steps.length > 0 && (
            <ol className="flex flex-col gap-2">
              {help.steps.map((step) => (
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
