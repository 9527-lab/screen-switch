import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { CheckIcon, MonitorIcon } from "./components/icons";
import { useI18n } from "./services/i18n";
import { ALT_SOURCES, STANDARD_SOURCES, sourceLabel, type SwitchOverlayEvent } from "./types";

export default function Overlay() {
  const { t } = useI18n();
  const [transition, setTransition] = useState<SwitchOverlayEvent | null>(null);

  useEffect(() => {
    let disposed = false;
    const subscription = listen<SwitchOverlayEvent>("switch-overlay", ({ payload }) => {
      if (!disposed) setTransition(payload);
    }, { target: "overlay" }).catch(() => undefined);
    return () => {
      disposed = true;
      void subscription.then((off) => off?.());
    };
  }, []);

  if (!transition) return null;
  const { id, side, phase, protocol } = transition;
  const preview = phase === "preview";
  const sources = protocol === "input-alt" ? ALT_SOURCES : STANDARD_SOURCES;
  const animationKey = `${id}-${phase}`;

  const item = (target: "local" | "peer") => {
    const active = side === target;
    const { value, label } = transition[target];
    const name = label?.trim() || sourceLabel(sources, value);
    return (
      <div className={`overlay-item${active ? " is-active" : ""}`}>
        <span className={`overlay-icon${target === "peer" ? " is-peer" : ""}`}>
          <MonitorIcon size={26} />
        </span>
        <span className="overlay-copy">
          <strong>{t(active ? (preview ? "overlaySwitching" : "overlayArriving") : target === "local" ? "overlayLocal" : "overlayPeer")}</strong>
          <em title={name}>{name}</em>
        </span>
        {active && !preview && (
          <span className="overlay-check">
            <CheckIcon size={14} />
          </span>
        )}
      </div>
    );
  };

  return (
    <div className="overlay-root">
      <div key={animationKey} className="overlay-bar" role="status">
        {item("local")}
        <div className="overlay-divider" />
        {item("peer")}
      </div>
    </div>
  );
}
