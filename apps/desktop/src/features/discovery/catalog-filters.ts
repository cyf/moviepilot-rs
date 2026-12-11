import type { BrowseFilters, BrowseSort, BrowseSource, MetadataProviderKind } from '@/shared/api/generated'

export function providerCharts(provider: MetadataProviderKind | null | undefined, kind: string): BrowseSource[] {
  if (provider === 'ani_list') return ['trending', 'popular', 'top_rated', 'filtered']
  if (provider === 'tvdb') return ['search']
  if (provider === 'douban') {
    return kind === 'movie'
      ? ['now_playing', 'popular', 'top_rated', 'filtered']
      : ['popular', 'douban_animation', 'filtered', 'douban_weekly_chinese', 'douban_weekly_global']
  }
  return provider === 'bangumi' && kind === 'tv' ? ['trending', 'filtered'] : []
}

export function catalogLabel(provider: MetadataProviderKind | null | undefined, source: BrowseSource) {
  if (provider === 'bangumi' && source === 'trending') return 'browseBangumiCalendar'
  if (provider === 'bangumi' && source === 'filtered') return 'browseBangumiSubjects'
  if (provider === 'douban' && source === 'filtered') return 'browseDoubanNew'
  if (provider === 'douban' && source === 'top_rated') return 'browseDoubanTop250'
  return `browse_${source}`
}

export const catalogSorts: BrowseSort[] = [
  'popularity',
  'popularity_ascending',
  'rating',
  'rating_ascending',
  'release_date',
  'release_date_ascending',
]
export function emptyCatalogFilters(): BrowseFilters {
  return {
    original_language: null,
    origin_country: null,
    min_rating: null,
    min_votes: null,
    release_from: null,
    release_to: null,
    genre_match: 'all',
    keyword_ids: [],
    keyword_match: 'all',
    watch_provider_ids: [],
    watch_provider_match: 'all',
    watch_region: null,
  }
}
