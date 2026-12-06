// Build the macOS app bundle and, before Tauri seals it, re-sign the prepared
// Deskflow runtime with the same stable identity (signing only the outer .app
// cannot sign code inside the runtime archive).
// Usage: node scripts/pack/macos.mjs [--target <triple>] [--features <list>] [--updater] [--notarize]
import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { join } from "node:path";
import { argValue, fromRoot, root, run, runPnpm, sha256 } from "../lib/project.mjs";

if (process.platform !== "darwin") throw new Error("macOS packaging requires a Mac.");
const flags = process.argv.slice(2);
const notarize = flags.includes("--notarize");
const updater = flags.includes("--updater");
const tauriArgs = flags.filter((arg) => !["--notarize", "--updater"].includes(arg));
const targetTriple = argValue(
  "--target",
  `${process.arch === "arm64" ? "aarch64" : "x86_64"}-apple-darwin`,
);

const localIdentity = () => {
  const result = spawnSync(
    "git",
    ["config", "--local", "--get", "screenswitch.macos-signing-identity"],
    {
      cwd: root,
      encoding: "utf8",
    },
  );
  return result.status === 0 ? result.stdout.trim() : "";
};
const identity = process.env.APPLE_SIGNING_IDENTITY?.trim() || localIdentity();
const { APPLE_ID: appleId, APPLE_PASSWORD: password, APPLE_TEAM_ID: team } = process.env;
if (!identity || identity === "-") {
  throw new Error(
    "Set APPLE_SIGNING_IDENTITY or run `git config --local screenswitch.macos-signing-identity <certificate-fingerprint>`. " +
      "A stable identity is required so macOS privacy and firewall grants survive updates (see docs/DEVELOPMENT.md).",
  );
}
if (notarize && (!appleId || !password || !team)) {
  throw new Error("--notarize requires APPLE_ID, APPLE_PASSWORD, and APPLE_TEAM_ID.");
}
const env = { ...process.env, APPLE_SIGNING_IDENTITY: identity };
if (!notarize) {
  // Do not let inherited Apple credentials trigger Tauri notarization.
  for (const key of [
    "APPLE_ID",
    "APPLE_PASSWORD",
    "APPLE_TEAM_ID",
    "APPLE_API_KEY",
    "APPLE_API_ISSUER",
    "APPLE_API_KEY_PATH",
  ])
    delete env[key];
}
console.log(`Signing ScreenSwitch and bundled Deskflow with stable identity: ${identity}`);

function signEngine() {
  const resources = fromRoot("src-tauri/resources/deskflow");
  const manifestPath = join(resources, "manifest.json");
  const archive = join(resources, "runtime.tar.gz");
  if (!existsSync(manifestPath))
    throw new Error("Prepare the engine first (pnpm prepare:engine:universal).");
  const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
  if (manifest.platform !== "darwin" || manifest.archiveSha256 !== sha256(archive)) {
    throw new Error(
      "Prepare a valid macOS Deskflow runtime before packaging (pnpm prepare:engine:universal).",
    );
  }
  const stage = mkdtempSync(join(resources, ".sign-runtime-"));
  try {
    run("/usr/bin/tar", ["-xzf", archive, "-C", stage]);
    const app = join(stage, "Deskflow.app");
    const contents = join(app, "Contents");
    const binary = join(stage, manifest.binary);
    if (manifest.sha256 !== sha256(binary))
      throw new Error("Prepared Deskflow executable checksum mismatch.");
    // Use the same stable identity for the app and its nested runtime so
    // TCC and the macOS firewall recognize both across in-app updates.
    const sign = (path) =>
      run("/usr/bin/codesign", [
        "--force",
        "--sign",
        identity,
        "--options",
        "runtime",
        notarize ? "--timestamp" : "--timestamp=none",
        path,
      ]);
    // macdeployqt lays out Qt as versioned frameworks and Mach-O plug-ins.
    // Sign inside out; never use --deep to replace the signatures.
    const plugins = join(contents, "PlugIns");
    for (const entry of readdirSync(plugins, { recursive: true, withFileTypes: true })) {
      if (entry.isFile() && entry.name.endsWith(".dylib")) sign(join(entry.parentPath, entry.name));
    }
    const frameworks = join(contents, "Frameworks");
    for (const entry of readdirSync(frameworks, { withFileTypes: true })) {
      const path = join(frameworks, entry.name);
      if (entry.isDirectory() && entry.name.endsWith(".framework")) {
        for (const version of readdirSync(join(path, "Versions"), { withFileTypes: true })) {
          if (version.isDirectory()) sign(join(path, "Versions", version.name));
        }
      } else if (entry.isFile() && entry.name.endsWith(".dylib")) {
        sign(path);
      }
    }
    sign(app);
    run("/usr/bin/codesign", ["--verify", "--deep", "--strict", app]);
    if (notarize) notarizeEngine(stage, app);
    const output = join(stage, "runtime.tar.gz");
    // Keep Apple metadata (including the notarization ticket).
    run("/usr/bin/tar", ["-czf", output, "-C", stage, "Deskflow.app"]);
    const nextManifest = join(stage, "manifest.json");
    writeFileSync(
      nextManifest,
      JSON.stringify(
        { ...manifest, sha256: sha256(binary), archiveSha256: sha256(output) },
        null,
        2,
      ) + "\n",
    );
    renameSync(output, archive);
    renameSync(nextManifest, manifestPath);
  } finally {
    rmSync(stage, { recursive: true, force: true });
  }
}

