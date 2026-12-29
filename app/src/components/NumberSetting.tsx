import { type FormEvent, useId, useRef, useState } from "react";
import type { NumberName, NumberValue } from "@/lib/protocol.ts";
import { NUMBERS, numberSays, typedNumber } from "@/lib/settings.ts";
import { Button } from "./Button.tsx";
import type { OnChange } from "./EditableList.tsx";
import { Lock } from "./Lock.tsx";

const ROW = "flex min-h-9 w-full items-center gap-3 px-1 text-left text-sm text-fg";

/** A setting that is one number: a row that says it, and a dialog over the window to change it. */
export function NumberSetting({
  name,
  setting,
  file,
  busy,
  onChange,
}: {
  name: NumberName;
  setting: NumberValue;
  file: string;
  busy: boolean;
  onChange: OnChange;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [text, setText] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const titleId = useId();
  const noteId = useId();
  const { label, unit, explains } = NUMBERS[name];
  const says = <span className="shrink-0 text-muted">{numberSays(name, setting.value)}</span>;

  if (setting.from === "file") {
    return (
      <div className={ROW}>
        <span className="flex-1">{label}</span>
        {says}
        <Lock file={file} />
      </div>
    );
  }

  const change = async (value: number | null) => {
    const error = await onChange({ change: "set", setting: name, value });
    setProblem(error);
    if (error === null) dialog.current?.close();
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    const typed = typedNumber(text);
    if ("error" in typed) setProblem(typed.error);
    else if (typed.value === setting.value) dialog.current?.close();
    else change(typed.value);
  };

  return (
    <>
      <button
        type="button"
        className={`${ROW} hover:bg-raised`}
        onClick={() => {
          setText(String(setting.value));
          setProblem(null);
          dialog.current?.showModal();
        }}
      >
        <span className="flex-1">{label}</span>
        {says}
        <svg
          viewBox="0 0 5 8"
          aria-hidden="true"
          focusable="false"
          shapeRendering="crispEdges"
          className="h-3 w-3 shrink-0 fill-fg"
        >
          <path d="M0 0h2v1h1v1h1v1h1v2h-1v1h-1v1h-1v1h-2v-1h1v-1h1v-1h1v-2h-1v-1h-1v-1h-1z" />
        </svg>
      </button>
      <dialog ref={dialog} aria-labelledby={titleId} className="frame m-auto w-72 bg-surface">
        <form onSubmit={submit}>
          <h2 id={titleId} className="py-3 text-center font-display text-lg text-fg">
            {label}
          </h2>
          <div className="flex flex-col gap-4 border-t border-border p-4">
            <div className="flex items-center justify-center gap-3">
              <input
                type="text"
                inputMode="numeric"
                autoComplete="off"
                aria-label={`${label}, in ${unit}`}
                aria-invalid={problem !== null}
                aria-describedby={noteId}
                value={text}
                onChange={(event) => {
                  setText(event.target.value);
                  setProblem(null);
                }}
                className="frame min-h-10 w-28 bg-sunken text-center font-display text-lg text-fg tabular-nums"
              />
              <span className="text-sm text-fg">{unit}</span>
            </div>
            <p
              id={noteId}
              aria-live="polite"
              className={
                problem
                  ? "break-words text-center text-xs text-blocked"
                  : "text-center text-xs text-muted"
              }
            >
              {problem ??
                (busy
                  ? "Waiting for the password…"
                  : `${explains} Changing it asks for an administrator's password.`)}
            </p>
            {setting.from === "daemon" && (
              <Button disabled={busy} onClick={() => change(null)}>
                Back to the default
              </Button>
            )}
            <div className="grid grid-cols-2 gap-5">
              <Button size="large" onClick={() => dialog.current?.close()}>
                Cancel
              </Button>
              <Button size="large" type="submit" on="picked" disabled={busy}>
                Apply
              </Button>
            </div>
          </div>
        </form>
      </dialog>
    </>
  );
}
