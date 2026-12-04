import { useEffect, useState } from "react";
import { api } from "../services/api";
import { useI18n } from "../services/i18n";
import type { SharingSetting, SharingSnapshot } from "../types";
import { GlassButton, GlassCard, GlassSwitch } from "./ui/Glass";

const controls = {
  input: "sharingInput",
  clipboard: "sharingClipboard",
  diagnostics: "sharingDiagnostics",
} as const;

export function SharingOptions() {
  const { t } = useI18n();
  const [sharing, setSharing] = useState<SharingSnapshot | null>(null);
  const [saving, setSaving] = useState(false);
  const [reading, setReading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [logs, setLogs] = useState<string | null>(null);

  useEffect(() => {
    if (saving) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      try {
        const state = await api.sharingSettings();
        if (live) setSharing(state);
      } catch (cause) {
        if (live) { setSharing(null); setError(String(cause)); }
      } finally {
        if (live) timer = setTimeout(poll, 1100);
      }
    }
    void poll();
    return () => { live = false; clearTimeout(timer); };
  }, [saving]);

  async function toggle(setting: SharingSetting, enabled: boolean) {
    setSaving(true);
    setError(null);
    try { setSharing(await api.setSharingSetting(setting, enabled)); }
    catch (cause) { setError(String(cause)); }
    finally { setSaving(false); }
  }

  async function readLogs() {
    setReading(true);
    setError(null);
    setLogs(null);
    try { setLogs(await api.peerDiagnostics()); }
    catch { setError(t("peerLogsUnavailable")); }
    finally { setReading(false); }
  }

  const canRead = !!sharing?.local.diagnostics && !!sharing.remote?.diagnostics;
  useEffect(() => { if (!canRead) setLogs(null); }, [canRead, sharing?.peerName]);

  return <GlassCard title={t("sharingTitle")}>
    <p className="hint">{t("sharingHint")}</p>
    {(Object.keys(controls) as SharingSetting[]).map((setting) => <div className="sharing-option" key={setting}>
      <GlassSwitch label={t(controls[setting])} checked={sharing?.local[setting] ?? setting !== "diagnostics"}
        disabled={!sharing || saving} onChange={(enabled) => void toggle(setting, enabled)} />
      {sharing?.peerName && <p className="hint">{sharing.peerName} · {t(sharing.remote
        ? sharing.remote[setting] ? "peerOn" : "peerOff" : "peerUnknown")}</p>}
    </div>)}
    <p className="hint">{t("sharingDiagHint")}</p>
    {sharing?.peerName && <div className="settings-actions">
      <GlassButton size="sm" disabled={!canRead || reading} onClick={() => void readLogs()}>
        {t(reading ? "lanWorking" : "peerLogs")}
      </GlassButton>
    </div>}
    {error && <p className="hint" role="alert">{error}</p>}
    {canRead && logs !== null && (logs
      ? <textarea className="peer-logs" aria-label={t("peerLogs")} readOnly value={logs} />
      : <p className="hint" role="status">{t("peerLogsEmpty")}</p>)}
  </GlassCard>;
}
