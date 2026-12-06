import { useEffect, useState, useSyncExternalStore } from "react";
import { useI18n } from "../services/i18n";
import {
  checkForUpdates,
  currentPlatform,
  downloadAndInstallUpdate,
  downloadUpdate,
  getCurrentVersion,
  getUpdateStatus,
  maybeCheckForUpdates,
  onUpdateProgress,
  updaterEnabled,
} from "../services/updater";
import { GlassButton, GlassCard } from "./ui/Glass";

export function SoftwareUpdate() {
  const { locale, t } = useI18n();
  const status = useSyncExternalStore(onUpdateProgress, getUpdateStatus);
  const [version, setVersion] = useState<string | null>(null);
  useEffect(() => {
    let mounted = true;
    void getCurrentVersion().then((current) => {
      if (mounted) setVersion(current);
    });
    void maybeCheckForUpdates();
    return () => {
      mounted = false;
    };
  }, []);

  const date = (value: number | string | null | undefined) => {
    const parsed = value == null ? null : new Date(value);
    return parsed && Number.isFinite(parsed.getTime())
      ? new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" }).format(parsed)
      : "—";
  };
  const error = status.phase === "error" ? status.error : null;
  const canDownload =
    status.phase === "available" || (error?.stage === "download" && error.kind !== "signature");
  const canInstall =
    status.phase === "downloaded" || error?.stage === "install" || error?.stage === "restart";
  const canCheck =
    updaterEnabled &&
    !["checking", "downloading", "installing", "completed", "downloaded"].includes(status.phase) &&
    error?.stage !== "restart";
  const progress = status.phase === "downloading" ? status.progress : null;
  const percent = progress?.total
    ? Math.min(100, Math.floor((progress.downloaded / progress.total) * 100))
    : undefined;
  const latest = status.latest;

  return (
    <GlassCard
      title={t("updatesTitle")}
      className="software-update"
      action={
        <GlassButton
          type="button"
          size="sm"
          disabled={!canCheck}
          onClick={() => void checkForUpdates()}
        >
          {t("updatesCheck")}
        </GlassButton>
      }
    >
      <dl className="software-update__facts">
        <div>
          <dt>{t("updatesCurrent")}</dt>
          <dd>{version ?? "—"}</dd>
        </div>
        <div>
          <dt>{t("updatesPlatform")}</dt>
          <dd>{currentPlatform ?? "—"}</dd>
        </div>
        <div>
          <dt>{t("updatesLatest")}</dt>
          <dd>{latest?.version ?? (status.phase === "not-available" ? version : null) ?? "—"}</dd>
        </div>
        <div>
          <dt>{t("updatesLastCheck")}</dt>
          <dd>{date(status.lastCheckedAt)}</dd>
        </div>
      </dl>
      <p className="hint" role="status">
        {t(
          !updaterEnabled
            ? "updatesUnsupported"
            : error
              ? `updatesError-${error.kind === "other" ? error.stage : error.kind}`
              : `updatesState-${status.phase}`,
        )}
      </p>
      {error && (
        <details className="software-update__notes">
          <summary>{t("updatesDetails")}</summary>
          <p>{error.detail}</p>
        </details>
      )}
      {latest && (
        <details className="software-update__notes" open>
          <summary>
            {t("updatesNotes")} · {latest.version}
          </summary>
          {latest.publishedAt && (
            <p className="hint">
              {t("updatesPublished")}：{date(latest.publishedAt)}
            </p>
          )}
          <p>{latest.notes || t("updatesNoNotes")}</p>
        </details>
      )}
      {progress && (
        <div className="software-update__progress">
          <progress aria-label={t("updatesState-downloading")} value={percent} max={100} />
          <span>
            {percent !== undefined
              ? `${percent}%`
              : `${(progress.downloaded / 1048576).toFixed(1)} MiB`}
          </span>
        </div>
      )}
      {(canDownload || canInstall) && (
        <div className="software-update__actions">
          <GlassButton
            type="button"
            variant="primary"
            size="sm"
            onClick={() => void (canInstall ? downloadAndInstallUpdate() : downloadUpdate())}
          >
            {t(
              error?.stage === "restart"
                ? "updatesRestart"
                : canInstall
                  ? "updatesInstall"
                  : "updatesDownload",
            )}
          </GlassButton>
        </div>
      )}
    </GlassCard>
  );
}
