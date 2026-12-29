import { useId } from "react";

/** The app's own setting, and what is not needed day to day: the raw status, and what this is. */
export function Settings({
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
    <div className="flex flex-1 flex-col gap-3 text-xs text-muted">
      <div className="flex min-h-9 items-center gap-3 border-b border-border pb-2 text-base text-fg">
        <span className="relative mx-0.5 flex size-5 shrink-0">
          <input
            id={id}
            type="checkbox"
            className="peer frame size-5 cursor-pointer appearance-none bg-sunken disabled:opacity-50"
            checked={startsAtLogin ?? false}
            disabled={startsAtLogin === null}
            onChange={(event) => onStartsAtLogin(event.target.checked)}
          />
          <svg
            viewBox="0 0 10 10"
            aria-hidden="true"
            focusable="false"
            shapeRendering="crispEdges"
            className="pointer-events-none invisible absolute inset-0 fill-allowed peer-checked:visible"
          >
            <path d="M8 2h1v2h-1v1h-1v1h-1v1h-1v1h-2v-1h-1v-1h-1v-2h1v1h1v1h2v-1h1v-1h1v-1h1z" />
          </svg>
        </span>
        <label htmlFor={id} className="flex-1 cursor-pointer">
          Start in the tray when I log in
        </label>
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
  );
}
