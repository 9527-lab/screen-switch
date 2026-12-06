// Build, verify and publish a GitHub Release with signed updater artifacts.
// Usage: pnpm release <macos|windows|finalize> <version> [--notes-file FILE] [--build-only] [--notarize] [--source-dir TAG_CHECKOUT]
// See docs/RELEASING.md for the full process.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { homedir, tmpdir } from "node:os";
import { isAbsolute, join, relative, resolve } from "node:path";
import { parseArgs } from "node:util";
import {
  compareVersions,
  isUploaded,
  makeManifest,
  platformAssets,
  repositoryFromEndpoint,
  validateReleaseVersion,
} from "../lib/release-assets.mjs";
import { root as defaultRoot } from "../lib/project.mjs";

let root, target, buildEnv, publicEnv;
const configFile = "src-tauri/tauri.conf.json";
const versionFiles = ["package.json", configFile, "src-tauri/Cargo.toml", "src-tauri/Cargo.lock"];
const text = (file) => readFileSync(file, "utf8");
const digest = (file) => createHash("sha256").update(readFileSync(file)).digest("hex");

function run(cmd, args, { capture = false, quiet = false, env = publicEnv } = {}) {
  const result = spawnSync(cmd, args, {
    cwd: root,
    env,
    encoding: "utf8",
    windowsHide: true,
    stdio: [
      capture || quiet ? "ignore" : "inherit",
      capture ? "pipe" : quiet ? "ignore" : "inherit",
      quiet ? "ignore" : "inherit",
    ],
    maxBuffer: 64 * 1024 * 1024,
  });
  if (result.error || result.status !== 0) {
    // Do not repeat command lines or environment values in release errors.
    throw new Error(
      `${cmd.split(/[\\/]/).at(-1)} ${args[0] ?? ""} failed (${result.error?.code ?? result.status ?? result.signal}).`,
    );
  }
  return result.stdout ?? "";
}
const read = (cmd, args) => run(cmd, args, { capture: true }).trim();
const git = (...args) => read("git", args);
function pnpm(args, options) {
  const entry = process.env.npm_execpath;
  if (!entry)
    throw new Error(
      "Run this script through pnpm: pnpm release <macos|windows|finalize> <version>.",
    );
  return /\.exe$/i.test(entry)
    ? run(entry, args, options)
    : run(process.execPath, [entry, ...args], options);
}

function requireKey() {
  let value =
    buildEnv.TAURI_SIGNING_PRIVATE_KEY ||
    join(homedir(), ".screenswitch-updater", "ScreenSwitch.key");
  const passwordFile = join(homedir(), ".screenswitch-updater", "password");
  if (
    buildEnv.TAURI_SIGNING_PRIVATE_KEY_PASSWORD === undefined &&
    !buildEnv.TAURI_SIGNING_PRIVATE_KEY &&
    existsSync(passwordFile)
  ) {
    if (process.platform !== "win32" && statSync(passwordFile).mode & 0o077)
      throw new Error("Restrict the updater password file to your user (chmod 600).");
    buildEnv.TAURI_SIGNING_PRIVATE_KEY_PASSWORD = text(passwordFile).replace(/\r?\n$/, "");
  }
  if (!buildEnv.TAURI_SIGNING_PRIVATE_KEY_PASSWORD)
    throw new Error("Set TAURI_SIGNING_PRIVATE_KEY_PASSWORD for an encrypted updater key.");
  const candidate = resolve(root, value);
  delete buildEnv.TAURI_SIGNING_PRIVATE_KEY_PATH;
  if (existsSync(candidate)) {
    value = realpathSync(candidate);
    if (!statSync(value).isFile() || !statSync(value).size)
      throw new Error("The updater key is not a readable private-key file.");
    const rel = relative(realpathSync(root), value);
    if (!isAbsolute(rel) && !/^\.\.(?:[\\/]|$)/.test(rel))
      throw new Error("Keep the private key outside the Git checkout.");
    if (process.platform !== "win32" && statSync(value).mode & 0o077)
      throw new Error("Restrict the updater private key to your user (chmod 600).");
  } else if (
    !/^[A-Za-z0-9+/]+={0,2}$/.test(value) ||
    !Buffer.from(value, "base64")
      .toString()
      .startsWith("untrusted comment: minisign encrypted secret key")
  ) {
    throw new Error(
      "Set TAURI_SIGNING_PRIVATE_KEY to the local key path or its full base64 contents.",
    );
  }
  buildEnv.TAURI_SIGNING_PRIVATE_KEY = value;
}

