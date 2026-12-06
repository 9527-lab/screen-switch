// Build the native DDC helpers bundled with the app.
//   macOS:   compiles m1ddc (Apple Silicon) and intel-ddc (Intel) into
//            src-tauri/resources/native/bin/{arm64,x86_64}/. Both helpers are
//            always built so single-architecture and universal bundles share
//            the same resources.
//   Windows: copies the DXVA2 PowerShell bridge to src-tauri/resources/native/.
import { cpSync, mkdirSync } from "node:fs";
import { fromRoot, run } from "../lib/project.mjs";

const native = fromRoot("src-tauri/resources/native");
mkdirSync(native, { recursive: true });

if (process.platform === "win32") {
  cpSync(
    fromRoot("native/windows/monitor.ps1"),
    fromRoot("src-tauri/resources/native/monitor.ps1"),
  );
  console.log("Copied the Windows DXVA2 bridge to src-tauri/resources/native/monitor.ps1");
} else if (process.platform === "darwin") {
  const cache = fromRoot(".native-cache");
  const headers = fromRoot("src-tauri/resources/vendor/m1ddc/headers");
  mkdirSync(cache, { recursive: true });
  const helpers = [
    {
      cpu: "arm64",
      output: "m1ddc",
      flags: ["-fmodules", "-framework", "CoreDisplay"],
      sources: ["i2c.m", "ioregistry.m", "m1ddc.m"].map((name) =>
        fromRoot("src-tauri/resources/vendor/m1ddc/sources", name),
      ),
    },
    {
      cpu: "x86_64",
      output: "intel-ddc",
      flags: ["-fobjc-arc", "-framework", "AppKit"],
      sources: [fromRoot("native/macos/ddc/mac-intel-ddc.m")],
    },
  ];
  for (const helper of helpers) {
    const outDir = fromRoot("src-tauri/resources/native/bin", helper.cpu);
    mkdirSync(outDir, { recursive: true });
    run("clang", [
      ...helper.flags,
      "-target",
      `${helper.cpu}-apple-macosx14.0`,
      `-fmodules-cache-path=${cache}`,
      "-I",
      headers,
      "-framework",
      "Foundation",
      "-framework",
      "IOKit",
      "-framework",
      "CoreGraphics",
      ...helper.sources,
      "-o",
      `${outDir}/${helper.output}`,
    ]);
    console.log(`Built ${helper.output} (${helper.cpu})`);
  }
} else {
  throw new Error("Native DDC helpers are only built on macOS and Windows.");
}
