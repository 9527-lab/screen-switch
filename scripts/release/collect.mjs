// Collect a built bundle into versioned release files:
//   ScreenSwitch-<version>-<target>.(zip|-setup.exe)
//   ScreenSwitch-<version>-<target>-deskflow-sources.tar.gz
//   ScreenSwitch-<version>-<target>-SHA256SUMS.txt
// Usage: node scripts/release/collect.mjs <macos-universal|windows-x64> <bundle path> [output directory]
import { execFileSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  writeFileSync,
} from "node:fs";
import { join, resolve } from "node:path";
import { fromRoot, sha256 } from "../lib/project.mjs";

const [target, bundle, output = "release"] = process.argv.slice(2);
const targets = {
  "macos-universal": { platform: "darwin", arch: "universal", name: "macos-universal.zip" },
  "windows-x64": { platform: "win32", arch: "x64", name: "windows-x64-setup.exe" },
};
const info = Object.hasOwn(targets, target) && targets[target];
if (!info || !bundle)
  throw new Error(
    "Usage: node scripts/release/collect.mjs <macos-universal|windows-x64> <bundle path> [output directory]",
  );
const { version } = JSON.parse(readFileSync(fromRoot("src-tauri/tauri.conf.json")));
const resources = fromRoot("src-tauri/resources/deskflow");
const manifest = JSON.parse(readFileSync(join(resources, "manifest.json")));
if (manifest.platform !== info.platform || manifest.arch !== info.arch)
  throw new Error(`Prepared engine ${manifest.platform}/${manifest.arch} does not match ${target}`);
const upstream = `deskflow-${manifest.version}-source.tar.gz`;
if (sha256(join(resources, upstream)) !== manifest.sourceSha256)
  throw new Error("Incorrect Deskflow source checksum");
const sourceArchive = /(?:-source\.tar\.gz|\.tar\.xz)$/;
const sourceEntries = ["manifest.json", "licenses", upstream, "screenswitch-patches"];
for (const file of readdirSync(resources)) {
  if (file !== upstream && sourceArchive.test(file)) sourceEntries.push(file);
}
for (const file of [
  "screenswitch-patches",
  `qtbase-everywhere-src-${manifest.qtVersion}.tar.xz`,
  `openssl-${manifest.opensslVersion}-source.tar.gz`,
]) {
  if (!existsSync(join(resources, file)))
    throw new Error(`Missing corresponding source material: ${file}`);
}
const out = resolve(fromRoot(), output);
mkdirSync(out, { recursive: true });
const prefix = `ScreenSwitch-${version}`;
const binary = `${prefix}-${info.name}`;
if (info.platform === "darwin") {
  const packaged = join(resolve(bundle), "Contents/Resources/resources/deskflow");
  if (
    sha256(join(packaged, "runtime.tar.gz")) !== manifest.archiveSha256 ||
    readdirSync(packaged).some((file) => sourceArchive.test(file))
  )
    throw new Error("App contains an incorrect runtime or unwanted source archives");
  execFileSync("ditto", ["-c", "-k", "--keepParent", resolve(bundle), join(out, binary)], {
    stdio: "inherit",
  });
} else {
  copyFileSync(resolve(bundle), join(out, binary));
}
const sources = `${prefix}-${target}-deskflow-sources.tar.gz`;
execFileSync("tar", ["-czf", join(out, sources), "-C", resources, ...sourceEntries], {
  env: { ...process.env, COPYFILE_DISABLE: "1" },
  stdio: "inherit",
});
writeFileSync(
  join(out, `${prefix}-${target}-SHA256SUMS.txt`),
  [binary, sources].map((file) => `${sha256(join(out, file))}  ${file}\n`).join(""),
);
