import { type FormEvent, useId, useRef, useState } from "react";
import type { Listed } from "@/lib/settings.ts";
import { Button } from "./Button.tsx";
import type { OnChange } from "./EditableList.tsx";

/** A button that opens a dialog to say what a client is called. */
export function Label({
  entry: { list, value, label },
  name,
  busy,
  onChange,
}: {
  entry: Listed;
  /** The machine's name on the network, to start from. */
  name: string | undefined;
  busy: boolean;
  onChange: OnChange;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [text, setText] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const titleId = useId();
  const noteId = useId();
  const says = label === undefined ? `Label ${value}` : `Change the label of ${value}`;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    const typed = text.trim() || undefined;
    const error =
      typed === label
        ? null
        : await onChange({ change: "label", list, value, label: typed ?? null });
    setProblem(error);
    if (error === null) dialog.current?.close();
  };

  return (
    <>
      <Button
        className="size-7 min-h-7 shrink-0"
        aria-label={says}
        title={says}
        onClick={() => {
          setText(label ?? name ?? "");
          setProblem(null);
          dialog.current?.showModal();
        }}
      >
        <svg
          viewBox="0 0 8 8"
          aria-hidden="true"
          focusable="false"
          shapeRendering="crispEdges"
          className="size-3 fill-fg"
        >
          <path d="M5 0h2v1h1v2h-1v1h-1v1h-1v1h-1v1h-1v1h-3v-3h1v-1h1v-1h1v-1h1v-1h1z" />
        </svg>
      </Button>
      <dialog ref={dialog} aria-labelledby={titleId} className="frame m-auto w-72 bg-surface">
        <form onSubmit={submit}>
          <h2 id={titleId} className="break-all px-4 py-3 text-center font-display text-lg text-fg">
            {value}
          </h2>
          <div className="flex flex-col gap-4 border-t border-border p-4">
            <input
              type="text"
              autoComplete="off"
              aria-label="Label"
              aria-invalid={problem !== null}
              aria-describedby={noteId}
              value={text}
              onChange={(event) => {
                setText(event.target.value);
                setProblem(null);
              }}
              className="frame min-h-10 bg-sunken px-2 text-sm text-fg"
            />
            <p
              id={noteId}
              aria-live="polite"
              className={
                problem
                  ? "break-words text-center text-xs text-blocked"
                  : "text-center text-xs text-muted"
              }
            >
              {problem ?? "What you call it, such as Kitchen laptop. Leave it empty for none."}
            </p>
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
