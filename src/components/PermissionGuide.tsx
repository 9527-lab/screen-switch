import { useEffect, useRef, useState } from "react";
import { api } from "../services/api";
import { useI18n } from "../services/i18n";
import type { usePermissions } from "../hooks/usePermissions";
import type { PermissionCheck, PermissionId } from "../types";
import { RefreshIcon, ShieldIcon } from "./icons";
import { GlassButton, GlassCard } from "./ui/Glass";

const permissions = {
  localNetwork: {
    title: "permissionLocalNetwork", purpose: "permissionLocalNetworkPurpose",
  },
  deskflowAccessibility: {
    title: "permissionDeskflowAccessibility", purpose: "permissionDeskflowAccessibilityPurpose",
  },
  clipboardAccessibility: {
    title: "permissionClipboardAccessibility", purpose: "permissionClipboardAccessibilityPurpose",
  },
  inputMonitoring: {
    title: "permissionInputMonitoring", purpose: "permissionInputMonitoringPurpose",
  },
  appFirewall: {
    title: "permissionAppFirewall", purpose: "permissionAppFirewallPurpose",
  },
  deskflowFirewall: {
    title: "permissionDeskflowFirewall", purpose: "permissionDeskflowFirewallPurpose",
  },
} satisfies Record<PermissionId, { title: string; purpose: string }>;

const statusKey = { granted: "permissionGranted", missing: "permissionMissing", unknown: "permissionUnknown", ineffective: "permissionIneffective" } as const;

export function PermissionReminders({ pending, selected, onOpen }: {
  pending: PermissionCheck[];
  selected?: PermissionId;
  onOpen: (id: PermissionId) => void;
}) {
  const { t } = useI18n();
  if (pending.length === 0) return null;
  return <section className="permission-reminders" aria-labelledby="permission-reminder-title">
    <h2 id="permission-reminder-title"><ShieldIcon size={15} />{t("permissionTitle")}</h2>
    <ul>
      {pending.map(({ id, status }) => <li key={id}>
        <button type="button" onClick={() => onOpen(id)} aria-current={selected === id ? "location" : undefined}>
          <span>{t(permissions[id].title)}</span>
          <span className={`permission-tag permission-tag--${status}`}>{t(statusKey[status])}</span>
        </button>
      </li>)}
    </ul>
  </section>;
}

export function PermissionGuide({ checks, checking, failed, networkOptIn, recheck, pending, selected, target, onSelect }:
  ReturnType<typeof usePermissions> & {
    pending: PermissionCheck[];
    selected?: PermissionId;
    target: { id: PermissionId } | null;
    onSelect: (id: PermissionId) => void;
  }) {
  const { t, locale } = useI18n();
  const [opening, setOpening] = useState(false);
  const [message, setMessage] = useState<{ id: PermissionId; key: string; error?: boolean } | null>(null);
  const options = useRef<Partial<Record<PermissionId, HTMLInputElement | null>>>({});
  const granted = checks?.filter(({ status }) => status === "granted") ?? [];

  const targetPending = target !== null && target.id === selected;
  useEffect(() => {
    if (!target || !targetPending) return;
    const option = options.current[target.id];
    option?.focus({ preventScroll: true });
    option?.scrollIntoView({ block: "nearest" });
  }, [target, targetPending]);

  async function openGuide(id: PermissionId) {
    setMessage(null);
    if (id === "localNetwork" && !networkOptIn) {
      recheck(true);
      return;
    }

    setOpening(true);
    const firewall = id === "appFirewall" || id === "deskflowFirewall";
    try {
      if (firewall) {
        const added = await api.authorizeWindowsFirewall(id);
        setMessage({ id, key: added ? "permissionFirewallRecheck" : "permissionFirewallCancelled" });
      } else if (id === "localNetwork") {
        await api.openPermissionSettings(id);
      } else {
        await api.guideMacPermission(id, locale);
      }
    } catch {
      const key = firewall ? "permissionFirewallError" : "permissionGuideError";
      setMessage({ id, key, error: true });
    } finally {
      if (firewall) recheck(false);
      setOpening(false);
    }
  }

  return <>
    <GlassCard className="permission-overview">
      <div className="permission-overview__row">
        <span className={`permission-overview__icon${checks?.length && pending.length === 0 ? " is-ready" : ""}`}><ShieldIcon size={21} /></span>
        <div className="permission-overview__copy">
          <h2>{t(checks === null ? (failed ? "permissionCheckFailed" : "permissionChecking")
            : checks.length === 0 ? "permissionNone" : pending.length ? "permissionNeedsAttention" : "permissionReady")}</h2>
          <p>{t("permissionAutoRecheck")}</p>
        </div>
        <GlassButton size="sm" onClick={() => recheck(false)} disabled={checking}>
          <RefreshIcon size={13} />{t(checking ? "permissionChecking" : "permissionRecheck")}
        </GlassButton>
      </div>
      {failed && checks !== null && <p className="hint" role="status">{t("permissionCheckFailed")}</p>}
    </GlassCard>
    {selected && <GlassCard className="permission-card">
      <div className="permission-options" role="radiogroup" aria-label={t("permissionNeedsAttention")}>
        {pending.map(({ id, status }) => <label key={id} className="permission-option">
          <input type="radio" name="permission-guide-target" checked={id === selected}
            ref={(el) => { options.current[id] = el; }} onChange={() => onSelect(id)}
            aria-labelledby={`permission-title-${id}`} aria-describedby={`permission-purpose-${id} permission-status-${id}`} />
          <span className="permission-option__copy">
            <span id={`permission-title-${id}`} className="permission-option__title">{t(permissions[id].title)}</span>
            <span id={`permission-purpose-${id}`} className="permission-option__purpose">{t(permissions[id].purpose)}</span>
          </span>
          <span id={`permission-status-${id}`} className={`permission-tag permission-tag--${status}`}>{t(statusKey[status])}</span>
        </label>)}
      </div>
      <div className="permission-card__actions">
        <GlassButton size="sm" variant="primary" disabled={opening || checking} onClick={() => void openGuide(selected)}>
          {t("permissionOpenGuide")}
        </GlassButton>
      </div>
      {message?.id === selected && <p className="hint" role={message.error ? "alert" : "status"}>{t(message.key)}</p>}
    </GlassCard>}
    {granted.length > 0 && <GlassCard title={t("permissionGrantedTitle")} className="permission-granted">
      <ul>{granted.map(({ id }) => <li key={id}><span>{t(permissions[id].title)}</span>
        <span className="permission-tag permission-tag--granted">{t("permissionGranted")}</span></li>)}</ul>
    </GlassCard>}
  </>;
}
