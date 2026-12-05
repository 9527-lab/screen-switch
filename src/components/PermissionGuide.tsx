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
    steps: ["permissionNetworkStep"], settings: "permissionOpenLocalNetwork", reveal: false,
  },
  deskflowAccessibility: {
    title: "permissionDeskflowAccessibility", purpose: "permissionDeskflowAccessibilityPurpose",
    steps: ["permissionMacDrag", "permissionRestartDeskflow"], settings: "permissionOpenAccessibility", reveal: true,
  },
  clipboardAccessibility: {
    title: "permissionClipboardAccessibility", purpose: "permissionClipboardAccessibilityPurpose",
    steps: ["permissionMacDrag", "permissionRestartApp"], settings: "permissionOpenAccessibility", reveal: true,
  },
  inputMonitoring: {
    title: "permissionInputMonitoring", purpose: "permissionInputMonitoringPurpose",
    steps: ["permissionMacDrag", "permissionRestartApp"], settings: "permissionOpenInputMonitoring", reveal: true,
  },
  appFirewall: {
    title: "permissionAppFirewall", purpose: "permissionAppFirewallPurpose",
    steps: ["permissionFirewallAdd", "permissionFirewallPrivate"], settings: "permissionOpenFirewall", reveal: true,
  },
  deskflowFirewall: {
    title: "permissionDeskflowFirewall", purpose: "permissionDeskflowFirewallPurpose",
    steps: ["permissionFirewallAdd", "permissionFirewallPrivate"], settings: "permissionOpenFirewall", reveal: true,
  },
} satisfies Record<PermissionId, { title: string; purpose: string; steps: string[]; settings: string; reveal: boolean }>;

const statusKey = { granted: "permissionGranted", missing: "permissionMissing", unknown: "permissionUnknown" } as const;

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

export function PermissionGuide({ checks, checking, failed, networkOptIn, recheck, target }:
  ReturnType<typeof usePermissions> & { target: { id: PermissionId } | null }) {
  const { t, locale } = useI18n();
  const [action, setAction] = useState<PermissionId | null>(null);
  const [message, setMessage] = useState<{ id: PermissionId; key: string; error?: boolean } | null>(null);
  const [manualFirewall, setManualFirewall] = useState<PermissionId | null>(null);
  const headings = useRef<Partial<Record<PermissionId, HTMLHeadingElement | null>>>({});
  const pending = checks?.filter(({ status }) => status !== "granted") ?? [];
  const granted = checks?.filter(({ status }) => status === "granted") ?? [];
  const initialNetworkCheck = pending.some(({ id }) => id === "localNetwork") && !networkOptIn;

  useEffect(() => {
    if (!target) return;
    const heading = headings.current[target.id];
    heading?.focus({ preventScroll: true });
    heading?.scrollIntoView({ block: "nearest" });
  }, [target]);

  async function open(id: PermissionId, mode: "settings" | "guide" | "firewall" | "reveal") {
    setAction(id);
    setMessage(null);
    try {
      if (mode === "firewall") {
        const added = await api.authorizeWindowsFirewall(id);
        setMessage({ id, key: added ? "permissionFirewallRecheck" : "permissionFirewallCancelled" });
      } else if (mode === "guide") {
        await api.guideMacPermission(id, locale);
      } else if (mode === "settings") {
        if (id === "appFirewall" || id === "deskflowFirewall") setManualFirewall(id);
        await api.openPermissionSettings(id);
      } else {
        await api.revealPermissionApp(id);
      }
    } catch {
      const key = {
        settings: "permissionSettingsError", guide: "permissionGuideError",
        firewall: "permissionFirewallError", reveal: "permissionRevealError",
      }[mode];
      setMessage({ id, key, error: true });
    } finally {
      if (mode === "firewall") recheck(false);
      setAction(null);
    }
  }

  return <>
    <GlassCard className="permission-overview">
      <div className="permission-overview__row">
        <span className={`permission-overview__icon${checks?.length && pending.length === 0 ? " is-ready" : ""}`}><ShieldIcon size={21} /></span>
        <div className="permission-overview__copy">
          <h2>{t(checks === null ? (failed ? "permissionCheckFailed" : "permissionChecking")
            : checks.length === 0 ? "permissionNone" : pending.length ? "permissionNeedsAttention" : "permissionReady")}</h2>
          <p>{t(initialNetworkCheck ? "permissionCheckPrompt" : "permissionAutoRecheck")}</p>
        </div>
        <GlassButton size="sm" onClick={() => recheck(initialNetworkCheck)} disabled={checking}>
          <RefreshIcon size={13} />{t(checking ? "permissionChecking" : "permissionRecheck")}
        </GlassButton>
      </div>
      {failed && checks !== null && <p className="hint" role="status">{t("permissionCheckFailed")}</p>}
    </GlassCard>
    {pending.map(({ id, status }) => {
      const guide = permissions[id];
      const firewall = id === "appFirewall" || id === "deskflowFirewall";
      const nativeGuide = !firewall && id !== "localNetwork";
      return <GlassCard key={id} className="permission-card">
        <div className="permission-card__head">
          <h2 ref={(el) => { headings.current[id] = el; }} tabIndex={-1}>{t(guide.title)}</h2>
          <span className={`permission-tag permission-tag--${status}`}>{t(statusKey[status])}</span>
        </div>
        <p className="permission-card__purpose">{t(guide.purpose)}</p>
        {firewall && <p className="hint">{t(id === "appFirewall" ? "permissionFirewallPromptApp" : "permissionFirewallPrompt")}</p>}
        {(!firewall || manualFirewall === id) && <ol className="permission-card__steps">
          {guide.steps.map((step) => <li key={step}>{t(step)}</li>)}
        </ol>}
        <div className="permission-card__actions">
          <GlassButton size="sm" variant="primary" disabled={action !== null}
            onClick={() => void open(id, firewall ? "firewall" : nativeGuide ? "guide" : "settings")}>
            {t(firewall ? "permissionFirewallAuthorize" : nativeGuide ? "permissionOpenNativeGuide" : guide.settings)}
          </GlassButton>
          {(firewall || (nativeGuide && message?.id === id && message.key === "permissionGuideError")) &&
            <GlassButton size="sm" onClick={() => void open(id, "settings")} disabled={action !== null}>{t(guide.settings)}</GlassButton>}
          {guide.reveal && <GlassButton size="sm" onClick={() => void open(id, "reveal")} disabled={action !== null}>{t("permissionShowApp")}</GlassButton>}
          {id === "localNetwork" && !networkOptIn && <GlassButton size="sm" onClick={() => recheck(true)} disabled={checking}>{t("permissionCheckNetwork")}</GlassButton>}
        </div>
        {message?.id === id && <p className="hint" role={message.error ? "alert" : "status"}>{t(message.key)}</p>}
      </GlassCard>;
    })}
    {granted.length > 0 && <GlassCard title={t("permissionGrantedTitle")} className="permission-granted">
      <ul>{granted.map(({ id }) => <li key={id}><span>{t(permissions[id].title)}</span>
        <span className="permission-tag permission-tag--granted">{t("permissionGranted")}</span></li>)}</ul>
    </GlassCard>}
  </>;
}
