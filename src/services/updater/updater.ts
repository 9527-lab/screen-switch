import type { DownloadEvent, Update } from "@tauri-apps/plugin-updater";
import type { UpdateError, UpdateProgress, UpdateStatus } from "./types.ts";

type UpdateHandle = Pick<Update, "version" | "date" | "body" | "download" | "install" | "close">;
export interface UpdaterBackend {
  enabled: boolean;
  now: () => number;
  check: () => Promise<UpdateHandle | null>;
  relaunch: () => Promise<void>;
}

const CHECK_INTERVAL = 6 * 60 * 60 * 1000;
const PANEL_OPEN_COOLDOWN = 5_000;

export function hasAvailableUpdate(status: UpdateStatus): boolean {
  if (!status.latest || status.phase === "completed") return false;
  if (status.phase === "error" && status.error.kind === "signature") return false;
  return true;
}

function updateError(stage: UpdateError["stage"], cause: unknown): UpdateError {
  const detail = cause instanceof Error ? cause.message : String(cause);
  const kind =
    /signatur|minisign|wrong key|unexpected key|invalid encoding|invalid base64|signed version|signed for|(?:invalid (?:byte|symbol|padding)|invalid last symbol)/i.test(
      detail,
    )
      ? "signature"
      : /platform.*not found|fallback platforms|unsupported (?:os|application architecture)/i.test(
            detail,
          )
        ? "platform"
        : /network|https?|tim(?:e ?out|ed out)|connection|dns|fetch|download request|error decoding response body/i.test(
              detail,
            )
          ? "network"
          : "other";
  return { stage, kind, detail };
}

// This instance lives as long as the main webview, not the Settings card.
// Returning from another page must not lose progress or the verified bytes.
export function createUpdater(backend: UpdaterBackend) {
  const listeners = new Set<() => void>();
  let state: UpdateStatus = { phase: "idle", latest: null, lastCheckedAt: null };
  let pending: UpdateHandle | null = null;
  let installed = false;
  let lastAttempt: number | undefined;
  let active: Promise<void> | null = null;

  function publish(next: UpdateStatus) {
    state = next;
    for (const listener of listeners) listener();
  }

  function setPhase(phase: Exclude<UpdateStatus["phase"], "downloading" | "error">) {
    publish({ phase, latest: state.latest, lastCheckedAt: state.lastCheckedAt });
  }

  function fail(stage: UpdateError["stage"], cause: unknown) {
    publish({
      phase: "error",
      latest: state.latest,
      lastCheckedAt: state.lastCheckedAt,
      error: updateError(stage, cause),
    });
  }

  function run(operation: () => Promise<void>): Promise<void> {
    if (active) return active;
    active = Promise.resolve()
      .then(operation)
      .finally(() => {
        active = null;
      });
    return active;
  }

  async function releasePending() {
    const previous = pending;
    pending = null;
    await previous?.close().catch(() => undefined);
  }

  function checkForUpdates(): Promise<void> {
    if (active) return active;
    if (!backend.enabled || installed || state.phase === "downloaded") return Promise.resolve();
    return run(async () => {
      lastAttempt = backend.now();
      setPhase("checking");
      try {
        await releasePending();
        pending = await backend.check();
        publish({
          phase: pending ? "available" : "not-available",
          latest: pending
            ? { version: pending.version, notes: pending.body, publishedAt: pending.date }
            : null,
          lastCheckedAt: backend.now(),
        });
      } catch (error) {
        publish({
          phase: "error",
          latest: null,
          lastCheckedAt: backend.now(),
          error: updateError("check", error),
        });
      }
    });
  }

  function maybeCheckForUpdates(): Promise<void> {
    if (pending || (lastAttempt !== undefined && backend.now() - lastAttempt < CHECK_INTERVAL)) {
      return Promise.resolve();
    }
    return checkForUpdates();
  }

  function checkOnPanelOpen(): Promise<void> {
    if (lastAttempt !== undefined && backend.now() - lastAttempt < PANEL_OPEN_COOLDOWN) {
      return active ?? Promise.resolve();
    }
    return checkForUpdates();
  }

  function downloadUpdate(): Promise<void> {
    if (active) return active;
    const update = pending;
    if (
      !update ||
      (state.phase !== "available" &&
        !(state.phase === "error" && state.error.stage === "download"))
    ) {
      return Promise.resolve();
    }
    return run(async () => {
      let progress: UpdateProgress = { downloaded: 0 };
      let receiving = true;
      const report = () =>
        publish({
          phase: "downloading",
          latest: state.latest,
          lastCheckedAt: state.lastCheckedAt,
          progress,
        });
      report();
      try {
        await update.download(
          (event: DownloadEvent) => {
            if (!receiving) return;
            if (event.event === "Started") {
              progress = { downloaded: 0, total: event.data.contentLength || undefined };
            } else if (event.event === "Progress") {
              progress = { ...progress, downloaded: progress.downloaded + event.data.chunkLength };
            } else {
              // Finished means bytes arrived, NOT that Rust verified the signature.
              return;
            }
            report();
          },
          { timeout: 5 * 60 * 1000 },
        );
        receiving = false;
        setPhase("downloaded");
      } catch (error) {
        receiving = false;
        const parsed = updateError("download", error);
        if (parsed.kind === "signature") {
          publish({
            phase: "error",
            latest: null,
            lastCheckedAt: state.lastCheckedAt,
            error: parsed,
          });
          await releasePending();
        } else {
          fail("download", error);
        }
      }
    });
  }

  function downloadAndInstallUpdate(): Promise<void> {
    if (active) return active;
    const update = pending;
    const canInstall =
      state.phase === "downloaded" || (state.phase === "error" && state.error.stage === "install");
    const canRestart = installed && state.phase === "error" && state.error.stage === "restart";
    if (!(canInstall && update) && !canRestart) return Promise.resolve();
    return run(async () => {
      setPhase("installing");
      if (!installed && update) {
        try {
          // On Windows the official installer takes over, exits the old app, and
          // relaunches it after installation. The JS call normally never returns.
          await update.install({ restartAfterInstall: true });
          installed = true;
          await releasePending();
        } catch (error) {
          fail("install", error);
          return;
        }
      }
      setPhase("completed");
      try {
        await backend.relaunch();
      } catch (error) {
        fail("restart", error);
      }
    });
  }

  return {
    checkForUpdates,
    maybeCheckForUpdates,
    checkOnPanelOpen,
    downloadUpdate,
    // Downloads are deliberately a separate user action before this confirmation.
    downloadAndInstallUpdate,
    getUpdateStatus: () => state,
    onUpdateProgress: (listener: () => void) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}
