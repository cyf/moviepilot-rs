import { copyFileSync, existsSync, linkSync, mkdirSync, readdirSync, renameSync, rmSync, statSync } from 'node:fs'
import { homedir } from 'node:os'
import { dirname, join } from 'node:path'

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
