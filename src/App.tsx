import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useMemo, useState, useSyncExternalStore } from "react";
import {
  DesktopIcon,
  InfoIcon,
  MonitorIcon,
  RefreshIcon,
  SettingsIcon,
  ShieldIcon,
} from "./components/icons";
import { PermissionGuide, PermissionReminders } from "./components/PermissionGuide";
import { SharingOptions } from "./components/SharingOptions";
import { SoftwareUpdate } from "./components/SoftwareUpdate";
import { WakeOnLanCard } from "./components/WakeOnLanCard";
import {
  checkOnPanelOpen,
  getUpdateStatus,
  hasAvailableUpdate,
  onUpdateProgress,
  updaterEnabled,
} from "./services/updater";
import { PeerPairing } from "./components/PeerPairing";
import { ShortcutRecorder } from "./components/ShortcutRecorder";
import {
  GlassButton,
  GlassCard,
  GlassField,
  GlassSwitch,
  SegmentedControl,
} from "./components/ui/Glass";
import {
  inputDraft,
  inputValue,
  resolveScannedDisplay,
  type InputDraft,
} from "./services/inputSources";
import { api } from "./services/api";
import { useTheme } from "./hooks/useTheme";
import { usePairing } from "./hooks/usePairing";
import { useLanPanel } from "./hooks/useLanPanel";
import { usePermissions } from "./hooks/usePermissions";
import { useSharingSettings } from "./hooks/useSharingSettings";
import { sameInputMapping } from "./services/pairing";
import { useI18n, type Locale } from "./services/i18n";
import {
  ALT_SOURCES,
  STANDARD_SOURCES,
  type Config,
  type Detection,
  type Display,
  type InputProtocol,
  type ProtocolChoice,
  type PermissionCheck,
  type PermissionId,
  type Side,
  type ShortcutStatus,
  type Source,
  type StateSnapshot,
  type View,
} from "./types";

const viewCopy = {
  main: ["switchTitle", "switchSubtitle"],
  settings: ["settingsTitle", "settingsSubtitle"],
  permissions: ["permissionTitle", "permissionSubtitle"],
  about: ["aboutTitle", "aboutSubtitle"],
} as const satisfies Record<View, readonly [string, string]>;

