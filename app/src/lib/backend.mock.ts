/**
 * A stand-in for the shell, for a browser: `?scene=<name>` picks what it shows, `&theme=dark`
 * or `light` pins the theme, and `&refuse` makes it turn overrides down as the daemon would
 * for someone who is not at the desk. `&windows` is a daemon that can't gate users. Its clock stands still, so a screenshot is the same
 * every time.
 */
import type { Backend } from "./backend.ts";
import type {
  Action,
  AppState,
  DaemonSettings,
  Gate,
  Outcome,
  SettingsAnswer,
  SettingsChange,
} from "./protocol.ts";
import {
  CLIENT_CANDIDATES,
  GATES,
  NAMES,
  NOW,
  PORT_CANDIDATES,
  REPORT,
  SCENE_NAMES,
  type SceneName,
  SETTINGS,
  scene,
} from "./scenes.ts";

const params = new URLSearchParams(globalThis.location?.search ?? "");
const theme = params.get("theme");
if (theme === "dark" || theme === "light") document.documentElement.dataset.theme = theme;

const asked = params.get("scene") ?? "in_use";
const name = SCENE_NAMES.find((known) => known === asked) ?? ("in_use" satisfies SceneName);

let state: AppState = scene(name);
let startsAtLogin = true;
let settings: DaemonSettings =
  name === "nothing_gated"
    ? { ...SETTINGS, sources: [], users: [] }
    : { ...SETTINGS, gates_users: !params.has("windows") };
const listeners = new Set<(state: AppState) => void>();

function after(action: Action): Gate {
  if (action.action === "auto") return GATES.in_use;
  const verdict = action.mode === "allow" ? "allowed" : "blocked";
  const until = action.seconds === null ? undefined : NOW + action.seconds;
  const clock = until === undefined ? "" : new Date(until * 1000).toISOString().slice(11, 16);
  const reason = until === undefined ? "override" : `override until ${clock}`;
  const clients = GATES.in_use.status.clients;
  return {
    kind: "status",
    status: {
      verdict,
      since: NOW,
      reason,
      clients,
      override: { mode: action.mode, ...(until === undefined ? {} : { until }) },
    },
    statusLine: `desk-gate: clients (${clients}) ${verdict} since Mon 18:20 - ${reason}`,
    gpuDetail: null,
  };
}

async function act(action: Action): Promise<Outcome> {
  if (params.has("refuse")) {
    return { error: "only the user at the desk, or root, may override the gate", state };
  }
  const gate = after(action);
  state = { gate, history: [{ at: NOW, gate }, ...state.history], checkedAt: NOW };
  for (const listener of listeners) listener(state);
  return { error: null, state };
}

async function changeSettings(change: SettingsChange): Promise<SettingsAnswer> {
  if (params.has("refuse")) {
    return { error: "root can't be gated", settings };
  }
  if (change.change === "set") {
    const { setting, value } = change;
    const held = settings[setting];
    settings = { ...settings, [setting]: { ...held, value: value ?? held.default } };
  } else if (change.change === "label") {
    const { [change.value]: _, ...labels } = settings.labels ?? {};
    if (change.label !== null) labels[change.value] = change.label;
    settings = { ...settings, labels };
  } else {
    const { list, value } = change;
    const others = settings[list].filter((entry) => entry !== value);
    settings = { ...settings, [list]: change.change === "add" ? [...others, value] : others };
  }
  return { error: null, settings };
}

export const mock: Backend = {
  settings: async () => ({ error: null, settings }),
  changeSettings,
  portCandidates: async () => PORT_CANDIDATES,
  clientCandidates: async () =>
    settings.gates_users ? CLIENT_CANDIDATES : { ...CLIENT_CANDIDATES, accounts: [] },
  namesOf: async () => NAMES,
  check: async () => REPORT,
  appState: async () => state,
  act,
  appInfo: async () => ({ version: "0.0.0-mock", socket: "/run/desk-gate/desk-gate.sock" }),
  onChange: async (handler) => {
    listeners.add(handler);
    return () => listeners.delete(handler);
  },
  onActionFailed: async () => () => {},
  startsAtLogin: async () => startsAtLogin,
  setStartsAtLogin: async (on) => {
    startsAtLogin = on;
  },
  now: () => NOW,
  zone: { locale: "en-GB", timeZone: "UTC" },
};
