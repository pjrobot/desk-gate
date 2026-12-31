/**
 * The window's one way to the shell. Every command, event and plugin call goes through here,
 * typed; nothing else imports @tauri-apps.
 *
 * Outside the shell (a browser, for development and the screenshots) the same interface is
 * served by backend.mock.ts, which invents its answers.
 */
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Zone } from "./format.ts";
import type {
  Action,
  AppInfo,
  AppState,
  CheckReport,
  ClientCandidates,
  Names,
  Outcome,
  PortCandidate,
  SettingsAnswer,
  SettingsChange,
} from "./protocol.ts";

export type Unlisten = () => void;

export interface Backend {
  /** The shell's current view of the gate. */
  appState(): Promise<AppState>;
  /** Asks the daemon for an override or its end. A refusal comes back as `error`. */
  act(action: Action): Promise<Outcome>;
  appInfo(): Promise<AppInfo>;
  /** The daemon's settings. */
  settings(): Promise<SettingsAnswer>;
  /** Changes one of them. A refusal comes back as `error`. */
  changeSettings(change: SettingsChange): Promise<SettingsAnswer>;
  /** The ports known services seem to be listening on, gated or not. */
  portCandidates(): Promise<PortCandidate[]>;
  /** The machines and accounts worth offering, gated or not, given the gated ports. */
  clientCandidates(ports: number[]): Promise<ClientCandidates>;
  /** The names of addresses, which can take a few seconds. */
  namesOf(addresses: string[]): Promise<Names>;
  /** Looks for what keeps a gated client from its answer. It can take a few seconds. */
  check(): Promise<CheckReport>;
  /** Called with every change the shell sees. */
  onChange(handler: (state: AppState) => void): Promise<Unlisten>;
  /** Called when an override asked for from the tray's menu was not carried out. */
  onActionFailed(handler: (error: string) => void): Promise<Unlisten>;
  startsAtLogin(): Promise<boolean>;
  setStartsAtLogin(on: boolean): Promise<void>;
  /** Epoch seconds. */
  now(): number;
  zone: Zone;
}

const shell: Backend = {
  appState: () => invoke<AppState>("app_state"),
  act: (action) => invoke<Outcome>("act", { action }),
  appInfo: () => invoke<AppInfo>("app_info"),
  settings: () => invoke<SettingsAnswer>("settings"),
  changeSettings: (change) => invoke<SettingsAnswer>("change_settings", { change }),
  portCandidates: () => invoke<PortCandidate[]>("port_candidates"),
  clientCandidates: (ports) => invoke<ClientCandidates>("client_candidates", { ports }),
  namesOf: (addresses) => invoke<Names>("names_of", { addresses }),
  check: () => invoke<CheckReport>("check_connection"),
  onChange: (handler) => listen<AppState>("gate-changed", (event) => handler(event.payload)),
  onActionFailed: (handler) => listen<string>("action-failed", (event) => handler(event.payload)),
  startsAtLogin: () => invoke<boolean>("starts_at_login"),
  setStartsAtLogin: (on) => invoke<void>("set_starts_at_login", { on }),
  now: () => Math.floor(Date.now() / 1000),
  zone: {},
};

export const backend: Backend = isTauri() ? shell : (await import("./backend.mock.ts")).mock;
