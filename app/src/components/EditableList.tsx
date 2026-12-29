import { type FormEvent, type ReactNode, useId, useRef, useState } from "react";
import type { SettingsChange } from "@/lib/protocol.ts";
import type { Listed, Typed } from "@/lib/settings.ts";
import { Button } from "./Button.tsx";
import { Lock, LockNote } from "./Lock.tsx";

/** Makes a change and says why it was not made, or null. */
export type OnChange = (change: SettingsChange) => Promise<string | null>;

/**
 * Entries the person can add to and take out of. The field comes first, so that it stays where
 * it is however long the list is.
 */
export function EditableList({
  label,
  hint,
  empty,
  entries,
  file,
  busy,
  read,
  before,
  after,
  onChange,
}: {
  /** What the field is for. */
  label: string;
  /** Under the field, until there is something wrong to say. */
  hint: string;
  empty: string;
  entries: Listed[];
  file: string;
  busy: boolean;
  read: (text: string) => Typed;
  before?: (entry: Listed) => ReactNode;
  after?: (entry: Listed) => ReactNode;
  onChange: OnChange;
}) {
  const [text, setText] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [removing, setRemoving] = useState(false);
  const field = useRef<HTMLInputElement>(null);
  const id = useId();
  const noteId = useId();

  const add = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    const typed = read(text);
    if ("error" in typed) {
      setProblem(typed.error);
      return;
    }
    const error = await onChange({ change: "add", ...typed });
    setProblem(error);
    if (error === null) setText("");
  };
  const remove = async ({ list, value }: Listed, button: HTMLElement) => {
    if (busy) return;
    setProblem(null);
    setRemoving(true);
    setProblem(await onChange({ change: "remove", list, value }));
    setRemoving(false);
    // Its button goes with an entry: on to what is always there.
    requestAnimationFrame(() => button.isConnected || field.current?.focus());
  };

  return (
    <>
      <form onSubmit={add} className="flex flex-col gap-2 px-0.5 pt-1">
        <label htmlFor={id} className="text-sm text-fg">
          {label}
        </label>
        <div className="flex gap-3">
          <input
            ref={field}
            id={id}
            type="text"
            autoComplete="off"
            autoCapitalize="off"
            spellCheck={false}
            value={text}
            aria-invalid={problem !== null}
            aria-describedby={noteId}
            onChange={(event) => {
              setText(event.target.value);
              setProblem(null);
            }}
            className="frame min-h-8 min-w-0 flex-1 bg-sunken px-2 text-sm text-fg"
          />
          <Button type="submit" className="w-16" disabled={busy}>
            Add
          </Button>
        </div>
        <p
          id={noteId}
          aria-live="polite"
          className={problem ? "break-words text-xs text-blocked" : "text-xs text-muted"}
        >
          {problem ?? hint}
        </p>
      </form>
      {entries.length === 0 ? (
        <p className="border-t border-border pt-2 text-sm text-fg">{empty}</p>
      ) : (
        <ul className="border-t border-border">
          {entries.map((entry) => (
            <li
              key={`${entry.list} ${entry.value}`}
              className="flex min-h-10 items-center gap-3 border-t border-border py-1 text-sm text-fg first:border-t-0"
            >
              {before?.(entry)}
              <span className="min-w-0 flex-1 break-all">{entry.value}</span>
              {after?.(entry)}
              <span className="flex w-8 shrink-0 justify-center">
                {entry.managed ? (
                  <Lock file={file} />
                ) : (
                  <Button
                    className="size-7 min-h-7"
                    aria-label={`Remove ${entry.value}`}
                    title={`Remove ${entry.value}`}
                    // Not `disabled`, which would drop the focus while the password is asked for.
                    aria-disabled={busy}
                    onClick={(event) => remove(entry, event.currentTarget)}
                  >
                    <svg
                      viewBox="0 0 7 7"
                      aria-hidden="true"
                      focusable="false"
                      shapeRendering="crispEdges"
                      className="size-3 fill-fg"
                    >
                      <path d="M0 0h2v1h1v1h1v-1h1v-1h2v2h-1v1h-1v1h1v1h1v2h-2v-1h-1v-1h-1v1h-1v1h-2v-2h1v-1h1v-1h-1v-1h-1z" />
                    </svg>
                  </Button>
                )}
              </span>
            </li>
          ))}
        </ul>
      )}
      <div className="mt-auto flex flex-col gap-1 pb-1">
        {entries.some((entry) => entry.managed) && <LockNote file={file} />}
        <p aria-live="polite" className="text-xs text-muted">
          {removing
            ? "Waiting for the password…"
            : "Removing asks for an administrator's password."}
        </p>
      </div>
    </>
  );
}
