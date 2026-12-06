// Prepare the bundled Deskflow engine and the native DDC helpers for the
// current platform. Run on the target operating system:
//   macOS:   node scripts/engine/prepare.mjs --arch arm64|x64
//   Windows: node scripts/engine/prepare.mjs
// Output: src-tauri/resources/deskflow/ and src-tauri/resources/native/.
import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { buildMacCore } from "./build-macos.mjs";
import { buildWindowsCore } from "./build-windows.mjs";
import { downloadVerified } from "../lib/download.mjs";
import { macArchitecture, verifyMacArchitecture } from "../lib/macos-arch.mjs";
import { argValue, fromRoot, run, sha256 } from "../lib/project.mjs";

const DESKFLOW_VERSION = "1.27.0";
const DESKFLOW_REVISION = "081f6478e654a112168879e67a41ce7d7e4ae3af";
const DESKFLOW_SOURCE_SHA256 = "d2a7b6686deda74095f5a8fe88826d4cdd5554f5e0a5362eec3e654098aa4191";

const platform = process.platform;
if (platform !== "darwin" && platform !== "win32") {
  throw new Error("The engine can only be prepared on macOS or Windows.");
}
const arch = platform === "darwin" ? macArchitecture(argValue("--arch", process.arch)).arch : "x64";
if (platform === "win32" && process.arch !== "x64") {
  throw new Error("The Windows engine must be prepared on an x64 host.");
}

const cache = fromRoot(".engine-cache");
const target = fromRoot("src-tauri/resources/deskflow");
const tar = platform === "win32" ? join(process.env.SystemRoot, "System32", "tar.exe") : "tar";
mkdirSync(cache, { recursive: true });

const source = downloadVerified({
  cache,
  name: `deskflow-${DESKFLOW_VERSION}-source.tar.gz`,
  url: `https://codeload.github.com/deskflow/deskflow/tar.gz/${DESKFLOW_REVISION}`,
  sha256: DESKFLOW_SOURCE_SHA256,
});

const staging = mkdtempSync(join(tmpdir(), "screenswitch-engine-"));
try {
  rmSync(target, { recursive: true, force: true });
  mkdirSync(target, { recursive: true });
  const build = { cache, source, sourceRevision: DESKFLOW_REVISION, target, arch, tar };
  const patched = platform === "darwin" ? buildMacCore(build) : buildWindowsCore(build);
  if (platform === "darwin") {
    const nativeFiles = verifyMacArchitecture(join(target, "Deskflow.app"), arch);
    console.log(`Verified ${nativeFiles} native engine files for macOS/${arch}`);
  }

  const binaryName = platform === "darwin" ? "deskflow-core" : "deskflow-core.exe";
  const findBinary = (directory, prefix = "") => {
    for (const entry of readdirSync(directory, { withFileTypes: true })) {
      const relative = join(prefix, entry.name);
      if (entry.isFile() && entry.name === binaryName) return relative.replaceAll("\\", "/");
      if (entry.isDirectory()) {
        const found = findBinary(join(directory, entry.name), relative);
        if (found) return found;
      }
    }
  };
  const binary = findBinary(target);
  if (!binary) throw new Error("The engine build produced no deskflow-core");
  const binarySha256 = sha256(join(target, binary));

  // One archive preserves Qt framework symlinks through Tauri resource copying.
  const runtimeFolder = platform === "darwin" ? "Deskflow.app" : "runtime";
  const runtimeArchive = join(target, "runtime.tar.gz");
  execFileSync(tar, ["-czf", runtimeArchive, "-C", target, runtimeFolder], {
    // BSD tar otherwise writes AppleDouble ._* entries. Rust tar extracts
    // those as real files, invalidating the signed Qt framework resource seal.
    env: { ...process.env, COPYFILE_DISABLE: "1" },
  });
  rmSync(join(target, runtimeFolder), { recursive: true, force: true });

  // Ship the upstream source and its notices beside the runtime.
  mkdirSync(join(target, "licenses"), { recursive: true });
  cpSync(source, join(target, `deskflow-${DESKFLOW_VERSION}-source.tar.gz`));
  const sourceRoot = `deskflow-${DESKFLOW_REVISION}`;
  // Extract only the notices; the full tree contains symlinks that an
  // ordinary Windows user cannot create.
  execFileSync(tar, [
    "-xzf",
    source,
    "-C",
    staging,
    `${sourceRoot}/LICENSE`,
    `${sourceRoot}/LICENSES`,
  ]);
  cpSync(join(staging, sourceRoot, "LICENSES"), join(target, "licenses"), { recursive: true });
  cpSync(join(staging, sourceRoot, "LICENSE"), join(target, "licenses/DESKFLOW-LICENSE"));

  const manifest = {
    version: DESKFLOW_VERSION,
    platform,
    arch,
    binary,
    sha256: binarySha256,
    archiveSha256: sha256(runtimeArchive),
    sourceRevision: DESKFLOW_REVISION,
    sourceSha256: sha256(source),
    inputRoute: true,
    patchSha256: patched.patchSha256,
    qtVersion: patched.qtVersion,
    opensslVersion: patched.opensslVersion,
  };
  writeFileSync(join(target, "manifest.json"), JSON.stringify(manifest, null, 2) + "\n");

  run(process.execPath, [fromRoot("scripts/native/build.mjs")]);
  console.log(`Prepared Deskflow ${DESKFLOW_VERSION} for ${platform}/${arch}: ${target}`);
} finally {
  rmSync(staging, { recursive: true, force: true });
}
