import { type FormEvent, type RefObject, useId, useState } from "react";
import { customSeconds } from "@/lib/format.ts";
import { Button, type On } from "./Button.tsx";

function Field({
  label,
  value,
  invalid,
  describedBy,
  onChange,
}: {
  label: string;
  value: string;
  invalid: boolean;
  describedBy: string;
  onChange: (value: string) => void;
}) {
  const id = useId();
  return (
    <div className="flex min-w-0 flex-1 flex-col items-center gap-2">
      <label htmlFor={id} className="text-sm text-fg">
        {label}
      </label>
      <input
        id={id}
        type="text"
        inputMode="numeric"
        autoComplete="off"
        value={value}
        aria-invalid={invalid}
        aria-describedby={describedBy}
        onChange={(event) => onChange(event.target.value)}
        className="frame min-h-10 w-full bg-sunken text-center font-display text-lg text-fg tabular-nums"
      />
    </div>
  );
}

/** A length of the person's own, asked for over the window. */
export function CustomLength({
  dialog,
  on,
  onApply,
}: {
  dialog: RefObject<HTMLDialogElement | null>;
  /** What applying it goes with: the override in force, or nothing yet. */
  on: On;
  onApply: (seconds: number) => void;
}) {
  const [hours, setHours] = useState("2");
  const [minutes, setMinutes] = useState("0");
  const [problem, setProblem] = useState<string | null>(null);
  const titleId = useId();
  const noteId = useId();

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const length = customSeconds(hours, minutes);
    if ("error" in length) {
      setProblem(length.error);
      return;
    }
    dialog.current?.close();
    onApply(length.seconds);
  };

  return (
    <dialog
      ref={dialog}
      aria-labelledby={titleId}
      onClose={() => setProblem(null)}
      className="frame m-auto w-72 bg-surface"
    >
      <form onSubmit={submit}>
        <h2 id={titleId} className="py-3 text-center font-display text-lg text-fg">
          Custom length
        </h2>
        <div className="flex flex-col gap-4 border-t border-border p-4">
          <div className="flex gap-5">
            <Field
              label="Hours"
              value={hours}
              invalid={problem !== null}
              describedBy={noteId}
              onChange={(value) => {
                setHours(value);
                setProblem(null);
              }}
            />
            <Field
              label="Minutes"
              value={minutes}
              invalid={problem !== null}
              describedBy={noteId}
              onChange={(value) => {
                setMinutes(value);
                setProblem(null);
              }}
            />
          </div>
          {/* The note gives way to what is wrong with the length, so nothing below it moves. */}
          <p
            id={noteId}
            aria-live="polite"
            className={
              problem ? "text-center text-xs text-blocked" : "text-center text-xs text-muted"
            }
          >
            {problem ?? "Up to 7 days."}
          </p>
          <div className="grid grid-cols-2 gap-5">
            <Button size="large" onClick={() => dialog.current?.close()}>
              Cancel
            </Button>
            <Button size="large" type="submit" on={on}>
              Apply
            </Button>
          </div>
        </div>
      </form>
    </dialog>
  );
}
