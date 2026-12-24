import { useCallback, useEffect, useMemo, useState } from "react";
import { Controls } from "@/components/Controls.tsx";
import { Details } from "@/components/Footer.tsx";
import { Gated } from "@/components/Gated.tsx";
import { History } from "@/components/History.tsx";
import { ActionError, GateNotice } from "@/components/Notices.tsx";
import { StatusCard } from "@/components/StatusCard.tsx";
import { backend, type Unlisten } from "@/lib/backend.ts";
import { describe, describeChange } from "@/lib/describe.ts";
import type { Action, AppState } from "@/lib/protocol.ts";

/** How often the wording of times is brought up to date. It changes by the minute. */
const TICK_MS = 5000;

const NOTHING: AppState = { gate: null, history: [], checkedAt: 0 };

export function App() {
  const [state, setState] = useState(NOTHING);
  const [now, setNow] = useState(() => backend.now());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [version, setVersion] = useState("");
  const [startsAtLogin, setStartsAtLogin] = useState<boolean | null>(null);

  // A look never replaces a newer one, whichever order the answers arrive in.
  const take = useCallback((next: AppState) => {
    setState((held) => (held.checkedAt > next.checkedAt ? held : next));
    setNow(backend.now());
  }, []);

  useEffect(() => {
    let live = true;
    const unlisten: Unlisten[] = [];
    const keep = (off: Unlisten) => (live ? unlisten.push(off) : off());
    backend.onChange(take).then(keep, () => {});
    backend.onActionFailed(setError).then(keep, () => {});
    backend.appState().then(
      (first) => live && take(first),
      () => {},
    );
    backend.appInfo().then(
      (info) => live && setVersion(info.version),
      () => {},
    );
    backend.startsAtLogin().then(
      (on) => live && setStartsAtLogin(on),
      () => {},
    );
    const timer = setInterval(() => setNow(backend.now()), TICK_MS);
    return () => {
      live = false;
      clearInterval(timer);
      for (const off of unlisten) off();
    };
  }, [take]);

  const act = useCallback(
    async (action: Action) => {
      setBusy(true);
      setError(null);
      try {
        const outcome = await backend.act(action);
        take(outcome.state);
        setError(outcome.error);
      } catch (failure) {
        setError(String(failure));
      } finally {
        setBusy(false);
      }
    },
    [take],
  );

  const changeStartsAtLogin = useCallback(async (on: boolean) => {
    try {
      await backend.setStartsAtLogin(on);
      setStartsAtLogin(await backend.startsAtLogin());
    } catch (failure) {
      setError(`Starting at login could not be changed: ${String(failure)}`);
    }
  }, []);

  const view = useMemo(() => describe(state.gate, now, backend.zone), [state.gate, now]);
  const changes = useMemo(
    () =>
      state.history.map((change, index) => ({
        ...describeChange(change, now, backend.zone),
        key: `${change.at}-${state.history.length - index}`,
      })),
    [state.history, now],
  );

  return (
    <main className="mx-auto flex min-h-screen max-w-xl flex-col gap-2 p-2">
      <StatusCard view={view} />
      {error && <ActionError message={error} onDismiss={() => setError(null)} />}
      <GateNotice
        override={view.override}
        safety={view.safety}
        busy={busy}
        onCancel={() => act({ action: "auto" })}
      />
      {view.canOverride && (
        <Controls busy={busy} offerAutomatic={view.canGoAutomatic && !view.override} onAct={act} />
      )}
      <div className="rounded-card border border-border bg-surface">
        {view.gated && <Gated gated={view.gated} />}
        <History changes={changes} />
        <Details
          startsAtLogin={startsAtLogin}
          onStartsAtLogin={changeStartsAtLogin}
          version={version}
          statusLine={view.statusLine}
        />
      </div>
    </main>
  );
}
