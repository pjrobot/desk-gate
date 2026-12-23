import { cx } from "@/lib/cx.ts";
import type { Notice, OverrideView } from "@/lib/describe.ts";
import { Button } from "./Button.tsx";

const FRAME = "rounded-card border p-3";

/**
 * The override in force and the way out of it, and, under a safety rule, why an allow is not
 * opening the gate. One notice carries both, so that "Back to automatic" is offered once.
 */
export function GateNotice({
  override,
  safety,
  busy,
  onCancel,
}: {
  override: OverrideView | null;
  safety: Notice | null;
  busy: boolean;
  onCancel: () => void;
}) {
  if (!override && !safety) return null;
  const tone = safety
    ? "border-safety bg-safety-tint"
    : override?.mode === "allow"
      ? "border-allowed bg-allowed-tint"
      : "border-blocked bg-blocked-tint";
  return (
    <section aria-label={safety ? "Safety rule" : "Override"} className={cx(FRAME, tone)}>
      {safety && (
        <div className="text-sm text-fg">
          <h2 className="inline font-semibold text-safety">{safety.title}</h2>{" "}
          <p className="inline">{safety.body}</p>
        </div>
      )}
      {override && (
        <div
          className={cx(
            "flex flex-wrap items-center justify-between gap-x-3 gap-y-2",
            safety && "mt-2",
          )}
        >
          <div className="min-w-0">
            <p className={cx("text-sm text-fg", !safety && "font-semibold")}>{override.text}</p>
            {override.left && <p className="text-xs text-muted tabular-nums">{override.left}</p>}
          </div>
          <Button kind="primary" disabled={busy} onClick={onCancel}>
            Back to automatic
          </Button>
        </div>
      )}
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
          <p className="break-words text-sm text-fg">{message}</p>
        </div>
        <Button onClick={onDismiss}>Dismiss</Button>
      </div>
    </section>
  );
}
