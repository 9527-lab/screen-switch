import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useI18n } from "./services/i18n";

type PasteStatus =
  | { phase: "receiving"; percent: number }
  | { phase: "preparing" | "finalizing" | "completed" | "ready" | "failed" };

const messages = {
  preparing: "clipboardPastePreparing",
  receiving: "clipboardPasteReceiving",
  finalizing: "clipboardPasteFinalizing",
  completed: "clipboardPasteCompleted",
  ready: "clipboardPasteReady",
  failed: "clipboardPasteFailed",
} as const;

export default function PasteOverlay() {
  const { t } = useI18n();
  const [status, setStatus] = useState<PasteStatus | null>(null);

  useEffect(() => {
    let disposed = false;
    let receivedEvent = false;
    const subscription = listen<PasteStatus | null>(
      "clipboard-paste-status",
      ({ payload }) => {
        receivedEvent = true;
        if (!disposed) setStatus(payload);
      },
      { target: "paste-overlay" },
    );
    void subscription
      .then(async () => {
        if (disposed || receivedEvent) return;
        const initial = await invoke<PasteStatus | null>("clipboard_paste_status");
        if (!disposed && !receivedEvent) setStatus(initial);
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      void subscription.then((off) => off()).catch(() => undefined);
    };
  }, []);

  if (!status) return null;
  const { phase } = status;
  const percent = phase === "receiving" ? status.percent : phase === "finalizing" ? 100 : undefined;
  const active = phase === "preparing" || phase === "receiving" || phase === "finalizing";
  const message = t(messages[phase]);
  return (
    <div className="overlay-root paste-overlay-root">
      <div className={`overlay-bar overlay-paste${phase === "failed" ? " is-failed" : ""}`}>
        <div className="overlay-paste__label">
          <span role="status">{message}</span>
          {percent !== undefined && <span aria-hidden="true">{percent}%</span>}
        </div>
        {active && <progress value={percent} max={100} aria-label={message} />}
      </div>
    </div>
  );
}
