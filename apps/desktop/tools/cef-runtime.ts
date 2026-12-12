import {
  copyFileSync,
  cpSync,
  existsSync,
  linkSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
} from 'node:fs'
import { homedir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

export function setCefCachePath() {
  if (process.env.CEF_PATH) return
  const cache =
    process.platform === 'win32'
      ? process.env.LOCALAPPDATA
      : process.platform === 'darwin'
        ? join(homedir(), 'Library', 'Caches')
        : process.env.XDG_CACHE_HOME || join(homedir(), '.cache')
  if (cache) process.env.CEF_PATH = join(cache, 'tauri-cef')
}

// The CEF build script resolves the cached distribution as
// <CEF_PATH>/<build metadata>/cef_<os>_<arch>; macOS keeps the framework there
// and leaves staging to the build tooling.
function cefBuildVersion(): string | undefined {
  try {
    const lock = readFileSync(fileURLToPath(new URL('../../../Cargo.lock', import.meta.url)), 'utf8')
    const match = /\[\[package\]\]\r?\nname = "cef-dll-sys"\r?\nversion = "([^"]+)"/.exec(lock)
    return match?.[1].split('+').at(-1)
  } catch {
    return undefined
  }
}

function macOSArch(target?: string): string {
  // The download cache uses Rust target architecture names: cef_macos_aarch64,
  // not the archive's "arm64" spelling.
  if (target?.includes('aarch64')) return 'aarch64'
  if (target?.includes('x86_64')) return 'x86_64'
  return process.arch === 'arm64' ? 'aarch64' : 'x86_64'
}

export function cefFrameworkPath(target?: string): string | undefined {
  const cache = process.env.CEF_PATH
  const version = cefBuildVersion()
  if (!cache || !version) return undefined
  const framework = join(cache, version, `cef_macos_${macOSArch(target)}`, 'Chromium Embedded Framework.framework')
  return existsSync(join(framework, 'Chromium Embedded Framework')) ? framework : undefined
}

// Loaders resolve macOS CEF from <executable>/../Frameworks (or the bundle's
// Contents/Frameworks), so stage a sibling copy for unbundled builds.
export function stageCefFramework(artifacts: string, target?: string) {
  const source = cefFrameworkPath(target)
  if (!source) return
  const destination = join(dirname(artifacts), 'Frameworks', 'Chromium Embedded Framework.framework')
  rmSync(destination, { recursive: true, force: true })
  mkdirSync(dirname(destination), { recursive: true })
  cpSync(source, destination, { recursive: true, verbatimSymlinks: true })
}

export function stageCefRuntime(artifacts: string, build: string, library: string) {
  const source = join(build, 'build')
  if (!existsSync(join(source, library))) return

  function stage(relative: string) {
    const from = join(source, relative)
    const to = join(artifacts, relative)
    const current = statSync(to, { throwIfNoEntry: false })
    const next = statSync(from)
    if (current?.dev === next.dev && current.ino === next.ino) return
    mkdirSync(dirname(to), { recursive: true })
    const pending = `${to}.${process.pid}.tmp`
    try {
      try {
        linkSync(from, pending)
      } catch (error) {
        const code = (error as NodeJS.ErrnoException).code
        if (!['EXDEV', 'EPERM', 'ENOTSUP', 'EACCES'].includes(code ?? '')) throw error
        copyFileSync(from, pending)
      }
      renameSync(pending, to)
    } finally {
      rmSync(pending, { force: true })
    }
  }
  for (const entry of readdirSync(source, { withFileTypes: true })) {
    if (entry.isFile() && /\.(dll|so(?:\.\d+)*|pak|dat|bin)$|^vk_swiftshader_icd\.json$/.test(entry.name))
      stage(entry.name)
  }
  for (const entry of readdirSync(join(source, 'locales'), { withFileTypes: true })) {
    if (entry.isFile() && entry.name.endsWith('.pak')) stage(join('locales', entry.name))
  }
}
