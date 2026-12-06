import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { CheckIcon, InfoIcon, KeyboardIcon, MonitorIcon, RefreshIcon } from "./components/icons";
import { useI18n } from "./services/i18n";
import {
  ALT_SOURCES,
  PLATFORM_LABELS,
  STANDARD_SOURCES,
  sourceLabel,
  type InputAlertOverlayEvent,
  type SwitchOverlayEvent,
} from "./types";

export default function Overlay() {
  const { t } = useI18n();
  const [transition, setTransition] = useState<SwitchOverlayEvent | null>(null);
  const [inputAlert, setInputAlert] = useState<InputAlertOverlayEvent | null>(null);

  useEffect(() => {
    let disposed = false;
    const switchSub = listen<SwitchOverlayEvent>(
      "switch-overlay",
      ({ payload }) => {
        if (!disposed) {
          setInputAlert(null);
          setTransition(payload);
        }
      },
      { target: "overlay" },
    );
    const alertSub = listen<InputAlertOverlayEvent>(
      "input-alert-overlay",
      ({ payload }) => {
        if (!disposed) {
          setInputAlert(payload);
          setTransition(null);
        }
      },
      { target: "overlay" },
    );
    return () => {
      disposed = true;
      void switchSub.then((off) => off()).catch(() => undefined);
      void alertSub.then((off) => off()).catch(() => undefined);
    };
  }, []);

  if (inputAlert) {
    const { id, alert } = inputAlert;
    const isRecovered = alert === "recovered";
    const isReconnecting = alert === "reconnecting";
    const toneClass = isRecovered
      ? "is-recovered"
      : isReconnecting
        ? "is-reconnecting"
        : "is-warning";
    const title = isRecovered
      ? t("inputShareRecoveredTitle")
      : isReconnecting
        ? t("inputShareReconnectingTitle")
        : t("inputAlertFailedTitle");
    const detail = isRecovered
      ? t("inputShareRecoveredDetail")
      : isReconnecting
        ? t("inputShareReconnectingDetail")
        : alert === "macPermission"
          ? t("shareVideoOnlyMacPermission")
          : alert === "handshake"
            ? t("shareVideoOnlyHandshake")
            : alert === "disconnected"
              ? t("inputShareDisconnected")
              : t("shareVideoOnly");

    return (
      <div className="overlay-root">
        <div
          key={`alert-${id}-${alert}`}
          className={`overlay-bar overlay-alert ${toneClass}`}
          role={isRecovered || isReconnecting ? "status" : "alert"}
        >
          <span className={`overlay-icon overlay-alert__icon ${toneClass}`}>
            {isRecovered ? (
              <CheckIcon size={22} />
            ) : isReconnecting ? (
              <RefreshIcon size={21} className="overlay-spin" />
            ) : alert === "macPermission" ? (
              <InfoIcon size={22} />
            ) : (
              <KeyboardIcon size={22} />
            )}
          </span>
          <span className="overlay-alert__copy">
            <strong>{title}</strong>
            <p>{detail}</p>
          </span>
        </div>
      </div>
    );
  }

  if (!transition) return null;
  if ("device" in transition) {
    return (
      <div className="overlay-root">
        <div
          key={`${transition.id}-${transition.phase}`}
          className="overlay-bar overlay-alert is-reconnecting"
          role="status"
        >
          <span className="overlay-icon overlay-alert__icon is-reconnecting" aria-hidden="true">
            <RefreshIcon size={21} className="overlay-spin" />
          </span>
          <span className="overlay-alert__copy">
            <strong>
              {t(
                transition.phase === "wol"
                  ? "overlayWolWaking"
                  : transition.phase === "waking"
                    ? "overlayWaking"
                    : "overlayWaiting",
              )}
            </strong>
            <p>{transition.device}</p>
          </span>
        </div>
      </div>
    );
  }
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
          <em title={name}>
            {active ? `${t(preview ? "overlaySwitching" : "overlayArriving")} · ` : ""}
            {name}
          </em>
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
