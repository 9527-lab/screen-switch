import { useRef, useState } from "react";
import { api } from "../services/api";
import type { useSharingSettings } from "../hooks/useSharingSettings";
import { useI18n } from "../services/i18n";
import type { MacosDeleteTarget, MacosKeyMap, MacosModifierTarget, SharingSetting } from "../types";
import { GlassButton, GlassCard, GlassSwitch } from "./ui/Glass";

const controls = {
  input: "sharingInput",
  clipboard: "sharingClipboard",
  diagnostics: "sharingDiagnostics",
} as const;

const MODIFIER_ROWS: {
  key: "command" | "control" | "option";
  labelKey: "macosKeyCommand" | "macosKeyControl" | "macosKeyOption";
}[] = [
  { key: "command", labelKey: "macosKeyCommand" },
  { key: "control", labelKey: "macosKeyControl" },
  { key: "option", labelKey: "macosKeyOption" },
];

const MODIFIER_TARGETS: { value: MacosModifierTarget; label?: string; labelKey?: string }[] = [
  { value: "ctrl", label: "Ctrl" },
  { value: "win", label: "Win" },
  { value: "alt", label: "Alt" },
  { value: "shift", label: "Shift" },
  { value: "none", labelKey: "macosKeyTargetNone" },
];

const DELETE_TARGETS: { value: MacosDeleteTarget; label: string }[] = [
  { value: "backspace", label: "Backspace" },
  { value: "delete", label: "Delete" },
];

type LogAction = "local" | "both" | "clear";

