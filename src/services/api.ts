import { invoke } from "@tauri-apps/api/core";
import type {
  Config,
  Detection,
  Display,
  InputProtocol,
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
  dismissOverlay: () => invoke("dismiss_overlay"),
  syncState: (request: {
    displayId: string;
    localInput: number | null;
    peerInput: number | null;
    protocol: InputProtocol;
  }) => invoke<string | null>("sync_state", { request }),
  setLocale: (locale: string) => invoke<string>("set_locale", { locale }),
  setShortcutPaused: (paused: boolean) =>
    invoke<boolean>("set_shortcut_paused", { paused }),
};