export default function App() {
  const { mode, resolved, changeTheme } = useTheme();
  const { locale, setLocale, t } = useI18n();

  const updateStatus = useSyncExternalStore(onUpdateProgress, getUpdateStatus);
  const hasUpdate = updaterEnabled && hasAvailableUpdate(updateStatus);

  useEffect(() => {
    if (!updaterEnabled) return;
    let disposed = false;
    if (!document.hidden) {
      void checkOnPanelOpen();
    }
    const onVisibility = () => {
      if (!disposed && !document.hidden) {
        void checkOnPanelOpen();
      }
    };
    document.addEventListener("visibilitychange", onVisibility);
    const sub = listen(
      "panel-opened",
      () => {
        if (!disposed) void checkOnPanelOpen();
      },
      { target: "main" },
    );
    return () => {
      disposed = true;
      document.removeEventListener("visibilitychange", onVisibility);
      void sub.then((off) => off()).catch(() => undefined);
    };
  }, []);

  const [snapshot, setSnapshot] = useState<StateSnapshot | null>(null);
  const [displays, setDisplays] = useState<Display[]>([]);
  const [scanning, setScanning] = useState(false);
  const [detecting, setDetecting] = useState(false);
  const [detection, setDetection] = useState<Detection | null>(null);

  const [view, setView] = useState<View>(() =>
    new URLSearchParams(window.location.search).get("view") === "settings" ? "settings" : "main",
  );
  const lanPanel = useLanPanel(view === "main");
  const sharingSettings = useSharingSettings();
  const { input, clipboard, diagnostics } = sharingSettings.sharing?.local ?? {};
  const permissions = usePermissions(input, clipboard, diagnostics);
  const [permissionTarget, setPermissionTarget] = useState<{ id: PermissionId } | null>(null);
  const pendingPermissions = permissions.checks?.filter(({ status }) => status !== "granted") ?? [];
  function openPermissions(id?: PermissionId) {
    setPermissionTarget(id ? { id } : null);
    setView("permissions");
  }
  useEffect(() => {
    let active = true;
    void api
      .permissionResume()
      .then((id) => {
        if (active && id) {
          setPermissionTarget({ id });
          setView("permissions");
        }
      })
      .catch(() => undefined);
    return () => {
      active = false;
    };
  }, []);
  useEffect(() => {
    let active = true;
    const subscriptions = [
      listen(
        "open-main",
        () => {
          if (active) setView("main");
        },
        { target: "main" },
      ),
      listen(
        "open-settings",
        () => {
          if (active) setView("settings");
        },
        { target: "main" },
      ),
    ];
    return () => {
      active = false;
      for (const subscription of subscriptions) {
        void subscription.then((unlisten) => unlisten()).catch(() => undefined);
      }
    };
  }, []);
  const [displayId, setDisplayId] = useState("");
  const [identity, setIdentity] = useState<string | null>(null);
  const [displayName, setDisplayName] = useState("");
  const [protocol, setProtocol] = useState<ProtocolChoice>("auto");
  const [localSource, setLocalSource] = useState(() => inputDraft(null));
  const localInput = inputValue(localSource.code);
  const [shortcut, setShortcut] = useState("");
  const [autostart, setAutostart] = useState(false);

  const [message, setMessage] = useState<string | null>(null);
  const [messageKind, setMessageKind] = useState<"info" | "error">("info");
  const [saving, setSaving] = useState(false);
  const [switching, setSwitching] = useState(false);

  const notify = useCallback((text: string, kind: "info" | "error" = "info") => {
    setMessage(text);
    setMessageKind(kind);
  }, []);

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
      setShortcut(s.config.shortcut);
      setAutostart(s.autostart);
      setLocale(s.locale === "en-US" ? "en-US" : "zh-CN");

      const list = await api.scanDisplays();
      setDisplays(list);

      const resolvedDisplay = resolveScannedDisplay(
        list,
        s.config.displayId,
        s.config.localInput !== null,
      );
      if (resolvedDisplay) {
        const { display, autoSelected, resetLocal, fillLocal } = resolvedDisplay;
        if (autoSelected) setDisplayId(display.id);
        if (resetLocal) setLocalSource(inputDraft(null));
        setIdentity(display.identity ?? null);
        setDisplayName(display.name ?? "");
        await detectFor(display.id, display.identity ?? null, fillLocal);
      }
    } catch (e) {
      notify(String(e), "error");
    }
  }, [detectFor, notify, setLocale]);

  useEffect(() => {
    void init();
  }, [init]);

  const pairing = usePairing();
  const effectiveProtocol: InputProtocol = useMemo(() => {
    if (protocol === "standard" || protocol === "input-alt") return protocol;
    return detection?.recommended ?? snapshot?.config.ddcAutoProtocol ?? "standard";
  }, [protocol, detection, snapshot]);

  const sources = effectiveProtocol === "input-alt" ? ALT_SOURCES : STANDARD_SOURCES;

  const config = useMemo<Config>(
    () => ({
      displayId,
      ddcProtocol: protocol,
      ddcAutoProtocol: effectiveProtocol,
      localInput,
      localInputLabel: localSource.label?.trim() ?? null,
      shortcut,
    }),
    [displayId, protocol, effectiveProtocol, localInput, localSource.label, shortcut],
  );
  const binding = pairing?.binding;
  const unsavedMapping = snapshot && !sameInputMapping(snapshot.config, config);

  useEffect(() => {
    let live = true;
    const subscriptions = [
      listen<ShortcutStatus>(
        "shortcut-changed",
        ({ payload }) => {
          if (live) setSnapshot((previous) => (previous ? { ...previous, ...payload } : previous));
        },
        { target: "main" },
      ),
      listen<string>(
        "switch-error",
        ({ payload }) => {
          if (live) notify(t(payload), "error");
        },
        { target: "main" },
      ),
      listen<string>(
        "switch-warning",
        ({ payload }) => {
          if (live) notify(t(payload));
        },
        { target: "main" },
      ),
    ];
    return () => {
      live = false;
      for (const subscription of subscriptions)
        void subscription.then((off) => off()).catch(() => undefined);
    };
  }, [notify, t]);

  const scan = useCallback(async () => {
    setScanning(true);
    setMessage(null);
    try {
      const list = await api.scanDisplays();
      setDisplays(list);
      if (list.length === 0) {
        notify(t("noDisplay"), "error");
      } else {
        const resolvedDisplay = resolveScannedDisplay(list, displayId, localInput !== null);
        if (resolvedDisplay) {
          const { display, autoSelected, resetLocal, fillLocal } = resolvedDisplay;
          if (autoSelected) setDisplayId(display.id);
          if (resetLocal) {
            setLocalSource(inputDraft(null));
            setDetection(null);
          }
          setIdentity(display.identity ?? null);
          setDisplayName(display.name ?? "");
          await detectFor(display.id, display.identity ?? null, fillLocal);
        }
      }
    } catch (e) {
      notify(String(e), "error");
    } finally {
      setScanning(false);
    }
  }, [displayId, localInput, detectFor, notify, t]);

  const selectDisplay = useCallback(
    async (id: string) => {
      const display = displays.find((d) => d.id === id);
      setDisplayId(id);
      setIdentity(display?.identity ?? null);
      setDisplayName(display?.name ?? "");
      setLocalSource(inputDraft(null));
      setDetection(null);
      if (display) await detectFor(id, display.identity ?? null, true);
    },
    [displays, detectFor],
  );

  const save = useCallback(async () => {
    if (localInput !== null && !displayId) {
      notify(t("errSelectDisplay"), "error");
      return;
    }
    if (localInput === null && localSource.code.trim()) {
      notify(t("errInputCode"), "error");
      return;
    }
    if (!shortcut.trim()) {
      notify(t("errShortcut"), "error");
      return;
    }

    setSaving(true);
    setMessage(null);
    try {
      await api.save({ config, identity, name: displayName });
      notify(t("toastSaved"));
    } catch (e) {
      notify(String(e), "error");
    } finally {
      // The source is saved even if shortcut registration failed.
      await api
        .state()
        .then(setSnapshot)
        .catch(() => undefined);
      setSaving(false);
    }
  }, [config, displayId, localInput, localSource.code, shortcut, identity, displayName, notify, t]);

  const switchSide = useCallback(
    async (target: Side) => {
      setSwitching(true);
      setMessage(null);
      try {
        const result = await api.switch(target);
        notify(t(result === "local" || result === "peer" ? "toastSwitchSent" : result));
      } catch (e) {
        notify(t(String(e)), "error");
      } finally {
        setSwitching(false);
      }
    },
    [notify, t],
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
  const [title, subtitle] = viewCopy[view];
  const showSwitchContext = view === "main" || view === "settings";

  return (
    <div className="app">
      <Sidebar
        view={view}
        onNavigate={setView}
        mode={mode}
        onChangeTheme={changeTheme}
        onOpenPermissions={openPermissions}
        selectedPermission={view === "permissions" ? permissionTarget?.id : undefined}
        pendingPermissions={pendingPermissions}
        hasUpdate={hasUpdate}
      />

      <main className="content">
        <header className="content-header">
          <div className="content-header__titles">
            <h1>{t(title)}</h1>
            <p>{t(subtitle)}</p>
          </div>
          {showSwitchContext && pairing && (
            <span className={`status-pill ${binding ? "ok" : "idle"}`}>
              <span className="status-dot" />
              {binding ? t("lanBound") : t("lanNotPaired")}
            </span>
          )}
        </header>

        {showSwitchContext && snapshot && !snapshot.available && (
          <div className="notice">{t("bridgeUnavailable")}</div>
        )}

        <div className="content-scroll" key={view}>
          {view === "main" ? (
            <>
              <GlassCard
                title={t("displaySetupTitle")}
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
                  <GlassButton
                    variant="primary"
                    block
                    onClick={scan}
                    disabled={scanning || detecting}
                  >
                    {scanning ? t("scanning") : t("scanDisplays")}
                  </GlassButton>
                )}

                {detection?.recommended && <p className="hint">{t("autoDetected")}</p>}

                <GlassField label={t("localInput")}>
                  <SourcePicker
                    draft={localSource}
                    sources={sources}
                    onChange={setLocalSource}
                    sideLabel={t("localInput")}
                    disabled={detecting}
                  />
                </GlassField>
                <div className="settings-actions">
                  <GlassButton
                    variant="primary"
                    onClick={() => void save()}
                    disabled={saving || detecting}
                  >
                    {saving ? t("saving") : t("save")}
                  </GlassButton>
                </div>
              </GlassCard>
              <PeerPairing
                pairing={pairing}
                {...lanPanel}
                switching={switching || saving}
                unsavedMapping={!!unsavedMapping}
                onSwitch={(side) => void switchSide(side)}
              />
            </>
          ) : view === "permissions" ? (
            <PermissionGuide
              {...permissions}
              pending={pendingPermissions}
              target={permissionTarget}
              macOS={platform === "darwin"}
            />
          ) : view === "about" ? (
            <SoftwareUpdate />
          ) : (
            <>
              <GlassCard title={t("shortcutTitle")}>
                <GlassField
                  label={t("shortcutLabel")}
                  hint={
                    (snapshot &&
                      t(
                        !snapshot.shortcutEnabled
                          ? "shortcutDisabled"
                          : snapshot.shortcutRegistered
                            ? "shortcutRegistered"
                            : "shortcutNotRegistered",
                      )) ||
                    undefined
                  }
                >
                  <ShortcutRecorder
                    value={shortcut}
                    platform={platform as "" | "darwin" | "win32" | "unsupported"}
                    onChange={setShortcut}
                  />
                </GlassField>
              </GlassCard>

              <GlassCard title={t("generalTitle")}>
                {snapshot && (
                  <GlassSwitch
                    checked={autostart}
                    onChange={toggleAutostart}
                    label={t("autostartLabel")}
                  />
                )}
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

              <SharingOptions {...sharingSettings} />

              {(snapshot?.platform === "win32" || snapshot?.platform === "darwin") && (
                <WakeOnLanCard onChange={() => permissions.recheck(false)} />
              )}

              <GlassCard
                title={t("permissionTitle")}
                action={
                  <GlassButton size="sm" onClick={() => openPermissions()}>
                    <ShieldIcon size={14} />
                    {t("permissionView")}
                  </GlassButton>
                }
              >
                <p className="hint">{t("permissionSettingsHint")}</p>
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
        <div className="toast" role={messageKind === "error" ? "alert" : "status"}>
          {message}
        </div>
      )}
    </div>
  );
}

