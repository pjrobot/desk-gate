import type { Notice } from "@/lib/describe.ts";
import { Button } from "./Button.tsx";

/** Under a safety rule, why an allow is not opening the gate. */
export function SafetyNotice({ notice }: { notice: Notice }) {
  return (
    <section aria-label="Safety rule" className="frame frame-safety bg-surface px-3 py-2 text-sm">
      <h2 className="inline font-semibold text-safety">{notice.title}</h2>{" "}
      <p className="inline text-fg">{notice.body}</p>
    </section>
  );
}

/** An override that was not carried out, in the words of whoever turned it down. */
export function ActionError({ message, onDismiss }: { message: string; onDismiss: () => void }) {
  return (
    <section
      role="alert"
      className="frame frame-blocked flex items-center justify-between gap-3 bg-surface px-3 py-2 text-sm"
    >
      <div className="min-w-0 flex-1">
        <h2 className="font-semibold text-blocked">That was not applied</h2>
        <p className="break-words text-fg">{message}</p>
      </div>
      <Button className="px-2" onClick={onDismiss}>
        Dismiss
      </Button>
    </section>
  );
}
