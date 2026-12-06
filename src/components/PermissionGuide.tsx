import { useEffect, useRef, useState } from "react";
import { api } from "../services/api";
import { useI18n } from "../services/i18n";
import type { usePermissions } from "../hooks/usePermissions";
import type { FirewallAuthorization, PermissionCheck, PermissionId } from "../types";
import { RefreshIcon, ShieldIcon } from "./icons";
import { GlassButton, GlassCard } from "./ui/Glass";

const permissions = {
  localNetwork: {
    title: "permissionLocalNetwork",
    purpose: "permissionLocalNetworkPurpose",
  },
  clipboardAccessibility: {
    title: "permissionClipboardAccessibility",
    purpose: "permissionClipboardAccessibilityPurpose",
  },
  deskflowAccessibility: {
    title: "permissionDeskflowAccessibility",
    purpose: "permissionDeskflowAccessibilityPurpose",
  },
  inputMonitoring: {
    title: "permissionInputMonitoring",
    purpose: "permissionInputMonitoringPurpose",
  },
  wakeForNetworkAccess: {
    title: "permissionWakeForNetworkAccess",
    purpose: "permissionWakeForNetworkAccessPurpose",
  },
  appFirewall: {
    title: "permissionAppFirewall",
    purpose: "permissionAppFirewallPurpose",
  },
  deskflowFirewall: {
    title: "permissionDeskflowFirewall",
    purpose: "permissionDeskflowFirewallPurpose",
  },
  windowsElevatedInput: {
    title: "permissionWindowsElevatedInput",
    purpose: "permissionWindowsElevatedInputPurpose",
  },
} satisfies Record<PermissionId, { title: string; purpose: string }>;

const statusKey = {
  granted: "permissionGranted",
  missing: "permissionMissing",
  unknown: "permissionUnknown",
  ineffective: "permissionIneffective",
  restricted: "permissionRestricted",
} as const;
const firewallOutcome = {
  ready: { key: "permissionFirewallRecheck", error: false },
  cancelled: { key: "permissionFirewallCancelled", error: false },
  notEffective: { key: "permissionFirewallNotEffective", error: true },
  addFailed: { key: "permissionFirewallAddFailed", error: true },
  verificationFailed: { key: "permissionFirewallVerificationFailed", error: true },
} satisfies Record<
  Exclude<FirewallAuthorization, "promptNotConfirmed">,
  { key: string; error: boolean }
>;

