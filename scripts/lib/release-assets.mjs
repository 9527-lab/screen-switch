export function validateReleaseVersion(version) {
  if (
    !/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(version ?? "") ||
    version.split(".").some((part) => Number(part) > 65535)
  ) {
    throw new Error(
      "Use a stable version MAJOR.MINOR.PATCH (no v prefix; each component 0–65535).",
    );
  }
  return version;
}

export function compareVersions(a, b) {
  const av = a.split(".").map(Number),
    bv = b.split(".").map(Number);
  for (let i = 0; i < 3; i++) if (av[i] !== bv[i]) return Math.sign(av[i] - bv[i]);
  return 0;
}

export function repositoryFromEndpoint(endpoint) {
  const match =
    /^https:\/\/github\.com\/([\w.-]+\/[\w.-]+)\/releases\/latest\/download\/latest\.json$/.exec(
      endpoint ?? "",
    );
  if (!match)
    throw new Error(
      "Configure the public GitHub Releases latest.json endpoint in tauri.conf.json.",
    );
  return match[1];
}

export function platformAssets(version) {
  validateReleaseVersion(version);
  const prefix = `ScreenSwitch-${version}`;
  return ["macos-universal", "windows-x64"].map((id) => {
    const mac = id === "macos-universal";
    const installer = `${prefix}-${id}${mac ? ".zip" : "-setup.exe"}`;
    const update = mac ? `${prefix}-${id}.app.tar.gz` : installer;
    const signature = `${update}.sig`;
    return {
      id,
      installer,
      update,
      signature,
      builtName: mac ? "ScreenSwitch.app.tar.gz" : `ScreenSwitch_${version}_x64-setup.exe`,
      names: [
        ...new Set([
          installer,
          update,
          signature,
          `${prefix}-${id}-deskflow-sources.tar.gz`,
          `${prefix}-${id}-SHA256SUMS.txt`,
        ]),
      ],
      targets: mac ? ["darwin-aarch64", "darwin-x86_64"] : ["windows-x86_64"],
    };
  });
}

export function isUploaded(asset) {
  return asset?.state === "uploaded" && Number.isSafeInteger(asset.size) && asset.size > 0;
}

// `signatures` contains exact .sig file contents, pre-verified against the actual
// downloaded assets. Drafts can use an `untagged-*` URL that will change on publication.
export function makeManifest({ repository, version, notes, date, assets, signatures, draftUrl }) {
  const releaseBase = `https://github.com/${repository}/releases/`;
  const draftPrefix = `${releaseBase}tag/`;
  const draftSlug = draftUrl?.startsWith(draftPrefix) ? draftUrl.slice(draftPrefix.length) : "";
  const temporarySlug = /^untagged-[a-f0-9]+$/.test(draftSlug) ? draftSlug : null;
  const platforms = {};
  for (const platform of platformAssets(version)) {
    if (!platform.names.every((name) => isUploaded(assets.get(name)))) continue;
    const signature = signatures.get(platform.signature);
    const url = assets.get(platform.update).browser_download_url;
    const expected = `${releaseBase}download/v${version}/${platform.update}`;
    const temporary = temporarySlug && `${releaseBase}download/${temporarySlug}/${platform.update}`;
    if (
      typeof signature !== "string" ||
      !signature.trim() ||
      (url !== expected && (!temporary || url !== temporary))
    ) {
      throw new Error(
        `Missing a verified signature or valid GitHub download URL for ${platform.update}.`,
      );
    }
    for (const target of platform.targets) platforms[target] = { signature, url: expected };
  }
  if (!Object.keys(platforms).length)
    throw new Error("No complete, verified platform assets exist on this release.");
  return { version, notes, pub_date: new Date(date).toISOString(), platforms };
}
