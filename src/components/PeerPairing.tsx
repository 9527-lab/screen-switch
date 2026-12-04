import { useEffect, useRef, useState } from "react";
import { api } from "../services/api";
import { useI18n } from "../services/i18n";
import { PLATFORM_LABELS, type LanDevice, type LanPanel, type PairingSnapshot, type PeerBinding, type Side } from "../types";
import { GlassButton, GlassCard } from "./ui/Glass";

const issues = {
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

function DeviceIcon({ device, caption, scanning }: { device?: LanDevice; caption?: string; scanning?: boolean }) {
  return <>
    <span className="lan-avatar">
      {scanning && <span className="lan-radar" aria-hidden="true"><i /><i /><i /></span>}
      <ComputerIcon platform={device?.platform} />
    </span>
    <strong className="lan-name" title={device?.name}>{device?.name ?? caption}</strong>
    {device && <span className="lan-platform">{caption ?? PLATFORM_LABELS[device.platform ?? ""]}</span>}
  </>;
}

// Keep existing devices in place when a newly discovered ID sorts ahead of them.
function orderDevices(previous: LanPanel | null, next: LanPanel): LanPanel {
  const unseen = new Map(next.devices.map((device) => [device.id, device]));
  const retained = previous?.devices.flatMap(({ id }) => {
    const device = unseen.get(id);
    unseen.delete(id);
    return device ? [device] : [];
  }) ?? [];
  return { ...next, devices: [...retained, ...unseen.values()] };
}

export function PeerPairing({ pairing, switching, unsavedMapping, onSwitch }: {
  pairing: PairingSnapshot | null; switching: boolean; unsavedMapping: boolean; onSwitch: (side: Side) => void;
}) {
  const { t } = useI18n();
  const [panel, setPanel] = useState<LanPanel | null>(null);
  const [scanError, setScanError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [selected, setSelected] = useState<PeerBinding | null>(null);
  const dialog = useRef<HTMLDialogElement>(null);
  const binding = pairing?.binding;
  const pending = binding ? null : panel?.pending;
  const counterpart = binding?.peer ?? pending?.peer;
  const peers = counterpart ? [counterpart] : panel?.devices.filter((device) => device.id !== pairing?.local.id) ?? [];
  const scanning = !binding && !pending && !scanError;
  const solo = peers.length === 0;
  const online = !!binding && !scanError && panel?.onlinePeer === binding.peer.id
    && panel.onlinePairing === binding.pairingId;
  const confirmUnbind = !!selected && selected.peer.id === binding?.peer.id && selected.pairingId === binding?.pairingId;

  useEffect(() => {
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      try {
        if (!document.hidden) {
          const next = await api.lanPanel();
          if (live) { setPanel((previous) => orderDevices(previous, next)); setScanError(null); }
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

  useEffect(() => {
    const modal = dialog.current;
    if (confirmUnbind && !modal?.open) modal?.showModal();
    if (!confirmUnbind && modal?.open) modal.close();
  }, [confirmUnbind]);

  async function run(action: () => Promise<unknown>) {
    setBusy(true);
    setActionError(null);
    try { await action(); }
    catch (error) { setActionError(String(error)); }
    finally { setBusy(false); }
  }

  return (
    <GlassCard title={t("lanTitle")}>
      <p className="hint">{t(binding ? "lanSwitchHint" : "lanHint")}</p>
      {binding && unsavedMapping && <p className="hint">{t("lanSavedOnly")}</p>}
      <div className={`lan-map${solo ? " lan-map--solo" : ""}${peers.length > 1 ? " lan-map--many" : ""}`}>
        {binding && <span className={`lan-link ${online ? "lan-link--online" : "lan-link--offline"}`} aria-hidden="true" />}
        <div className="lan-map__slot lan-map__local">
          {binding ? <button type="button" className="lan-device lan-device--button"
            title={t("switchLocal")} disabled={switching || busy} onClick={() => onSwitch("local")}>
            <DeviceIcon device={pairing?.local} caption={t("lanMe")} />
          </button> : <div className="lan-device">
            <DeviceIcon device={pairing?.local} caption={t("lanMe")} scanning={scanning} />
          </div>}
        </div>
        {peers.map((peer) => (
          <div className="lan-map__slot" key={peer.id}>
            {pending ? <div className="lan-device"><DeviceIcon device={peer} /></div> : (
              <button type="button" className="lan-device lan-device--button" disabled={!pairing || busy || switching}
                title={binding ? t("switchPeer") : peer.name}
                onClick={() => {
                  if (binding) onSwitch("peer");
                  else void run(() => api.requestPairing(peer.id));
                }}>
                <DeviceIcon device={peer} />
                {binding && <span className={`lan-status ${online ? "lan-status--online" : "lan-status--offline"}`}>
                  {t(online ? "lanOnline" : "lanOffline")}
                </span>}
              </button>
            )}
          </div>
        ))}
      </div>
      {solo && scanning && <p className="lan-search-status hint" role="status">{t("lanSearching")}</p>}
      {binding && <div className="settings-actions">
        <GlassButton size="sm" disabled={busy || switching} aria-haspopup="dialog" onClick={() => {
          setActionError(null); setSelected(binding);
        }}>{t("lanUnbind")}</GlassButton>
      </div>}
      {binding && pairing?.lastTarget && <p className="hint" role="status">{t("lanUnconfirmed")}</p>}
      {pending && (
        <div className="lan-pending__details" aria-live="polite">
          <p className="hint">{t(!pending.incoming ? "lanWaitingPeer" : pending.confirmed ? "lanPairSaving" : "lanPairIncoming")}</p>
          <div className="settings-actions">
            <GlassButton size="sm" disabled={busy} onClick={() => void run(() => api.cancelPairing(pending.id))}>{t("lanCancel")}</GlassButton>
            {pending.canAccept && <GlassButton size="sm" variant="primary" disabled={busy}
              onClick={() => void run(() => api.confirmPairing(pending.id))}>{t("lanConfirm")}</GlassButton>}
          </div>
        </div>
      )}
      {solo && <p className="hint">{t("lanNetworkHint")}</p>}
      {busy && !confirmUnbind && <p className="hint" role="status">{t("lanWorking")}</p>}
      {(scanError || (!confirmUnbind && actionError) || (!binding && panel?.issue)) && <p className="hint" role="alert">
        {(!confirmUnbind && actionError) || scanError || (panel?.issue && t(issues[panel.issue]))}
      </p>}
      <dialog className="lan-dialog" ref={dialog} aria-labelledby="lan-unbind-title" aria-describedby="lan-unbind-hint"
        onClose={() => setSelected(null)} onCancel={(event) => { if (busy) event.preventDefault(); }}>
        <h2 id="lan-unbind-title">{t("lanUnbindTitle")}</h2>
        <strong className="lan-dialog__peer">{selected?.peer.name}</strong>
        <p className="hint" id="lan-unbind-hint">{t("lanUnbindHint")}</p>
        {actionError && <p className="hint" role="alert">{actionError}</p>}
        <div className="settings-actions">
          <GlassButton autoFocus disabled={busy} onClick={() => dialog.current?.close()}>{t("lanKeepPairing")}</GlassButton>
          <GlassButton variant="danger" disabled={busy || !confirmUnbind} onClick={() => {
            if (!selected) return;
            void run(async () => {
              await api.unbindPeer(selected.peer.id, selected.pairingId);
              dialog.current?.close();
            });
          }}>{t(busy ? "lanWorking" : "lanUnbind")}</GlassButton>
        </div>
      </dialog>
    </GlassCard>
  );
}
