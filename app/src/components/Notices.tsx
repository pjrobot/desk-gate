import { cx } from "@/lib/cx.ts";
import type { Notice, OverrideView } from "@/lib/describe.ts";
import { Button } from "./Button.tsx";

const FRAME = "rounded-card border p-4";

/** Why an allow is not opening the gate. */
export function SafetyNote({ notice }: { notice: Notice }) {
  return (
    <section aria-label="Safety rule" className={cx(FRAME, "border-safety bg-safety-tint")}>
      <h2 className="text-sm font-semibold text-safety">{notice.title}</h2>
      <p className="mt-1 text-sm text-fg">{notice.body}</p>
    </section>
  );
}

/** The override in force, how long it has left, and the way out of it. */
export function OverrideBanner({
  override,
  busy,
  onCancel,
}: {
  override: OverrideView;
  busy: boolean;
  onCancel: () => void;
}) {
  const tone = override.waiting
    ? "border-safety bg-safety-tint"
    : override.mode === "allow"
      ? "border-allowed bg-allowed-tint"
      : "border-blocked bg-blocked-tint";
  return (
    <section aria-label="Override" className={cx(FRAME, tone)}>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0">
          <h2 className="text-sm font-semibold text-fg">
            {override.waiting ? "Override, waiting" : "Override"}
          </h2>
          <p className="text-sm text-fg">{override.text}</p>
          {override.left && <p className="text-sm text-muted tabular-nums">{override.left}</p>}
        </div>
        <Button kind="primary" disabled={busy} onClick={onCancel}>
          Back to automatic
        </Button>
      </div>
    </section>
  );
}

/** An override that was not carried out, in the words of whoever turned it down. */
export function ActionError({ message, onDismiss }: { message: string; onDismiss: () => void }) {
  return (
    <section role="alert" className={cx(FRAME, "border-blocked bg-blocked-tint")}>
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <h2 className="text-sm font-semibold text-blocked">The override was not applied</h2>
          <p className="mt-1 break-words text-sm text-fg">{message}</p>
        </div>
        <Button onClick={onDismiss}>Dismiss</Button>
      </div>
    </section>
  );
}
