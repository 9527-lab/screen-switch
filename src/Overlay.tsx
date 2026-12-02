import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { CheckIcon, MonitorIcon } from "./components/icons";
import { api } from "./services/api";
import { useI18n } from "./services/i18n";
import {
  ALT_SOURCES,
  STANDARD_SOURCES,
  sourceLabel,
  type Side,
  type StateSnapshot,
} from "./types";

const DISPLAY_MS = 1500;

/**
 * A lightweight Command+Tab style overlay rendered inside a tiny transparent,
 * frameless, always-on-top window. It shows which input is now active after a
 * successful switch and dismisses itself shortly after.
 */
export default function Overlay() {
  const { t } = useI18n();
  const [snapshot, setSnapshot] = useState<StateSnapshot | null>(null);
  const [active, setActive] = useState<Side | null>(null);
  const [visible, setVisible] = useState(false);
  const [seq, setSeq] = useState(0);
  const timer = useRef<number | null>(null);

  useEffect(() => {
    void api.state().then(setSnapshot).catch(() => undefined);
  }, []);

  useEffect(() => {
    const unlisten = listen<{ side: string }>("side-changed", (event) => {
      const side: Side = event.payload.side === "peer" ? "peer" : "local";
      setActive(side);
      setVisible(true);
      setSeq((n) => n + 1);

      if (timer.current != null) window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => {
        setVisible(false);
        void api.dismissOverlay();
      }, DISPLAY_MS);
    });

    return () => {
      void unlisten.then((off) => off());
      if (timer.current != null) window.clearTimeout(timer.current);
    };
  }, []);

  const protocol = snapshot?.config.ddcAutoProtocol ?? "standard";
  const sources = protocol === "input-alt" ? ALT_SOURCES : STANDARD_SOURCES;
  const localLabel = sourceLabel(sources, snapshot?.config.localInput ?? null, t("notSet"));
  const peerLabel = sourceLabel(sources, snapshot?.config.peerInput ?? null, t("notSet"));

  return (
    <div className={`overlay-root${visible ? " is-visible" : ""}`}>
      <div key={seq} className="overlay-bar" role="status" aria-live="polite">
        <div className={`overlay-item${active === "local" ? " is-active" : ""}`}>
          <span className="overlay-icon">
            <MonitorIcon size={26} />
          </span>
          <span className="overlay-copy">
            <strong>{t("overlayLocal")}</strong>
            <em>{localLabel}</em>
          </span>
          {active === "local" && (
            <span className="overlay-check">
              <CheckIcon size={14} />
            </span>
          )}
        </div>

        <div className="overlay-divider" />

        <div className={`overlay-item${active === "peer" ? " is-active" : ""}`}>
          <span className="overlay-icon is-peer">
            <MonitorIcon size={26} />
          </span>
          <span className="overlay-copy">
            <strong>{t("overlayPeer")}</strong>
            <em>{peerLabel}</em>
          </span>
          {active === "peer" && (
            <span className="overlay-check">
              <CheckIcon size={14} />
            </span>
          )}
        </div>
      </div>
    </div>
  );
}
