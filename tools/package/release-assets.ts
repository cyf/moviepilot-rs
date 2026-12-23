import { execFileSync } from 'node:child_process'
import { appendFileSync } from 'node:fs'

interface Release {
  id: number
  tag_name: string
  draft: boolean
  prerelease: boolean
  published_at: string | null
  immutable: boolean
}

const beta = /^v(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)-beta(?:\.(?:0|[1-9]\d*))?$/
const fields = '{id,tag_name,draft,prerelease,published_at,immutable}'

export function retention(releases: Release[], trigger?: string) {
  const published = releases.filter(
    (release): release is Release & { published_at: string } =>
      release.draft === false &&
      release.prerelease === true &&
      beta.test(release.tag_name) &&
      release.published_at !== null &&
      Number.isFinite(Date.parse(release.published_at)),
  )
  if (trigger && !published.some((release) => release.tag_name === trigger)) return null
  const unique = [...new Map(published.map((release) => [release.id, release])).values()]
  unique.sort((a, b) => Date.parse(b.published_at) - Date.parse(a.published_at) || b.id - a.id)
  return { keep: unique.slice(0, 5), prune: unique.slice(5).filter((release) => release.immutable === false) }
}

function github(...args: string[]) {
  return execFileSync('gh', ['api', ...args], { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 })
}

function report(message: string) {
  console.log(message)
  if (import.meta.main && process.env.GITHUB_STEP_SUMMARY)
    appendFileSync(process.env.GITHUB_STEP_SUMMARY, message + '\n\n')
}

export function clean(repository: string, preview: boolean, trigger?: string, api = github) {
  function list<T>(path: string, select: string): T[] {
    return api('--paginate', path, '--jq', `.[] | ${select}`)
      .split('\n')
      .filter(Boolean)
      .map((line) => JSON.parse(line) as T)
  }
  const base = `repos/${repository}/releases`
  const plan = retention(list<Release>(`${base}?per_page=100`, fields), trigger)
  if (!plan) return report('No published Beta matches the package run.')
  report(`Retained Beta releases: ${plan.keep.map((release) => release.tag_name).join(', ') || 'none'}`)
  let total = 0
  for (const release of plan.prune) {
    const path = `${base}/${release.id}`
    // Gather every page before deleting so changes cannot shift assets between pages.
    const ids = list<number>(`${path}/assets?per_page=100`, '.id')
    if (!ids.length) continue
    if (!preview) {
      const current: Release = JSON.parse(api(path, '--jq', fields))
      if (
        current.id !== release.id ||
        current.tag_name !== release.tag_name ||
        current.published_at !== release.published_at ||
        current.draft !== false ||
        current.prerelease !== true ||
        current.immutable !== false
      ) {
        throw new Error(`Release changed during cleanup: ${release.tag_name}`)
      }
      for (const id of ids) {
        if (!Number.isSafeInteger(id) || id <= 0) throw new Error('Invalid release asset ID')
        api('--method', 'DELETE', `${base}/assets/${id}`)
      }
    }
    report(`${release.tag_name} · ${ids.length} attachments ${preview ? 'selected' : 'deleted'}`)
    total += ids.length
  }
  report(`${preview ? 'Preview' : 'Cleanup'} · ${total} attachments`)
}

if (import.meta.main) {
  const { GITHUB_REPOSITORY, DRY_RUN, RELEASE_TAG } = process.env
  if (!GITHUB_REPOSITORY) throw new Error('Missing GITHUB_REPOSITORY')
  if (process.env.GITHUB_EVENT_NAME === 'workflow_run' && !RELEASE_TAG) throw new Error('Missing release tag')
  clean(GITHUB_REPOSITORY, DRY_RUN !== 'false', RELEASE_TAG)
}