function Sidebar(props: {
  view: View;
  onNavigate: (view: View) => void;
  onOpenPermissions: (id: PermissionId) => void;
  pendingPermissions: PermissionCheck[];
  selectedPermission?: PermissionId;
  hasUpdate: boolean;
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
          <span className="sidebar__nav-icon">
            <DesktopIcon size={17} />
          </span>
          <span>{t("navSwitch")}</span>
        </button>
        <button
          type="button"
          className={view === "settings" ? "is-active" : ""}
          onClick={() => onNavigate("settings")}
        >
          <span className="sidebar__nav-icon">
            <SettingsIcon size={15} strokeWidth={2} />
          </span>
          <span>{t("navSettings")}</span>
        </button>
        <button
          type="button"
          className={view === "about" ? "is-active" : ""}
          onClick={() => onNavigate("about")}
        >
          <span className="sidebar__nav-icon">
            <InfoIcon size={18} strokeWidth={1.65} />
          </span>
          <span>{t("navAbout")}</span>
          {props.hasUpdate && (
            <span className="sidebar__badge-dot" aria-label={t("updatesState-available")} />
          )}
        </button>
      </nav>

      <PermissionReminders
        pending={props.pendingPermissions}
        selected={props.selectedPermission}
        onOpen={props.onOpenPermissions}
      />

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

function SourcePicker({
  draft,
  sources,
  onChange,
  sideLabel,
  disabled,
}: {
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
          <option key={source.value} value={source.value}>
            {source.label}
          </option>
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
          {invalidCode && (
            <p className="hint" role="status">
              {t("errInputCode")}
            </p>
          )}
        </>
      )}
    </div>
  );
}
