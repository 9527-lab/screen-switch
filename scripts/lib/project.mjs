// Shared helpers for build and release scripts. Keep this module free of side
// effects so any script (and the tests) can import it.
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

/** Absolute path of the repository root, with a trailing separator. */
export const root = fileURLToPath(new URL("../../", import.meta.url));

/** Resolve a repository-relative path. */
export const fromRoot = (...parts) => join(root, ...parts);

export function sha256(file) {
  return createHash("sha256").update(readFileSync(file)).digest("hex");
}

/** Hash the concatenated contents of repository-relative files. */
export function sha256Files(files) {
  return createHash("sha256")
    .update(Buffer.concat(files.map((file) => readFileSync(fromRoot(file)))))
    .digest("hex");
}

/** Read `--name value` from argv, or return the fallback. */
export function argValue(name, fallback) {
  const at = process.argv.indexOf(name);
  return at < 0 ? fallback : process.argv[at + 1];
}

/** Run a command from the repository root and inherit its output. */
export function run(command, args, options = {}) {
  return execFileSync(command, args, {
    cwd: root,
    stdio: "inherit",
    windowsHide: true,
    ...options,
  });
}

/**
 * Run a package script with the same pnpm that started this process.
 *
 * Tauri's `beforeBuildCommand` calls `pnpm` from PATH. When the parent was
 * started through Corepack (`corepack pnpm ...`), a different global pnpm may
 * be first on PATH, so on macOS a temporary shim pins nested calls to the
 * same entry.
 */
export function runPnpm(args, { env = process.env, capture = false, quiet = false } = {}) {
  const entry = process.env.npm_execpath;
  if (!entry) throw new Error("Run this script through pnpm (for example `pnpm release ...`).");
  const stdio = [
    capture || quiet ? "ignore" : "inherit",
    capture ? "pipe" : quiet ? "ignore" : "inherit",
    quiet ? "ignore" : "inherit",
  ];
  const spawn = (command, commandArgs, spawnEnv) => {
    const result = spawnSync(command, commandArgs, {
      cwd: root,
      env: spawnEnv,
      stdio,
      encoding: "utf8",
      windowsHide: true,
    });
    if (result.error || result.status !== 0) {
      throw new Error(
        `pnpm ${args[0] ?? ""} failed (${result.error?.code ?? result.status ?? result.signal}).`,
      );
    }
    return result.stdout ?? "";
  };
  if (/\.(?:exe|cmd)$/i.test(entry)) return spawn(entry, args, env);
  if (process.platform === "win32") return spawn(process.execPath, [entry, ...args], env);
  const shimDir = mkdtempSync(join(tmpdir(), "screenswitch-pnpm-"));
  try {
    const shim = join(shimDir, "pnpm");
    writeFileSync(shim, `#!/bin/sh\nexec "${process.execPath}" "${entry}" "$@"\n`);
    chmodSync(shim, 0o755);
    return spawn(process.execPath, [entry, ...args], {
      ...env,
      PATH: `${shimDir}:${env.PATH ?? ""}`,
    });
  } finally {
    rmSync(shimDir, { recursive: true, force: true });
  }
}
