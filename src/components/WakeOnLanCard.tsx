import { useEffect, useState } from "react";
import { api } from "../services/api";
import { useI18n } from "../services/i18n";
import type {
  WolCheckItem,
  WolCheckStatus,
  WolSettings,
  WolStatusSnapshot,
  WolSupport,
} from "../types";
import { GlassButton, GlassCard, GlassField, GlassSwitch } from "./ui/Glass";

const supportKeys: Record<WolSupport, string> = {
  supported: "wolSupportSupported",
  conditional: "wolSupportConditional",
  unsupported: "wolSupportUnsupported",
  unknown: "wolSupportUnknown",
};

const checkKeys: Record<string, [string, string]> = {
  ethernetAdapter: ["wolCheckEthernetLabel", "wolCheckEthernetDesc"],
  wifiAdapter: ["wolCheckWifiLabel", "wolCheckWifiDesc"],
  osWakeSetting: ["wolCheckOsLabel", "wolCheckOsDesc"],
  nicDriverWake: ["wolCheckNicDriverLabel", "wolCheckNicDriverDesc"],
  fastStartup: ["wolCheckFastStartupLabel", "wolCheckFastStartupDesc"],
  biosPcieWake: ["wolCheckBiosLabel", "wolCheckBiosDesc"],
};

function checkTagClass(status: WolCheckStatus): string {
  if (status === "ok") return "permission-tag permission-tag--granted";
  if (status === "warn") return "permission-tag permission-tag--missing";
  return "permission-tag";
}

function checkStatusKey(status: WolCheckStatus): string {
  if (status === "ok") return "wolCheckOk";
  if (status === "warn") return "wolCheckWarn";
  return "wolCheckManual";
}

export function WakeOnLanCard({ platform }: { platform: string }) {
  const { t } = useI18n();
  const [snapshot, setSnapshot] = useState<WolStatusSnapshot | null>(null);
  const [broadcastDraft, setBroadcastDraft] = useState("");
  const [retryCount, setRetryCount] = useState(3);
  const [retryIntervalMs, setRetryIntervalMs] = useState(1200);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    void api
      .wolStatus()
      .then((data) => {
        if (!active) return;
        setSnapshot(data);
        setBroadcastDraft(data.settings.customBroadcast ?? "");
        setRetryCount(data.settings.retryCount);
        setRetryIntervalMs(data.settings.retryIntervalMs);
      })
      .catch((err) => {
        if (active) setError(String(err));
      });
    return () => {
      active = false;
    };
  }, []);

  async function updateSettings(next: WolSettings) {
    setSaving(true);
    setError(null);
    try {
      const updated = await api.setWolSettings(next);
      setSnapshot(updated);
      setBroadcastDraft(updated.settings.customBroadcast ?? "");
      setRetryCount(updated.settings.retryCount);
      setRetryIntervalMs(updated.settings.retryIntervalMs);
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  }

  async function refresh() {
    setSaving(true);
    setError(null);
    try {
      const data = await api.wolStatus();
      setSnapshot(data);
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  }

  const local = snapshot?.local;
  const settings = snapshot?.settings ?? {
    allowWifiWowlan: false,
    customBroadcast: null,
    retryCount: 3,
    retryIntervalMs: 1200,
  };

  return (
    <GlassCard
      title={t("wolCardTitle")}
      action={
        <GlassButton size="sm" disabled={saving} onClick={() => void refresh()}>
          {t("wolRefresh")}
        </GlassButton>
      }
    >
      <p className="hint">{t(platform === "win32" ? "wolWindowsBrief" : "wolMacBrief")}</p>

      {local && (
        <div className="wol-summary">
          <div className="wol-summary__row">
            <span className="wol-summary__label">{t("wolLocalCapabilityLabel")}</span>
            <span
              className={
                local.support === "supported"
                  ? "permission-tag permission-tag--granted"
                  : local.support === "unsupported"
                    ? "permission-tag permission-tag--missing"
                    : "permission-tag"
              }
            >
              {t(supportKeys[local.support])}
            </span>
          </div>

          {local.adapters.length > 0 && (
            <div className="wol-adapters">
              {local.adapters.map((adapter) => (
                <div className="wol-adapter" key={adapter.mac}>
                  <span>
                    {t(
                      adapter.kind === "ethernet"
                        ? "wolNicEthernet"
                        : adapter.kind === "wifi"
                          ? "wolNicWifi"
                          : "wolNicOther",
                    )}
                  </span>
                  <code>{adapter.mac}</code>
                </div>
              ))}
            </div>
          )}

          <div className="keymap-card">
            {local.checks.map((item: WolCheckItem) => {
              const keys = checkKeys[item.id];
              return (
                <div className="keymap-row wol-check-row" key={item.id}>
                  <div className="wol-check-row__text">
                    <span className="keymap-row__label">{keys ? t(keys[0]) : item.id}</span>
                    {keys && <span className="hint wol-check-row__desc">{t(keys[1])}</span>}
                  </div>
                  <span className={checkTagClass(item.status)}>
                    {t(checkStatusKey(item.status))}
                  </span>
                </div>
              );
            })}
          </div>
        </div>
      )}

      <div className="sharing-list wol-controls">
        <GlassSwitch
          checked={settings.allowWifiWowlan}
          disabled={saving || !snapshot}
          onChange={(checked) => void updateSettings({ ...settings, allowWifiWowlan: checked })}
          label={t("wolAllowWifiLabel")}
        />

        <div className="wol-grid">
          <GlassField label={t("wolBroadcastLabel")} hint={t("wolBroadcastHint")}>
            <div className="wol-inline">
              <input
                type="text"
                className="input wol-input"
                placeholder="255.255.255.255"
                value={broadcastDraft}
                disabled={saving || !snapshot}
                onChange={(e) => setBroadcastDraft(e.target.value)}
              />
              <GlassButton
                size="sm"
                disabled={saving || !snapshot}
                onClick={() =>
                  void updateSettings({
                    ...settings,
                    customBroadcast: broadcastDraft.trim() || null,
                    retryCount,
                    retryIntervalMs,
                  })
                }
              >
                {t("wolApply")}
              </GlassButton>
            </div>
          </GlassField>

          <GlassField label={t("wolRetryLabel")}>
            <div className="wol-inline">
              <div className="select-wrap">
                <select
                  className="select"
                  value={String(retryCount)}
                  disabled={saving || !snapshot}
                  onChange={(e) => {
                    const count = Number(e.target.value);
                    setRetryCount(count);
                    void updateSettings({ ...settings, retryCount: count });
                  }}
                >
                  {[1, 2, 3, 4, 5, 6].map((n) => (
                    <option key={n} value={String(n)}>
                      {n}
                    </option>
                  ))}
                </select>
              </div>
              <div className="select-wrap">
                <select
                  className="select"
                  value={String(retryIntervalMs)}
                  disabled={saving || !snapshot}
                  onChange={(e) => {
                    const interval = Number(e.target.value);
                    setRetryIntervalMs(interval);
                    void updateSettings({ ...settings, retryIntervalMs: interval });
                  }}
                >
                  {[800, 1200, 2000, 3000, 5000].map((ms) => (
                    <option key={ms} value={String(ms)}>
                      {ms} ms
                    </option>
                  ))}
                </select>
              </div>
            </div>
          </GlassField>
        </div>
      </div>

      {error && (
        <p className="hint" role="alert">
          {error}
        </p>
      )}
    </GlassCard>
  );
}
