import { invoke } from "@tauri-apps/api/core";
import type {
  Config,
  Detection,
  Display,
  InputProtocol,
  LanPanel,
  PairingSnapshot,
  Side,
  StateSnapshot,
  ThemeMode,
} from "../types";

export const api = {
  state: () => invoke<StateSnapshot>("state"),
  scanDisplays: () => invoke<Display[]>("scan_displays"),
  detect: (displayId: string, identity: string | null) =>
    invoke<Detection>("detect", { displayId, identity }),
  testInput: (displayId: string, protocol: InputProtocol, value: number) =>
    invoke("test_input", { displayId, protocol, value }),
  save: (request: { config: Config; identity: string | null; name: string }) =>
    invoke("save", { request }),
  switch: (target: Side, config: Config) =>
    invoke<string>("switch", { target, config }),
  setAutostart: (enabled: boolean) => invoke<boolean>("set_autostart", { enabled }),
  setTheme: (theme: ThemeMode) => invoke("set_theme", { theme }),
  pairingState: () => invoke<PairingSnapshot>("pairing_state"),
  lanPanel: () => invoke<LanPanel>("lan_panel"),
  requestPairing: (id: string, config: Config) => invoke("request_pairing", { id, config }),
  confirmPairing: (id: string) => invoke("confirm_pairing", { id }),
  cancelPairing: (id: string) => invoke("cancel_pairing", { id }),
  unbindPeer: () => invoke("unbind_peer"),
  setLocale: (locale: string) => invoke<string>("set_locale", { locale }),
  setShortcutPaused: (paused: boolean) =>
    invoke<boolean>("set_shortcut_paused", { paused }),
};
