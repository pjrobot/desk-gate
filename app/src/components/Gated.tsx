import { cx } from "@/lib/cx.ts";
import type { Gated as GatedClients } from "@/lib/describe.ts";

/** What a gated name is, drawn and said: a machine's address or an account on this one. */
const KIND = {
  address: { says: "Address", path: "M0 0h12v8h-5v1h2v1h-6v-1h2v-1h-5zM1 1v6h10v-6z" },
  user: { says: "Local user", path: "M4 0h4v1h1v3h-1v1h-4v-1h-1v-3h1zM2 6h8v1h1v3h-10v-3h1z" },
} as const;

function Client({
  name,
  kind,
  allowed,
}: {
  name: string;
  kind: keyof typeof KIND;
  allowed: boolean;
}) {
  return (
    <li className="flex min-h-8 items-center gap-3 border-t border-border py-1 text-sm text-fg first:border-t-0">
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
      <span className="min-w-0 flex-1 break-all">{name}</span>
      <span className={cx("shrink-0", allowed ? "text-allowed" : "text-blocked")}>
        {allowed ? "Allowed" : "Blocked"}
      </span>
    </li>
  );
}

/** How many there are, for the row that leads here. */
export function gatedCount(gated: GatedClients): string {
  const count = gated.addresses.length + gated.users.length;
  return count === 0 ? "nobody" : String(count);
}

/** Who the gate applies to, as far as the daemon says. Everyone else is never affected. */
export function Gated({ gated, allowed }: { gated: GatedClients; allowed: boolean }) {
  const count = gated.addresses.length + gated.users.length;
  return (
    <>
      {count === 0 ? (
        <p className="text-sm text-fg">
          Nobody: the daemon has no addresses or users configured, so the gate affects no one. Add
          them to its configuration file and restart it.
        </p>
      ) : (
        <ul>
          {gated.addresses.map((name) => (
            <Client key={name} name={name} kind="address" allowed={allowed} />
          ))}
          {gated.users.map((name) => (
            <Client key={name} name={name} kind="user" allowed={allowed} />
          ))}
        </ul>
      )}
      <p className="mt-auto pb-1 text-xs text-muted">
        Everyone else is never affected. The gated ports are in the daemon's configuration; it does
        not report them.
      </p>
    </>
  );
}
