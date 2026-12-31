import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Check } from "@/components/Check.tsx";
import { Controls } from "@/components/Controls.tsx";
import { Gated, gatedCount } from "@/components/Gated.tsx";
import { History } from "@/components/History.tsx";
import { ActionError, SafetyNotice } from "@/components/Notices.tsx";
import { Page, PageLink } from "@/components/Page.tsx";
import { Ports, Settings } from "@/components/Settings.tsx";
import { StatusCard } from "@/components/StatusCard.tsx";
import { backend, type Unlisten } from "@/lib/backend.ts";
import { describe, describeChange } from "@/lib/describe.ts";
import type {
  Action,
  AppState,
  ClientCandidates,
  DaemonSettings,
  Names,
  PortCandidate,
  SettingsChange,
} from "@/lib/protocol.ts";

/** How often the wording of times is brought up to date. It changes by the minute. */
const TICK_MS = 5000;

const TITLE = {
  gated: "Who is gated",
  history: "Recent changes",
  settings: "Settings",
  ports: "Gated ports",
  check: "Connection",
} as const;

const NOTHING: AppState = { gate: null, history: [], checkedAt: 0 };

const NO_CLIENTS: ClientCandidates = { machines: [], accounts: [] };

export function App() {
  const [state, setState] = useState(NOTHING);
  const [now, setNow] = useState(() => backend.now());
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [version, setVersion] = useState("");
  const [startsAtLogin, setStartsAtLogin] = useState<boolean | null>(null);
  const [settings, setSettings] = useState<DaemonSettings | null>(null);
  const [candidates, setCandidates] = useState<PortCandidate[]>([]);
  const [clientCandidates, setClientCandidates] = useState(NO_CLIENTS);
  const [names, setNames] = useState<Names>({});
  const [changing, setChanging] = useState(false);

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

  const changeSettings = useCallback(async (change: SettingsChange) => {
    setChanging(true);
    try {
      const answer = await backend.changeSettings(change);
      if (answer.settings) setSettings(answer.settings);
      return answer.error;
    } catch (failure) {
      return String(failure);
    } finally {
      setChanging(false);
    }
  }, []);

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
  const open = (page === "gated" && !view.gated) || (page === "ports" && !settings) ? null : page;

  // Asked for at the start (they say how many are gated) and with each page that shows them, and
  // again when the status names other clients: the command line can change them too.
  const clients = state.gate?.kind === "status" ? state.gate.status.clients : null;
  const wanted = open !== "history";
  // biome-ignore lint/correctness/useExhaustiveDependencies: `clients` is why it asks again.
  useEffect(() => {
    if (!wanted) return;
    let live = true;
    backend.settings().then(
      (answer) => live && setSettings(answer.settings),
      () => live && setSettings(null),
    );
    return () => {
      live = false;
    };
  }, [wanted, open, clients]);
  // Looked for each time the ports are opened: a service may have been started since.
  useEffect(() => {
    if (open !== "ports") return;
    let live = true;
    backend.portCandidates().then(
      (found) => live && setCandidates(found),
      () => live && setCandidates([]),
    );
    return () => {
      live = false;
    };
  }, [open]);
  // And who is about, each time that page is opened or the gated ports change. The names follow,
  // as they can take a while.
  const gatedPorts = open === "gated" ? settings?.ports.join(" ") : undefined;
  useEffect(() => {
    if (gatedPorts === undefined) return;
    let live = true;
    const look = async () => {
      const found = await backend.clientCandidates(
        gatedPorts.split(" ").filter(Boolean).map(Number),
      );
      if (!live) return;
      setClientCandidates(found);
      const named = await backend.namesOf(found.machines.map(({ address }) => address));
      if (live) setNames(named);
    };
    look().catch(() => {});
    return () => {
      live = false;
    };
  }, [gatedPorts]);
  const show = (next: keyof typeof TITLE, row: HTMLElement) => {
    cameFrom.current = row;
    setPage(next);
  };
  const close = useCallback(() => {
    // These two are pages of the settings.
    setPage((from) => (from === "ports" || from === "check" ? "settings" : null));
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
              title={`Who is gated (${gatedCount(view.gated, settings)})`}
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
        <Page key={open} title={TITLE[open]} view={view} onBack={close}>
          {error && <ActionError message={error} onDismiss={() => setError(null)} />}
          {open === "gated" && view.gated && (
            <Gated
              gated={view.gated}
              allowed={view.tone === "allowed"}
              settings={settings}
              candidates={clientCandidates}
              names={names}
              busy={changing}
              onChange={changeSettings}
            />
          )}
          {open === "history" && <History changes={changes} />}
          {open === "settings" && (
            <Settings
              startsAtLogin={startsAtLogin}
              onStartsAtLogin={changeStartsAtLogin}
              version={version}
              statusLine={view.statusLine}
              settings={settings}
              busy={changing}
              onChange={changeSettings}
              onPorts={() => setPage("ports")}
              onCheck={() => setPage("check")}
            />
          )}
          {open === "check" && <Check />}
          {open === "ports" && settings && (
            <Ports
              settings={settings}
              candidates={candidates}
              busy={changing}
              onChange={changeSettings}
            />
          )}
        </Page>
      )}
    </main>
  );
}
