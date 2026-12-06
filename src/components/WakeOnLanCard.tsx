import { useEffect, useState } from "react";
import { api } from "../services/api";
import { useI18n } from "../services/i18n";
import type { WindowsWolStatus } from "../types";
import { GlassCard, GlassSwitch } from "./ui/Glass";

export function WakeOnLanCard() {
  const { t } = useI18n();
  const [status, setStatus] = useState<WindowsWolStatus | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    void api
      .wolStatus()
      .then((data) => {
        if (active) setStatus(data);
      })
      .catch((err) => {
        if (active) setError(String(err));
      });
    return () => {
      active = false;
    };
  }, []);

  async function toggle(next: boolean) {
    setSaving(true);
    setError(null);
    try {
      setStatus(await api.setWolEnabled(next));
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  }

  const enabled = status?.enabled ?? true;
  return (
    <GlassCard title={t("wolCardTitle")}>
      <GlassSwitch
        checked={enabled}
        disabled={saving || !status}
        onChange={(next) => void toggle(next)}
        label={t("wolEnableSwitch")}
      />
      <p className="hint">{t("wolWindowsBrief")}</p>
      {status && enabled && (
        <div className="wol-hints">
          {!status.ethernetReady && <p className="hint wol-hint--warn">{t("wolHintNoEthernet")}</p>}
          {status.nicWakeDisabled && <p className="hint wol-hint--warn">{t("wolHintNicDriver")}</p>}
          {status.fastStartupOn && <p className="hint wol-hint--warn">{t("wolHintFastStartup")}</p>}
          <p className="hint">{t("wolHintBios")}</p>
        </div>
      )}
      {error && (
        <p className="hint" role="alert">
          {error}
        </p>
      )}
    </GlassCard>
  );
}
