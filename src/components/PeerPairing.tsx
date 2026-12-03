import { useEffect, useState } from "react";
import { api } from "../services/api";
import { useI18n } from "../services/i18n";
import { PLATFORM_LABELS, type Config, type LanDevice, type LanPanel, type PairingSnapshot } from "../types";
import { GlassButton, GlassCard } from "./ui/Glass";

const issues = {
  ports: "lanIssuePorts",
  bound: "lanIssueBound",
  cancelled: "lanIssueCancelled",
  expired: "lanIssueExpired",
  save: "lanIssueSave",
} as const;

function ComputerIcon({ platform }: { platform?: string }) {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5"
      strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      {platform === "darwin"
        ? <path d="M4.5 16V5.5h15V16m-15 0L2 19h20l-2.5-3zm5.5 0h4" />
        : <path d="M3 4.5h18v12H3zM12 16.5v3m-4 0h8" />}
    </svg>
  );
}

function DeviceIcon({ device }: { device: LanDevice }) {
  return <>
    <span className="lan-avatar"><ComputerIcon platform={device.platform} /></span>
    <strong className="lan-name" title={device.name}>{device.name}</strong>
    {device.platform && <span className="lan-platform">{PLATFORM_LABELS[device.platform]}</span>}
  </>;
}

export function PeerPairing({ pairing, config, canBind, localLabel, peerLabel }: {
  pairing: PairingSnapshot | null;
  config: Config;
  canBind: boolean;
  localLabel: string;
  peerLabel: string;
}) {
  const { t } = useI18n();
  const [panel, setPanel] = useState<LanPanel | null>(null);
  const [scanError, setScanError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const binding = pairing?.binding;
  const pending = binding ? null : panel?.pending;
  const devices = panel?.devices.filter((device) => device.id !== binding?.peer.id) ?? [];

  useEffect(() => {
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      try {
        if (!document.hidden) {
          const next = await api.lanPanel();
          if (live) { setPanel(next); setScanError(null); }
        }
      } catch (error) {
        if (live) setScanError(String(error));
      } finally {
        if (live) timer = setTimeout(poll, 950);
      }
    }
    void poll();
    return () => { live = false; clearTimeout(timer); };
  }, []);

  async function run(action: () => Promise<unknown>) {
    setBusy(true);
    setActionError(null);
    try { await action(); }
    catch (error) { setActionError(String(error)); }
    finally { setBusy(false); }
  }

  return (
    <GlassCard title={t("lanTitle")}>
      {binding ? (
        <div className="lan-binding">
          <p className="hint">{t("lanBound")}：<strong>{binding.peer.name}</strong></p>
          <GlassButton size="sm" disabled={busy} onClick={() => void run(api.unbindPeer)}>{t("lanUnbind")}</GlassButton>
        </div>
      ) : pending ? (
        <div className="lan-pending" aria-live="polite">
          <div className="lan-device"><DeviceIcon device={pending.peer} /></div>
          <div className="lan-pending__details">
            {pending.code && <output className="lan-code">{pending.code}</output>}
            <p className="hint">{t(pending.confirmed ? "lanWaitingPeer" : pending.code ? "lanCompare" : "lanWaitingCode")}</p>
            <p className="hint">{pairing?.local.name ?? t("lanMe")} → <strong>{localLabel}</strong><br />
              {pending.peer.name} → <strong>{peerLabel}</strong></p>
            {!canBind && <p className="hint">{t("lanSaveInputs")}</p>}
            <div className="settings-actions">
              <GlassButton size="sm" disabled={busy} onClick={() => void run(() => api.cancelPairing(pending.id))}>{t("lanCancel")}</GlassButton>
              {pending.code && !pending.confirmed && <GlassButton size="sm" variant="primary" disabled={busy || !canBind}
                onClick={() => void run(() => api.confirmPairing(pending.id))}>{t("lanConfirm")}</GlassButton>}
            </div>
          </div>
        </div>
      ) : (
        <>
          <p className="hint">{t("lanHint")}</p>
          <div className="lan-radar" aria-hidden="true">
            <span className="lan-radar__ring" /><span className="lan-radar__ring" /><span className="lan-radar__ring" />
            <span className="lan-avatar"><ComputerIcon platform={pairing?.local.platform} /></span>
          </div>
          {pairing && <p className="hint lan-radar__label">{t("lanMe")} · {pairing.local.name}</p>}
          {devices.length ? (
            <div className="lan-devices">
              {devices.map((device) => (
                <button key={device.id} type="button" className="lan-device lan-device--button"
                  disabled={!pairing || busy || !canBind} onClick={() => void run(() => api.requestPairing(device.id, config))}>
                  <DeviceIcon device={device} />
                </button>
              ))}
            </div>
          ) : (
            <>
              <p className="hint lan-radar__label" role="status">{t("lanSearching")}</p>
              <p className="hint lan-radar__label">{t("lanNetworkHint")}</p>
            </>
          )}
          {!canBind && <p className="hint">{t("lanSaveInputs")}</p>}
        </>
      )}
      {busy && <p className="hint" role="status">{t("lanWorking")}</p>}
      {(scanError || actionError || (!binding && panel?.issue)) && <p className="hint" role="alert">
        {actionError || scanError || (panel?.issue && t(issues[panel.issue]))}
      </p>}
    </GlassCard>
  );
}
