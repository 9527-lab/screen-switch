// Re-sign the prepared runtime before Tauri seals it into the outer app.
// Signing only the outer .app cannot sign code inside the runtime tarball.
import { execFileSync, spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { chmodSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../', import.meta.url))
const flags = process.argv.slice(2)
const release = flags.includes('--release')
const notarize = flags.includes('--notarize')
const updater = flags.includes('--updater')
const args = flags.filter(arg => !['--release', '--notarize', '--updater'].includes(arg))
const exec = (cmd, args) => execFileSync(cmd, args, { cwd: root, stdio: 'inherit' })
const localIdentity = () => {
  const result = spawnSync('git', ['config', '--local', '--get', 'screenswitch.macos-signing-identity'], { cwd: root, encoding: 'utf8' })
  return result.status === 0 ? result.stdout.trim() : ''
}
const configuredIdentity = process.env.APPLE_SIGNING_IDENTITY?.trim()
const identity = configuredIdentity || localIdentity()
const { APPLE_ID: appleId, APPLE_PASSWORD: password, APPLE_TEAM_ID: team } = process.env
if (process.platform !== 'darwin') throw new Error('macOS packaging requires a Mac.')
if (!identity || identity === '-') {
  throw new Error('Set APPLE_SIGNING_IDENTITY or run `git config --local screenswitch.macos-signing-identity <certificate-fingerprint>`. A stable identity is required so macOS privacy and firewall grants survive updates.')
}
if (notarize && (!release || !appleId || !password || !team)) {
  throw new Error('--notarize requires --release, APPLE_ID, APPLE_PASSWORD, and APPLE_TEAM_ID.')
}
if (!notarize) {
  // Do not let inherited Apple credentials trigger Tauri notarization.
  for (const key of ['APPLE_ID', 'APPLE_PASSWORD', 'APPLE_TEAM_ID', 'APPLE_API_KEY', 'APPLE_API_ISSUER', 'APPLE_API_KEY_PATH']) {
    delete process.env[key]
  }
}
console.log(`Signing ScreenSwitch and bundled Deskflow with stable identity: ${identity}`)

function digest(path) {
  return createHash('sha256').update(readFileSync(path)).digest('hex')
}

function signEngine() {
  const resources = join(root, 'src-tauri/resources/deskflow')
  const manifestPath = join(resources, 'manifest.json')
  const archive = join(resources, 'runtime.tar.gz')
  const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'))
  if (manifest.platform !== 'darwin' || manifest.archiveSha256 !== digest(archive)) {
    throw new Error('Prepare a valid macOS Deskflow runtime before packaging.')
  }
  const stage = mkdtempSync(join(resources, '.sign-runtime-'))
  try {
    exec('/usr/bin/tar', ['-xzf', archive, '-C', stage])
    const app = join(stage, 'Deskflow.app')
    const contents = join(app, 'Contents')
    const binary = join(stage, manifest.binary)
    if (manifest.sha256 !== digest(binary)) throw new Error('Prepared Deskflow executable checksum mismatch.')
    function sign(path) {
      // Use the same stable identity for the app and its nested runtime so
      // TCC and the macOS firewall recognize both across in-app updates.
      exec('/usr/bin/codesign', ['--force', '--sign', identity, '--options', 'runtime',
        notarize ? '--timestamp' : '--timestamp=none', path])
    }
    // macdeployqt lays out Qt as versioned frameworks and Mach-O plug-ins.
    // Sign inside out, never use --deep to replace the signatures.
    const plugins = join(contents, 'PlugIns')
    for (const entry of readdirSync(plugins, { recursive: true, withFileTypes: true })) {
      if (entry.isFile() && entry.name.endsWith('.dylib')) sign(join(entry.parentPath, entry.name))
    }
    const frameworks = join(contents, 'Frameworks')
    for (const entry of readdirSync(frameworks, { withFileTypes: true })) {
      const path = join(frameworks, entry.name)
      if (entry.isDirectory() && entry.name.endsWith('.framework')) {
        for (const version of readdirSync(join(path, 'Versions'), { withFileTypes: true })) {
          if (version.isDirectory()) sign(join(path, 'Versions', version.name))
        }
      } else if (entry.isFile() && entry.name.endsWith('.dylib')) {
        sign(path)
      }
    }
    sign(app)
    exec('/usr/bin/codesign', ['--verify', '--deep', '--strict', app])
    if (notarize) {
      const signature = spawnSync('/usr/bin/codesign', ['-dv', '--verbose=4', app], { encoding: 'utf8' })
      const lines = signature.stderr?.split('\n') ?? []
      if (!lines.some(line => line.startsWith('Authority=Developer ID Application:')) ||
          !lines.includes(`TeamIdentifier=${team}`)) {
        throw new Error('Deskflow must be signed with a Developer ID Application certificate from APPLE_TEAM_ID.')
      }
      // Apple cannot inspect an app hidden inside the final tarball. Notarize
      // and staple Deskflow separately before asking Tauri to notarize ScreenSwitch.
      const zip = join(stage, 'Deskflow.zip')
      exec('/usr/bin/ditto', ['-c', '-k', '--keepParent', app, zip])
      const result = spawnSync('/usr/bin/xcrun', ['notarytool', 'submit', zip, '--wait',
        '--apple-id', appleId, '--password', password, '--team-id', team, '--output-format', 'json'],
      { cwd: root, encoding: 'utf8' })
      // Do not include app-specific passwords in an exec error's command line.
      let response
      try { response = JSON.parse(result.stdout) } catch { /* see failure below */ }
      if (result.status !== 0 || response?.status !== 'Accepted') {
        throw new Error(`Deskflow notarization failed${response?.id ? ` (submission ${response.id})` : ''}. Check credentials or look up the submission with notarytool.`)
      }
      exec('/usr/bin/xcrun', ['stapler', 'staple', app])
      exec('/usr/bin/xcrun', ['stapler', 'validate', app])
    }
    const output = join(stage, 'runtime.tar.gz')
    // Keep Apple metadata (including the notarization ticket).
    exec('/usr/bin/tar', ['-czf', output, '-C', stage, 'Deskflow.app'])
    const nextManifest = join(stage, 'manifest.json')
    writeFileSync(nextManifest, JSON.stringify({ ...manifest, sha256: digest(binary), archiveSha256: digest(output) }, null, 2) + '\n')
    renameSync(output, archive)
    renameSync(nextManifest, manifestPath)
  } finally {
    rmSync(stage, { recursive: true, force: true })
  }
}

signEngine()
process.env.APPLE_SIGNING_IDENTITY = identity
const pnpmEntry = process.env.npm_execpath
const pnpmArgs = ['build:tauri', '--bundles', 'app', ...args,
  '--config', JSON.stringify({ bundle: { createUpdaterArtifacts: updater } })]
if (pnpmEntry && !/\.exe$/i.test(pnpmEntry)) {
  const shimDir = mkdtempSync(join(tmpdir(), 'screenswitch-pnpm-'))
  try {
    const shim = join(shimDir, 'pnpm')
    writeFileSync(shim, `#!/bin/sh\nexec "${process.execPath}" "${pnpmEntry}" "$@"\n`)
    chmodSync(shim, 0o755)
    process.env.PATH = `${shimDir}:${process.env.PATH ?? ''}`
    exec(process.execPath, [pnpmEntry, ...pnpmArgs])
  } finally {
    rmSync(shimDir, { recursive: true, force: true })
  }
} else {
  exec(pnpmEntry || 'pnpm', pnpmArgs)
}
if (release) {
  // The published Mac artifact is always universal.
  const app = join(root, 'src-tauri/target/universal-apple-darwin/release/bundle/macos/ScreenSwitch.app')
  exec('/usr/bin/codesign', ['--verify', '--deep', '--strict', app])
  if (notarize) exec('/usr/bin/xcrun', ['stapler', 'validate', app])
}
