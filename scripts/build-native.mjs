import { execFileSync } from 'node:child_process'
import { cpSync, mkdirSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')

// Windows ships a self-contained DXVA2 PowerShell bridge; nothing to compile.
if (process.platform === 'win32') {
  const dest = resolve(root, 'src-tauri/resources/native')
  mkdirSync(dest, { recursive: true })
  cpSync(resolve(root, 'native/windows/monitor.ps1'), resolve(dest, 'monitor.ps1'))
  console.log('Windows 使用随附的 DXVA2 PowerShell 桥，已复制到 resources。')
  process.exit(0)
}

if (process.platform !== 'darwin') {
  console.log('当前系统无需编译原生 DDC 桥。')
  process.exit(0)
}

const vendor = resolve(root, 'src-tauri/resources/vendor')
const cache = resolve(root, '.native-cache')
mkdirSync(cache, { recursive: true })

function normalizeCpu(arch) {
  if (arch === 'arm64' || arch === 'aarch64') return 'arm64'
  if (arch === 'x64' || arch === 'x86_64') return 'x86_64'
  throw new Error(`Unsupported macOS architecture: ${arch}`)
}

function buildMac(cpu) {
  const outDir = resolve(root, 'src-tauri/resources/native/bin', cpu === 'arm64' ? 'arm64' : 'x86_64')
  mkdirSync(outDir, { recursive: true })
  const target = `${cpu}-apple-macosx14.0`

  if (cpu === 'arm64') {
    execFileSync(
      'clang',
      [
        '-fmodules',
        '-target',
        target,
        `-fmodules-cache-path=${cache}`,
        '-I',
        resolve(vendor, 'm1ddc/headers'),
        '-framework',
        'CoreDisplay',
        '-framework',
        'Foundation',
        '-framework',
        'IOKit',
        '-framework',
        'CoreGraphics',
        resolve(vendor, 'm1ddc/sources/i2c.m'),
        resolve(vendor, 'm1ddc/sources/ioregistry.m'),
        resolve(vendor, 'm1ddc/sources/m1ddc.m'),
        '-o',
        resolve(outDir, 'm1ddc'),
      ],
      { stdio: 'inherit' },
    )
    console.log('已编译 Apple Silicon 显示器桥：m1ddc (arm64)')
  } else {
    execFileSync(
      'clang',
      [
        '-fobjc-arc',
        '-target',
        target,
        `-fmodules-cache-path=${cache}`,
        '-I',
        resolve(vendor, 'm1ddc/headers'),
        '-framework',
        'AppKit',
        '-framework',
        'Foundation',
        '-framework',
        'IOKit',
        '-framework',
        'CoreGraphics',
        resolve(root, 'native/macos/ddc/mac-intel-ddc.m'),
        '-o',
        resolve(outDir, 'intel-ddc'),
      ],
      { stdio: 'inherit' },
    )
    console.log('已编译 Intel 显示器桥：intel-ddc (x86_64)')
  }
}

const at = process.argv.indexOf('--arch')
if (at >= 0) {
  buildMac(normalizeCpu(process.argv[at + 1]))
} else {
  // Produce both Apple Silicon and Intel helpers so a single (or universal)
  // macOS build carries everything needed for either chip.
  buildMac('arm64')
  buildMac('x86_64')
}
