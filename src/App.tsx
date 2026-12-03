import { useCallback, useEffect, useMemo, useState } from "react";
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
import { inputDraft, inputValue, type InputDraft } from "./services/inputSources";
import { api } from "./services/api";
import { useTheme } from "./hooks/useTheme";
import { useCurrentInput } from "./hooks/useCurrentInput";
import { activeInputSide } from "./services/inputStatus";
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
  const [localSource, setLocalSource] = useState(() => inputDraft(null));
  const [peerSource, setPeerSource] = useState(() => inputDraft(null));
  const localInput = inputValue(localSource.code);
  const peerInput = inputValue(peerSource.code);
  const [shortcut, setShortcut] = useState("Cmd+Shift+ArrowRight");
  const [autostart, setAutostart] = useState(false);

  const [message, setMessage] = useState<string | null>(null);
  const [messageKind, setMessageKind] = useState<"info" | "error">("info");
  const [saving, setSaving] = useState(false);
  const [switching, setSwitching] = useState(false);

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

        if (fillLocal && d.savedProfile) {
          setLocalSource(inputDraft(d.savedProfile.localInput, d.savedProfile.localInputLabel));
          setPeerSource(inputDraft(d.savedProfile.peerInput, d.savedProfile.peerInputLabel));
        } else if (fillLocal) {
          const rec = d.recommended ?? "standard";
          const current =
            d.readings.find((r) => r.protocol === rec)?.currentInput ?? null;
          if (current != null) setLocalSource(inputDraft(current));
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
      setLocalSource(inputDraft(s.config.localInput, s.config.localInputLabel));
      setPeerSource(inputDraft(s.config.peerInput, s.config.peerInputLabel));
      setShortcut(s.shortcut || s.config.shortcut || "Cmd+Shift+ArrowRight");
      setAutostart(s.autostart);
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
    Boolean(displayId) && localInput != null && peerInput != null && localInput !== peerInput;

  const { current, syncing, syncNow } = useCurrentInput(displayId, effectiveProtocol, !scanning && !detecting);
  const currentSide = activeInputSide(current?.input ?? null, effectiveProtocol, localInput, peerInput);
  const currentLabel = current && (
    (currentSide === "local" ? localSource.label?.trim() : currentSide === "peer" ? peerSource.label?.trim() : null)
    || sourceLabel(current.input.protocol === "input-alt" ? ALT_SOURCES : STANDARD_SOURCES, current.input.value)
  );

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
          await detectFor(display.id, display.identity ?? null, false);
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
      setLocalSource(inputDraft(null));
      setPeerSource(inputDraft(null));
      setDetection(null);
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
      notify(t(localSource.code.trim() ? "errInputCode" : "errSetLocalInput"), "error");
      return;
    }
    if (peerInput == null) {
      notify(t(peerSource.code.trim() ? "errInputCode" : "errSetPeerInput"), "error");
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
      localInputLabel: localSource.label?.trim() ?? null,
      peerInputLabel: peerSource.label?.trim() ?? null,
      shortcut,
    };
    try {
      await api.save({ config, identity, name: displayName });
      notify(t("toastSaved"));
      const s = await api.state();
      setSnapshot(s);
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
    localSource,
    peerSource,
    shortcut,
    identity,
    displayName,
    notify,
    t,
  ]);

  const switchSide = useCallback(
    async (target: Side) => {
      setSwitching(true);
      setMessage(null);
      try {
        const config: Config = {
          displayId,
          ddcProtocol: protocol,
          ddcAutoProtocol: effectiveProtocol,
          localInput,
          peerInput,
          localInputLabel: localSource.label?.trim() ?? null,
          peerInputLabel: peerSource.label?.trim() ?? null,
          shortcut,
        };
        const side = await api.switch(target, config);
        notify(side === "local" ? t("toastSwitchedLocal") : t("toastSwitchedPeer"));
      } catch (e) {
        notify(String(e), "error");
      } finally {
        setSwitching(false);
      }
    },
    [displayId, protocol, effectiveProtocol, localInput, peerInput, localSource.label, peerSource.label, shortcut, notify, t],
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
                  <GlassButton size="sm" onClick={scan} disabled={scanning || detecting}>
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
                        disabled={scanning || detecting}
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
                  <GlassButton variant="primary" block onClick={scan} disabled={scanning || detecting}>
                    {scanning ? t("scanning") : t("scanDisplays")}
                  </GlassButton>
                )}

                {displayId && !scanning && !detecting && (
                  <p className="hint">
                    {t("currentInput")}：<strong>{currentLabel ?? t(syncing ? "syncing" : "inputUnreadable")}</strong>
                    {current?.pending && ` · ${t("inputPending")}`}
                  </p>
                )}
                {detection?.recommended && <p className="hint">{t("autoDetected")}</p>}
              </GlassCard>

              <GlassCard title={t("inputTitle")}>
                <GlassField label={t("localInput")}>
                  <SourcePicker draft={localSource} sources={sources} onChange={setLocalSource} sideLabel={t("localInput")} disabled={detecting} />
                </GlassField>
                <GlassField label={t("peerInput")}>
                  <SourcePicker draft={peerSource} sources={sources} onChange={setPeerSource} sideLabel={t("peerInput")} disabled={detecting} />
                </GlassField>
                <p className="hint">{t("inputHint")}</p>
                <div className="settings-actions">
                  <GlassButton variant="primary" onClick={() => void save()} disabled={saving || detecting}>
                    {saving ? t("saving") : t("save")}
                  </GlassButton>
                </div>
              </GlassCard>

              <GlassCard title={t("quickTitle")}>
                <p className="hint">{t("quickHint")}</p>
                <div className="quick-switch">
                  <SwitchButton
                    title={t("switchLocal")}
                    subtitle={localInput != null && localSource.label?.trim() || sourceLabel(sources, localInput, t("notSet"))}
                    icon={<DesktopIcon size={22} />}
                    active={currentSide === "local"}
                    disabled={switching || !configured}
                    onSwitch={() => void switchSide("local")}
                  />
                  <SwitchButton
                    title={t("switchPeer")}
                    subtitle={peerInput != null && peerSource.label?.trim() || sourceLabel(sources, peerInput, t("notSet"))}
                    icon={<LaptopIcon size={22} />}
                    active={currentSide === "peer"}
                    disabled={switching || !configured}
                    onSwitch={() => void switchSide("peer")}
                  />
                </div>
                <div className="quick-switch__sync">
                  <GlassButton size="sm" onClick={syncNow} disabled={syncing || switching || scanning || detecting || !displayId}>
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

