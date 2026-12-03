import { useState } from "react";
import { api } from "../services/api";
import { useI18n } from "../services/i18n";
import type { Config, LanDevice, PairingSnapshot } from "../types";
import { GlassButton, GlassCard, GlassField } from "./ui/Glass";

export function PeerPairing({ pairing, config, canBind, localLabel, peerLabel }: {
  pairing: PairingSnapshot | null;
  config: Config;
  canBind: boolean;
  localLabel: string;
  peerLabel: string;
}) {
  const { t } = useI18n();
  const [devices, setDevices] = useState<LanDevice[] | null>(null);
  const [selected, setSelected] = useState("");
  const [fingerprint, setFingerprint] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const binding = pairing?.binding;
  const selectedDevice = devices?.find((device) => device.id === selected);

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError(null);
    try { await action(); }
    catch (error) { setError(String(error)); }
    finally { setBusy(false); }
  }

  function scan() {
    void run(async () => {
      setDevices(null);
      setSelected("");
      setFingerprint("");
      setDevices(await api.scanLan());
    });
  }

  return (
    <GlassCard title={t("lanTitle")} action={
      <GlassButton size="sm" disabled={busy || !pairing} onClick={scan}>{t("lanScan")}</GlassButton>
    }>
      <p className="hint">{t("lanHint")}</p>
      {pairing && <p className="hint">{t("lanMyCode")}：<code className="lan-code">{pairing.fingerprint}</code></p>}
      {binding && (
        <div className="lan-binding">
          <p className="hint">{t("lanBound")}：<strong>{binding.peer.name}</strong></p>
          <GlassButton size="sm" disabled={busy} onClick={() => void run(async () => {
            await api.unbindPeer();
            setDevices(null);
            setSelected("");
            setFingerprint("");
          })}>{t("lanUnbind")}</GlassButton>
        </div>
      )}
      {devices?.length === 0 && <p className="hint">{t("lanEmpty")}</p>}
      {!!devices?.length && (
        <>
          <GlassField label={t("lanDevice")}>
            <div className="select-wrap">
              <select className="select" aria-label={t("lanDevice")} value={selected} disabled={busy} onChange={(e) => {
                setSelected(e.target.value);
                setFingerprint("");
              }}>
                <option value="">{t("lanPick")}</option>
                {devices.map((device) => <option key={device.id} value={device.id}>{device.name}</option>)}
              </select>
            </div>
          </GlassField>
          {selectedDevice && (
            <>
              <p className="hint">{pairing?.local.name ?? t("localInput")} → <strong>{localLabel}</strong></p>
              <p className="hint">{selectedDevice.name} → <strong>{peerLabel}</strong></p>
              {!canBind && <p className="hint">{t("lanSaveInputs")}</p>}
              <GlassField label={t("lanPeerCode")}>
                <input className="input" aria-label={t("lanPeerCode")} autoComplete="off" spellCheck={false}
                  disabled={busy} maxLength={20} value={fingerprint} onChange={(e) => setFingerprint(e.target.value)} />
              </GlassField>
              <div className="settings-actions">
                <GlassButton variant="primary" disabled={busy || !canBind || !/^[a-f\d]{20}$/i.test(fingerprint.trim())}
                  onClick={() => void run(async () => {
                    await api.bindPeer(selectedDevice.id, fingerprint, config);
                    setDevices(null);
                    setSelected("");
                    setFingerprint("");
                  })}>{t("lanBind")}</GlassButton>
              </div>
            </>
          )}
        </>
      )}
      {busy && <p className="hint" role="status">{t("lanWorking")}</p>}
      {error && <p className="hint" role="alert">{error}</p>}
    </GlassCard>
  );
}
