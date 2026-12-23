import { useId } from "react";
import { Fold } from "./Card.tsx";

/** The app's own setting, and what is not needed day to day: the raw status, and what this is. */
export function Details({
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
    <Fold title="Settings and details">
      <div className="flex flex-col gap-2 text-xs text-muted">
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
        <p>
          The daemon decides who may override: the person at the desk, or an administrator. No
          override gets past the memory floor or the GPU cooldown.
        </p>
        {statusLine && <p className="break-words font-mono">{statusLine}</p>}
        <p>
          desk-gate tray {version}. Closing this window leaves it in the tray; Quit is in the tray's
          menu.
        </p>
      </div>
    </Fold>
  );
}
