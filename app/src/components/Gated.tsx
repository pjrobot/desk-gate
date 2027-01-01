import { cx } from "@/lib/cx.ts";
import type { Gated as GatedClients } from "@/lib/describe.ts";
import type { ClientCandidates, DaemonSettings, Names } from "@/lib/protocol.ts";
import { clientsIn, suggestedClients, typedClient } from "@/lib/settings.ts";
import { EditableList, type OnChange } from "./EditableList.tsx";
import { Label } from "./Label.tsx";

/** What a gated name is, drawn and said: a machine's address or an account on this one. */
const KIND = {
  address: { says: "Address", path: "M0 0h12v8h-5v1h2v1h-6v-1h2v-1h-5zM1 1v6h10v-6z" },
  user: { says: "Local user", path: "M4 0h4v1h1v3h-1v1h-4v-1h-1v-3h1zM2 6h8v1h1v3h-10v-3h1z" },
} as const;

function Kind({ kind }: { kind: keyof typeof KIND }) {
  return (
    <>
      <svg
        viewBox="0 0 12 10"
        aria-hidden="true"
        focusable="false"
        shapeRendering="crispEdges"
        className="h-4 w-5 shrink-0 fill-fg"
      >
        <path fillRule="evenodd" d={KIND[kind].path} />
      </svg>
      <span className="sr-only">{KIND[kind].says}: </span>
    </>
  );
}

function Verdict({ allowed }: { allowed: boolean }) {
  return (
    <span className={cx("shrink-0", allowed ? "text-allowed" : "text-blocked")}>
      {allowed ? "Allowed" : "Blocked"}
    </span>
  );
}

/** How many there are, for the row that leads here. */
export function gatedCount(gated: GatedClients, settings: DaemonSettings | null): string {
  const users = settings?.gates_users === false ? 0 : gated.users.length;
  const count = gated.addresses.length + users;
  return count === 0 ? "nobody" : String(count);
}

/** Who the gate applies to, and the way to change it. Everyone else is never affected. */
export function Gated({
  gated,
  allowed,
  settings,
  candidates,
  names,
  busy,
  onChange,
}: {
  gated: GatedClients;
  allowed: boolean;
  /** Null until the daemon has said, or when it will not: then the list can only be read. */
  settings: DaemonSettings | null;
  /** Who might be worth adding. */
  candidates: ClientCandidates;
  names: Names;
  busy: boolean;
  onChange: OnChange;
}) {
  if (settings) {
    return (
      <EditableList
        label="Gate another client"
        hint={
          settings.gates_users
            ? "A machine's address, or the name of a user on this one."
            : "A machine's address. Users of this one can't be gated on Windows yet."
        }
        empty="Nobody yet, so the gate affects no one."
        entries={clientsIn(settings)}
        busy={busy}
        read={typedClient}
        suggestions={suggestedClients(settings, candidates, names)}
        before={(entry) => <Kind kind={entry.list === "users" ? "user" : "address"} />}
        after={(entry) => (
          <>
            {entry.list === "users" && !settings.gates_users ? (
              <span className="shrink-0 text-muted">Not gated</span>
            ) : (
              <Verdict allowed={allowed} />
            )}
            {settings.labels && (
              <Label entry={entry} name={names[entry.value]} busy={busy} onChange={onChange} />
            )}
          </>
        )}
        onChange={onChange}
      />
    );
  }
  const clients = [
    ...gated.addresses.map((name) => ({ name, kind: "address" as const })),
    ...gated.users.map((name) => ({ name, kind: "user" as const })),
  ];
  if (clients.length === 0) {
    return <p className="text-sm text-fg">Nobody yet, so the gate affects no one.</p>;
  }
  return (
    <ul>
      {clients.map(({ name, kind }) => (
        <li
          key={name}
          className="flex min-h-10 items-center gap-3 border-t border-border py-1 text-sm text-fg first:border-t-0"
        >
          <Kind kind={kind} />
          <span className="min-w-0 flex-1 break-all">{name}</span>
          <Verdict allowed={allowed} />
        </li>
      ))}
    </ul>
  );
}
