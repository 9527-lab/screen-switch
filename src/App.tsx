import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import {
  CheckIcon,
  DesktopIcon,
  LaptopIcon,
  MonitorIcon,
  RefreshIcon,
  SettingsIcon,
} from "./components/icons";
import { ShortcutRecorder } from "./components/ShortcutRecorder";
import {
  GlassButton,
  GlassCard,
  GlassField,
  GlassSwitch,
  SegmentedControl,
} from "./components/ui/Glass";
import { api } from "./services/api";
import { useTheme } from "./hooks/useTheme";
import { useI18n, type Locale } from "./services/i18n";
import {
  ALT_SOURCES,
  STANDARD_SOURCES,
  sourceLabel,
  type Config,
  type Detection,
  type Display,
  type InputProtocol,
  type ProtocolChoice,
  type Side,
  type Source,
  type StateSnapshot,
  type View,
} from "./types";

export default function App() {
  const { mode, resolved, changeTheme } = useTheme();
  const { locale, setLocale, t } = useI18n();

  const [snapshot, setSnapshot] = useState<StateSnapshot | null>(null);
  const [displays, setDisplays] = useState<Display[]>([]);
  const [scanning, setScanning] = useState(false);
  const [detecting, setDetecting] = useState(false);
  const [detection, setDetection] = useState<Detection | null>(null);
  const [syncing, setSyncing] = useState(false);

  const [view, setView] = useState<View>(
    () =>
      new URLSearchParams(window.location.search).get("view") === "settings"
        ? "settings"
        : "main",
  );
  const [displayId, setDisplayId] = useState("");
  const [identity, setIdentity] = useState<string | null>(null);
  const [displayName, setDisplayName] = useState("");
  const [protocol, setProtocol] = useState<ProtocolChoice>("auto");
  const [localInput, setLocalInput] = useState<number | null>(null);
  const [peerInput, setPeerInput] = useState<number | null>(null);
  const [shortcut, setShortcut] = useState("Cmd+Shift+ArrowRight");
  const [autostart, setAutostart] = useState(false);

  const [currentSide, setCurrentSide] = useState<Side>("local");
  const [message, setMessage] = useState<string | null>(null);
  const [messageKind, setMessageKind] = useState<"info" | "error">("info");
  const [saving, setSaving] = useState(false);
  const [switching, setSwitching] = useState(false);
  const switchingRef = useRef(false);

  const notify = useCallback(
    (text: string, kind: "info" | "error" = "info") => {
      setMessage(text);
      setMessageKind(kind);
    },
    [],
  );

  useEffect(() => {
    void api.setTheme(resolved).catch(() => undefined);
  }, [resolved]);

  const detectFor = useCallback(
    async (id: string, ident: string | null, fillLocal: boolean) => {
      setDetecting(true);
      setMessage(null);
      try {
        const d = await api.detect(id, ident);
        setDetection(d);

        if (d.savedProfile) {
          setLocalInput(d.savedProfile.localInput);
          setPeerInput(d.savedProfile.peerInput);
        } else if (fillLocal) {
          const rec = d.recommended ?? "standard";
          const current =
            d.readings.find((r) => r.protocol === rec)?.currentInput ?? null;
          if (current != null) setLocalInput((prev) => prev ?? current);
        }
      } catch (e) {
        notify(String(e), "error");
      } finally {
        setDetecting(false);
      }
    },
    [notify],
  );

  const init = useCallback(async () => {
    try {
      const s = await api.state();
      setSnapshot(s);
      setDisplayId(s.config.displayId);
      setProtocol(s.config.ddcProtocol);
      setLocalInput(s.config.localInput);
      setPeerInput(s.config.peerInput);
      setShortcut(s.shortcut || s.config.shortcut || "Cmd+Shift+ArrowRight");
      setAutostart(s.autostart);
      setCurrentSide(s.currentSide);
      setLocale(s.locale === "en-US" ? "en-US" : "zh-CN");

      const list = await api.scanDisplays();
      setDisplays(list);

      if (s.config.displayId) {
        const display = list.find((d) => d.id === s.config.displayId);
        if (display) {
          setIdentity(display.identity ?? null);
          setDisplayName(display.name ?? "");
          await detectFor(display.id, display.identity ?? null, false);
        }
      }
    } catch (e) {
      notify(String(e), "error");
    }
  }, [detectFor, notify, setLocale]);

  useEffect(() => {
    void init();
  }, [init]);

  const effectiveProtocol: InputProtocol = useMemo(() => {
    if (protocol === "standard" || protocol === "input-alt") return protocol;
    return detection?.recommended ?? snapshot?.config.ddcAutoProtocol ?? "standard";
  }, [protocol, detection, snapshot]);

  const sources = effectiveProtocol === "input-alt" ? ALT_SOURCES : STANDARD_SOURCES;

  const configured =
    Boolean(displayId) && localInput != null && peerInput != null;

  const currentInput = useMemo(() => {
    const reading = detection?.readings.find((r) => r.protocol === effectiveProtocol);
    return reading?.currentInput ?? null;
  }, [detection, effectiveProtocol]);

  const scan = useCallback(async () => {
    setScanning(true);
    setMessage(null);
    try {
      const list = await api.scanDisplays();
      setDisplays(list);
      if (list.length === 0) {
        notify(t("noDisplay"), "error");
      } else if (displayId) {
        const display = list.find((d) => d.id === displayId);
        if (display) {
          setIdentity(display.identity ?? null);
          setDisplayName(display.name ?? "");
          await detectFor(display.id, display.identity ?? null, true);
        }
      }
    } catch (e) {
      notify(String(e), "error");
    } finally {
      setScanning(false);
    }
  }, [displayId, detectFor, notify, t]);

  const selectDisplay = useCallback(
    async (id: string) => {
      const display = displays.find((d) => d.id === id);
      setDisplayId(id);
      setIdentity(display?.identity ?? null);
      setDisplayName(display?.name ?? "");
      if (display) await detectFor(id, display.identity ?? null, true);
    },
    [displays, detectFor],
  );

  const save = useCallback(async () => {
    if (!displayId) {
      notify(t("errSelectDisplay"), "error");
      return;
    }
    if (localInput == null) {
      notify(t("errSetLocalInput"), "error");
      return;
    }
    if (peerInput == null) {
      notify(t("errSetPeerInput"), "error");
      return;
    }
    if (localInput === peerInput) {
      notify(t("errSameInput"), "error");
      return;
    }
    if (!shortcut.trim()) {
      notify(t("errShortcut"), "error");
      return;
    }

    setSaving(true);
    setMessage(null);
    const config: Config = {
      displayId,
      ddcProtocol: protocol,
      ddcAutoProtocol: effectiveProtocol,
      localInput,
      peerInput,
      shortcut,
    };
    try {
      await api.save({ config, identity, name: displayName });
      notify(t("toastSaved"));
      const s = await api.state();
      setSnapshot(s);
      setCurrentSide(s.currentSide);
    } catch (e) {
      notify(String(e), "error");
    } finally {
      setSaving(false);
    }
  }, [
    displayId,
    protocol,
    effectiveProtocol,
    localInput,
    peerInput,
    shortcut,
    identity,
    displayName,
    notify,
    t,
  ]);

  const switchSide = useCallback(
    async (target: Side) => {
      setSwitching(true);
      switchingRef.current = true;
      setMessage(null);
      try {
        const config: Config = {
          displayId,
          ddcProtocol: protocol,
          ddcAutoProtocol: effectiveProtocol,
          localInput,
          peerInput,
          shortcut,
        };
        const side = await api.switch(target, config);
        setCurrentSide(side === "local" ? "local" : "peer");
        notify(side === "local" ? t("toastSwitchedLocal") : t("toastSwitchedPeer"));
      } catch (e) {
        notify(String(e), "error");
      } finally {
        setSwitching(false);
        switchingRef.current = false;
      }
    },
    [displayId, protocol, effectiveProtocol, localInput, peerInput, shortcut, notify, t],
  );

  const toggleAutostart = useCallback(async () => {
    setMessage(null);
    try {
      const enabled = await api.setAutostart(!autostart);
      setAutostart(enabled);
      notify(enabled ? t("toastAutostartOn") : t("toastAutostartOff"));
    } catch (e) {
      notify(String(e), "error");
    }
  }, [autostart, notify, t]);

  const changeLocale = useCallback(
    (next: Locale) => {
      setLocale(next);
      void api.setLocale(next).catch(() => undefined);
    },
    [setLocale],
  );

  const syncNow = useCallback(async () => {
    if (!displayId || switchingRef.current) return;
    setSyncing(true);
    try {
      const side = await api.syncState({
        displayId,
        localInput,
        peerInput,
        protocol: effectiveProtocol,
      });
      if (side === "local" || side === "peer") setCurrentSide(side);
    } catch {
      // Background sync is best-effort; never surface transient read errors.
    } finally {
      setSyncing(false);
    }
  }, [displayId, localInput, peerInput, effectiveProtocol]);

  // Keep the active side in sync with the physical monitor input. This covers
  // switching made directly on the monitor or by the other computer.
  useEffect(() => {
    if (!displayId || localInput == null || peerInput == null) return;
    const id = window.setInterval(() => {
      if (switchingRef.current) return;
      void api
        .syncState({ displayId, localInput, peerInput, protocol: effectiveProtocol })
        .then((side) => {
          if (side === "local" || side === "peer") {
            setCurrentSide((prev) => (prev === side ? prev : side));
          }
        })
        .catch(() => undefined);
    }, 4000);
    return () => window.clearInterval(id);
  }, [displayId, localInput, peerInput, effectiveProtocol]);

  // Success / info toasts auto-dismiss; errors stay a little longer.
  useEffect(() => {
    if (message == null) return;
    const ms = messageKind === "error" ? 5000 : 2200;
    const id = window.setTimeout(() => setMessage(null), ms);
    return () => window.clearTimeout(id);
  }, [message, messageKind]);

  const platform = snapshot?.platform ?? "";

  return (
    <div className="app">
      <Sidebar
        view={view}
        onNavigate={setView}
        mode={mode}
        onChangeTheme={changeTheme}
      />

      <main className="content">
        <header className="content-header">
          <div className="content-header__titles">
            <h1>{view === "main" ? t("switchTitle") : t("settingsTitle")}</h1>
            <p>{view === "main" ? t("switchSubtitle") : t("settingsSubtitle")}</p>
          </div>
          <span className={`status-pill ${configured ? "ok" : "idle"}`}>
            <span className="status-dot" />
            {configured ? t("ready") : t("pending")}
          </span>
        </header>

        {!snapshot?.available && <div className="notice">{t("bridgeUnavailable")}</div>}

        <div className="content-scroll">
          {view === "main" ? (
            <>
              <GlassCard
                title={t("displayTitle")}
                action={
                  <GlassButton size="sm" onClick={scan} disabled={scanning}>
                    <RefreshIcon size={13} />
                    {scanning ? t("scanning") : t("rescan")}
                  </GlassButton>
                }
              >
                {displays.length > 0 ? (
                  <div className="display-row">
                    <div className="select-wrap display-row__select">
                      <select
                        className="select"
                        value={displayId}
                        onChange={(e) => void selectDisplay(e.target.value)}
                      >
                        <option value="">{t("selectDisplay")}</option>
                        {displays.map((d) => (
                          <option key={d.id} value={d.id}>
                            {d.name}
                          </option>
                        ))}
                      </select>
                    </div>
                    {detecting && <span className="detecting">{t("detecting")}</span>}
                  </div>
                ) : (
                  <GlassButton variant="primary" block onClick={scan} disabled={scanning}>
                    {scanning ? t("scanning") : t("scanDisplays")}
                  </GlassButton>
                )}

                {currentInput != null && (
                  <p className="hint">
                    {t("currentInput")}：<strong>{sourceLabel(sources, currentInput, t("notSet"))}</strong>
                  </p>
                )}
                {detection?.recommended && <p className="hint">{t("autoDetected")}</p>}
              </GlassCard>

              <GlassCard title={t("inputTitle")}>
                <GlassField label={t("localInput")}>
                  <SourcePicker value={localInput} sources={sources} onChange={setLocalInput} />
                </GlassField>
                <GlassField label={t("peerInput")}>
                  <SourcePicker value={peerInput} sources={sources} onChange={setPeerInput} />
                </GlassField>
                <p className="hint">{t("inputHint")}</p>
              </GlassCard>

              <GlassCard title={t("quickTitle")}>
                <p className="hint">{t("quickHint")}</p>
                <div className="quick-switch">
                  <SwitchButton
                    title={t("switchLocal")}
                    subtitle={sourceLabel(sources, localInput, t("notSet"))}
                    icon={<DesktopIcon size={22} />}
                    active={currentSide === "local"}
                    disabled={switching || !configured}
                    onSwitch={() => void switchSide("local")}
                  />
                  <SwitchButton
                    title={t("switchPeer")}
                    subtitle={sourceLabel(sources, peerInput, t("notSet"))}
                    icon={<LaptopIcon size={22} />}
                    active={currentSide === "peer"}
                    disabled={switching || !configured}
                    onSwitch={() => void switchSide("peer")}
                  />
                </div>
                <div className="quick-switch__sync">
                  <GlassButton size="sm" onClick={syncNow} disabled={syncing || !displayId}>
                    <RefreshIcon size={13} />
                    {syncing ? t("syncing") : t("syncNow")}
                  </GlassButton>
                </div>
              </GlassCard>
            </>
          ) : (
            <>
              <GlassCard title={t("shortcutTitle")}>
                <GlassField
                  label={t("shortcutLabel")}
                  hint={snapshot?.shortcutRegistered ? t("shortcutRegistered") : t("shortcutNotRegistered")}
                >
                  <ShortcutRecorder
                    value={shortcut}
                    platform={platform as "" | "darwin" | "win32" | "unsupported"}
                    onChange={setShortcut}
                  />
                </GlassField>
              </GlassCard>

              <GlassCard title={t("generalTitle")}>
                <GlassSwitch
                  checked={autostart}
                  onChange={toggleAutostart}
                  label={t("autostartLabel")}
                />
                <GlassField label={t("languageLabel")}>
                  <SegmentedControl
                    ariaLabel={t("languageLabel")}
                    value={locale}
                    onChange={(value) => changeLocale(value as Locale)}
                    options={[
                      { value: "zh-CN", label: "中文", title: "简体中文" },
                      { value: "en-US", label: "English", title: "English" },
                    ]}
                  />
                </GlassField>
              </GlassCard>

              <GlassCard title={t("advancedTitle")}>
                <GlassField label={t("protocolLabel")}>
                  <div className="select-wrap">
                    <select
                      className="select"
                      value={protocol}
                      onChange={(e) => setProtocol(e.target.value as ProtocolChoice)}
                    >
                      <option value="auto">{t("protocolAuto")}</option>
                      <option value="standard">{t("protocolStandard")}</option>
                      <option value="input-alt">{t("protocolInputAlt")}</option>
                    </select>
                  </div>
                </GlassField>
                <p className="hint">{t("protocolHint")}</p>
              </GlassCard>

              <footer className="settings-actions">
                <GlassButton variant="primary" onClick={() => void save()} disabled={saving}>
                  {saving ? t("saving") : t("save")}
                </GlassButton>
              </footer>
            </>
          )}
        </div>
      </main>

      {message && (
        <div className="toast" role="status">
          {message}
        </div>
      )}
    </div>
  );
}

