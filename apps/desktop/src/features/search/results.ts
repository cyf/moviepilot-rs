import type { Release, ResourceSearchTags } from '@/shared/api/generated'

export const facets = [
  'indexer',
  'resourceSeasonEpisode',
  'resourceReleaseGroup',
  'resourceVideoCodec',
  'resourcePromotion',
  'resourceEdition',
  'resolution',
] as const

export const sortFields = ['resourceDefaultOrder', 'indexer', 'size', 'seeders', 'resourcePublished'] as const
export type ReleaseFacet = (typeof facets)[number]
export type ReleaseSort = (typeof sortFields)[number]
export type ReleaseFilters = Record<ReleaseFacet, string[]>

export function groupReleases(releases: readonly Release[], tags: Record<string, ResourceSearchTags | undefined>) {
  const groups = new Map<string, [Release, ...Release[]]>()
  for (const release of releases) {
    const meta = tags[release.guid]
    const title = release.attributes.media_category === 'music' ? release.title : meta?.title || release.title
    const key = JSON.stringify([
      title,
      meta?.resolution,
      meta?.edition,
      meta?.release_group,
      meta?.season_episode,
      release.size,
    ])
    const group = groups.get(key)
    if (group) group.push(release)
    else groups.set(key, [release])
  }
  return [...groups.values()]
}

export const emptyFilters: ReleaseFilters = {
  indexer: [],
  resourceSeasonEpisode: [],
  resourceReleaseGroup: [],
  resourceVideoCodec: [],
  resourcePromotion: [],
  resourceEdition: [],
  resolution: [],
}

export function filterResourceResults(
  releases: readonly Release[],
  tags: Record<string, ResourceSearchTags | undefined>,
  selected: ReleaseFilters,
  sort: ReleaseSort,
  ascending: boolean,
) {
  const options = Object.fromEntries(facets.map((facet) => [facet, new Set(selected[facet])])) as Record<
    ReleaseFacet,
    Set<string>
  >
  const visible: Release[] = []
  for (const release of releases) {
    const metadata = tags[release.guid]
    const promotion = release.attributes.download_volume_factor
    const values = {
      indexer: release.indexer,
      resourceSeasonEpisode: metadata?.season_episode,
      resourceReleaseGroup: metadata?.release_group,
      resourceVideoCodec: metadata?.video_codec,
      resourcePromotion: promotion == null ? undefined : String(promotion),
      resourceEdition: metadata?.edition,
      resolution: metadata?.resolution ? `${metadata.resolution}p` : undefined,
    }
    const unmatched = facets.filter((facet) => {
      const value = values[facet]
      return selected[facet].length > 0 && (!value || !selected[facet].includes(value))
    })
    if (unmatched.length > 1) continue
    if (!unmatched.length) visible.push(release)
    for (const facet of unmatched.length ? unmatched : facets) {
      const value = values[facet]
      if (value) options[facet].add(value)
    }
  }
  const direction = ascending ? 1 : -1
  switch (sort) {
    case 'indexer':
      visible.sort((a, b) => direction * a.indexer.localeCompare(b.indexer))
      break
    case 'size':
      visible.sort((a, b) => direction * (a.size - b.size))
      break
    case 'seeders':
      visible.sort((a, b) => direction * (a.seeders - b.seeders))
      break
    case 'resourcePublished':
      visible.sort((a, b) => direction * (publicationTime(a) - publicationTime(b)))
      break
  }
  return { visible, options }
}

function publicationTime(release: Release) {
  return Date.parse(release.attributes.published_at ?? '') || 0
}
