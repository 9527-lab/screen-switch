import { isTauri } from "@tauri-apps/api/core";
import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import Overlay from "./Overlay";
import PasteOverlay from "./PasteOverlay";
import MacTray from "./tray/MacTray";
import { WindowsTitleBar } from "./components/WindowsTitleBar";
import { I18nProvider } from "./services/i18n";
import "./style.css";

function syncDocumentTheme() {
  const storedTheme = localStorage.getItem("ddc-theme");
  const mode =
    storedTheme === "light" || storedTheme === "dark" || storedTheme === "system"
      ? storedTheme
      : "system";
  const systemDark = window.matchMedia("(prefers-color-scheme: dark)").matches;
  document.documentElement.dataset.theme =
    mode === "system" ? (systemDark ? "dark" : "light") : mode;
}

// Apply the persisted / system theme to <html> before the first paint so the
// renderer never flashes the wrong (dark) tokens before React mounts, and keep
// auxiliary windows (overlay / paste-overlay / tray) synchronized live.
syncDocumentTheme();
window.addEventListener("storage", (event) => {
  if (!event.key || event.key === "ddc-theme") syncDocumentTheme();
});
window.matchMedia("(prefers-color-scheme: dark)").addEventListener("change", syncDocumentTheme);

// The backend creates a second tiny window (label "overlay") and marks its
// webview with this flag before the bundle loads, so it can render the
// lightweight switch animation instead of the full settings UI.
const isOverlay = (window as unknown as { __DDC_OVERLAY__?: boolean }).__DDC_OVERLAY__ === true;

const isWindows = isTauri() && /\bWindows\b/i.test(navigator.userAgent);
const view = new URLSearchParams(window.location.search).get("view");
const isTray = view === "tray";
const isPasteOverlay = view === "paste-overlay";
const windowsMain = !isOverlay && !isPasteOverlay && !isTray && isWindows;
if (isTray) document.documentElement.dataset.surface = "tray";
if (isWindows)
  document.documentElement.dataset.windowChrome =
    isOverlay || isPasteOverlay ? "windows-overlay" : "windows";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <I18nProvider>
      {isPasteOverlay ? (
        <PasteOverlay />
      ) : isOverlay ? (
        <Overlay />
      ) : isTray ? (
        <MacTray />
      ) : (
        <>
          {windowsMain && <WindowsTitleBar />}
          <App />
        </>
      )}
    </I18nProvider>
  </React.StrictMode>,
);
