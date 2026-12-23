import type { ChangeView } from "@/lib/describe.ts";
import { Card } from "./Card.tsx";
import { StateIcon } from "./StateIcon.tsx";

/** The changes the app has seen since it started, newest first. */
export function History({ changes }: { changes: (ChangeView & { key: string })[] }) {
  return (
    <Card title="Recent changes">
      {changes.length === 0 ? (
        <p className="text-sm text-muted">Nothing yet.</p>
      ) : (
        <ol className="flex flex-col gap-2">
          {changes.map((change) => (
            <li key={change.key} className="flex items-start gap-2 text-sm text-fg">
              <StateIcon state={change.icon} className="mt-0.5 size-4 shrink-0" />
              <span className="w-28 shrink-0 text-muted tabular-nums">{change.at}</span>
              <span className="min-w-0 flex-1 break-words">{change.text}</span>
            </li>
          ))}
        </ol>
      )}
      <p className="mt-3 text-xs text-muted">
        As seen by this app since it started. The daemon's own log has every change:{" "}
        <span className="font-mono">journalctl -u desk-gate</span>
      </p>
    </Card>
  );
}
