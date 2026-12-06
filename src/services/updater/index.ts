import { getVersion } from "@tauri-apps/api/app";
import { isTauri } from "@tauri-apps/api/core";
import { relaunch } from "@tauri-apps/plugin-process";
import { check } from "@tauri-apps/plugin-updater";
import { createUpdater, hasAvailableUpdate } from "./updater";

export { hasAvailableUpdate };

export const currentPlatform = /\bWindows\b/i.test(navigator.userAgent)
  ? "Windows"
  : /\b(?:Macintosh|Mac OS X)\b/i.test(navigator.userAgent)
    ? "macOS"
    : null;
export const updaterEnabled = isTauri() && currentPlatform !== null;
let version: Promise<string | null> | undefined;
export const getCurrentVersion = () =>
  (version ??= isTauri() ? getVersion().catch(() => null) : Promise.resolve(null));

export const {
  checkForUpdates,
  maybeCheckForUpdates,
  checkOnPanelOpen,
  downloadUpdate,
  downloadAndInstallUpdate,
  getUpdateStatus,
  onUpdateProgress,
} = createUpdater({
  enabled: updaterEnabled,
  now: Date.now,
  check: () => check({ timeout: 20_000 }),
  relaunch,
});