function Sidebar(props: {
  view: View;
  onNavigate: (view: View) => void;
  mode: "light" | "dark" | "system";
  onChangeTheme: (mode: "light" | "dark" | "system") => void;
}) {
  const { view, onNavigate, mode, onChangeTheme } = props;
  const { t } = useI18n();

  return (
    <aside className="sidebar">
      <div className="sidebar__brand">
        <span className="sidebar__logo">
          <MonitorIcon size={21} />
        </span>
        <span className="sidebar__brand-name">{t("brand")}</span>
      </div>

      <nav className="sidebar__nav">
        <button
          type="button"
          className={view === "main" ? "is-active" : ""}
          onClick={() => onNavigate("main")}
        >
          <MonitorIcon size={17} />
          <span>{t("navSwitch")}</span>
        </button>
        <button
          type="button"
          className={view === "settings" ? "is-active" : ""}
          onClick={() => onNavigate("settings")}
        >
          <SettingsIcon size={17} />
          <span>{t("navSettings")}</span>
        </button>
      </nav>

      <div className="sidebar__footer">
        <SegmentedControl
          ariaLabel={t("themeSystemTitle")}
          value={mode}
          onChange={(value) => onChangeTheme(value as typeof mode)}
          options={[
            { value: "light", label: t("themeLight"), title: t("themeLightTitle") },
            { value: "system", label: t("themeSystem"), title: t("themeSystemTitle") },
            { value: "dark", label: t("themeDark"), title: t("themeDarkTitle") },
          ]}
        />
      </div>
    </aside>
  );
}