// Apple cannot inspect an app hidden inside the runtime archive. Notarize and
// staple Deskflow separately before Tauri notarizes ScreenSwitch.
function notarizeEngine(stage, app) {
  const signature = spawnSync("/usr/bin/codesign", ["-dv", "--verbose=4", app], {
    encoding: "utf8",
  });
  const lines = signature.stderr?.split("\n") ?? [];
  if (
    !lines.some((line) => line.startsWith("Authority=Developer ID Application:")) ||
    !lines.includes(`TeamIdentifier=${team}`)
  ) {
    throw new Error(
      "Deskflow must be signed with a Developer ID Application certificate from APPLE_TEAM_ID.",
    );
  }
  const zip = join(stage, "Deskflow.zip");
  run("/usr/bin/ditto", ["-c", "-k", "--keepParent", app, zip]);
  const result = spawnSync(
    "/usr/bin/xcrun",
    [
      "notarytool",
      "submit",
      zip,
      "--wait",
      "--apple-id",
      appleId,
      "--password",
      password,
      "--team-id",
      team,
      "--output-format",
      "json",
    ],
    { cwd: root, encoding: "utf8" },
  );
  // Never include app-specific passwords in an error's command line.
  let response;
  try {
    response = JSON.parse(result.stdout);
  } catch {
    // Reported below.
  }
  if (result.status !== 0 || response?.status !== "Accepted") {
    throw new Error(
      `Deskflow notarization failed${response?.id ? ` (submission ${response.id})` : ""}. Check credentials or look up the submission with notarytool.`,
    );
  }
  run("/usr/bin/xcrun", ["stapler", "staple", app]);
  run("/usr/bin/xcrun", ["stapler", "validate", app]);
}

signEngine();
runPnpm(
  [
    "tauri",
    "build",
    "--no-binary-patching",
    "--bundles",
    "app",
    ...(tauriArgs.includes("--target") ? [] : ["--target", targetTriple]),
    ...tauriArgs,
    "--config",
    "src-tauri/tauri.release.conf.json",
    "--config",
    JSON.stringify({ bundle: { createUpdaterArtifacts: updater } }),
    "--",
    "--locked",
  ],
  { env },
);
const app = fromRoot("src-tauri/target", targetTriple, "release/bundle/macos/ScreenSwitch.app");
run("/usr/bin/codesign", ["--verify", "--deep", "--strict", app]);
if (notarize) run("/usr/bin/xcrun", ["stapler", "validate", app]);
console.log(`Built ${app}`);
