// Sign the built Windows binary and bundled Deskflow archive digests so an
// already-authorized ScreenSwitchInputService can verify and self-upgrade.
// Usage: node scripts/pack/sign-service.mjs [--require-key]
import { spawnSync } from "node:child_process";
import {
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
import { fromRoot, root, runPnpm, sha256 } from "../lib/project.mjs";

const requireKey = process.argv.includes("--require-key");
const trustPath = fromRoot("src-tauri/resources/native/windows-service-trust.json");
rmSync(trustPath, { force: true });

const targetRoot = process.env.CARGO_TARGET_DIR || fromRoot("src-tauri/target");
const exePath = join(targetRoot, "x86_64-pc-windows-msvc", "release", "ScreenSwitch.exe");
const manifestPath = fromRoot("src-tauri/resources/deskflow/manifest.json");
const archivePath = fromRoot("src-tauri/resources/deskflow/runtime.tar.gz");

if (!existsSync(exePath)) throw new Error(`Built Windows binary not found: ${exePath}`);
if (!existsSync(manifestPath) || !existsSync(archivePath)) {
  throw new Error("Prepared Windows Deskflow resources not found.");
}

const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
const serviceExeSha256 = sha256(exePath);
const deskflowArchiveSha256 = sha256(archivePath);
if (deskflowArchiveSha256 !== manifest.archive_sha256) {
  throw new Error("Deskflow archive checksum does not match manifest.json.");
}

function isInlineKey(value) {
  if (!value) return false;
  if (value.startsWith("untrusted comment: ")) return true;
  if (!/^[A-Za-z0-9+/]+={0,2}$/.test(value)) return false;
  return Buffer.from(value, "base64")
    .toString("utf8")
    .startsWith("untrusted comment: minisign encrypted secret key");
}

function resolveSigningMaterial() {
  const defaultKey = join(homedir(), ".screenswitch-updater", "ScreenSwitch.key");
  const defaultPassword = join(homedir(), ".screenswitch-updater", "password");
  const envKey =
    process.env.TAURI_SIGNING_PRIVATE_KEY_PATH || process.env.TAURI_SIGNING_PRIVATE_KEY;
  let password = process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD;
  if (password === undefined && !envKey && existsSync(defaultPassword)) {
    if (process.platform !== "win32" && statSync(defaultPassword).mode & 0o077) {
      throw new Error("Restrict the updater password file to your user (chmod 600).");
    }
    password = readFileSync(defaultPassword, "utf8").replace(/\r?\n$/, "");
  }

  let key = envKey || defaultKey;
  if (!key || !password) return null;

  if (!isInlineKey(key)) {
    const candidate = resolve(root, key);
    if (!existsSync(candidate)) {
      if (!envKey) return null;
      throw new Error("Configured Tauri signing private key file does not exist.");
    }
    key = realpathSync(candidate);
    if (!statSync(key).isFile() || !statSync(key).size) {
      throw new Error("The updater key is not a readable private-key file.");
    }
    const rel = relative(realpathSync(root), key);
    if (!isAbsolute(rel) && !/^\.\.(?:[\\/]|$)/.test(rel)) {
      throw new Error("Keep the private key outside the Git checkout.");
    }
    if (process.platform !== "win32" && statSync(key).mode & 0o077) {
      throw new Error("Restrict the updater private key to your user (chmod 600).");
    }
  }
  return { key, password };
}

function signPayload(payloadPath, material) {
  const env = { ...process.env };
  for (const name of [
    "TAURI_SIGNING_PRIVATE_KEY",
    "TAURI_SIGNING_PRIVATE_KEY_PATH",
    "TAURI_SIGNING_PRIVATE_KEY_PASSWORD",
    "TAURI_PRIVATE_KEY",
    "TAURI_PRIVATE_KEY_PATH",
    "TAURI_PRIVATE_KEY_PASSWORD",
  ]) {
    delete env[name];
  }
  env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD = material.password;
  env[isInlineKey(material.key) ? "TAURI_SIGNING_PRIVATE_KEY" : "TAURI_SIGNING_PRIVATE_KEY_PATH"] =
    material.key;

  if (process.env.npm_execpath) {
    runPnpm(["tauri", "signer", "sign", payloadPath], { env, quiet: true });
    return;
  }
  const cmd = process.platform === "win32" ? "pnpm.cmd" : "pnpm";
  const result = spawnSync(cmd, ["tauri", "signer", "sign", payloadPath], {
    cwd: root,
    env,
    stdio: ["ignore", "ignore", "inherit"],
    windowsHide: true,
    shell: process.platform === "win32",
  });
  if (result.error || result.status !== 0) {
    throw new Error(
      `pnpm tauri signer sign failed (${result.error?.code ?? result.status ?? result.signal}).`,
    );
  }
}

const material = resolveSigningMaterial();
if (!material) {
  if (requireKey) {
    throw new Error("Windows service trust signing requires the ScreenSwitch updater private key.");
  }
  console.log("Skipping Windows service trust signing (no local updater key configured).");
  process.exit(0);
}

const scratch = mkdtempSync(join(tmpdir(), "screenswitch-svc-sign-"));
try {
  const payloadPath = join(scratch, "windows-service-trust.txt");
  const payload = `screenswitch-windows-service-v1\nexe:${serviceExeSha256}\narchive:${deskflowArchiveSha256}\n`;
  writeFileSync(payloadPath, payload);
  signPayload(payloadPath, material);

  const rawSig = readFileSync(`${payloadPath}.sig`, "utf8").trim();
  const signature = rawSig.startsWith("untrusted comment: ")
    ? rawSig
    : Buffer.from(rawSig, "base64").toString("utf8").trim();
  const lines = signature.split(/\r?\n/);
  if (lines.length !== 4 || !lines[0].startsWith("untrusted comment: ")) {
    throw new Error("Unexpected Minisign signature format from tauri signer sign.");
  }

  mkdirSync(fromRoot("src-tauri/resources/native"), { recursive: true });
  writeFileSync(
    trustPath,
    JSON.stringify(
      {
        version: 1,
        serviceExeSha256,
        deskflowArchiveSha256,
        signature: `${signature}\n`,
      },
      null,
      2,
    ) + "\n",
  );
  console.log("Signed Windows elevated service trust manifest.");
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
