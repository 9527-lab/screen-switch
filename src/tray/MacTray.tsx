import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { CheckIcon, MonitorIcon, PortIcon, PowerIcon, SettingsIcon } from "../components/icons";
import { GlassSwitch } from "../components/ui/Glass";
import { useTheme } from "../hooks/useTheme";
import { useI18n, type Locale } from "../services/i18n";
import {
  ALT_SOURCES,
  STANDARD_SOURCES,
  sourceLabel,
  type InputProtocol,
  type ShortcutStatus,
  type Side,
} from "../types";
import "./mac-tray.css";

interface Port {
  value: number;
  label: string | null;
  protocol: InputProtocol;
}
interface PeerInput {
  port: Port | null;
}
interface Peer {
  name: string;
  input: PeerInput | null;
}
interface Snapshot extends ShortcutStatus {
  displayName: string;
  localName: string;
  locale: Locale;
  local: Port | null;
  peer: Peer | null;
  lastTarget: Side | null;
}

type Action = "hide" | "settings" | "quit";
const perform = (action: Action) => invoke<void>("tray_action", { action });
const portName = (port: Port) =>
  port.label?.trim() ||
  sourceLabel(port.protocol === "input-alt" ? ALT_SOURCES : STANDARD_SOURCES, port.value);

export default function MacTray() {
  useTheme();
  const { t, setLocale } = useI18n();
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [feedback, setFeedback] = useState("");
  const [busy, setBusy] = useState<Side | "shortcut" | "action" | null>(null);
  const pending = useRef(false);
  const frame = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLElement>(null);

  useLayoutEffect(() => {
    panel.current?.focus({ preventScroll: true });
  }, []);

  useEffect(() => {
    let live = true;
    let generation = 0;
    const refresh = async () => {
      const request = ++generation;
      try {
        const next = await invoke<Snapshot>("tray_snapshot");
        if (!live || request !== generation) return;
        setSnapshot(next);
        setLocale(next.locale);
      } catch (error) {
        if (live && request === generation) setFeedback(String(error));
      }
    };
    const subscriptions = [
      listen(
        "tray-opened",
        () => {
          if (!live) return;
          panel.current?.focus({ preventScroll: true });
          if (!pending.current) setFeedback("");
          void refresh();
        },
        { target: "tray-panel" },
      ),
      listen(
        "tray-peer-input-changed",
        () => {
          if (live) void refresh();
        },
        { target: "tray-panel" },
      ),
      listen(
        "tray-changed",
        () => {
          if (live) void refresh();
        },
        { target: "tray-panel" },
      ),
    ];
    // Subscribe before the initial snapshot so a change during startup is not lost.
    void Promise.all(subscriptions)
      .then(() => {
        if (live) void refresh();
      })
      .catch((error) => {
        if (live) setFeedback(String(error));
      });
    return () => {
      live = false;
      for (const subscription of subscriptions)
        void subscription.then((off) => off()).catch(() => undefined);
    };
  }, [setLocale]);

  useEffect(() => {
    const node = frame.current;
    if (!node) return;
    let previous = 0;
    const resize = () => {
      const height = Math.ceil(node.getBoundingClientRect().height);
      if (height === previous || height === 0) return;
      previous = height;
      void invoke("tray_resize", { height }).catch(() => undefined);
    };
    const observer = new ResizeObserver(resize);
    observer.observe(node);
    resize();
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") void perform("hide").catch(() => undefined);
    };
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, []);

  async function run(operation: NonNullable<typeof busy>, action: () => Promise<void>) {
    if (pending.current) return;
    pending.current = true;
    setBusy(operation);
    setFeedback("");
    try {
      await action();
    } catch (error) {
      setFeedback(String(error));
    } finally {
      pending.current = false;
      setBusy(null);
    }
  }

  const peer = snapshot?.peer ?? null;
  const local = snapshot?.local ?? null;
  const remote = peer?.input;
  const selected = snapshot?.lastTarget ?? (local ? "local" : null);
  const rows = [
    ...(snapshot && local
      ? [
          {
            side: "local" as const,
            label: `${snapshot.localName} · ${portName(local)}`,
            ready: true,
          },
        ]
      : []),
    ...(peer
      ? [
          {
            side: "peer" as const,
            label: `${peer.name} · ${remote?.port ? portName(remote.port) : t(remote ? "trayPeerInputUnset" : "trayPeerInputUnknown")}`,
            ready: !!remote?.port,
          },
        ]
      : []),
  ];
  return (
    <div className="mac-tray-frame" ref={frame}>
      <section className="mac-tray" ref={panel} tabIndex={-1} aria-label="ScreenSwitch">
        <header className="mac-tray__header">
          <MonitorIcon size={19} />
          <span className="mac-tray__title" title={snapshot?.displayName || undefined}>
            {snapshot?.displayName || t("trayDisplay")}
          </span>
          <div className="mac-tray__toggle" title={snapshot ? t("trayShortcut") : undefined}>
            {snapshot && (
              <GlassSwitch
                checked={snapshot.shortcutEnabled}
                disabled={busy !== null}
                label={t("trayShortcut")}
                onChange={(enabled) =>
                  void run("shortcut", async () => {
                    await invoke("tray_set_shortcut", { enabled });
                  })
                }
              />
            )}
          </div>
        </header>
        <div
          className="mac-tray__sources"
          aria-label={t("traySources")}
          aria-busy={busy === "local" || busy === "peer"}
        >
          {rows.length === 0 && (
            <div className="mac-tray__empty">{t(snapshot ? "trayNoSources" : "trayLoading")}</div>
          )}
          {rows.map(({ side, label, ready }) => (
            <button
              className="mac-tray__source"
              key={side}
              type="button"
              aria-current={selected === side ? true : undefined}
              disabled={!peer || !ready || busy !== null}
              title={
                selected === side && snapshot?.lastTarget
                  ? `${label} · ${t("trayLastTarget")}`
                  : label
              }
              onClick={() =>
                void run(side, async () => {
                  const result = await invoke<string>("tray_switch", { target: side });
                  if (result === "local" || result === "peer") await perform("hide");
                  else setFeedback(result);
                })
              }
            >
              <span className="mac-tray__source-icon">
                <PortIcon size={15} />
              </span>
              <span className="mac-tray__label">{label}</span>
              {busy === side ? (
                <span className="mac-tray__indicator" aria-label={t("traySwitching")}>
                  …
                </span>
              ) : (
                selected === side && <CheckIcon className="mac-tray__indicator" size={15} />
              )}
            </button>
          ))}
        </div>
        {feedback && (
          <div className="mac-tray__feedback" role="status">
            {t(feedback)}
          </div>
        )}
        <footer className="mac-tray__footer">
          <button
            type="button"
            title={t("traySettings")}
            aria-label={t("traySettings")}
            disabled={busy === "action"}
            onClick={() => void perform("settings").catch((error) => setFeedback(String(error)))}
          >
            <SettingsIcon size={14} strokeWidth={2.2} />
          </button>
          <button
            type="button"
            title={t("trayQuit")}
            aria-label={t("trayQuit")}
            disabled={busy !== null}
            onClick={() => void run("action", () => perform("quit"))}
          >
            <PowerIcon size={18} />
          </button>
        </footer>
      </section>
    </div>
  );
}
