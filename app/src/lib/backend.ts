/**
 * The window's one way to the shell. Every command, event and plugin call goes through here,
 * typed; nothing else imports @tauri-apps.
 *
 * Outside the shell (a browser, for development and the screenshots) the same interface is
 * served by backend.mock.ts, which invents its answers.
 */
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { disable, enable, isEnabled } from "@tauri-apps/plugin-autostart";
import type { Zone } from "./format.ts";
import type {
  Action,
  AppInfo,
  AppState,
  Outcome,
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
  /** Changes one of them. All but adding may wait while the system asks for a password. */
  changeSettings(change: SettingsChange): Promise<SettingsAnswer>;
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
  onChange: (handler) => listen<AppState>("gate-changed", (event) => handler(event.payload)),
  onActionFailed: (handler) => listen<string>("action-failed", (event) => handler(event.payload)),
  startsAtLogin: () => isEnabled(),
  setStartsAtLogin: (on) => (on ? enable() : disable()),
  now: () => Math.floor(Date.now() / 1000),
  zone: {},
};

export const backend: Backend = isTauri() ? shell : (await import("./backend.mock.ts")).mock;
