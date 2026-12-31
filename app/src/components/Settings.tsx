import { useId } from "react";
import type { DaemonSettings, PortCandidate } from "@/lib/protocol.ts";
import { listed, NUMBER_NAMES, suggestedPorts, typedPort } from "@/lib/settings.ts";
import { EditableList, type OnChange } from "./EditableList.tsx";
import { NumberSetting } from "./NumberSetting.tsx";

/** The ports the gate shuts, which are the same for every client. */
export function Ports({
  settings,
  candidates,
  busy,
  onChange,
}: {
  settings: DaemonSettings;
  /** The ports known services seem to be listening on. */
  candidates: PortCandidate[];
  busy: boolean;
  onChange: OnChange;
}) {
  return (
    <EditableList
      label="Gate another port"
      hint="The TCP port of a service here, such as 11434 for Ollama."
      empty="None, so the gate shuts nothing."
      entries={listed(settings, "ports")}
      busy={busy}
      read={typedPort}
      suggestions={suggestedPorts(settings, candidates)}
      onChange={onChange}
    />
  );
}

/** A row that leads to a page of the settings. */
function Row({ title, says, onOpen }: { title: string; says?: string; onOpen: () => void }) {
  return (
    <button
      type="button"
      onClick={onOpen}
      className="flex min-h-9 w-full items-center gap-3 px-1 text-left text-sm text-fg hover:bg-raised"
    >
      <span className="shrink-0">{title}</span>
      <span className="min-w-0 flex-1 truncate text-right text-muted">{says}</span>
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
  );
}

/** The app's own setting, the daemon's, and what is not needed day to day. */
export function Settings({
  startsAtLogin,
  onStartsAtLogin,
  version,
  statusLine,
  settings,
  busy,
  onChange,
  onPorts,
  onCheck,
}: {
  /** Null while it is not known, or when this system cannot do it. */
  startsAtLogin: boolean | null;
  onStartsAtLogin: (on: boolean) => void;
  version: string;
  statusLine: string;
  /** Null until the daemon has said, or when it will not. */
  settings: DaemonSettings | null;
  busy: boolean;
  onChange: OnChange;
  /** Opens the gated ports. */
  onPorts: () => void;
  /** Opens the connection check. */
  onCheck: () => void;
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
      {settings && (
        <div className="-mt-3 flex flex-col divide-y divide-border border-b border-border">
          <Row title="Gated ports" says={settings.ports.join(", ") || "none"} onOpen={onPorts} />
          <Row title="Check the connection" onOpen={onCheck} />
          {NUMBER_NAMES.map((name) => (
            <NumberSetting
              key={name}
              name={name}
              setting={settings[name]}
              busy={busy}
              onChange={onChange}
            />
          ))}
        </div>
      )}
      {settings && <p className="break-words">These are kept in {settings.file}.</p>}
      {statusLine && <p className="break-words font-mono">{statusLine}</p>}
      <p>
        desk-gate tray {version}. Closing this window leaves it in the tray; Quit is in the tray's
        menu.
      </p>
    </div>
  );
}
