import { execFileSync } from 'node:child_process'
import { appendFileSync } from 'node:fs'

interface PackageVersion {
  id: number
  name: string
  metadata: { container: { tags: string[] } }
}

interface Manifest {
  digest: string
  children: string[]
}

const releaseTag = /^v(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)(?:-beta(?:\.(?:0|[1-9]\d*))?)?$/
const digestPattern = /^sha256:[a-f0-9]{64}$/

function retainedTag(tag: string): boolean {
  return tag === 'nightly' || releaseTag.test(tag)
}

export async function findDeletions(
  versions: PackageVersion[],
  tags: string[],
  inspect: (reference: string) => Promise<Manifest>,
): Promise<PackageVersion[]> {
  const pending = new Set(tags.filter(retainedTag))
  for (const version of versions) {
    if (!Number.isSafeInteger(version.id) || version.id <= 0 || !digestPattern.test(version.name)) {
      throw new Error('Invalid GHCR package version.')
    }
    if (version.metadata.container.tags.some(retainedTag)) pending.add(version.name)
  }
  const retained = new Set<string>()
  for (const reference of pending) {
    if (retained.has(reference)) continue
    const { digest, children } = await inspect(reference)
    retained.add(digest)
    for (const child of children) pending.add(child)
  }
  return versions.filter((version) => !retained.has(version.name))
}

async function plan(repository: string, output: string) {
  const [owner, packageName] = repository.split('/')
  if (!owner || !packageName) throw new Error('Expected the GHCR package repository.')
  const endpoint = `users/${owner}/packages/container/${packageName}/versions?per_page=100`
  const pages: PackageVersion[][] = JSON.parse(
    execFileSync('gh', ['api', '--paginate', '--slurp', endpoint], { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 }),
  )
  const versions = pages.flat()
  const image = repository.toLowerCase()
  const registry = 'https://ghcr.io'
  const tokenUrl = new URL('/token', registry)
  tokenUrl.search = new URLSearchParams({ service: 'ghcr.io', scope: `repository:${image}:pull` }).toString()
  const tokenResponse = await fetch(tokenUrl, { signal: AbortSignal.timeout(20_000) })
  if (!tokenResponse.ok) throw new Error(`GHCR rejected the public pull token request (${tokenResponse.status}).`)
  const { token } = (await tokenResponse.json()) as { token?: string }
  if (!token) throw new Error('GHCR returned no pull token.')

  const apiPath = `/v2/${image}`
  const tags: string[] = []
  let tagPage: string | undefined = `${registry}${apiPath}/tags/list?n=100`
  const visitedTagPages = new Set<string>()
  while (tagPage) {
    const pageUrl = new URL(tagPage, registry)
    if (
      pageUrl.origin !== registry ||
      pageUrl.pathname !== `${apiPath}/tags/list` ||
      visitedTagPages.has(pageUrl.href)
    ) {
      throw new Error('Unexpected GHCR tag pagination link.')
    }
    visitedTagPages.add(pageUrl.href)
    const response = await fetch(pageUrl, {
      headers: { Authorization: `Bearer ${token}` },
      signal: AbortSignal.timeout(20_000),
    })
    if (!response.ok) throw new Error(`GHCR could not list the image tags (${response.status}).`)
    const page = (await response.json()) as { tags: string[] | null }
    if (page.tags !== null) tags.push(...page.tags)
    tagPage = /<([^>]+)>;\s*rel="?next"?/.exec(response.headers.get('link') ?? '')?.[1]
  }

  const accept = [
    'application/vnd.oci.image.index.v1+json',
    'application/vnd.oci.image.manifest.v1+json',
    'application/vnd.docker.distribution.manifest.list.v2+json',
    'application/vnd.docker.distribution.manifest.v2+json',
  ]
  const deletions = await findDeletions(versions, tags, async (reference) => {
    const response = await fetch(`${registry}${apiPath}/manifests/${reference}`, {
      headers: { Authorization: `Bearer ${token}`, Accept: accept.join(', ') },
      signal: AbortSignal.timeout(20_000),
    })
    if (!response.ok) throw new Error(`GHCR could not read retained manifest ${reference} (${response.status}).`)
    const digest = response.headers.get('docker-content-digest')
    if (!digest || !digestPattern.test(digest) || (digestPattern.test(reference) && digest !== reference)) {
      throw new Error(`Unexpected digest for retained manifest ${reference}.`)
    }
    const manifest = (await response.json()) as {
      schemaVersion: number
      manifests?: { digest: string }[]
      subject?: { digest: string }
    }
    const children = manifest.manifests?.map((entry) => entry.digest) ?? []
    if (manifest.subject) children.push(manifest.subject.digest)
    if (manifest.schemaVersion !== 2 || children.some((child) => !digestPattern.test(child))) {
      throw new Error(`Unexpected format for retained manifest ${reference}.`)
    }
    return { digest, children }
  })
  const batches = []
  for (let offset = 0; offset < deletions.length; offset += 20) {
    batches.push(
      deletions
        .slice(offset, offset + 20)
        .map((version) => version.id)
        .join(','),
    )
  }
  console.log(`Selected ${deletions.length} of ${versions.length} GHCR package versions for deletion.`)
  appendFileSync(output, `batches=${JSON.stringify(batches)}\n`)
}

if (import.meta.main) {
  const { GITHUB_REPOSITORY, GITHUB_OUTPUT } = process.env
  if (!GITHUB_REPOSITORY || !GITHUB_OUTPUT) throw new Error('Run the GHCR cleanup from GitHub Actions.')
  await plan(GITHUB_REPOSITORY, GITHUB_OUTPUT)
}