function SourcePicker({ draft, sources, onChange, sideLabel, disabled }: {
  draft: InputDraft;
  sources: Source[];
  onChange: (draft: InputDraft) => void;
  sideLabel: string;
  disabled: boolean;
}) {
  const { t } = useI18n();
  const value = inputValue(draft.code);
  const preset = sources.find((source) => source.value === value);
  const custom = draft.label !== null || (draft.code !== "" && !preset);
  const selectValue = custom ? "custom" : preset ? String(preset.value) : "empty";
  const invalidCode = draft.code.trim() !== "" && value === null;

  return (
    <div className="source-picker">
      <select
        className="select"
        aria-label={sideLabel}
        disabled={disabled}
        value={selectValue}
        onChange={(e) => {
          const next = e.target.value;
          if (next === "custom") onChange({ ...draft, label: "" });
          else onChange(inputDraft(next === "empty" ? null : Number(next)));
        }}
      >
        <option value="empty">{t("notSet")}</option>
        {sources.map((source) => (
          <option key={source.value} value={source.value}>{source.label}</option>
        ))}
        <option value="custom">{t("custom")}</option>
      </select>
      {custom && (
        <>
          <div className="source-picker__custom">
            <label>
              {t("inputLabel")}
              <input
                className="input"
                disabled={disabled}
                maxLength={64}
                value={draft.label ?? ""}
                onChange={(e) => onChange({ ...draft, label: e.target.value })}
              />
            </label>
            <label>
              {t("inputCode")}
              <input
                className="input"
                disabled={disabled}
                aria-invalid={invalidCode}
                spellCheck={false}
                placeholder="17 / 0x11"
                value={draft.code}
                onChange={(e) => onChange({ code: e.target.value, label: draft.label ?? "" })}
              />
            </label>
          </div>
          {invalidCode && <p className="hint" role="status">{t("errInputCode")}</p>}
        </>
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
