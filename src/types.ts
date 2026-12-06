export type ProtocolChoice = "auto" | "standard" | "input-alt";
export type InputProtocol = "standard" | "input-alt";
export type Side = "local" | "peer";
export type View = "main" | "settings" | "permissions" | "about";
export type ThemeMode = "light" | "dark" | "system";

export interface Config {
  displayId: string;
  ddcProtocol: ProtocolChoice;
  ddcAutoProtocol: InputProtocol;
  localInput: number | null;
  localInputLabel: string | null;
  shortcut: string;
}

export interface ShortcutStatus {
  shortcutEnabled: boolean;
  shortcutRegistered: boolean;
}

export interface StateSnapshot extends ShortcutStatus {
  platform: string;
  available: boolean;
  config: Config;
  autostart: boolean;
  locale: string;
}

export interface Display {
  id: string;
  identity?: string | null;
  name: string;
  currentInput?: number | null;
  readable?: boolean;
}

export interface Reading {
  protocol: InputProtocol;
  currentInput: number | null;
  error: string | null;
}

export type NicKind = "ethernet" | "wifi" | "other";
export type WolSupport = "supported" | "conditional" | "unsupported" | "unknown";
export type PeerPowerState =
  "online" | "sleeping" | "hibernating" | "poweredOff" | "disconnected" | "unknown";
export type WolCheckStatus = "ok" | "warn" | "manual";

export interface WakeTargetNic {
  mac: string;
  kind: NicKind;
  broadcastV4?: string | null;
  active: boolean;
}

export interface PeerWakeProfile {
  platform: string;
  support: WolSupport;
  adapters: WakeTargetNic[];
  updatedMs: number;
}

export interface WolSettings {
  allowWifiWowlan: boolean;
  customBroadcast: string | null;
  retryCount: number;
  retryIntervalMs: number;
}

export interface WolCheckItem {
  id: string;
  status: WolCheckStatus;
}

export interface LocalWolCapability {
  platform: string;
  support: WolSupport;
  adapters: WakeTargetNic[];
  checks: WolCheckItem[];
}

export interface WolStatusSnapshot {
  settings: WolSettings;
  local: LocalWolCapability;
}

export interface LanDevice {
  id: string;
  name: string;
  platform?: string;
  wakeProfile?: PeerWakeProfile | null;
}

export interface LanPending {
  id: string;
  peer: LanDevice;
  incoming: boolean;
  canAccept: boolean;
  confirmed: boolean;
}

export interface LanPanel {
  peerPresence: {
    peerId: string;
    pairingId: string | null;
    online: boolean;
    powerState: PeerPowerState;
  } | null;
  devices: LanDevice[];
  pending: LanPending | null;
  issue: "bound" | "cancelled" | "expired" | "save" | null;
}

export interface PeerBinding {
  pairingId: string | null;
  peer: LanDevice;
  wolEnabled?: boolean;
  wakeProfile?: PeerWakeProfile | null;
  peerPowerState?: PeerPowerState | null;
}

export interface PairingSnapshot {
  local: LanDevice;
  binding: PeerBinding | null;
  localPort: { protocol: InputProtocol; value: number; label: string | null } | null;
  peerEffectivePowerState?: PeerPowerState;
}

interface OverlaySource {
  device: string;
  platform: string;
  protocol: InputProtocol;
  value: number;
  label: string | null;
}

export type InputAlertKind =
  "reconnecting" | "recovered" | "disconnected" | "failed" | "macPermission" | "handshake";

export interface InputAlertOverlayEvent {
  id: string;
  alert: InputAlertKind;
}

export type SwitchOverlayEvent =
  | { id: string; phase: "waiting" | "waking"; device: string }
  | {
      id: string;
      phase: "preview" | "applied";
      side: Side;
      left: Side;
      local: OverlaySource;
      peer: OverlaySource;
    };

export interface Profile {
  identity: string;
  name: string;
  platform: string;
  protocol: InputProtocol;
  localInput: number;
  localInputLabel: string | null;
}

export interface Detection {
  displayId: string;
  identity?: string | null;
  readings: Reading[];
  recommended?: InputProtocol | null;
  savedProfile?: Profile | null;
}

export interface Source {
  label: string;
  value: number;
}

export const STANDARD_SOURCES: Source[] = [
  { label: "DP 1", value: 15 },
  { label: "DP 2", value: 16 },
  { label: "HDMI 1", value: 17 },
  { label: "HDMI 2", value: 18 },
  { label: "USB-C", value: 27 },
];

export const ALT_SOURCES: Source[] = [
  { label: "DP 1", value: 208 },
  { label: "DP 2", value: 209 },
  { label: "HDMI 1", value: 144 },
  { label: "HDMI 2", value: 145 },
  { label: "USB-C / DP3", value: 210 },
];

export const PLATFORM_LABELS: Record<string, string> = {
  darwin: "macOS",
  win32: "Windows",
  unsupported: "暂不支持",
};

export function sourceLabel(sources: Source[], value: number | null, notSet = "未设置"): string {
  if (value == null) return notSet;
  const preset = sources.find((s) => s.value === value);
  return preset ? preset.label : String(value);
}

export type SharingSetting = "input" | "clipboard" | "diagnostics";
export type SharingPreferences = Record<SharingSetting, boolean>;
export type MacosModifierTarget = "ctrl" | "win" | "alt" | "shift" | "none";
export type MacosDeleteTarget = "backspace" | "delete";

export interface MacosKeyMap {
  command: MacosModifierTarget;
  control: MacosModifierTarget;
  option: MacosModifierTarget;
  delete: MacosDeleteTarget;
}

export interface SharingSnapshot {
  reverseMouseScroll?: boolean;
  macosKeyMapEnabled?: boolean;
  macosKeyMap?: MacosKeyMap;
  local: SharingPreferences;
  logsAvailable: boolean;
  peerName: string | null;
}

export type PermissionId =
  | "localNetwork"
  | "clipboardAccessibility"
  | "deskflowAccessibility"
  | "inputMonitoring"
  | "appFirewall"
  | "deskflowFirewall"
  | "windowsElevatedInput";
export type PermissionStatus = "granted" | "missing" | "unknown" | "ineffective" | "restricted";
export type FirewallAuthorization =
  | "cancelled"
  | "ready"
  | "promptNotConfirmed"
  | "notEffective"
  | "addFailed"
  | "verificationFailed";
export interface PermissionCheck {
  id: PermissionId;
  status: PermissionStatus;
}
