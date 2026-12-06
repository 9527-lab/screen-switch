import assert from "node:assert/strict";
import { test } from "node:test";
import {
  compareVersions,
  makeManifest,
  platformAssets,
  repositoryFromEndpoint,
  validateReleaseVersion,
} from "../scripts/lib/release-assets.mjs";

const repository = "test-org/test-project";
const version = "1.2.3";
const date = "2026-12-05T10:00:00Z";
const baseUrl = `https://github.com/${repository}/releases/download/v${version}/`;
const profiles = platformAssets(version);

function assetsFor(...platforms) {
  const assets = new Map();
  const signatures = new Map();
  for (const { names, signature } of platforms) {
    for (const name of names)
      assets.set(name, { state: "uploaded", size: 123, browser_download_url: baseUrl + name });
    signatures.set(signature, `test signature text for ${signature}`);
  }
  return { repository, version, notes: "demo", date, assets, signatures };
}

test("manifest maps both Mac architectures to one archive and uses the NSIS exe on Windows", () => {
  const args = assetsFor(...profiles);
  const manifest = makeManifest(args);
  assert.equal(manifest.version, version);
  assert.equal(manifest.pub_date, "2026-12-05T10:00:00.000Z");
  assert.deepEqual(manifest.platforms["darwin-aarch64"], manifest.platforms["darwin-x86_64"]);
  assert.equal(manifest.platforms["darwin-x86_64"].url, baseUrl + profiles[0].update);
  assert.equal(manifest.platforms["windows-x86_64"].url, baseUrl + profiles[1].installer);
  assert.equal(
    manifest.platforms["windows-x86_64"].signature,
    args.signatures.get(profiles[1].signature),
  );
});

test("a draft manifest does not invent artifacts for an absent or incomplete platform", () => {
  const args = assetsFor(...profiles);
  args.assets.get(profiles[1].installer).state = "starter";
  assert.deepEqual(Object.keys(makeManifest(args).platforms), ["darwin-aarch64", "darwin-x86_64"]);
  assert.throws(() => makeManifest(assetsFor()), /No complete/);
});

test("a verified draft asset with a temporary GitHub slug uses the final tag URL", () => {
  const args = assetsFor(profiles[0]);
  const slug = "untagged-1234567890abcdef";
  args.draftUrl = `https://github.com/${repository}/releases/tag/${slug}`;
  const asset = args.assets.get(profiles[0].update);
  asset.browser_download_url = `https://github.com/${repository}/releases/download/${slug}/${profiles[0].update}`;
  assert.equal(makeManifest(args).platforms["darwin-aarch64"].url, baseUrl + profiles[0].update);
  assert.throws(() => makeManifest({ ...args, draftUrl: undefined }), /valid GitHub download URL/);
  assert.throws(
    () => makeManifest({ ...args, draftUrl: args.draftUrl + "0" }),
    /valid GitHub download URL/,
  );
  assert.throws(
    () => makeManifest({ ...args, draftUrl: args.draftUrl.replace(repository, "other/project") }),
    /valid GitHub download URL/,
  );
});

test("manifest rejects an unverified signature or a URL for a different tag/asset", () => {
  const args = assetsFor(profiles[1]);
  args.assets.get(profiles[1].update).browser_download_url = baseUrl + profiles[1].signature;
  assert.throws(() => makeManifest(args), /verified signature or valid/);
  args.assets.get(profiles[1].update).browser_download_url = baseUrl + profiles[1].update;
  args.signatures.clear();
  assert.throws(() => makeManifest(args), /verified signature or valid/);
});

test("release versions are strict, monotonic and do not allow shell/path injection", () => {
  assert.equal(validateReleaseVersion("0.10.65432"), "0.10.65432");
  assert.equal(compareVersions("1.10.0", "1.9.9"), 1);
  assert.equal(compareVersions("1.0.0", "1.0.0"), 0);
  for (const invalid of [
    "v1.2.0",
    "1.2.0-rc.1",
    "1.2",
    "1.02.0",
    "1.2.65536",
    "../1.2.3",
    "1.2.3 & x",
  ]) {
    assert.throws(() => validateReleaseVersion(invalid), /stable version/);
  }
  assert.equal(
    repositoryFromEndpoint(`https://github.com/${repository}/releases/latest/download/latest.json`),
    repository,
  );
  assert.throws(() =>
    repositoryFromEndpoint("https://github.com.evil.test/a/b/releases/latest/download/latest.json"),
  );
});