function SourcePicker(props: {
  value: number | null;
  sources: Source[];
  onChange: (value: number | null) => void;
}) {
  const { value, sources, onChange } = props;
  const { t } = useI18n();
  const presetMatch = sources.find((s) => s.value === value);
  const selectValue = value == null ? "empty" : presetMatch ? String(value) : "custom";

  return (
    <div className="source-picker">
      <select
        className="select"
        value={selectValue}
        onChange={(e) => {
          const v = e.target.value;
          if (v === "empty") onChange(null);
          else if (v === "custom") onChange(value ?? 0);
          else onChange(Number(v));
        }}
      >
        <option value="empty">{t("notSet")}</option>
        {sources.map((s) => (
          <option key={s.value} value={String(s.value)}>
            {s.label}
          </option>
        ))}
        <option value="custom">{t("custom")}</option>
      </select>
      {selectValue === "custom" && (
        <input
          className="input"
          type="number"
          value={value ?? ""}
          onChange={(e) => onChange(e.target.value === "" ? null : Number(e.target.value))}
          placeholder={t("inputPlaceholder")}
        />
      )}
    </div>
  );
}

function SwitchButton(props: {
  title: string;
  subtitle: string;
  icon: ReactNode;
  active: boolean;
  disabled: boolean;
  onSwitch: () => void;
}) {
  const { title, subtitle, icon, active, disabled, onSwitch } = props;
  const { t } = useI18n();

  return (
    <button
      type="button"
      className={`switch-tile${active ? " is-active" : ""}`}
      onClick={onSwitch}
      disabled={disabled}
      aria-pressed={active}
    >
      <span className="switch-tile__icon">{icon}</span>
      <span className="switch-tile__copy">
        <strong>{title}</strong>
        <em>{subtitle}</em>
      </span>
      {active && (
        <span className="switch-tile__badge">
          <CheckIcon size={11} />
          {t("current")}
        </span>
      )}
    </button>
  );
}
