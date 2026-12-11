import { createElement } from 'react'
import { createPortal } from 'react-dom'
import CollectionPanel from '@/features/discovery/CollectionPanel'
import DoubanComments from '@/features/discovery/DoubanComments'
import PersonPanel from '@/features/discovery/PersonPanel'
import { api, errorMessage } from '@/shared/api/client'
import type {
  BrowseSource,
  EpisodeGroupDetails,
  Media,
  MediaMetadata,
  MediaPage,
  SeasonMetadata,
  ServerMediaAvailability,
} from '@/shared/api/generated'
import {
  afterRender,
  component,
  derived,
  desktopStrings,
  state as observableState,
  shallowState,
} from '@/shared/controller'
import type { TranslationKey } from '@/shared/i18n'
import { MediaDetail } from './MediaDetail'

const MediaDetailPanel = component<
  { media: Media; revision: number; error: string; searching: boolean } & { onClose?: (...args: []) => unknown } & {
    onSelect?: (...args: [media: Media]) => unknown
  } & { onSearch?: (media: Media, options?: { imdb?: boolean; season?: number }) => unknown } & {
    onSubscribe?: (...args: [selection: { media: Media; season: number | null; end_episode: number | null }]) => unknown
  }
>((scope, props) => {
  const { t } = desktopStrings()
  const openingControl = document.activeElement

  async function dismiss() {
    props.onClose?.()
    await afterRender()
    if (openingControl instanceof HTMLElement && openingControl.isConnected) {
      openingControl.focus({ preventScroll: true })
    }
  }

  const productionStatusKeys: Record<NonNullable<MediaMetadata['status']>, TranslationKey> = {
    unknown: 'status_unknown',
    planned: 'status_planned',
    in_production: 'status_in_production',
    released: 'status_released',
    returning: 'status_returning',
    ended: 'status_ended',
    cancelled: 'status_cancelled',
  }
  const productionStatus = (status: MediaMetadata['status'] | null | undefined) =>
    t(status && productionStatusKeys[status] ? productionStatusKeys[status] : 'status_unknown')
  const metadata = observableState<MediaMetadata | null>(null),
    season = observableState<SeasonMetadata | null>(null),
    selectedSeason = observableState<number | null>(null),
    person = observableState<number | null>(null)
  const collection = observableState<number | null>(null)
  const selectedGroup = observableState<string | null>(props.media.episode_group ?? null)
  const selectedRevision = observableState<string | null>(props.media.episode_order_revision ?? null)
  const groupDetails = observableState<EpisodeGroupDetails | null>(null)
  const orderReady = observableState(!selectedGroup.value)
  const busy = observableState(false),
    seasonBusy = observableState(false),
    errorDetail = observableState<unknown>(null),
    seasonError = observableState<unknown>(null),
    limit = observableState(false),
    episodePage = observableState(1)
  const related = observableState<MediaPage | null>(null),
    relatedSource = observableState<Extract<BrowseSource, 'recommendations' | 'similar'>>('recommendations'),
    relatedShown = observableState(false),
    relatedBusy = observableState(false),
    relatedError = observableState<unknown>(null),
    availability = observableState<ServerMediaAvailability[] | null>(null),
    availabilityBusy = observableState(false),
    availabilityError = observableState<unknown>(null)
  let version = 0,
    seasonVersion = 0,
    relatedVersion = 0,
    availabilityVersion = 0
  const error = derived(() => (errorDetail.value ? errorMessage(errorDetail.value) : ''))
  const current = derived(() => ({
    ...(metadata.value?.media ?? props.media),
    imdb_id: metadata.value?.media.imdb_id ?? props.media.imdb_id,
    episode_group: selectedGroup.value,
    episode_order_revision: selectedGroup.value ? selectedRevision.value : null,
  }))
  const tmdbIdentity = derived(() => (current.value.provider ?? 'tmdb') === 'tmdb')
  const supportsRelated = derived(() =>
    ['tmdb', 'douban', 'bangumi', 'ani_list'].includes(props.media.provider ?? 'tmdb'),
  )
  const doubanId = derived(
    () => metadata.value?.douban_id ?? (current.value.provider === 'douban' ? current.value.id : null),
  )
  const tmdbMatches = observableState<Media[] | null>(null)
  const tmdbLookupBusy = observableState(false)
  const tmdbLookupError = observableState('')
  let matchedSeasonFromTitle: number | null = null
  let requestedSeason: number | null = null
  const canFindTmdbMatch = derived(
    () =>
      !!current.value.imdb_id || ['tvdb', 'douban', 'bangumi', 'ani_list'].includes(current.value.provider ?? 'tmdb'),
  )
  async function findTmdbIdentity() {
    const requestVersion = version
    tmdbLookupBusy.value = true
    tmdbLookupError.value = ''
    tmdbMatches.value = null
    try {
      const matches = await api({ type: 'find_tmdb_identity', args: { media: current.value } })
      if (requestVersion !== version) return
      if (matches.length && current.value.kind === 'tv' && selectedSeason.value === null) {
        const result = await api({
          type: 'preview_recognition',
          args: { request: { title: current.value.title, description: '', inherit: false, words: [] } },
        }).catch(() => null)
        if (requestVersion !== version) return
        matchedSeasonFromTitle = result?.recognition.season_conflict ? null : (result?.recognition.season ?? null)
      }
      if (requestVersion === version) tmdbMatches.value = matches
    } catch (reason) {
      if (requestVersion === version) tmdbLookupError.value = errorMessage(reason)
    } finally {
      if (requestVersion === version) tmdbLookupBusy.value = false
    }
  }
  function selectTmdbMatch(value: Media) {
    requestedSeason = selectedSeason.value ?? matchedSeasonFromTitle
    props.onSelect?.(value)
  }
  const seasons = derived(() =>
    selectedGroup.value ? (groupDetails.value?.seasons ?? []) : (metadata.value?.seasons ?? []),
  )
  const groupSeason = derived(() => groupDetails.value?.seasons.find((item) => item.season === selectedSeason.value))
  const seasonLoaded = derived(() => (selectedGroup.value ? !!groupSeason.value : !!season.value))
  const episodes = derived(() =>
    selectedGroup.value
      ? (groupSeason.value?.episodes.map((item) => item.episode) ?? [])
      : (season.value?.episodes ?? []),
  )
  const episodePages = derived(() => Math.max(1, Math.ceil(episodes.value.length / 30)))
  const visibleEpisodes = derived(() => episodes.value.slice((episodePage.value - 1) * 30, episodePage.value * 30))
  const limitCount = derived(() => {
    const numbers = episodes.value.map((episode) => episode.episode).sort((a, b) => a - b)
    return numbers.length > 0 && numbers.length <= 500 && numbers.every((n, index) => n === index + 1)
      ? numbers.length
      : null
  })
  async function load() {
    const currentVersion = ++version
    busy.value = true
    errorDetail.value = null
    try {
      const value = await api({
        type: 'media_details',
        args: { id: props.media.id, kind: props.media.kind, provider: props.media.provider ?? 'tmdb' },
      })
      if (currentVersion === version) {
        metadata.value = value
        chooseSeason()
      }
    } catch (error) {
      if (currentVersion === version) errorDetail.value = error
    } finally {
      if (currentVersion === version) busy.value = false
    }
  }
  function chooseSeason() {
    if (seasons.value.some((item) => item.season === selectedSeason.value)) return
    const matchingSeason = seasons.value.find((item) => item.season === requestedSeason)
    requestedSeason = null
    const first = selectedGroup.value
      ? seasons.value[0]
      : (seasons.value.find((item) => item.season > 0) ?? seasons.value[0])
    selectedSeason.value = matchingSeason?.season ?? first?.season ?? null
  }
  function resolveOrder(value: EpisodeGroupDetails | null) {
    groupDetails.value = value
    chooseSeason()
  }
  async function loadSeason() {
    const currentVersion = ++seasonVersion
    season.value = null
    seasonError.value = null
    limit.value = false
    episodePage.value = 1
    if (selectedSeason.value === null || selectedGroup.value) {
      seasonBusy.value = false
      return
    }
    seasonBusy.value = true
    try {
      const value = await api({
        type: 'media_season',
        args: { id: props.media.id, season: selectedSeason.value, provider: props.media.provider ?? 'tmdb' },
      })
      if (currentVersion === seasonVersion) season.value = value
    } catch (error) {
      if (currentVersion === seasonVersion) seasonError.value = error
    } finally {
      if (currentVersion === seasonVersion) seasonBusy.value = false
    }
  }
  async function loadRelated(page = 1) {
    if (!supportsRelated.value) return
    const provider = props.media.provider ?? 'tmdb'
    const currentVersion = ++relatedVersion
    relatedShown.value = true
    relatedBusy.value = true
    relatedError.value = null
    try {
      const value = await api({
        type: 'browse',
        args: {
          request: {
            kind: props.media.kind,
            source: provider === 'tmdb' ? relatedSource.value : 'recommendations',
            provider,
            query: '',
            page,
            genre_ids: [],
            year: null,
            sort: 'popularity',
            reference_id: props.media.id,
          },
        },
      })
      if (currentVersion === relatedVersion) related.value = value
    } catch (error) {
      if (currentVersion === relatedVersion) relatedError.value = error
    } finally {
      if (currentVersion === relatedVersion) relatedBusy.value = false
    }
  }
  async function loadAvailability() {
    if (!tmdbIdentity.value) return
    const currentVersion = ++availabilityVersion
    availabilityBusy.value = true
    availability.value = null
    availabilityError.value = null
    try {
      const value = await api({
        type: 'server_media_availability',
        args: {
          request: {
            media: current.value,
            season: current.value.kind === 'tv' ? selectedSeason.value : null,
          },
        },
      })
      if (currentVersion === availabilityVersion) availability.value = value
    } catch (error) {
      if (currentVersion === availabilityVersion) availabilityError.value = error
    } finally {
      if (currentVersion === availabilityVersion) availabilityBusy.value = false
    }
  }
  function subscribe() {
    if (
      !tmdbIdentity.value ||
      !orderReady.value ||
      (selectedGroup.value && (groupDetails.value?.id !== selectedGroup.value || !groupSeason.value))
    )
      return
    props.onSubscribe?.({
      media: current.value,
      season: current.value.kind === 'tv' ? (selectedSeason.value ?? 1) : null,
      end_episode: limit.value ? limitCount.value : null,
    })
  }
  function resetAvailability() {
    availabilityVersion++
    availability.value = null
    availabilityError.value = null
    availabilityBusy.value = false
  }
  scope.watch([selectedSeason, selectedGroup], resetAvailability, { flush: 'sync' })
  scope.watch(selectedSeason, () => void loadSeason())
  scope.watch(
    selectedGroup,
    () => {
      seasonVersion++
      selectedRevision.value = null
      groupDetails.value = null
      season.value = null
      selectedSeason.value = null
      orderReady.value = !selectedGroup.value
      limit.value = false
      episodePage.value = 1
      if (!selectedGroup.value) chooseSeason()
    },
    { flush: 'sync' },
  )
  scope.watch(relatedSource, () => {
    related.value = null
    if (relatedShown.value) void loadRelated()
  })
  scope.watch(
    () => [
      props.media.id,
      props.media.kind,
      props.media.provider,
      props.media.episode_group,
      props.media.episode_order_revision,
      props.revision,
    ],
    () => {
      collection.value = null
      version++
      seasonVersion++
      relatedVersion++
      metadata.value = null
      tmdbMatches.value = null
      matchedSeasonFromTitle = null
      tmdbLookupBusy.value = false
      tmdbLookupError.value = ''
      selectedGroup.value = props.media.episode_group ?? null
      selectedRevision.value = props.media.episode_order_revision ?? null
      groupDetails.value = null
      orderReady.value = !selectedGroup.value
      season.value = null
      selectedSeason.value = null
      person.value = null
      limit.value = false
      episodePage.value = 1
      related.value = null
      relatedShown.value = false
      relatedBusy.value = false
      seasonBusy.value = false
      seasonError.value = null
      relatedError.value = null
      resetAvailability()
      void load()
    },
    { immediate: true },
  )
  scope.dispose(() => {
    version++
    seasonVersion++
    relatedVersion++
    availabilityVersion++
  })

  const nestedHost = shallowState<HTMLDivElement | null>(null)
  const commentsHost = shallowState<HTMLDivElement | null>(null)
  const setNestedHost = (node: HTMLDivElement | null) => {
    nestedHost.value = node
  }
  const setCommentsHost = (node: HTMLDivElement | null) => {
    commentsHost.value = node
  }
  const changeOrder = (value: string | null) => {
    selectedGroup.value = value
  }
  const setOrderReady = (value: boolean) => {
    orderReady.value = value
  }
  const facts = derived<{ label: TranslationKey; value: string }[]>(() => {
    if (!metadata.value) return []
    const value = metadata.value
    const items: { label: TranslationKey; value: string }[] = [
      { label: 'originalTitle', value: value.media.original_title ?? '' },
      { label: 'productionStatus', value: productionStatus(value.status) },
      { label: 'releaseDate', value: value.release_date },
      { label: 'runtime', value: value.runtime_minutes ? t('runtimeMinutes', { count: value.runtime_minutes }) : '' },
      { label: 'genres', value: value.genres.join(', ') },
      { label: 'directors', value: value.directors.join(', ') },
      { label: 'writers', value: value.writers.join(', ') },
      { label: 'studios', value: value.studios.join(', ') },
      { label: 'countries', value: value.countries.join(', ') },
    ]
    return items.filter((item) => item.value)
  })

  const renderContent = () =>
    createElement(MediaDetail, {
      media: current.value,
      revision: props.revision,
      identity: tmdbIdentity.value,
      tagline: metadata.value?.tagline,
      facts: facts.value,
      cast: metadata.value?.cast ?? [],
      collection: metadata.value?.collection,
      season:
        current.value.kind === 'tv'
          ? {
              order: selectedGroup.value,
              options: seasons.value,
              selected: selectedSeason.value,
              ready: orderReady.value,
              loading: seasonBusy.value,
              error: seasonError.value ? errorMessage(seasonError.value) : '',
              overview: selectedGroup.value ? undefined : season.value?.overview,
              next: selectedGroup.value ? null : metadata.value?.next_episode,
              loaded: seasonLoaded.value,
              episodes: visibleEpisodes.value,
              count: episodes.value.length,
              page: episodePage.value,
              pages: episodePages.value,
              limit: limit.value,
              canLimit: tmdbIdentity.value && limitCount.value !== null,
              choose: (value) => {
                selectedSeason.value = value
              },
              changeOrder,
              resolveOrder,
              setOrderReady,
              changePage: (value) => {
                episodePage.value = value
              },
              changeLimit: (value) => {
                limit.value = value
              },
              retry: loadSeason,
              search:
                props.onSearch && selectedSeason.value !== null && orderReady.value && !selectedGroup.value
                  ? () => {
                      const season = selectedSeason.value
                      if (season !== null) props.onSearch?.(current.value, { season })
                    }
                  : null,
            }
          : null,
      details: { loading: busy.value, error: error.value, retry: load },
      related: supportsRelated.value
        ? {
            source: relatedSource.value,
            shown: relatedShown.value,
            loading: relatedBusy.value,
            error: relatedError.value ? errorMessage(relatedError.value) : '',
            result: related.value,
            changeSource: (value) => {
              relatedSource.value = value
            },
            load: loadRelated,
          }
        : null,
      availability: {
        loading: availabilityBusy.value,
        error: availabilityError.value ? errorMessage(availabilityError.value) : '',
        items: availability.value,
        load: loadAvailability,
      },
      match:
        !tmdbIdentity.value && canFindTmdbMatch.value
          ? {
              loading: tmdbLookupBusy.value,
              error: tmdbLookupError.value,
              items: tmdbMatches.value,
              find: findTmdbIdentity,
              select: selectTmdbMatch,
            }
          : null,
      nested: person.value !== null || collection.value !== null,
      contentHost: setNestedHost,
      comments: doubanId.value ? setCommentsHost : undefined,
      appError: props.error,
      select: (value) => props.onSelect?.(value),
      showPerson: (id) => {
        person.value = id
      },
      showCollection: (id) => {
        collection.value = id
      },
      close: dismiss,
      search: () => props.onSearch?.(current.value),
      searching: props.searching,
      searchImdb:
        props.onSearch &&
        (current.value.kind === 'movie' || current.value.kind === 'tv') &&
        /^tt[0-9]{7,12}$/.test(current.value.imdb_id ?? '')
          ? () => props.onSearch?.(current.value, { imdb: true })
          : null,
      subscribe: busy.value || !orderReady.value || (selectedGroup.value && !groupSeason.value) ? null : subscribe,
      t,
    })
  return () => {
    const renderedNestedHost = nestedHost.value
    const renderedPerson = person.value
    const renderedCurrent = current.value
    const renderedRevision = props.revision
    const renderedCollection = collection.value
    const renderedCommentsHost = commentsHost.value
    const renderedDoubanId = doubanId.value
    return (
      <>
        <div className={'shell-component'}>{renderContent()}</div>
        {renderedNestedHost
          ? createPortal(
              renderedPerson !== null ? (
                <PersonPanel
                  id={renderedPerson}
                  provider={renderedCurrent.provider}
                  revision={renderedRevision}
                  onBack={() => {
                    person.value = null
                  }}
                  onSelect={($event) => {
                    props.onSelect?.($event)
                  }}
                />
              ) : renderedCollection !== null ? (
                <CollectionPanel
                  id={renderedCollection}
                  revision={renderedRevision}
                  backLabel={t('backToTitle')}
                  onBack={() => {
                    collection.value = null
                  }}
                  onSelect={($event) => {
                    props.onSelect?.($event)
                  }}
                />
              ) : null,
              renderedNestedHost,
            )
          : null}
        {renderedCommentsHost && renderedDoubanId
          ? createPortal(
              <DoubanComments
                key={`${renderedCurrent.kind}:${renderedDoubanId}`}
                id={renderedDoubanId}
                kind={renderedCurrent.kind}
              />,
              renderedCommentsHost,
            )
          : null}
      </>
    )
  }
})
export default MediaDetailPanel
