import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Controls } from "@/components/Controls.tsx";
import { Gated, gatedCount } from "@/components/Gated.tsx";
import { History } from "@/components/History.tsx";
import { ActionError, SafetyNotice } from "@/components/Notices.tsx";
import { Page, PageLink } from "@/components/Page.tsx";
import { Settings } from "@/components/Settings.tsx";
import { StatusCard } from "@/components/StatusCard.tsx";
import { backend, type Unlisten } from "@/lib/backend.ts";
import { describe, describeChange } from "@/lib/describe.ts";
import type { Action, AppState } from "@/lib/protocol.ts";

/** How often the wording of times is brought up to date. It changes by the minute. */
const TICK_MS = 5000;

const TITLE = {
  gated: "Who is gated",
  history: "Recent changes",
  settings: "Settings",
} as const;

const NOTHING: AppState = { gate: null, history: [], checkedAt: 0 };

export function App() {
  const [state, setState] = useState(NOTHING);
  const [now, setNow] = useState(() => backend.now());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [version, setVersion] = useState("");
  const [startsAtLogin, setStartsAtLogin] = useState<boolean | null>(null);

  const [page, setPage] = useState<keyof typeof TITLE | null>(null);
  const cameFrom = useRef<HTMLElement>(null);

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

  // A page about clients nobody can name any more gives way to the reason why.
  const open = page === "gated" && !view.gated ? null : page;
  const show = (next: keyof typeof TITLE, row: HTMLElement) => {
    cameFrom.current = row;
    setPage(next);
  };
  const close = useCallback(() => {
    setPage(null);
    // Back to the row that led to the page, once it is on screen again.
    requestAnimationFrame(() => cameFrom.current?.focus());
  }, []);

  return (
    <main className="mx-auto flex min-h-screen max-w-md flex-col gap-4 p-3">
      {/* Kept while a page is open, so that a length picked here is still picked after it. */}
      <div className={open ? "hidden" : "flex flex-1 flex-col justify-between gap-4"}>
        <StatusCard view={view} />
        {error && <ActionError message={error} onDismiss={() => setError(null)} />}
        {view.safety && <SafetyNotice notice={view.safety} />}
        {view.canOverride && <Controls override={view.override} busy={busy} onAct={act} />}
        <nav aria-label="More" className="flex flex-col gap-2.5 px-0.5 pb-0.5">
          {view.gated && (
            <PageLink
              title={`Who is gated (${gatedCount(view.gated)})`}
              onOpen={(row) => show("gated", row)}
            />
          )}
          <PageLink
            title={`Recent changes (${changes.length})`}
            onOpen={(row) => show("history", row)}
          />
          <PageLink title="Settings" onOpen={(row) => show("settings", row)} />
        </nav>
      </div>
      {open && (
        <Page title={TITLE[open]} view={view} onBack={close}>
          {error && <ActionError message={error} onDismiss={() => setError(null)} />}
          {open === "gated" && view.gated && (
            <Gated gated={view.gated} allowed={view.tone === "allowed"} />
          )}
          {open === "history" && <History changes={changes} />}
          {open === "settings" && (
            <Settings
              startsAtLogin={startsAtLogin}
              onStartsAtLogin={changeStartsAtLogin}
              version={version}
              statusLine={view.statusLine}
            />
          )}
        </Page>
      )}
    </main>
  );
}