function verifyArtifact(artifact, signature, pubkey, dir, version, builtName) {
  const publicBytes = Buffer.from(pubkey, "base64");
  if (publicBytes.toString("base64") !== pubkey)
    throw new Error("Use the unmodified Tauri updater public key.");
  const decodedPublic = publicBytes.toString("utf8").trim().split(/\r?\n/)[1];
  if (!decodedPublic || !/^[A-Za-z0-9+/]{56}$/.test(decodedPublic))
    throw new Error("Invalid Tauri updater public key.");
  const signatureBytes = Buffer.from(signature, "base64");
  if (signatureBytes.toString("base64") !== signature)
    throw new Error("The .sig file is not the original Tauri Base64 output.");
  const decodedSig = signatureBytes.toString("utf8");
  const comment = decodedSig.split(/\r?\n/)[2];
  if (
    version &&
    (!comment?.startsWith("trusted comment: ") ||
      comment
        .split("\t")
        .filter((field) => field.startsWith("version:"))
        .join() !== `version:${version}` ||
      comment
        .split("\t")
        .filter((field) => field.startsWith("file:"))
        .join() !== `file:${builtName}`)
  ) {
    throw new Error(
      "Updater signature is missing the expected authenticated release version or bundle name.",
    );
  }
  const rawSignature = join(dir, "verify.minisig");
  writeFileSync(rawSignature, decodedSig);
  try {
    run("minisign", ["-VQ", "-P", decodedPublic, "-m", artifact, "-x", rawSignature], {
      quiet: true,
    });
  } catch {
    throw new Error(
      "Updater signature verification failed. Check the configured key and ensure the archive/installer matches its .sig file.",
    );
  }
}

function verifySigningKey(pubkey, dir) {
  const sample = join(dir, "signing-key-check.txt");
  writeFileSync(sample, "ScreenSwitch release signing key check\n");
  // Unlike the bundler, `signer sign` expects a separate variable for a file path.
  const env = {
    ...publicEnv,
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: buildEnv.TAURI_SIGNING_PRIVATE_KEY_PASSWORD,
  };
  const key = buildEnv.TAURI_SIGNING_PRIVATE_KEY;
  env[isAbsolute(key) ? "TAURI_SIGNING_PRIVATE_KEY_PATH" : "TAURI_SIGNING_PRIVATE_KEY"] = key;
  pnpm(["tauri", "signer", "sign", sample], { env, quiet: true });
  verifyArtifact(sample, text(`${sample}.sig`), pubkey, dir);
}

function syncVersion(current, next) {
  const matchers = [
    /^  "version": "([^"]+)",(?=\r?$)/m,
    /^  "version": "([^"]+)",(?=\r?$)/m,
    /(\[package\]\r?\n(?:(?!\[)[^\r\n]+\r?\n)*?^version = ")([^"]+)"/m,
    /(\[\[package\]\]\r?\nname = "screenswitch"\r?\nversion = ")([^"]+)"/,
  ];
  const replacements = versionFiles.map((file, i) => {
    const content = text(join(root, file));
    const match = content.match(matchers[i]);
    if (!match || match[i < 2 ? 1 : 2] !== current)
      throw new Error(`Version is not ${current} in ${file}; reconcile versions before releasing.`);
    return content.replace(matchers[i], (...args) =>
      i < 2 ? `  "version": "${next}",` : `${args[1]}${next}"`,
    );
  });
  if (current !== next)
    versionFiles.forEach((file, i) => writeFileSync(join(root, file), replacements[i]));
}

function ensureClean() {
  if (git("status", "--porcelain=v1", "--untracked-files=all"))
    throw new Error("Commit or stash all changes before a release build.");
}

function ghApi(route, ...options) {
  return JSON.parse(read("gh", ["api", route, ...options]));
}
const assetsOf = (release) => new Map(release.assets.map((asset) => [asset.name, asset]));

