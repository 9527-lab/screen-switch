import { useEffect, useState } from "react";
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

export function SharingOptions({ sharing, saving, error, update, isMac }: ReturnType<typeof useSharingSettings> & { isMac: boolean }) {
  const { t } = useI18n();
  const [reading, setReading] = useState(false);
  const [logError, setLogError] = useState<string | null>(null);
  const [permissionError, setPermissionError] = useState<string | null>(null);
  const [logs, setLogs] = useState<string | null>(null);

  async function readLogs() {
    setReading(true);
    setLogError(null);
    setLogs(null);
    try { setLogs(await api.peerDiagnostics()); }
    catch { setLogError(t("peerLogsUnavailable")); }
    finally { setReading(false); }
  }

  async function openPermission(action: () => Promise<void>) {
    setPermissionError(null);
    try { await action(); }
    catch (cause) { setPermissionError(String(cause)); }
  }

  const canRead = !!sharing?.logsAvailable;
  useEffect(() => { if (!canRead) setLogs(null); }, [canRead, sharing?.peerName]);

  return <GlassCard title={t("sharingTitle")}>
    <p className="hint">{t("sharingHint")}</p>
    {!sharing && !error && <p className="hint" role="status">{t("sharingLoading")}</p>}
    {sharing && <>
      {(Object.keys(controls) as SharingSetting[]).map((setting) => <div className="sharing-option" key={setting}>
        <GlassSwitch label={t(controls[setting])} checked={sharing.local[setting]}
          disabled={saving} onChange={(enabled) => void update(() => api.setSharingSetting(setting, enabled))} />
        {setting === "clipboard" && sharing.local.clipboard && <p className="hint">{t("sharingClipboardHint")}</p>}
      </div>)}
      <p className="hint">{t("sharingDiagHint")}</p>
      {isMac && (sharing.local.input || sharing.local.clipboard) && <>
        <p className="hint">{t("sharingMacPermissionHint")}</p>
        {sharing.local.clipboard && sharing.filePasteReady === false && <p className="hint">{t("sharingPastePermission")}</p>}
        <div className="settings-actions">
          {sharing.local.input && <GlassButton size="sm" onClick={() => void openPermission(api.revealInputEngine)}>
            {t("sharingRevealEngine")}
          </GlassButton>}
          <GlassButton size="sm" onClick={() => void openPermission(api.openMacAccessibility)}>
            {t("sharingOpenAccessibility")}
          </GlassButton>
        </div>
      </>}
      {sharing.peerName && <div className="settings-actions">
        <GlassButton size="sm" disabled={!canRead || reading} onClick={() => void readLogs()}>
          {t(reading ? "lanWorking" : "peerLogs")}
        </GlassButton>
      </div>}
    </>}
    {(error || logError || permissionError) && <p className="hint" role="alert">{error || logError || permissionError}</p>}
    {canRead && logs !== null && (logs
      ? <textarea className="peer-logs" aria-label={t("peerLogs")} readOnly value={logs} />
      : <p className="hint" role="status">{t("peerLogsEmpty")}</p>)}
  </GlassCard>;
}
