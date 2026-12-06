import { useRef, useState } from "react";
import { api } from "../services/api";
import type { useSharingSettings } from "../hooks/useSharingSettings";
import { useI18n } from "../services/i18n";
import type { SharingSetting } from "../types";
import { GlassButton, GlassCard, GlassSwitch } from "./ui/Glass";

const controls = {
  input: "sharingInput",
  clipboard: "sharingClipboard",
  diagnostics: "sharingDiagnostics",
} as const;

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
          {error === "reverseMouseScrollNeedsSharing" ? t(error) : error}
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
