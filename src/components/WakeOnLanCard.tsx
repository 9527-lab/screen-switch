import { useEffect, useState } from "react";
import { api } from "../services/api";
import { useI18n } from "../services/i18n";
import type { WolStatus } from "../types";
import { GlassCard, GlassSwitch } from "./ui/Glass";

export function WakeOnLanCard({ onChange }: { onChange?: (enabled: boolean) => void }) {
  const { t } = useI18n();
  const [status, setStatus] = useState<WolStatus | null>(null);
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
      const updated = await api.setWolEnabled(next);
      setStatus(updated);
      onChange?.(updated.enabled);
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  }

  const enabled = status?.enabled ?? true;
  const hasWarnings =
    !!status && enabled && (!status.networkReady || status.nicWakeDisabled || status.fastStartupOn);

  return (
    <GlassCard title={t("wolCardTitle")}>
      <GlassSwitch
        checked={enabled}
        disabled={saving || !status}
        onChange={(next) => void toggle(next)}
        label={t("wolEnableSwitch")}
      />
      <p className="hint">{t("wolBrief")}</p>
      {hasWarnings && (
        <div className="wol-hints">
          {!status.networkReady && <p className="hint wol-hint--warn">{t("wolHintNoNetwork")}</p>}
          {status.nicWakeDisabled && <p className="hint wol-hint--warn">{t("wolHintNicDriver")}</p>}
          {status.fastStartupOn && <p className="hint wol-hint--warn">{t("wolHintFastStartup")}</p>}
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
