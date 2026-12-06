import assert from "node:assert/strict";
import { test } from "node:test";
import { createUpdater, hasAvailableUpdate } from "../src/services/updater/updater.ts";

function deferred() {
  let resolve, reject;
  const promise = new Promise((ok, fail) => {
    resolve = ok;
    reject = fail;
  });
  return { promise, resolve, reject };
}

function fixture() {
  const calls = { check: 0, download: 0, install: 0, close: 0, restart: 0 };
  const control = { now: 1000 };
  const handle = {
    version: "1.2.0",
    body: "Fixed issues",
    date: "2026-12-05T10:00:00Z",
    async download(progress) {
      calls.download++;
      return control.download?.(progress);
    },
    async install(options) {
      calls.install++;
      assert.equal(options.restartAfterInstall, true);
      return control.install?.();
    },
    async close() {
      calls.close++;
    },
  };
  const updater = createUpdater({
    enabled: true,
    now: () => control.now,
    check: async () => {
      calls.check++;
      return control.check ? control.check() : handle;
    },
    relaunch: async () => {
      calls.restart++;
      return control.restart?.();
    },
  });
  return { updater, calls, control, handle };
}

test("check, download and installation are independently confirmed and deduplicated", async () => {
  const { updater, calls, control, handle } = fixture();
  const states = [];
  const unsubscribe = updater.onUpdateProgress(() => states.push(updater.getUpdateStatus()));
  const check = deferred();
  control.check = () => check.promise;
  const checking = updater.checkForUpdates();
  assert.equal(updater.checkForUpdates(), checking);
  await Promise.resolve();
  assert.equal(updater.getUpdateStatus().phase, "checking");
  check.resolve(handle);
  await checking;
  assert.deepEqual(updater.getUpdateStatus(), {
    phase: "available",
    latest: { version: handle.version, notes: handle.body, publishedAt: handle.date },
    lastCheckedAt: 1000,
  });
  await updater.downloadAndInstallUpdate();
  assert.equal(calls.install, 0);
  const verification = deferred();
  control.download = async (emit) => {
    emit({ event: "Started", data: { contentLength: 10 } });
    emit({ event: "Progress", data: { chunkLength: 4 } });
    emit({ event: "Progress", data: { chunkLength: 6 } });
    emit({ event: "Finished" });
    return verification.promise;
  };
  const downloading = updater.downloadUpdate();
  assert.equal(updater.downloadUpdate(), downloading);
  assert.equal(updater.checkForUpdates(), downloading);
  await Promise.resolve();
  assert.deepEqual(
    states.filter((s) => s.phase === "downloading").map((s) => s.progress.downloaded),
    [0, 0, 4, 10],
  );
  assert.equal(updater.getUpdateStatus().phase, "downloading");
  unsubscribe();
  const observed = states.length;
  verification.resolve();
  await downloading;
  assert.equal(updater.getUpdateStatus().phase, "downloaded");
  assert.equal(states.length, observed);
  await updater.checkForUpdates();
  assert.equal(calls.check, 1);
  const installing = updater.downloadAndInstallUpdate();
  assert.equal(updater.downloadAndInstallUpdate(), installing);
  await installing;
  assert.equal(updater.getUpdateStatus().phase, "completed");
  assert.deepEqual(calls, { check: 1, download: 1, install: 1, close: 1, restart: 1 });
});

test("a failed signature never enables installation and a fresh check is possible", async () => {
  const { updater, calls, control } = fixture();
  await updater.checkForUpdates();
  control.download = async (emit) => {
    emit({ event: "Finished" });
    throw new Error("Signature verification failed");
  };
  await updater.downloadUpdate();
  assert.equal(updater.getUpdateStatus().error.kind, "signature");
  await updater.downloadAndInstallUpdate();
  await updater.downloadUpdate();
  assert.equal(calls.install, 0);
  assert.equal(calls.download, 1);
  assert.equal(calls.close, 1);
  await updater.checkForUpdates();
  assert.equal(updater.getUpdateStatus().phase, "available");
});

test("download, install and restart failures allow the appropriate retry only", async () => {
  const { updater, calls, control } = fixture();
  await updater.checkForUpdates();
  control.download = async () => {
    throw "operation timed out";
  };
  await updater.downloadUpdate();
  assert.equal(updater.getUpdateStatus().error.kind, "network");
  control.download = undefined;
  await updater.downloadUpdate();
  assert.equal(updater.getUpdateStatus().phase, "downloaded");
  control.install = async () => {
    throw "Permission denied";
  };
  await updater.downloadAndInstallUpdate();
  assert.equal(updater.getUpdateStatus().error.stage, "install");
  control.install = undefined;
  control.restart = async () => {
    throw "Cannot launch";
  };
  await updater.downloadAndInstallUpdate();
  assert.equal(updater.getUpdateStatus().error.stage, "restart");
  control.restart = undefined;
  await updater.downloadAndInstallUpdate();
  assert.equal(updater.getUpdateStatus().phase, "completed");
  assert.equal(calls.install, 2); // first failed, successful installation was not repeated
  assert.equal(calls.restart, 2);
});

test("automatic checks are throttled and manual checks can be forced", async () => {
  const { updater, calls, control } = fixture();
  control.check = async () => null;
  await updater.maybeCheckForUpdates();
  await updater.maybeCheckForUpdates();
  assert.equal(updater.getUpdateStatus().phase, "not-available");
  assert.equal(calls.check, 1);
  control.now += 6 * 60 * 60 * 1000;
  await updater.maybeCheckForUpdates();
  assert.equal(calls.check, 2);
  control.check = async () => {
    throw "the platform `darwin-aarch64` was not found in the response `platforms` object";
  };
  await updater.checkForUpdates();
  assert.equal(calls.check, 3);
  assert.equal(updater.getUpdateStatus().error.kind, "platform");
});

test("panel open triggers update check with burst deduplication and drives badge visibility", async () => {
  const { updater, calls, control, handle } = fixture();
  assert.equal(hasAvailableUpdate(updater.getUpdateStatus()), false);

  control.check = async () => null;
  await updater.checkOnPanelOpen();
  await updater.checkOnPanelOpen();
  assert.equal(calls.check, 1);
  assert.equal(hasAvailableUpdate(updater.getUpdateStatus()), false);

  control.now += 5000;
  control.check = async () => handle;
  await updater.checkOnPanelOpen();
  assert.equal(calls.check, 2);
  assert.equal(hasAvailableUpdate(updater.getUpdateStatus()), true);

  control.download = async () => {
    throw new Error("Signature verification failed");
  };
  await updater.downloadUpdate();
  assert.equal(hasAvailableUpdate(updater.getUpdateStatus()), false);

  control.now += 5000;
  control.download = undefined;
  await updater.checkOnPanelOpen();
  assert.equal(hasAvailableUpdate(updater.getUpdateStatus()), true);
  await updater.downloadUpdate();
  assert.equal(hasAvailableUpdate(updater.getUpdateStatus()), true);
  await updater.downloadAndInstallUpdate();
  assert.equal(hasAvailableUpdate(updater.getUpdateStatus()), false);
});
