import { useId } from "react";

/** The app's own settings, and what it is. */
export function Footer({
  startsAtLogin,
  onStartsAtLogin,
  version,
  statusLine,
}: {
  /** Null while it is not known, or when this system cannot do it. */
  startsAtLogin: boolean | null;
  onStartsAtLogin: (on: boolean) => void;
  version: string;
  statusLine: string;
}) {
  const id = useId();
  return (
    <footer className="flex flex-col gap-3 px-1 pb-2 text-xs text-muted">
      <div className="flex items-center gap-2 text-sm text-fg">
        <input
          id={id}
          type="checkbox"
          className="size-4 accent-accent"
          checked={startsAtLogin ?? false}
          disabled={startsAtLogin === null}
          onChange={(event) => onStartsAtLogin(event.target.checked)}
        />
        <label htmlFor={id}>Start in the tray when I log in</label>
      </div>
      {statusLine && <p className="break-words font-mono">{statusLine}</p>}
      <p>
        desk-gate tray {version}. Closing this window leaves it in the tray; Quit is in the tray's
        menu.
      </p>
    </footer>
  );
}