export function PermissionReminders({
  pending,
  selected,
  onOpen,
}: {
  pending: PermissionCheck[];
  selected?: PermissionId;
  onOpen: (id: PermissionId) => void;
}) {
  const { t } = useI18n();
  if (pending.length === 0) return null;
  return (
    <section className="permission-reminders" aria-labelledby="permission-reminder-title">
      <h2 id="permission-reminder-title">
        <ShieldIcon size={17} />
        {t("permissionTitle")}
      </h2>
      <ul>
        {pending.map(({ id, status }) => (
          <li key={id}>
            <button
              type="button"
              onClick={() => onOpen(id)}
              aria-current={selected === id ? "location" : undefined}
            >
              <span>{t(permissions[id].title)}</span>
              <span className={`permission-tag permission-tag--${status}`}>
                {t(statusKey[status])}
              </span>
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}

export function PermissionGuide({
  checks,
  checking,
  failed,
  networkOptIn,
  recheck,
  pending,
  target,
  macOS,
}: ReturnType<typeof usePermissions> & {
  pending: PermissionCheck[];
  target: { id: PermissionId } | null;
  macOS: boolean;
}) {
  const { t, locale } = useI18n();
  const [opening, setOpening] = useState(false);
  const [deskflowSettingsNeeded, setDeskflowSettingsNeeded] = useState(false);
  const [message, setMessage] = useState<{ id: PermissionId; key: string; error?: boolean } | null>(
    null,
  );
  const headings = useRef<Partial<Record<PermissionId, HTMLHeadingElement | null>>>({});
  const granted = checks?.filter(({ status }) => status === "granted") ?? [];

  const targetPending = target !== null && pending.some(({ id }) => id === target.id);
  useEffect(() => {
    if (!target || !targetPending) return;
    const heading = headings.current[target.id];
    heading?.focus({ preventScroll: true });
    heading?.scrollIntoView({ block: "nearest" });
  }, [target, targetPending]);

  async function openGuide(id: PermissionId) {
    setMessage(null);
    if (id === "localNetwork" && !networkOptIn) {
      recheck(true);
      return;
    }

    setOpening(true);
    const firewall =
      id === "appFirewall" || id === "deskflowFirewall" || id === "windowsElevatedInput";
    try {
      if (firewall && macOS) {
        await api.guideMacPermission(id, locale);
      } else if (id === "deskflowFirewall" && deskflowSettingsNeeded) {
        await api.openPermissionSettings(id);
      } else if (firewall) {
        if (id === "deskflowFirewall") {
          setMessage({ id, key: "permissionFirewallWaiting" });
        }
        const result = await api.authorizeWindowsFirewall(id);
        if (result === "promptNotConfirmed") {
          setDeskflowSettingsNeeded(true);
          setMessage(null);
        } else {
          setMessage({ id, ...firewallOutcome[result] });
        }
      } else if (id === "localNetwork" || id === "wakeForNetworkAccess") {
        await api.openPermissionSettings(id);
      } else {
        await api.guideMacPermission(id, locale);
      }
    } catch (error) {
      const key =
        error === "permissionFirewallRuntimeUnavailable" ||
        error === "permissionFirewallCancelled" ||
        error === "permissionMacFirewallUnverified" ||
        error === "permissionServiceError"
          ? error
          : firewall
            ? macOS
              ? "permissionMacFirewallError"
              : id === "windowsElevatedInput"
                ? "permissionServiceError"
                : "permissionFirewallError"
            : "permissionGuideError";
      setMessage({ id, key, error: key !== "permissionFirewallCancelled" });
    } finally {
      if (firewall) recheck(false);
      setOpening(false);
    }
  }

  return (
    <>
      <GlassCard className="permission-overview">
        <div className="permission-overview__row">
          <span
            className={`permission-overview__icon${checks?.length && pending.length === 0 ? " is-ready" : ""}`}
          >
            <ShieldIcon size={21} />
          </span>
          <div className="permission-overview__copy">
            <h2>
              {t(
                checks === null
                  ? failed
                    ? "permissionCheckFailed"
                    : "permissionChecking"
                  : checks.length === 0
                    ? "permissionNone"
                    : pending.length
                      ? "permissionNeedsAttention"
                      : "permissionReady",
              )}
            </h2>
            <p>{t("permissionAutoRecheck")}</p>
          </div>
          <GlassButton size="sm" onClick={() => recheck(false)} disabled={checking}>
            <RefreshIcon size={13} />
            {t(checking ? "permissionChecking" : "permissionRecheck")}
          </GlassButton>
        </div>
        {failed && checks !== null && (
          <p className="hint" role="status">
            {t("permissionCheckFailed")}
          </p>
        )}
      </GlassCard>
      {pending.map(({ id, status }) => {
        const macFirewall = macOS && (id === "appFirewall" || id === "deskflowFirewall");
        const showFirewallSettings = !macOS && id === "deskflowFirewall" && deskflowSettingsNeeded;
        return (
          <GlassCard key={id} className="permission-card">
            <div className="permission-card__head">
              <h2
                id={`permission-title-${id}`}
                ref={(el) => {
                  headings.current[id] = el;
                }}
                tabIndex={-1}
              >
                {t(permissions[id].title)}
              </h2>
              <span className={`permission-tag permission-tag--${status}`}>
                {t(statusKey[status])}
              </span>
            </div>
            <p className="permission-card__purpose">{t(permissions[id].purpose)}</p>
            {macFirewall && (
              <p className="hint">
                {t(
                  status === "restricted"
                    ? "permissionMacFirewallRestricted"
                    : "permissionMacFirewallHint",
                )}
              </p>
            )}
            <GlassButton
              className="permission-card__action"
              size="sm"
              variant="primary"
              disabled={opening || checking}
              aria-describedby={`permission-title-${id}${showFirewallSettings ? " deskflow-firewall-settings-hint" : ""}`}
              onClick={() => void openGuide(id)}
            >
              {t(
                macFirewall && status === "restricted"
                  ? "permissionMacFirewallSettings"
                  : !macOS && id === "deskflowFirewall"
                    ? showFirewallSettings
                      ? "permissionFirewallOpenSettings"
                      : "permissionFirewallAuthorize"
                    : !macOS && id === "windowsElevatedInput"
                      ? "permissionFirewallAuthorize"
                      : id === "wakeForNetworkAccess"
                        ? "permissionOpenSystemSettings"
                        : "permissionOpenGuide",
              )}
            </GlassButton>
            {showFirewallSettings && (
              <p id="deskflow-firewall-settings-hint" className="hint" role="status">
                {t("permissionFirewallSettingsHint")}
              </p>
            )}
            {message?.id === id && (
              <p className="hint" role={message.error ? "alert" : "status"}>
                {t(message.key)}
              </p>
            )}
          </GlassCard>
        );
      })}
      {granted.length > 0 && (
        <GlassCard title={t("permissionGrantedTitle")} className="permission-granted">
          <ul>
            {granted.map(({ id }) => (
              <li key={id}>
                <span>{t(permissions[id].title)}</span>
                <span className="permission-tag permission-tag--granted">
                  {t("permissionGranted")}
                </span>
              </li>
            ))}
          </ul>
        </GlassCard>
      )}
      {message?.key === "permissionFirewallRecheck" &&
        granted.some(({ id }) => id === message.id) && (
          <p className="hint" role="status">
            {t(message.key)}
          </p>
        )}
    </>
  );
}
