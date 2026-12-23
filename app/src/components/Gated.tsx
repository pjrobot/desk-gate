import type { Gated as GatedClients } from "@/lib/describe.ts";
import { Fold } from "./Card.tsx";

function Names({ label, names }: { label: string; names: string[] }) {
  if (names.length === 0) return null;
  return (
    <div className="flex flex-col gap-1">
      <dt className="text-xs text-muted">{label}</dt>
      <dd className="flex flex-wrap gap-2">
        {names.map((name) => (
          <span
            key={name}
            className="break-all rounded-control bg-sunken px-2 py-1 font-mono text-xs text-fg"
          >
            {name}
          </span>
        ))}
      </dd>
    </div>
  );
}

/** Who the gate applies to, as far as the daemon says. Everyone else is never affected. */
export function Gated({ gated }: { gated: GatedClients }) {
  const count = gated.addresses.length + gated.users.length;
  return (
    <Fold title="Who is gated" note={count === 0 ? "nobody" : String(count)}>
      {count === 0 ? (
        <p className="text-sm text-fg">
          Nobody: the daemon has no addresses or users configured, so the gate affects no one. Add
          them to its configuration file and restart it.
        </p>
      ) : (
        <dl className="flex flex-col gap-2">
          <Names label="Addresses" names={gated.addresses} />
          <Names label="Local users" names={gated.users} />
        </dl>
      )}
      <p className="mt-2 text-xs text-muted">
        Everyone else is never affected. The gated ports are in the daemon's configuration; it does
        not report them.
      </p>
    </Fold>
  );
}