function listReleases(repository) {
  return ghApi(`repos/${repository}/releases?per_page=100`, "--paginate", "--slurp").flat();
}
function sameRepository(repository) {
  const origin = git("remote", "get-url", "--push", "origin");
  const match =
    /^(?:https:\/\/(?:[^/]+@)?github\.com\/|git@github\.com:|ssh:\/\/git@github\.com(?::22)?\/)([^?#\s]+)$/i.exec(
      origin,
    );
  if (match?.[1].replace(/\.git$/, "").toLowerCase() !== repository.toLowerCase()) {
    throw new Error("The Git origin push URL must match the GitHub repository in tauri.conf.json.");
  }
}
function ensureCurrentRelease(releases, version, tag) {
  if (releases.some((release) => release.tag_name === tag && !release.draft)) {
    throw new Error(
      `${tag} is already published. Published assets are never overwritten; choose a higher version.`,
    );
  }
  if (
    releases.some(
      (release) =>
        !release.draft &&
        !release.prerelease &&
        /^v?\d+\.\d+\.\d+$/.test(release.tag_name) &&
        compareVersions(release.tag_name.replace(/^v/, ""), version) >= 0,
    )
  ) {
    throw new Error("Choose a version higher than all published stable releases.");
  }
  return releases.find((release) => release.tag_name === tag);
}

function initializeSource(current, version, tag, draft) {
  const ref = `refs/tags/${tag}`;
  const remote = git("ls-remote", "--tags", "origin", ref, `${ref}^{}`).split("\n").filter(Boolean);
  const local = git("tag", "--list", tag);
  const head = git("rev-parse", "HEAD");
  if (draft && !remote.length)
    throw new Error(
      `Existing draft ${tag} has no remote tag; restore the correct tag before continuing.`,
    );
  if (remote.length || local) {
    const remoteCommit = (remote.find((line) => line.endsWith("^{}")) ?? remote[0])?.split(
      /\s+/,
    )[0];
    if (
      (remoteCommit && remoteCommit !== head) ||
      (local && git("rev-parse", `${ref}^{commit}`) !== head) ||
      current !== version
    ) {
      throw new Error(
        `Check out the exact source for ${tag} (git fetch origin --tags, then git switch --detach ${tag}). Never move a release tag.`,
      );
    }
  }
  syncVersion(current, version);
  if (current !== version) {
    run("git", ["add", "--", ...versionFiles]);
    run("git", ["commit", "-m", `Release ${tag}`, "--", ...versionFiles]);
  }
  ensureClean();
  // Do not push a source tag or create a Release until the local artifact is verified.
  return () => {
    if (!local) run("git", ["tag", tag, "HEAD"]);
    if (!remote.length) run("git", ["push", "origin", `${ref}:${ref}`]);
  };
}

function buildPlatform(platform, info, version, pubkey, scratch, notarize) {
  const out = join(root, "release", `v${version}`, info.id);
  mkdirSync(out, { recursive: true });
  const mac = platform === "macos";
  const bundle = mac
    ? join(target, "universal-apple-darwin", "release", "bundle", "macos", "ScreenSwitch.app")
    : join(target, "x86_64-pc-windows-msvc", "release", "bundle", "nsis", info.builtName);
  const update = mac ? `${bundle}.tar.gz` : bundle;
  rmSync(update, { force: true });
  rmSync(`${update}.sig`, { force: true });
  if (mac) {
    pnpm(["prepare:engine:universal"]);
    pnpm(["pack:mac:universal", "--updater", ...(notarize ? ["--notarize"] : [])], {
      env: buildEnv,
    });
    run("lipo", [
      join(bundle, "Contents", "MacOS", "ScreenSwitch"),
      "-verify_arch",
      "arm64",
      "x86_64",
    ]);
  } else {
    pnpm(["prepare:engine"]);
    // Optional Authenticode signing reads SCREENSWITCH_WINDOWS_CERTIFICATE_THUMBPRINT.
    pnpm(["pack:win", "--updater"], { env: buildEnv });
  }
  if (!existsSync(update) || !existsSync(`${update}.sig`))
    throw new Error(
      "The Tauri build did not produce the expected update archive/installer and .sig.",
    );
  verifyArtifact(update, text(`${update}.sig`), pubkey, scratch, version, info.builtName);
  run(process.execPath, ["scripts/release/collect.mjs", info.id, bundle, out]);
  if (mac) copyFileSync(update, join(out, info.update));
  copyFileSync(`${update}.sig`, join(out, info.signature));
  const sums = info.names.find((name) => name.endsWith("-SHA256SUMS.txt"));
  writeFileSync(
    join(out, sums),
    info.names
      .filter((name) => name !== sums)
      .map((name) => `${digest(join(out, name))}  ${name}\n`)
      .join(""),
  );
  return out;
}

function verifyDraft(repository, tag, version, draft, profiles, pubkey, dir) {
  const assets = assetsOf(draft);
  const signatures = new Map();
  for (const platform of profiles) {
    if (!platform.names.every((name) => isUploaded(assets.get(name)))) continue;
    run("gh", [
      "release",
      "download",
      tag,
      "--repo",
      repository,
      "--dir",
      dir,
      "--pattern",
      platform.update,
      "--pattern",
      platform.signature,
      "--clobber",
    ]);
    const signature = text(join(dir, platform.signature));
    verifyArtifact(join(dir, platform.update), signature, pubkey, dir, version, platform.builtName);
    signatures.set(platform.signature, signature);
  }
  return makeManifest({
    repository,
    version,
    notes: draft.body ?? "",
    date: new Date(),
    assets,
    signatures,
    draftUrl: draft.html_url,
  });
}

async function confirmPublicFeed(endpoint, expected) {
  // GitHub's anonymous CDN can take a little time to see a just-published release.
  for (let attempt = 0; attempt < 4; attempt++) {
    try {
      const res = await fetch(endpoint, { signal: AbortSignal.timeout(12_000), cache: "no-store" });
      if (res.ok && JSON.stringify(await res.json()) === JSON.stringify(expected)) return;
    } catch {
      /* retry transient errors */
    }
    if (attempt < 3) await new Promise((done) => setTimeout(done, 2500));
  }
  console.warn(
    `Release is published, but the anonymous feed could not be confirmed yet: ${endpoint}`,
  );
}

async function publishDraft({
  repository,
  endpoint,
  tag,
  version,
  profiles,
  pubkey,
  scratch,
  out,
  uploadedProfile,
}) {
  const draft = ensureCurrentRelease(listReleases(repository), version, tag);
  if (!draft) throw new Error(`No draft Release exists for ${tag}.`);
  if (
    uploadedProfile &&
    !uploadedProfile.names.every((name) => isUploaded(assetsOf(draft).get(name)))
  ) {
    throw new Error("The uploaded platform assets are incomplete.");
  }
  const manifest = verifyDraft(repository, tag, version, draft, profiles, pubkey, scratch);
  const manifestPath = join(out, "latest.json");
  const contents = JSON.stringify(manifest, null, 2) + "\n";
  mkdirSync(out, { recursive: true });
  writeFileSync(manifestPath, contents);
  run("gh", ["release", "upload", tag, "--repo", repository, "--clobber", manifestPath]);
  const uploaded = ensureCurrentRelease(listReleases(repository), version, tag);
  const uploadedManifest = uploaded && assetsOf(uploaded).get("latest.json");
  if (!isUploaded(uploadedManifest))
    throw new Error("GitHub has not confirmed upload of latest.json.");
  // Keep the read-back separate from the source asset, including when --dir
  // is on the same machine as a manually staged manifest.
  const readBack = join(scratch, "read-back");
  mkdirSync(readBack);
  run("gh", [
    "release",
    "download",
    tag,
    "--repo",
    repository,
    "--dir",
    readBack,
    "--pattern",
    "latest.json",
    "--clobber",
  ]);
  if (text(join(readBack, "latest.json")) !== contents)
    throw new Error("Uploaded latest.json does not match the verified manifest.");
  const missing = profiles
    .flatMap((profile) => profile.targets)
    .filter((id) => !manifest.platforms[id]);
  if (missing.length) {
    console.log(
      `Draft ready; still waiting for ${missing.join(", ")}. Build the other platform from tag ${tag}.\n${draft.html_url}`,
    );
    return;
  }
  const finalDraft = ensureCurrentRelease(listReleases(repository), version, tag);
  const finalAssets = finalDraft && assetsOf(finalDraft);
  const verifiedAssets = assetsOf(draft);
  if (
    !finalAssets ||
    finalDraft.body !== draft.body ||
    finalAssets.get("latest.json")?.id !== uploadedManifest.id ||
    profiles
      .flatMap((profile) => profile.names)
      .some(
        (name) =>
          !isUploaded(finalAssets.get(name)) ||
          finalAssets.get(name).id !== verifiedAssets.get(name)?.id,
      )
  ) {
    throw new Error(
      "Draft assets changed during verification; rerun without concurrent publishers.",
    );
  }
  run("gh", [
    "release",
    "edit",
    tag,
    "--repo",
    repository,
    "--draft=false",
    "--prerelease=false",
    "--latest",
  ]);
  const published = listReleases(repository).find(
    (release) => release.tag_name === tag && !release.draft && !release.prerelease,
  );
  if (
    !published ||
    [...finalAssets].some(
      ([name, asset]) =>
        !isUploaded(assetsOf(published).get(name)) || asset.id !== assetsOf(published).get(name).id,
    )
  ) {
    throw new Error(
      "GitHub has not confirmed the published release with its verified assets; check the release in the browser.",
    );
  }
  console.log(`Published ${published.html_url}`);
  await confirmPublicFeed(endpoint, manifest);
}

async function main() {
  const {
    positionals: [platform, requested, ...extra],
    values,
  } = parseArgs({
    allowPositionals: true,
    options: {
      "notes-file": { type: "string" },
      "build-only": { type: "boolean" },
      notarize: { type: "boolean" },
      "source-dir": { type: "string" },
    },
  });
  if (extra.length || !["macos", "windows", "finalize"].includes(platform))
    throw new Error(
      "Usage: pnpm release <macos|windows|finalize> VERSION [--notes-file FILE] [--build-only] [--notarize (macOS only)] [--source-dir TAG_CHECKOUT]",
    );
  if (values.notarize && platform !== "macos")
    throw new Error("--notarize is for macOS builds only.");
  const version = validateReleaseVersion(requested);
  const tag = `v${version}`;
  if (
    (platform === "macos" && process.platform !== "darwin") ||
    (platform === "windows" && process.platform !== "win32")
  ) {
    throw new Error(`Run the ${platform} release script on its native operating system.`);
  }
  if (values["source-dir"] !== undefined && (!values["source-dir"] || values["build-only"])) {
    throw new Error("--source-dir requires an existing draft and a clean checkout of its tag.");
  }
  // Use fixed tooling to resume an existing draft without rebuilding from a different commit.
  root = values["source-dir"] ? realpathSync(values["source-dir"]) : defaultRoot;
  target = join(root, "src-tauri", "target");
  buildEnv = { ...process.env, CARGO_TARGET_DIR: target };
  publicEnv = { ...buildEnv, GH_PROMPT_DISABLED: "1", GIT_TERMINAL_PROMPT: "0" };
  for (const key of [
    "TAURI_SIGNING_PRIVATE_KEY",
    "TAURI_SIGNING_PRIVATE_KEY_PATH",
    "TAURI_SIGNING_PRIVATE_KEY_PASSWORD",
    "TAURI_PRIVATE_KEY",
    "TAURI_PRIVATE_KEY_PATH",
    "TAURI_PRIVATE_KEY_PASSWORD",
    "APPLE_PASSWORD",
    "APPLE_API_KEY",
  ])
    delete publicEnv[key];
  const config = JSON.parse(text(join(root, configFile)));
  const current = validateReleaseVersion(config.version);
  const finalize = platform === "finalize";
  if (finalize && (values["build-only"] || values["notes-file"] || version !== current)) {
    throw new Error(
      "Finalize from the exact release tag; edit notes on the draft first. Only --source-dir is accepted.",
    );
  }
  const {
    endpoints: [endpoint],
    pubkey,
    requireSignedVersion,
  } = config.plugins.updater;
  if (!requireSignedVersion || !pubkey || !config.bundle.createUpdaterArtifacts)
    throw new Error("Updater signing and signed-version checks must be enabled.");
  const repository = repositoryFromEndpoint(endpoint);
  const thumbprint = process.env.SCREENSWITCH_WINDOWS_CERTIFICATE_THUMBPRINT?.replace(/\s/g, "");
  if (
    values.notarize &&
    (!process.env.APPLE_SIGNING_IDENTITY?.trim() ||
      process.env.APPLE_SIGNING_IDENTITY.trim() === "-" ||
      !process.env.APPLE_ID ||
      !process.env.APPLE_PASSWORD ||
      !process.env.APPLE_TEAM_ID)
  ) {
    throw new Error(
      "Configure Developer ID Application and Apple notarization environment variables to use --notarize.",
    );
  }
  if (platform === "windows" && thumbprint && !/^[a-f\d]{40}$/i.test(thumbprint))
    throw new Error("Expected a 40-digit Authenticode certificate thumbprint.");
  const notesFile = values["notes-file"] && resolve(values["notes-file"]);
  if (notesFile && !statSync(notesFile).isFile()) throw new Error("Release notes must be a file.");
  if (values["build-only"] && (current !== version || notesFile))
    throw new Error(
      "--build-only requires the current project version and does not take a notes file.",
    );
  if (compareVersions(version, current) < 0)
    throw new Error(`Requested ${version} is older than project version ${current}.`);
  ensureClean();
  if (!finalize) requireKey();
  try {
    run("minisign", ["-v"], { quiet: true });
  } catch {
    throw new Error("Install the official Minisign CLI and add it to PATH before releasing.");
  }
  if (!values["build-only"]) {
    sameRepository(repository);
    run("gh", ["--version"], { quiet: true });
    // API calls accept GH_TOKEN as well as a local `gh auth login` session.
    const remote = ghApi(`repos/${repository}`);
    if (remote.visibility !== "public")
      throw new Error(
        "The updater requires a public repository. Private Releases require separate client authentication.",
      );
    if (!remote.permissions?.push)
      throw new Error("Authenticate GitHub CLI with write access to the release repository.");
  }
  const scratch = mkdtempSync(join(tmpdir(), "screenswitch-release-"));
  try {
    const profiles = platformAssets(version);
    if (finalize) {
      const draft = ensureCurrentRelease(listReleases(repository), version, tag);
      if (!draft) throw new Error(`No draft Release exists for ${tag}.`);
      initializeSource(current, version, tag, draft); // validates local HEAD against remote tag; does not push
      await publishDraft({
        repository,
        endpoint,
        tag,
        version,
        profiles,
        pubkey,
        scratch,
        out: join(root, "release", tag),
      });
      return;
    }
    pnpm(["install", "--frozen-lockfile"]);
    verifySigningKey(pubkey, scratch);
    let draft, pushTag;
    if (values["build-only"]) syncVersion(current, version);
    else {
      draft = ensureCurrentRelease(listReleases(repository), version, tag);
      if (values["source-dir"] && (!draft || current !== version))
        throw new Error("--source-dir requires an existing draft and a clean checkout of its tag.");
      pushTag = initializeSource(current, version, tag, draft);
    }
    const info = profiles[platform === "macos" ? 0 : 1];
    const out = buildPlatform(platform, info, version, pubkey, scratch, values.notarize);
    ensureClean();
    console.log(`Verified local release files: ${out}`);
    if (values["build-only"]) return;
    pushTag();
    draft = ensureCurrentRelease(listReleases(repository), version, tag);
    if (!draft) {
      run("gh", [
        "release",
        "create",
        tag,
        "--draft",
        "--verify-tag",
        "--title",
        `ScreenSwitch ${version}`,
        "--repo",
        repository,
        ...(notesFile ? ["--notes-file", notesFile] : ["--generate-notes"]),
      ]);
    } else if (notesFile) {
      run("gh", ["release", "edit", tag, "--repo", repository, "--notes-file", notesFile]);
    }
    run("gh", [
      "release",
      "upload",
      tag,
      "--repo",
      repository,
      "--clobber",
      ...info.names.map((name) => join(out, name)),
    ]);
    await publishDraft({
      repository,
      endpoint,
      tag,
      version,
      profiles,
      pubkey,
      scratch,
      out,
      uploadedProfile: info,
    });
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

main().catch((error) => {
  console.error(error.message);
  process.exitCode = 1;
});
