import type { ChangeView } from "@/lib/describe.ts";
import { Fold } from "./Card.tsx";
import { StateIcon } from "./StateIcon.tsx";

/** The changes the app has seen since it started, newest first. */
export function History({ changes }: { changes: (ChangeView & { key: string })[] }) {
  return (
    <Fold title={`Recent changes (${changes.length})`}>
      {changes.length === 0 ? (
        <p className="text-sm text-muted">Nothing yet.</p>
      ) : (
        <ol>
          {changes.map((change) => (
            <li
              key={change.key}
              className="flex min-h-8 items-center gap-2 border-t border-border py-1 text-sm text-fg first:border-t-0"
            >
              <StateIcon state={change.icon} className="size-4 shrink-0" />
              <span className="min-w-0 flex-1 break-words">{change.text}</span>
              <span className="shrink-0 text-xs text-muted tabular-nums">{change.at}</span>
            </li>
          ))}
        </ol>
      )}
      <p className="mt-2 text-xs text-muted">
        As seen by this app since it started. The daemon's own log has every change:{" "}
        <span className="font-mono">journalctl -u desk-gate</span>
      </p>
    </Fold>
  );
}
