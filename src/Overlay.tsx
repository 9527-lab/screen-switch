import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { CheckIcon, MonitorIcon } from "./components/icons";
import { useI18n } from "./services/i18n";
import { ALT_SOURCES, PLATFORM_LABELS, STANDARD_SOURCES, sourceLabel, type SwitchOverlayEvent } from "./types";

export default function Overlay() {
  const { t } = useI18n();
  const [transition, setTransition] = useState<SwitchOverlayEvent | null>(null);

  const [paste, setPaste] = useState<"ready" | "failed" | null>(null);

  useEffect(() => {
    let disposed = false;
    const subscriptions = [
      listen<SwitchOverlayEvent>("switch-overlay", ({ payload }) => {
        if (!disposed) { setPaste(null); setTransition(payload); }
      }, { target: "overlay" }),
      listen<"ready" | "failed">("clipboard-paste-status", ({ payload }) => {
        if (!disposed) { setTransition(null); setPaste(payload); }
      }, { target: "overlay" }),
    ];
    return () => {
      disposed = true;
      for (const subscription of subscriptions) void subscription.then((off) => off()).catch(() => undefined);
    };
  }, []);

  if (paste) return (
    <div className="overlay-root">
      <div className="overlay-bar overlay-paste" role="status">
        {t(paste === "ready" ? "clipboardPasteReady" : "clipboardPasteFailed")}
      </div>
    </div>
  );

  if (!transition) return null;
  const { id, side, phase, left } = transition;
  const preview = phase === "preview";
  const right = left === "local" ? "peer" : "local";
  const sameName = transition.local.device.toLowerCase() === transition.peer.device.toLowerCase();
  const animationKey = `${id}-${phase}`;

  const item = (target: "local" | "peer") => {
    const active = side === target;
    const { device, platform, protocol, value, label } = transition[target];
    const platformLabel = PLATFORM_LABELS[platform];
    const deviceTitle = sameName && platformLabel ? `${device} · ${platformLabel}` : device;
    const sources = protocol === "input-alt" ? ALT_SOURCES : STANDARD_SOURCES;
    const name = label?.trim() || sourceLabel(sources, value);
    return (
      <div className={`overlay-item${active ? " is-active" : ""}`}>
        <span className={`overlay-icon${target === right ? " is-right" : ""}`}>
          <MonitorIcon size={26} />
        </span>
        <span className="overlay-copy">
          <strong title={deviceTitle}>{deviceTitle}</strong>
          <em title={name}>{active ? `${t(preview ? "overlaySwitching" : "overlayArriving")} · ` : ""}{name}</em>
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
        {item(left)}
        <div className="overlay-divider" />
        {item(right)}
      </div>
    </div>
  );
}
