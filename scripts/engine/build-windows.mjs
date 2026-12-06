// Build the patched Deskflow core for Windows x64 with MSVC, a static OpenSSL
// and the app-local Qt runtime. Called by scripts/engine/prepare.mjs.
import { execFileSync } from "node:child_process";
import { copyFileSync, cpSync, existsSync, mkdirSync, writeFileSync } from "node:fs";
import { delimiter, join, resolve } from "node:path";
import { PATCH_INPUTS, patchEngine } from "./patch.mjs";
import { downloadVerified } from "../lib/download.mjs";
import { fromRoot, sha256Files } from "../lib/project.mjs";

export function buildWindowsCore({ cache, source, sourceRevision, target, tar }) {
  if (process.platform !== "win32")
    throw new Error("Windows engine preparation requires a Windows build host");
  const qtVersion = "6.8.3";
  const qtPrefix = resolve(
    process.env.SCREENSWITCH_QT_WIN ?? join(cache, "qt", qtVersion, "msvc2022_64"),
  );
  const qtBin = join(qtPrefix, "bin");
  const deploy = join(qtBin, "windeployqt.exe");
  if (!existsSync(deploy))
    throw new Error(
      `Install Qt ${qtVersion} for MSVC x64 and set SCREENSWITCH_QT_WIN to its SDK directory`,
    );
  const env = { ...process.env, PATH: `${qtBin}${delimiter}${process.env.PATH}` };
  if (process.env.SCREENSWITCH_JOM) env.CL = `${env.CL ?? ""} /FS`;
  const run = (command, args, cwd) =>
    execFileSync(command, args, { env, cwd, stdio: "inherit", windowsHide: true });
  const download = (name, url, sha256) => downloadVerified({ cache, name, url, sha256 });
  const opensslVersion = "3.5.9";
  const opensslArchive = download(
    `openssl-${opensslVersion}.tar.gz`,
    `https://github.com/openssl/openssl/releases/download/openssl-${opensslVersion}/openssl-${opensslVersion}.tar.gz`,
    "603f5602e2eef00d77fbd429d34dcd5822bb301757a1bc9cdb24c670f1eb859a",
  );
  const sslRoot = join(cache, `win-ssl-${opensslVersion}`);
  const sslSource = join(sslRoot, `openssl-${opensslVersion}`);
  const sslPrefix = join(sslRoot, "install");
  if (!existsSync(join(sslPrefix, ".complete"))) {
    mkdirSync(sslRoot, { recursive: true });
    if (!existsSync(join(sslSource, "Configure")))
      run(tar, ["-xzf", opensslArchive, "-C", sslRoot]);
    const perl = process.env.SCREENSWITCH_PERL ?? "perl.exe";
    run(
      perl,
      ["Configure", "VC-WIN64A", "no-shared", "no-asm", "no-tests", `--prefix=${sslPrefix}`],
      sslSource,
    );
    if (process.env.SCREENSWITCH_JOM)
      run(process.env.SCREENSWITCH_JOM, ["/J", "8", "_build_sw"], sslSource);
    else run("nmake.exe", ["/nologo", "build_sw"], sslSource);
    run("nmake.exe", ["/nologo", "install_sw"], sslSource);
    writeFileSync(join(sslPrefix, ".complete"), opensslVersion);
  }
  const recipe = [...PATCH_INPUTS, "scripts/engine/build-windows.mjs"];
  const patchSha256 = sha256Files(recipe);
  const patchedRoot = join(
    cache,
    `win-core-${sourceRevision.slice(0, 8)}-${patchSha256.slice(0, 12)}`,
  );
  const tree = join(patchedRoot, `deskflow-${sourceRevision}`);
  if (!existsSync(join(patchedRoot, ".patched"))) {
    mkdirSync(patchedRoot, { recursive: true });
    // The GUI-only icon aliases are symlinks, which normal Windows users
    // cannot extract. The core target only uses the standalone app icon.
    run(tar, [
      "--exclude",
      "*/src/apps/res/icons/deskflow-*/actions/*@?x",
      "--exclude",
      "*/src/apps/res/icons/deskflow-*/actions/32/dialog-ok.svg",
      "-xzf",
      source,
      "-C",
      patchedRoot,
    ]);
    patchEngine(tree);
    writeFileSync(join(patchedRoot, ".patched"), patchSha256);
  }
  const build = join(patchedRoot, "build");
  run("cmake.exe", [
    "-S",
    tree,
    "-B",
    build,
    "-G",
    "Ninja",
    "-DCMAKE_BUILD_TYPE=Release",
    "-DBUILD_TESTS=OFF",
    "-DBUILD_INSTALLER=OFF",
    `-DCMAKE_PREFIX_PATH=${qtPrefix}`,
    `-DOPENSSL_ROOT_DIR=${sslPrefix}`,
    "-DOPENSSL_USE_STATIC_LIBS=TRUE",
  ]);
  run("cmake.exe", ["--build", build, "--target", "deskflow-core", "--parallel", "6"]);
  const runtime = join(target, "runtime");
  mkdirSync(runtime, { recursive: true });
  const core = join(runtime, "deskflow-core.exe");
  copyFileSync(join(build, "bin", "deskflow-core.exe"), core);
  // Ship only the Qt Base runtime, including its Windows platform plugin.
  run(deploy, [
    "--release",
    "--no-translations",
    "--no-opengl-sw",
    "--no-system-d3d-compiler",
    "--no-system-dxc-compiler",
    "--no-compiler-runtime",
    "--skip-plugin-types",
    "generic,iconengines,imageformats,networkinformation,styles,tls",
    core,
  ]);
  // windeployqt copies the VC redistributable installer by default; it would
  // not be run by ScreenSwitch. Deploy the supported app-local DLLs instead.
  const redist = process.env.VCToolsRedistDir;
  if (!redist)
    throw new Error(
      "Open an x64 Visual Studio Developer PowerShell with the MSVC redistributable installed",
    );
  cpSync(join(redist, "x64", "Microsoft.VC143.CRT"), runtime, { recursive: true });
  run(core, ["--version"]);

  const patches = join(target, "screenswitch-patches");
  mkdirSync(patches, { recursive: true });
  for (const file of [
    ...recipe,
    "scripts/engine/prepare.mjs",
    "scripts/lib/download.mjs",
    "scripts/lib/project.mjs",
  ])
    copyFileSync(fromRoot(file), join(patches, file.split("/").pop()));
  const qtSourceName = `qtbase-everywhere-src-${qtVersion}`;
  const qtSource = download(
    `${qtSourceName}.tar.xz`,
    `https://download.qt.io/archive/qt/6.8/${qtVersion}/submodules/${qtSourceName}.tar.xz`,
    "56001b905601bb9023d399f3ba780d7fa940f3e4861e496a7c490331f49e0b80",
  );
  // Windows inbox tar may require an external xz.exe; CMake ships xz support.
  run("cmake.exe", ["-E", "tar", "xf", qtSource, "--", `${qtSourceName}/LICENSES`], patchedRoot);
  cpSync(join(patchedRoot, qtSourceName, "LICENSES"), join(target, "licenses", "qtbase"), {
    recursive: true,
  });
  copyFileSync(join(sslSource, "LICENSE.txt"), join(target, "licenses", "OPENSSL-LICENSE.txt"));
  copyFileSync(opensslArchive, join(target, `openssl-${opensslVersion}-source.tar.gz`));
  copyFileSync(qtSource, join(target, `${qtSourceName}.tar.xz`));
  return { patchSha256, qtVersion, opensslVersion };
}