export function SharingOptions({
  sharing,
  saving,
  error,
  update,
}: ReturnType<typeof useSharingSettings>) {
  const { t } = useI18n();
  const pending = useRef(false);
  const [busy, setBusy] = useState<LogAction | null>(null);
  const [confirmClear, setConfirmClear] = useState(false);
  const [feedback, setFeedback] = useState<{ key: string; error?: boolean } | null>(null);

  async function run(action: LogAction) {
    if (pending.current) return;
    pending.current = true;
    setBusy(action);
    setConfirmClear(false);
    setFeedback(null);
    try {
      if (action === "clear") {
        await api.clearDiagnostics();
        setFeedback({ key: "logsCleared" });
      } else if (
        await api.exportDiagnostics(
          action === "both",
          t(action === "both" ? "logsExportBoth" : "logsExportLocal"),
        )
      ) {
        setFeedback({ key: "logsExported" });
      }
    } catch (cause) {
      const code = String(cause);
      const key =
        code === "logsLocalUnavailable" || code === "logsPeerUnavailable"
          ? code
          : action === "clear"
            ? "logsClearFailed"
            : "logsExportFailed";
      setFeedback({ key, error: true });
    } finally {
      pending.current = false;
      setBusy(null);
    }
  }

  // Use the same app-level snapshot as the switches rather than a second fetch
  // that resets availability every time the settings page opens.
  const disabled = saving || busy !== null || confirmClear;
  return (
    <GlassCard title={t("sharingTitle")}>
      <p className="hint">{t("sharingHint")}</p>
      {!sharing && !error && (
        <p className="hint" role="status">
          {t("sharingLoading")}
        </p>
      )}
      {sharing &&
        (Object.keys(controls) as SharingSetting[]).map((setting) => (
          <div className="sharing-option" key={setting}>
            <GlassSwitch
              label={t(controls[setting])}
              checked={sharing.local[setting]}
              disabled={saving}
              onChange={(enabled) => void update(() => api.setSharingSetting(setting, enabled))}
            />
            {setting === "input" && sharing.reverseMouseScroll !== undefined && (
              <div className="sharing-option__subsetting">
                <GlassSwitch
                  label={t("reverseMouseScroll")}
                  checked={sharing.reverseMouseScroll}
                  disabled={saving || !sharing.local.input}
                  onChange={(enabled) => void update(() => api.setReverseMouseScroll(enabled))}
                />
                <p className="hint">
                  {t(
                    sharing.local.input
                      ? "reverseMouseScrollHint"
                      : "reverseMouseScrollNeedsSharing",
                  )}
                </p>
              </div>
            )}
            {setting === "input" &&
              sharing.macosKeyMapEnabled !== undefined &&
              sharing.macosKeyMap !== undefined && (
                <div className="sharing-option__subsetting">
                  <GlassSwitch
                    label={t("macosKeyMap")}
                    checked={sharing.macosKeyMapEnabled}
                    disabled={saving || !sharing.local.input}
                    onChange={(enabled) =>
                      void update(() => api.setMacosKeyMap(enabled, sharing.macosKeyMap!))
                    }
                  />
                  <p className="hint">
                    {t(sharing.local.input ? "macosKeyMapHint" : "macosKeyMapNeedsSharing")}
                  </p>
                  {sharing.macosKeyMapEnabled && (
                    <div
                      className={`keymap-card${sharing.local.input ? "" : " is-disabled"}`}
                      role="group"
                      aria-label={t("macosKeyMap")}
                    >
                      {MODIFIER_ROWS.map((row) => (
                        <label className="keymap-row" key={row.key}>
                          <span className="keymap-row__label">{t(row.labelKey)}</span>
                          <span className="select-wrap keymap-row__select">
                            <select
                              className="select"
                              value={sharing.macosKeyMap![row.key]}
                              disabled={saving || !sharing.local.input}
                              onChange={(event) => {
                                const nextMap: MacosKeyMap = {
                                  ...sharing.macosKeyMap!,
                                  [row.key]: event.target.value as MacosModifierTarget,
                                };
                                void update(() => api.setMacosKeyMap(true, nextMap));
                              }}
                            >
                              {MODIFIER_TARGETS.map((option) => (
                                <option key={option.value} value={option.value}>
                                  {option.labelKey ? t(option.labelKey) : option.label}
                                </option>
                              ))}
                            </select>
                          </span>
                        </label>
                      ))}
                      <label className="keymap-row">
                        <span className="keymap-row__label">{t("macosKeyDelete")}</span>
                        <span className="select-wrap keymap-row__select">
                          <select
                            className="select"
                            value={sharing.macosKeyMap.delete}
                            disabled={saving || !sharing.local.input}
                            onChange={(event) => {
                              const nextMap: MacosKeyMap = {
                                ...sharing.macosKeyMap!,
                                delete: event.target.value as MacosDeleteTarget,
                              };
                              void update(() => api.setMacosKeyMap(true, nextMap));
                            }}
                          >
                            {DELETE_TARGETS.map((option) => (
                              <option key={option.value} value={option.value}>
                                {option.label}
                              </option>
                            ))}
                          </select>
                        </span>
                      </label>
                    </div>
                  )}
                </div>
              )}
            {setting === "clipboard" && sharing.local.clipboard && (
              <p className="hint">{t("sharingClipboardHint")}</p>
            )}
          </div>
        ))}
      <p className="hint">{t("sharingDiagHint")}</p>
      <div className="settings-actions diagnostic-actions" aria-busy={busy !== null}>
        <GlassButton
          size="sm"
          disabled={disabled || !sharing?.local.diagnostics}
          onClick={() => void run("local")}
        >
          {t(busy === "local" ? "lanWorking" : "logsExportLocal")}
        </GlassButton>
        <GlassButton
          size="sm"
          disabled={disabled || !sharing?.logsAvailable}
          onClick={() => void run("both")}
        >
          {t(busy === "both" ? "lanWorking" : "logsExportBoth")}
        </GlassButton>
        <GlassButton
          size="sm"
          disabled={disabled}
          onClick={() => {
            setFeedback(null);
            setConfirmClear(true);
          }}
        >
          {t(busy === "clear" ? "lanWorking" : "logsClear")}
        </GlassButton>
      </div>
      {confirmClear && (
        <div>
          <p className="hint" role="status">
            {t("logsClearConfirm")}
          </p>
          <div className="settings-actions diagnostic-actions">
            <GlassButton size="sm" onClick={() => setConfirmClear(false)}>
              {t("logsClearCancel")}
            </GlassButton>
            <GlassButton size="sm" variant="danger" onClick={() => void run("clear")}>
              {t("logsClearConfirmButton")}
            </GlassButton>
          </div>
        </div>
      )}
      {error && (
        <p className="hint" role="alert">
          {error === "reverseMouseScrollNeedsSharing" || error === "macosKeyMapNeedsSharing"
            ? t(error)
            : error}
        </p>
      )}
      {feedback && (
        <p className="hint" role={feedback.error ? "alert" : "status"}>
          {t(feedback.key)}
        </p>
      )}
    </GlassCard>
  );
}
