// Merge the per-architecture Deskflow cores produced by `pnpm prepare:engine`
// into one universal Deskflow.app. Qt frameworks deployed by macdeployqt are
// already universal, so only the core binary needs to be fat.
import { execFileSync } from 'node:child_process'
import { cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createHash } from 'node:crypto'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { resolve, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const resources = join(root, 'src-tauri/resources/deskflow')
const cache = join(root, '.engine-cache')
const manifestPath = join(resources, 'manifest.json')
if (!existsSync(manifestPath)) throw new Error('Run `pnpm prepare:engine` for arm64 and x64 first.')
const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'))
const shortHash = manifest.patchSha256.slice(0, 16)
const cores = {
  arm64: join(cache, `mac-core-arm64-${shortHash}`, 'deployed-core'),
  x86_64: join(cache, `mac-core-x64-${shortHash}`, 'deployed-core'),
}
for (const [arch, file] of Object.entries(cores))
  if (!existsSync(file)) throw new Error(`Missing ${arch} core: ${file}`)

const staging = join(tmpdir(), 'ddc-universal-engine')
rmSync(staging, { recursive: true, force: true })
mkdirSync(staging, { recursive: true })
execFileSync('tar', ['-xzf', join(resources, 'runtime.tar.gz'), '-C', staging])
const app = join(staging, 'Deskflow.app')
const binary = join(app, 'Contents/MacOS/deskflow-core')
execFileSync('lipo', ['-create', '-output', binary, cores.arm64, cores.x86_64])
execFileSync('codesign', ['--force', '--deep', '--sign', '-', app], { stdio: 'inherit' })
const linked = execFileSync('otool', ['-L', binary], { encoding: 'utf8' })
if (/\n\s*\/(?:opt|Users|usr\/local)\//.test(linked))
  throw new Error(`Core depends on build-machine libraries:\n${linked}`)
for (const arch of ['arm64', 'x86_64'])
  execFileSync(binary, ['--version'], { encoding: 'utf8', env: { ...process.env, ARCHPREFERENCE: arch } })
const runtimeArchive = join(staging, 'runtime.tar.gz')
execFileSync('tar', ['-czf', runtimeArchive, '-C', staging, 'Deskflow.app'], {
  env: { ...process.env, COPYFILE_DISABLE: '1' },
})
cpSync(runtimeArchive, join(resources, 'runtime.tar.gz'))
const nextManifest = {
  ...manifest,
  arch: 'universal',
  sha256: createHash('sha256').update(readFileSync(binary)).digest('hex'),
  archiveSha256: createHash('sha256').update(readFileSync(runtimeArchive)).digest('hex'),
}
writeFileSync(manifestPath, JSON.stringify(nextManifest, null, 2) + '\n')
console.log(
  `Prepared universal Deskflow engine: ${binary} (archive ${nextManifest.archiveSha256.slice(0, 12)}…)`,
)
