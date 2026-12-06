import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useI18n } from "../services/i18n";

export function WindowsTitleBar() {
  const { t } = useI18n();
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    const appWindow = getCurrentWindow();
    let active = true;
    const refresh = () => {
      void appWindow
        .isMaximized()
        .then((value) => {
          if (active) setMaximized(value);
        })
        .catch(console.error);
    };
    const listener = appWindow.onResized(refresh);
    void listener.then(refresh).catch(console.error);
    return () => {
      active = false;
      void listener.then((unlisten) => unlisten()).catch(console.error);
    };
  }, []);

  const minimize = t("windowMinimize");
  const maximize = t(maximized ? "windowRestore" : "windowMaximize");
  const close = t("windowClose");

  return (
    <div className="windows-titlebar">
      <div className="windows-titlebar__drag" data-tauri-drag-region="deep">
        {t("brand")}
      </div>
      <button
        type="button"
        aria-label={minimize}
        title={minimize}
        onClick={() => void getCurrentWindow().minimize().catch(console.error)}
      >
        <svg viewBox="0 0 12 12" aria-hidden="true">
          <path d="M1 6h10" />
        </svg>
      </button>
      <button
        type="button"
        aria-label={maximize}
        title={maximize}
        onClick={() => void getCurrentWindow().toggleMaximize().catch(console.error)}
      >
        <svg viewBox="0 0 12 12" aria-hidden="true">
          {maximized ? (
            <path d="M3.5 2.5V1.5h7v7h-1M1.5 3.5h7v7h-7z" />
          ) : (
            <path d="M1.5 1.5h9v9h-9z" />
          )}
        </svg>
      </button>
      <button
        type="button"
        className="windows-titlebar__close"
        aria-label={close}
        title={close}
        onClick={() => void getCurrentWindow().close().catch(console.error)}
      >
        <svg viewBox="0 0 12 12" aria-hidden="true">
          <path d="m1.5 1.5 9 9m0-9-9 9" />
        </svg>
      </button>
    </div>
  );
}
