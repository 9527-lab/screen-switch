// Merge the per-architecture Deskflow cores produced by
// `node scripts/engine/prepare.mjs --arch arm64|x64` into one universal
// Deskflow.app. The Qt frameworks deployed by macdeployqt are already
// universal, so only the core binary needs to be fat.
import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fromRoot, sha256 } from "../lib/project.mjs";

const resources = fromRoot("src-tauri/resources/deskflow");
const manifestPath = join(resources, "manifest.json");
if (!existsSync(manifestPath))
  throw new Error("Prepare the arm64 and x64 engines first (pnpm prepare:engine:universal).");
const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
const shortHash = manifest.patchSha256.slice(0, 16);
const cores = {
  arm64: fromRoot(".engine-cache", `mac-core-arm64-${shortHash}`, "deployed-core"),
  x86_64: fromRoot(".engine-cache", `mac-core-x64-${shortHash}`, "deployed-core"),
};
for (const [arch, file] of Object.entries(cores))
  if (!existsSync(file)) throw new Error(`Missing ${arch} core: ${file}`);

const staging = mkdtempSync(join(tmpdir(), "screenswitch-universal-engine-"));
try {
  execFileSync("tar", ["-xzf", join(resources, "runtime.tar.gz"), "-C", staging]);
  const app = join(staging, "Deskflow.app");
  const binary = join(app, "Contents/MacOS/deskflow-core");
  execFileSync("lipo", ["-create", "-output", binary, cores.arm64, cores.x86_64]);
  execFileSync("codesign", ["--force", "--deep", "--sign", "-", app], { stdio: "inherit" });
  const linked = execFileSync("otool", ["-L", binary], { encoding: "utf8" });
  if (/\n\s*\/(?:opt|Users|usr\/local)\//.test(linked))
    throw new Error(`Core depends on build-machine libraries:\n${linked}`);
  for (const arch of ["arm64", "x86_64"])
    execFileSync(binary, ["--version"], {
      encoding: "utf8",
      env: { ...process.env, ARCHPREFERENCE: arch },
    });
  const runtimeArchive = join(staging, "runtime.tar.gz");
  execFileSync("tar", ["-czf", runtimeArchive, "-C", staging, "Deskflow.app"], {
    env: { ...process.env, COPYFILE_DISABLE: "1" },
  });
  cpSync(runtimeArchive, join(resources, "runtime.tar.gz"));
  const nextManifest = {
    ...manifest,
    arch: "universal",
    sha256: sha256(binary),
    archiveSha256: sha256(runtimeArchive),
  };
  writeFileSync(manifestPath, JSON.stringify(nextManifest, null, 2) + "\n");
  console.log(
    `Prepared universal Deskflow engine (archive ${nextManifest.archiveSha256.slice(0, 12)}…)`,
  );
} finally {
  rmSync(staging, { recursive: true, force: true });
}
