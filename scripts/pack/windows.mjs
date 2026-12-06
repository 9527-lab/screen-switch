// Build the Windows x64 NSIS installer from prepared resources.
// Usage: node scripts/pack/windows.mjs [--features <list>] [--updater]
// Optional: SCREENSWITCH_WINDOWS_CERTIFICATE_THUMBPRINT=<40 hex digits> signs
// the installer with an Authenticode certificate from the user store.
import { existsSync, readFileSync } from "node:fs";
import { fromRoot, run, runPnpm } from "../lib/project.mjs";

if (process.platform !== "win32") throw new Error("Windows packaging requires Windows x64.");
const flags = process.argv.slice(2);
const updater = flags.includes("--updater");
const tauriArgs = flags.filter((arg) => arg !== "--updater");

const manifestPath = fromRoot("src-tauri/resources/deskflow/manifest.json");
if (
  !existsSync(manifestPath) ||
  JSON.parse(readFileSync(manifestPath, "utf8")).platform !== "win32"
) {
  throw new Error("Prepare the Windows engine first (pnpm prepare:engine).");
}
const thumbprint = process.env.SCREENSWITCH_WINDOWS_CERTIFICATE_THUMBPRINT?.replace(/\s/g, "");
if (thumbprint && !/^[a-f\d]{40}$/i.test(thumbprint))
  throw new Error("Expected a 40-digit Authenticode certificate thumbprint.");

run(process.execPath, [fromRoot("scripts/pack/nsis-toolchain.mjs")]);
const overrides = {
  build: {
    beforeBundleCommand: updater
      ? "node scripts/pack/sign-service.mjs --require-key"
      : "node scripts/pack/sign-service.mjs",
  },
  bundle: { createUpdaterArtifacts: updater },
};
if (thumbprint) {
  overrides.bundle.windows = {
    certificateThumbprint: thumbprint,
    digestAlgorithm: "SHA256",
    timestampUrl: "http://timestamp.digicert.com",
    tsp: true,
  };
}
runPnpm([
  "tauri",
  "build",
  "--no-binary-patching",
  "--bundles",
  "nsis",
  "--target",
  "x86_64-pc-windows-msvc",
  ...tauriArgs,
  "--config",
  "src-tauri/tauri.release.conf.json",
  "--config",
  JSON.stringify(overrides),
  "--",
  "--locked",
]);
const { version } = JSON.parse(readFileSync(fromRoot("src-tauri/tauri.conf.json"), "utf8"));
const installer = fromRoot(
  "src-tauri/target/x86_64-pc-windows-msvc/release/bundle/nsis",
  `ScreenSwitch_${version}_x64-setup.exe`,
);
if (!existsSync(installer)) throw new Error(`Tauri did not produce ${installer}`);
if (thumbprint) {
  run(
    "powershell.exe",
    [
      "-NoProfile",
      "-NonInteractive",
      "-Command",
      'if ((Get-AuthenticodeSignature -LiteralPath $env:SCREENSWITCH_INSTALLER).Status -ne "Valid") { exit 1 }',
    ],
    { env: { ...process.env, SCREENSWITCH_INSTALLER: installer } },
  );
}
console.log(`Built ${installer}`);
