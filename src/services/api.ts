import { invoke } from "@tauri-apps/api/core";
import type {
  Config,
  Detection,
  Display,
  FirewallAuthorization,
  LanPanel,
  MacosKeyMap,
  PairingSnapshot,
  PermissionCheck,
  PermissionId,
  Side,
  StateSnapshot,
  SharingSnapshot,
  SharingSetting,
  ThemeMode,
  WolSettings,
  WolStatusSnapshot,
} from "../types";

export const api = {
  state: () => invoke<StateSnapshot>("state"),
  scanDisplays: () => invoke<Display[]>("scan_displays"),
  detect: (displayId: string, identity: string | null) =>
    invoke<Detection>("detect", { displayId, identity }),
  save: (request: { config: Config; identity: string | null; name: string }) =>
    invoke("save", { request }),
  switch: (target: Side) => invoke<string>("switch", { target }),
  setReverseMouseScroll: (enabled: boolean) =>
    invoke<SharingSnapshot>("set_reverse_mouse_scroll", { enabled }),
  setMacosKeyMap: (enabled: boolean, keyMap: MacosKeyMap) =>
    invoke<SharingSnapshot>("set_macos_key_map", { enabled, keyMap }),
  setAutostart: (enabled: boolean) => invoke<boolean>("set_autostart", { enabled }),
  setTheme: (theme: ThemeMode) => invoke("set_theme", { theme }),
  pairingState: () => invoke<PairingSnapshot>("pairing_state"),
  permissionStatus: (checkNetwork: boolean) =>
    invoke<PermissionCheck[]>("permission_status", { checkNetwork }),
  openPermissionSettings: (permission: PermissionId) =>
    invoke<void>("open_permission_settings", { permission }),
  guideMacPermission: (permission: PermissionId, locale: string) =>
    invoke<void>("guide_mac_permission", { permission, locale }),
  authorizeWindowsFirewall: (
    permission: "appFirewall" | "deskflowFirewall" | "windowsElevatedInput",
  ) => invoke<FirewallAuthorization>("authorize_windows_firewall", { permission }),
  permissionResume: () => invoke<PermissionId | null>("permission_resume"),
  sharingSettings: () => invoke<SharingSnapshot>("sharing_settings"),
  setSharingSetting: (setting: SharingSetting, enabled: boolean) =>
    invoke<SharingSnapshot>("set_sharing_setting", { setting, enabled }),
  exportDiagnostics: (includePeer: boolean, title: string) =>
    invoke<boolean>("export_diagnostics", { includePeer, title }),
  clearDiagnostics: () => invoke<void>("clear_diagnostics"),
  lanPanel: () => invoke<LanPanel>("lan_panel"),
  requestPairing: (id: string) => invoke("request_pairing", { id }),
  confirmPairing: (id: string) => invoke("confirm_pairing", { id }),
  cancelPairing: (id: string) => invoke("cancel_pairing", { id }),
  unbindPeer: (peerId: string, pairingId: string | null) =>
    invoke("unbind_peer", { peerId, pairingId }),
  setLocale: (locale: string) => invoke<string>("set_locale", { locale }),
  setShortcutPaused: (paused: boolean) => invoke<boolean>("set_shortcut_paused", { paused }),
  wolStatus: () => invoke<WolStatusSnapshot>("wol_status"),
  setWolSettings: (settings: WolSettings) =>
    invoke<WolStatusSnapshot>("set_wol_settings", { settings }),
  setPeerWolEnabled: (enabled: boolean) =>
    invoke<PairingSnapshot>("set_peer_wol_enabled", { enabled }),
};
