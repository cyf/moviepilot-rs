import { Disc3, LoaderCircle, Music2, Search, UserRound, X } from 'lucide-react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  MusicAlbum,
  MusicAlbumDetails,
  MusicArtist,
  MusicArtistDetails,
  MusicArtistSubscriptionResult,
  MusicDownloadSource,
  MusicExplorePage,
  MusicExploreRequest,
  MusicRecording,
  MusicRelease,
  MusicSearchPage,
  MusicSubscriptionConfig,
} from '@/shared/api/generated'
import { forwardEvent, joinClasses } from '@/shared/form-controls'
import AlbumEditions from './AlbumEditions'
import ArtistCatalog from './ArtistCatalog'
import ArtistCollectionDownload from './ArtistCollectionDownload'
import MusicAcquisition from './MusicAcquisition'
import MusicCatalogControls from './MusicCatalogControls'
import MusicExploreFilters from './MusicExploreFilters'
import MusicLibrary from './MusicLibrary'
import MusicLyricsPanel from './MusicLyricsPanel'
import MusicRecordings from './MusicRecordings'
import MusicSubscriptions from './MusicSubscriptions'
import MusicTabs from './MusicTabs'
import RecordingAcquisition from './RecordingAcquisition'
import RecordingSubscriptions from './RecordingSubscriptions'
import './MusicPanel.css'
import {
  afterRender,
  component,
  derived,
  desktopStrings,
  elementRef,
  state as observableState,
} from '@/shared/controller'

const MusicPanel = component<{ active: boolean; revision: number }>((scope, props) => {
  const { t } = desktopStrings()
  const view = observableState<'catalog' | 'library' | 'lyrics' | 'subscriptions' | 'recording-subscriptions'>(
    'catalog',
  )
  const catalogMode = observableState<'albums' | 'recordings'>('albums')
  const subscriptionRevision = observableState(0)
  const acquisitionSelection = observableState<{ albumId: string | null; releaseId: string | null } | null>(null)
  const recordingAcquisitionSelection = observableState<{ recordingId: string | null; subscribe?: boolean } | null>(
    null,
  )
  const downloadSource = observableState<MusicDownloadSource | null>(null)
  const query = observableState('')
  const explore = observableState<MusicExploreRequest>({
    mode: 'chart',
    entity: 'album',
    page: 1,
    count: 30,
    range_name: 'this_month',
    sort_by: 'listen_count.desc',
    min_listen_count: 0,
    with_cover: false,
    days: 14,
    sort: 'release_date',
    past: true,
    future: true,
    tags: '流行',
    douban_sort: 'U',
  })
  /** Douban Music explore rows use numeric subject IDs that cannot open MusicBrainz detail. */
  const canOpenAlbum = (id: string) => !/^\d+$/.test(id)
  const isMusicBrainz = (source: MusicArtist['source']) => source == null || source === 'musicbrainz'
  const hasCatalogDetail = (source: MusicArtist['source']) => isMusicBrainz(source) || source === 'theaudiodb'
  const canOpenSearchAlbum = (item: MusicAlbum) =>
    item.source === 'theaudiodb' ||
    item.source === 'doubanmusic' ||
    (isMusicBrainz(item.source) && canOpenAlbum(item.id))
  const canOpenAlbumArtist = (item: MusicAlbum) => !!item.artist_id && hasCatalogDetail(item.source)
  const catalogDetailId = (item: MusicAlbum | MusicArtist) =>
    item.source === 'theaudiodb' ? `theaudiodb:${item.id}` : item.id
  const resultKey = (item: { id: string; source?: MusicArtist['source'] }) => `${item.source ?? 'catalog'}-${item.id}`
  const result = observableState<MusicSearchPage | MusicExplorePage | null>(null)
  const appliedQuery = observableState('')
  const attempted = observableState({ query: '', page: 1 })
  const explorePage = derived(() =>
    result.value && 'items' in result.value ? (result.value as MusicExplorePage) : null,
  )
  const resultTotal = derived(() => (result.value && 'total' in result.value ? result.value.total : null))
  const listenCounts = derived(() => new Map(explorePage.value?.items.map((item) => [item.id, item.listen_count])))
  const hasAlbumArtwork = derived(() => result.value?.albums.some((item) => Boolean(item.cover)))
  const unavailableImages = observableState(new Set<string>())
  const busy = observableState(false)
  const failure = observableState<unknown>(null)
  const dialog = elementRef<HTMLDialogElement | null>(null)
  const detailHeading = elementRef<HTMLHeadingElement | null>(null)
  const album = observableState<MusicAlbumDetails | null>(null)
  const artist = observableState<MusicArtistDetails | null>(null)
  const detailBusy = observableState(false)
  const detailFailure = observableState<unknown>(null)
  const attemptedRelease = observableState<string | null>(null)
  const detailSession = observableState(0)
  const artistBatchBusy = observableState(false)
  const artistBatchFailure = observableState<unknown>(null)
  const artistBatchResult = observableState<MusicArtistSubscriptionResult | null>(null)
  const artistBatchTitles = observableState(new Map<string, string>())
  let requestVersion = 0,
    detailVersion = 0,
    albumVersion = 0,
    artistVersion = 0
  let disposed = false
  const error = derived(() => (failure.value ? errorMessage(failure.value) : ''))
  const currentAlbum = derived(() => album.value?.album)
  const currentArtist = derived(() => artist.value?.artist)
  const canAcquire = derived(
    () =>
      !!album.value?.selected_release &&
      album.value.release_id === album.value.selected_release.id &&
      !detailBusy.value &&
      !detailFailure.value,
  )
  const albumCover = derived(() => album.value?.selected_release?.cover || currentAlbum.value?.cover)
  const discs = derived(() => {
    const grouped = new Map<number, MusicAlbumDetails['tracks']>()
    for (const track of album.value?.tracks ?? []) {
      const tracks = grouped.get(track.disc_number) ?? []
      tracks.push(track)
      grouped.set(track.disc_number, tracks)
    }
    return [...grouped.entries()]
      .sort(([a], [b]) => a - b)
      .map(([number, tracks]) => ({ number, tracks: tracks.sort((a, b) => a.position - b.position) }))
  })
  const duration = (seconds: number | null) =>
    seconds == null ? '' : `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
  const release = (value: string | null) => value || t('musicUnknown')
  const markUnavailable = (value: string | null) => {
    if (value) unavailableImages.value.add(value)
  }
  async function load(searchQuery = '', page = 1) {
    if (!desktop) return
    const current = ++requestVersion
    attempted.value = { query: searchQuery, page }
    busy.value = true
    failure.value = null
    try {
      const response = searchQuery
        ? await api({ type: 'music_search', args: { query: searchQuery, page } })
        : await api({
            type: 'music_explore',
            args: { ...explore.value, page },
          })
      if (disposed || current !== requestVersion) return
      result.value = response
      appliedQuery.value = searchQuery
    } catch (reason) {
      if (!disposed && current === requestVersion) failure.value = reason
    } finally {
      if (!disposed && current === requestVersion) busy.value = false
    }
  }
  function search() {
    void load(query.value.trim())
  }
  function exploreCatalog() {
    query.value = ''
    void load('', 1)
  }
  function updateExplore(change: Partial<MusicExploreRequest>) {
    Object.assign(explore.value, change)
    if (!query.value.trim()) void load('', 1)
  }
  async function showDialog(context: number) {
    await afterRender()
    if (disposed || context !== detailVersion || !dialog.value) return
    if (!dialog.value.open) dialog.value.showModal()
    else detailHeading.value?.focus()
  }
  function openRelatedAlbum(item: MusicAlbum) {
    if (!canOpenSearchAlbum(item)) return
    void openAlbum(item)
  }
  async function openAlbum(item: MusicAlbum, releaseId: string | null = null) {
    detailSession.value++
    const context = ++detailVersion
    album.value = {
      album: item,
      release_id: null,
      selected_release: null,
      tracks: [],
      tracks_complete: true,
      related: [],
    }
    artist.value = null
    void showDialog(context)
    await loadAlbum(catalogDetailId(item), releaseId)
  }
  function openRecordingEdition(context: { album: MusicAlbum; release: MusicRelease }) {
    catalogMode.value = 'albums'
    void openAlbum(context.album, context.release.id)
  }
  function openRecordingArtist(item: MusicArtist) {
    catalogMode.value = 'albums'
    void openArtist(item)
  }
  async function loadAlbum(id: string, releaseId: string | null = null) {
    const context = detailVersion
    const current = ++albumVersion
    attemptedRelease.value = releaseId
    detailBusy.value = true
    detailFailure.value = null
    try {
      const response = releaseId
        ? await api({ type: 'music_album_edition', args: { id, release_id: releaseId } })
        : await api({ type: 'music_album', args: { id } })
      if (!disposed && context === detailVersion && current === albumVersion) {
        if (!response.album.title && album.value?.album.id === response.album.id) {
          response.album = album.value.album
        }
        album.value = response
      }
    } catch (reason) {
      if (!disposed && context === detailVersion && current === albumVersion) detailFailure.value = reason
    } finally {
      if (!disposed && context === detailVersion && current === albumVersion) detailBusy.value = false
    }
  }
  function selectEdition(release: MusicRelease) {
    if (currentAlbum.value) void loadAlbum(currentAlbum.value.id, release.id)
  }
  async function openArtist(item: MusicArtist) {
    artistBatchFailure.value = null
    artistBatchResult.value = null
    detailSession.value++
    const context = ++detailVersion
    artist.value = { artist: item, albums: [], albums_total: 0, albums_complete: true, related: [] }
    album.value = null
    void showDialog(context)
    await loadArtist(catalogDetailId(item))
  }
  async function loadArtist(id: string) {
    const context = detailVersion
    const current = ++artistVersion
    detailBusy.value = true
    detailFailure.value = null
    try {
      const response = await api({ type: 'music_artist', args: { id } })
      if (!disposed && context === detailVersion && current === artistVersion) artist.value = response
    } catch (reason) {
      if (!disposed && context === detailVersion && current === artistVersion) detailFailure.value = reason
    } finally {
      if (!disposed && context === detailVersion && current === artistVersion) detailBusy.value = false
    }
  }
  function defaultArtistSubscriptionConfig(): MusicSubscriptionConfig {
    return {
      enabled: false,
      query: '',
      source: 'search',
      source_policy: { site_ids: null, include_prowlarr: true, allow_partial: true, rss_feed_ids: null },
      interval_minutes: null,
      audio_policy: {
        qualities: [],
        format_pattern: null,
        min_bitrate_bps: null,
        min_bit_depth: null,
        min_sample_rate_hz: null,
      },
      allow_upgrades: false,
      upgrade_until_score: null,
      min_seeders: 0,
      required: '',
      excluded: '',
      text_match_mode: 'terms',
      downloader_id: null,
      download_directory: null,
      server_policy: 'album',
    }
  }
  async function subscribeArtist(albums: MusicAlbum[]) {
    if (!currentArtist.value || artistBatchBusy.value || !albums.length) return
    const context = detailVersion
    const artistId = currentArtist.value.id
    artistBatchBusy.value = true
    artistBatchFailure.value = null
    artistBatchResult.value = null
    artistBatchTitles.value = new Map(albums.map((album) => [album.id, album.title]))
    try {
      const response = await api({
        type: 'save_music_artist_subscriptions',
        args: {
          request: {
            artist_id: artistId,
            album_ids: albums.map((album) => album.id),
            config: defaultArtistSubscriptionConfig(),
          },
        },
      })
      if (disposed) return
      subscriptionRevision.value++
      if (context === detailVersion) artistBatchResult.value = response
    } catch (reason) {
      if (!disposed && context === detailVersion) artistBatchFailure.value = reason
    } finally {
      if (!disposed) artistBatchBusy.value = false
    }
  }
  function openArtistSubscriptions() {
    closeDetails()
    view.value = 'subscriptions'
  }
  function openAlbumArtist(item: MusicAlbum) {
    if (!canOpenAlbumArtist(item) || !item.artist_id) return
    void openArtist({
      id: item.artist_id,
      name: item.artist_name,
      sort_name: item.artist_name,
      country: null,
      disambiguation: null,
      image: null,
      source: item.source,
    })
  }
  function closeDetails() {
    detailVersion++
    album.value = null
    artist.value = null
    detailFailure.value = null
    detailBusy.value = false
    dialog.value?.close()
  }
  function onDetailsClosed() {
    if (!dialog.value?.open && !acquisitionSelection.value) closeDetails()
  }
  function retryDetails() {
    if (currentAlbum.value) void loadAlbum(catalogDetailId(currentAlbum.value), attemptedRelease.value)
    else if (currentArtist.value) void loadArtist(catalogDetailId(currentArtist.value))
  }
  function findResources() {
    if (!canAcquire.value || !album.value?.selected_release) return
    acquisitionSelection.value = { albumId: album.value.album.id, releaseId: album.value.selected_release.id }
    dialog.value?.close()
  }
  function closeAcquisition() {
    acquisitionSelection.value = null
    if (view.value === 'catalog' && currentAlbum.value) void showDialog(detailVersion)
  }
  function subscriptionSaved() {
    acquisitionSelection.value = null
    closeDetails()
    subscriptionRevision.value++
    view.value = 'subscriptions'
  }
  function openDownloadedSource(source: MusicDownloadSource) {
    recordingAcquisitionSelection.value = null
    downloadSource.value = source
    view.value = 'library'
    closeDetails()
  }
  function acquireRecording(recording: MusicRecording | null) {
    recordingAcquisitionSelection.value = { recordingId: recording?.id ?? null }
  }
  function subscribeRecording(recording: MusicRecording) {
    recordingAcquisitionSelection.value = { recordingId: recording.id, subscribe: true }
  }
  function recordingSubscriptionSaved() {
    recordingAcquisitionSelection.value = null
    subscriptionRevision.value++
    view.value = 'recording-subscriptions'
  }
  scope.watch(
    () => props.active,
    (active) => {
      if (!active) {
        closeDetails()
        recordingAcquisitionSelection.value = null
      }
      if (active && !result.value && !busy.value && desktop) void load()
    },
    { immediate: true },
  )
  scope.watch(
    () => props.revision,
    () => {
      closeDetails()
      recordingAcquisitionSelection.value = null
      if (props.active && desktop) void load(appliedQuery.value, result.value?.page ?? 1)
    },
  )
  scope.dispose(() => {
    disposed = true
    requestVersion++
    detailVersion++
  })
  return () => {
    const renderedView = view.value
    const renderedBusy = busy.value
    const renderedCatalogMode = catalogMode.value
    const renderedQuery = query.value
    const renderedAppliedQuery = appliedQuery.value
    const renderedResultTotal = resultTotal.value
    const renderedExplore = explore.value
    const renderedError = error.value
    const renderedAttempted = attempted.value
    const renderedResult = result.value
    const renderedUnavailableImages = unavailableImages.value
    const renderedExplorePage = explorePage.value
    const renderedHasAlbumArtwork = hasAlbumArtwork.value
    const renderedListenCounts = listenCounts.value
    const renderedCurrentAlbum = currentAlbum.value
    const renderedDetailBusy = detailBusy.value
    const renderedAttemptedRelease = attemptedRelease.value
    const renderedDetailFailure = detailFailure.value
    const renderedAlbumCover = albumCover.value
    const renderedDetailSession = detailSession.value
    const renderedAlbum = album.value
    const renderedDiscs = discs.value
    const renderedCanAcquire = canAcquire.value
    const renderedCurrentArtist = currentArtist.value
    const renderedArtistBatchBusy = artistBatchBusy.value
    const renderedArtistBatchFailure = artistBatchFailure.value
    const renderedArtistBatchResult = artistBatchResult.value
    const renderedArtistBatchTitles = artistBatchTitles.value
    const renderedArtist = artist.value
    const renderedDownloadSource = downloadSource.value
    const renderedSubscriptionRevision = subscriptionRevision.value
    const renderedAcquisitionSelection = acquisitionSelection.value
    const renderedRecordingAcquisitionSelection = recordingAcquisitionSelection.value
    return (
      <section aria-label={t('music')} className={'music-panel'} data-screen-music-panel={''}>
        <MusicTabs
          modelValue={renderedView}
          onModelValueChange={(value) => {
            view.value = value as typeof view.value
          }}
        />
        <div
          id={'music-catalog-panel'}
          role={'tabpanel'}
          aria-labelledby={'music-catalog-tab'}
          style={{ display: renderedView === 'catalog' ? undefined : 'none' }}
          data-screen-music-panel={''}
        >
          <MusicCatalogControls
            desktop={desktop}
            busy={renderedBusy}
            onSearch={search}
            onExplore={exploreCatalog}
            onHistory={() => {
              acquisitionSelection.value = { albumId: null, releaseId: null }
            }}
            mode={renderedCatalogMode}
            onModeChange={(value) => {
              catalogMode.value = value as typeof catalogMode.value
            }}
            query={renderedQuery}
            onQueryChange={(value) => {
              query.value = value as typeof query.value
            }}
          />
          <div hidden={!(renderedCatalogMode === 'recordings')}>
            <MusicRecordings
              active={props.active && renderedView === 'catalog' && renderedCatalogMode === 'recordings'}
              revision={props.revision}
              onEdition={openRecordingEdition}
              onArtist={openRecordingArtist}
              onAcquire={acquireRecording}
              onSubscribe={subscribeRecording}
            />
          </div>
          <div
            className={'music-catalog-results'}
            style={{ display: renderedCatalogMode === 'albums' ? undefined : 'none' }}
            data-screen-music-panel={''}
          >
            <div className={'music-results-heading'} data-screen-music-panel={''}>
              <h2 data-screen-music-panel={''}>
                {renderedAppliedQuery ? t('musicResults', { query: renderedAppliedQuery }) : t('musicExplore')}
              </h2>
              {renderedResultTotal != null ? (
                <span className={'music-catalog-meta'} data-screen-music-panel={''}>
                  {t('browseTotal', { count: renderedResultTotal })}
                </span>
              ) : null}
            </div>
            {!renderedQuery.trim() ? <MusicExploreFilters filters={renderedExplore} onChange={updateExplore} /> : null}
            {renderedError ? (
              <div role={'alert'} className={'error-banner'} data-screen-music-panel={''}>
                <p data-screen-music-panel={''}>{renderedError}</p>
                <button
                  type={'button'}
                  onClick={() => {
                    load(renderedAttempted.query, renderedAttempted.page)
                  }}
                  className={'text-button'}
                  data-screen-music-panel={''}
                >
                  {t('browseRetry')}
                </button>
              </div>
            ) : null}
            {renderedBusy ? (
              <p role={'status'} className={'loading-line'} data-screen-music-panel={''}>
                <LoaderCircle size={15} className={'spin'} />
                {t('loading')}
              </p>
            ) : null}
            {renderedResult?.artists.length ? (
              <section aria-label={t('musicArtists')} data-screen-music-panel={''}>
                <h3 className={'music-section-title'} data-screen-music-panel={''}>
                  {t('musicArtists')}
                </h3>
                <div className={'music-artist-list'} data-screen-music-panel={''}>
                  {renderedResult.artists.map((item) => (
                    <article key={resultKey(item)} className={'music-artist-card'} data-screen-music-panel={''}>
                      {item.image && !renderedUnavailableImages.has(item.image) ? (
                        <img
                          src={item.image}
                          alt={''}
                          loading={'lazy'}
                          onError={() => {
                            markUnavailable(item.image)
                          }}
                          data-screen-music-panel={''}
                        />
                      ) : (
                        <span aria-hidden={'true'} className={'music-artist-avatar'} data-screen-music-panel={''}>
                          <UserRound size={18} />
                        </span>
                      )}
                      <span className={'music-artist-info'} data-screen-music-panel={''}>
                        <strong data-screen-music-panel={''}>{item.name}</strong>
                        {item.country || item.disambiguation ? (
                          <small data-screen-music-panel={''}>
                            {[item.country, item.disambiguation].filter(Boolean).join(' · ')}
                          </small>
                        ) : null}
                        {item.source ? (
                          <span className={'music-source-badge music-catalog-meta'} data-screen-music-panel={''}>
                            {t(`musicSource_${item.source}`)}
                          </span>
                        ) : null}
                      </span>
                      {hasCatalogDetail(item.source) ? (
                        <button
                          type={'button'}
                          aria-label={item.name}
                          onClick={() => {
                            openArtist(item)
                          }}
                          className={'music-result-action'}
                          data-screen-music-panel={''}
                        />
                      ) : null}
                    </article>
                  ))}
                </div>
              </section>
            ) : null}
            {renderedExplorePage?.recordings?.length ? (
              <section aria-label={t('musicExploreRecordings')} data-screen-music-panel={''}>
                <h3 className={'music-section-title'} data-screen-music-panel={''}>
                  {t('musicExploreRecordings')}
                </h3>
                <div className={'music-recording-list'} data-screen-music-panel={''}>
                  {renderedExplorePage.recordings.map((item) => (
                    <article key={item.id} className={'music-recording-row'} data-screen-music-panel={''}>
                      <div aria-hidden={'true'} className={'music-cover'} data-screen-music-panel={''}>
                        {item.cover && !renderedUnavailableImages.has(item.cover) ? (
                          <img
                            src={item.cover}
                            alt={''}
                            loading={'lazy'}
                            onError={() => {
                              markUnavailable(item.cover)
                            }}
                            data-screen-music-panel={''}
                          />
                        ) : (
                          <Music2 size={18} />
                        )}
                      </div>
                      <div className={'music-card-body'} data-screen-music-panel={''}>
                        <h4 data-screen-music-panel={''}>{item.title}</h4>
                        <p className={'music-catalog-meta'} data-screen-music-panel={''}>
                          {[item.artist_name || t('musicUnknown'), item.album].filter(Boolean).join(' · ')}
                        </p>
                      </div>
                      {item.listen_count != null ? (
                        <p className={'music-catalog-meta'} data-screen-music-panel={''}>
                          {t('musicExploreListens', { count: item.listen_count })}
                        </p>
                      ) : null}
                    </article>
                  ))}
                </div>
              </section>
            ) : null}
            {renderedResult?.albums.length ? (
              <section aria-label={t('musicAlbums')} data-screen-music-panel={''}>
                <h3 className={'music-section-title'} data-screen-music-panel={''}>
                  {t('musicAlbums')}
                </h3>
                <div
                  className={joinClasses('music-grid', { 'music-grid-compact': !renderedHasAlbumArtwork })}
                  data-screen-music-panel={''}
                >
                  {renderedResult.albums.map((item) => (
                    <article key={resultKey(item)} className={'music-card'} data-screen-music-panel={''}>
                      <div className={'music-cover'} data-screen-music-panel={''}>
                        {item.cover && !renderedUnavailableImages.has(item.cover) ? (
                          <img
                            src={item.cover}
                            alt={''}
                            loading={'lazy'}
                            onError={() => {
                              markUnavailable(item.cover)
                            }}
                            data-screen-music-panel={''}
                          />
                        ) : (
                          <Music2 size={28} aria-hidden={'true'} />
                        )}
                        {canOpenSearchAlbum(item) ? (
                          <button
                            type={'button'}
                            aria-label={t('musicOpenAlbum', { name: item.title })}
                            onClick={() => {
                              openAlbum(item)
                            }}
                            className={'music-result-action'}
                            data-screen-music-panel={''}
                          />
                        ) : null}
                      </div>
                      <div className={'music-card-body'} data-screen-music-panel={''}>
                        <h4 data-screen-music-panel={''}>{item.title}</h4>
                        {canOpenAlbumArtist(item) ? (
                          <button
                            type={'button'}
                            onClick={() => {
                              openAlbumArtist(item)
                            }}
                            className={'text-button music-artist'}
                            data-screen-music-panel={''}
                          >
                            {item.artist_name || t('musicUnknown')}
                          </button>
                        ) : (
                          <p className={'music-catalog-meta'} data-screen-music-panel={''}>
                            {item.artist_name || t('musicUnknown')}
                          </p>
                        )}
                        <p className={'music-catalog-meta'} data-screen-music-panel={''}>
                          {release(item.release_date)}
                          {item.track_count != null ? (
                            <span data-screen-music-panel={''}>
                              {' · '}
                              {t('musicTracks', { count: item.track_count })}
                            </span>
                          ) : null}
                          {renderedListenCounts.get(item.id) != null ? (
                            <span data-screen-music-panel={''}>
                              {' · '}
                              {t('musicExploreListens', { count: renderedListenCounts.get(item.id) })}
                            </span>
                          ) : null}
                        </p>
                        {item.source ? (
                          <span className={'music-source-badge music-catalog-meta'} data-screen-music-panel={''}>
                            {t(`musicSource_${item.source}`)}
                          </span>
                        ) : null}
                      </div>
                    </article>
                  ))}
                </div>
              </section>
            ) : null}
            {!renderedBusy &&
            !renderedError &&
            !renderedResult?.albums.length &&
            !renderedResult?.artists.length &&
            !renderedExplorePage?.recordings?.length ? (
              <div className={'music-catalog-empty'} data-screen-music-panel={''}>
                <Music2 size={24} aria-hidden={'true'} />
                {desktop ? (
                  <p className={'music-empty-title'} data-screen-music-panel={''}>
                    {t('musicNoResults')}
                  </p>
                ) : null}
                <p className={'music-catalog-meta'} data-screen-music-panel={''}>
                  {desktop ? t('musicNoResultsHint') : t('previewNotice')}
                </p>
              </div>
            ) : null}
            {renderedResult && renderedResult.pages > 1 ? (
              <div className={'library-pagination'} data-screen-music-panel={''}>
                <button
                  type={'button'}
                  disabled={renderedBusy || renderedResult.page <= 1}
                  onClick={() => {
                    load(renderedAppliedQuery, renderedResult.page - 1)
                  }}
                  className={'button secondary'}
                  data-screen-music-panel={''}
                >
                  {t('previousPage')}
                </button>
                <span data-screen-music-panel={''}>
                  {t('browsePage', { page: renderedResult.page, pages: renderedResult.pages })}
                </span>
                <button
                  type={'button'}
                  disabled={renderedBusy || renderedResult.page >= renderedResult.pages}
                  onClick={() => {
                    load(renderedAppliedQuery, renderedResult.page + 1)
                  }}
                  className={'button secondary'}
                  data-screen-music-panel={''}
                >
                  {t('nextPage')}
                </button>
              </div>
            ) : null}
          </div>
          <dialog
            ref={dialog.attach}
            aria-label={renderedCurrentAlbum ? t('musicAlbumDetails') : t('musicArtistDetails')}
            onCancel={($event) => {
              $event.preventDefault()
              forwardEvent(closeDetails, $event)
            }}
            onClose={($event) => {
              forwardEvent(onDetailsClosed, $event)
            }}
            className={'modal music-dialog'}
            data-screen-music-panel={''}
          >
            <button
              type={'button'}
              aria-label={t('close')}
              onClick={($event) => {
                forwardEvent(closeDetails, $event)
              }}
              className={'icon-button modal-close'}
              data-screen-music-panel={''}
            >
              <X size={20} />
            </button>
            {renderedDetailBusy ? (
              <p role={'status'} className={'loading-line'} data-screen-music-panel={''}>
                <LoaderCircle size={15} className={'spin'} />{' '}
                {renderedCurrentAlbum && renderedAttemptedRelease ? t('musicLoadingEdition') : t('loading')}
              </p>
            ) : null}
            {renderedDetailFailure ? (
              <div role={'alert'} className={'error-banner'} data-screen-music-panel={''}>
                <p data-screen-music-panel={''}>{errorMessage(renderedDetailFailure)}</p>
                <button
                  type={'button'}
                  onClick={($event) => {
                    forwardEvent(retryDetails, $event)
                  }}
                  className={'text-button'}
                  data-screen-music-panel={''}
                >
                  {t('browseRetry')}
                </button>
              </div>
            ) : null}
            {renderedCurrentAlbum ? (
              <>
                <div className={'music-detail-heading'} data-screen-music-panel={''}>
                  {renderedAlbumCover && !renderedUnavailableImages.has(renderedAlbumCover) ? (
                    <img
                      src={renderedAlbumCover}
                      onError={() => {
                        markUnavailable(renderedAlbumCover || null)
                      }}
                      alt={''}
                      data-screen-music-panel={''}
                    />
                  ) : (
                    <span aria-hidden={'true'} className={'music-artist-mark'} data-screen-music-panel={''}>
                      <Disc3 size={28} />
                    </span>
                  )}
                  <div data-screen-music-panel={''}>
                    <h2 ref={detailHeading.attach} tabIndex={-1} data-screen-music-panel={''}>
                      {renderedCurrentAlbum.title}
                    </h2>
                    <button
                      type={'button'}
                      disabled={!renderedCurrentAlbum.artist_id}
                      onClick={() => {
                        openAlbumArtist(renderedCurrentAlbum)
                      }}
                      className={'text-button'}
                      data-screen-music-panel={''}
                    >
                      <UserRound size={14} />
                      {renderedCurrentAlbum.artist_name}
                    </button>
                    <p className={'helper'} data-screen-music-panel={''}>
                      {release(renderedCurrentAlbum.release_date)}
                      {renderedCurrentAlbum.release_type ? (
                        <span data-screen-music-panel={''}>
                          {' · '}
                          {renderedCurrentAlbum.release_type}
                        </span>
                      ) : null}
                    </p>
                  </div>
                </div>
                {isMusicBrainz(renderedCurrentAlbum.source) ? (
                  <AlbumEditions
                    key={renderedDetailSession}
                    albumId={renderedCurrentAlbum.id}
                    selected={renderedAlbum?.selected_release ?? null}
                    onSelect={selectEdition}
                  />
                ) : null}
                {renderedAlbum?.tracks.length ? (
                  <ol aria-label={t('musicTrackList')} className={'music-disc-list'} data-screen-music-panel={''}>
                    {renderedDiscs.map((disc) => (
                      <li key={disc.number} data-screen-music-panel={''}>
                        <h3 data-screen-music-panel={''}>{t('musicDisc', { number: disc.number })}</h3>
                        <ol
                          aria-label={t('musicDiscTracks', { number: disc.number })}
                          className={'music-track-list'}
                          data-screen-music-panel={''}
                        >
                          {disc.tracks.map((track) => (
                            <li key={track.id} data-screen-music-panel={''}>
                              <span data-screen-music-panel={''}>{track.number}</span>
                              <span className={'music-track-credit'} data-screen-music-panel={''}>
                                <strong data-screen-music-panel={''}>{track.title}</strong>
                                {track.artist_name ? (
                                  <small data-screen-music-panel={''}>{track.artist_name}</small>
                                ) : null}
                              </span>
                              <small data-screen-music-panel={''}>{duration(track.length_seconds)}</small>
                            </li>
                          ))}
                        </ol>
                      </li>
                    ))}
                  </ol>
                ) : !renderedDetailBusy && !renderedDetailFailure ? (
                  <p className={'info-note'} data-screen-music-panel={''}>
                    {t('musicNoTracks')}
                  </p>
                ) : null}
                {!renderedDetailBusy && renderedAlbum && !renderedAlbum.tracks_complete ? (
                  <p className={'info-note'} data-screen-music-panel={''}>
                    {t('musicPartialTracks')}
                  </p>
                ) : null}
                {isMusicBrainz(renderedCurrentAlbum.source) ? (
                  <div className={'modal-actions'} data-screen-music-panel={''}>
                    <button
                      type={'button'}
                      disabled={!renderedCanAcquire}
                      onClick={($event) => {
                        forwardEvent(findResources, $event)
                      }}
                      className={'button primary'}
                      data-screen-music-panel={''}
                    >
                      <Search size={16} />
                      {t('findReleases')}
                    </button>
                  </div>
                ) : null}
                {renderedAlbum?.related.length ? (
                  <section aria-label={t('musicRelatedAlbums')} data-screen-music-panel={''}>
                    <h3 className={'music-section-title'} data-screen-music-panel={''}>
                      {t('musicRelatedAlbums')}
                    </h3>
                    <div className={'music-grid'} data-screen-music-panel={''}>
                      {renderedAlbum.related.map((item) => (
                        <article key={item.id} className={'panel music-card'} data-screen-music-panel={''}>
                          <button
                            type={'button'}
                            disabled={!canOpenSearchAlbum(item)}
                            aria-label={t('musicOpenAlbum', { name: item.title })}
                            onClick={() => {
                              openRelatedAlbum(item)
                            }}
                            className={'music-cover'}
                            data-screen-music-panel={''}
                          >
                            {item.cover && !renderedUnavailableImages.has(item.cover) ? (
                              <img
                                src={item.cover}
                                alt={item.title}
                                loading={'lazy'}
                                onError={() => {
                                  markUnavailable(item.cover)
                                }}
                                data-screen-music-panel={''}
                              />
                            ) : (
                              <span data-screen-music-panel={''}>
                                <Music2 size={32} />
                              </span>
                            )}
                          </button>
                          <div className={'music-card-body'} data-screen-music-panel={''}>
                            <h3 data-screen-music-panel={''}>{item.title}</h3>
                            <button
                              type={'button'}
                              disabled={!item.artist_id}
                              aria-label={`${item.artist_name || t('musicUnknown')} · ${item.title}`}
                              onClick={() => {
                                openAlbumArtist(item)
                              }}
                              className={'text-button music-artist'}
                              data-screen-music-panel={''}
                            >
                              <UserRound size={14} />
                              {item.artist_name || t('musicUnknown')}
                            </button>
                            <p className={'helper'} data-screen-music-panel={''}>
                              {release(item.release_date)}
                              {item.track_count != null ? (
                                <span data-screen-music-panel={''}>
                                  {' · '}
                                  {t('musicTracks', { count: item.track_count })}
                                </span>
                              ) : null}
                            </p>
                          </div>
                        </article>
                      ))}
                    </div>
                  </section>
                ) : null}
              </>
            ) : renderedCurrentArtist ? (
              <>
                <div className={'music-detail-heading'} data-screen-music-panel={''}>
                  {renderedCurrentArtist.image && !renderedUnavailableImages.has(renderedCurrentArtist.image) ? (
                    <img
                      src={renderedCurrentArtist.image}
                      alt={''}
                      onError={() => {
                        markUnavailable(renderedCurrentArtist.image)
                      }}
                      data-screen-music-panel={''}
                    />
                  ) : (
                    <span aria-hidden={'true'} className={'music-artist-mark'} data-screen-music-panel={''}>
                      <UserRound size={28} />
                    </span>
                  )}
                  <div data-screen-music-panel={''}>
                    <h2 ref={detailHeading.attach} tabIndex={-1} data-screen-music-panel={''}>
                      {renderedCurrentArtist.name}
                    </h2>
                    {renderedCurrentArtist.country || renderedCurrentArtist.disambiguation ? (
                      <p className={'helper'} data-screen-music-panel={''}>
                        {[renderedCurrentArtist.country, renderedCurrentArtist.disambiguation]
                          .filter(Boolean)
                          .join(' · ')}
                      </p>
                    ) : null}
                  </div>
                </div>
                {isMusicBrainz(renderedCurrentArtist.source) ? (
                  <ArtistCollectionDownload
                    key={renderedCurrentArtist.id}
                    artistId={renderedCurrentArtist.id}
                    artistName={renderedCurrentArtist.name}
                  />
                ) : null}
                {renderedArtistBatchBusy ? (
                  <p role={'status'} className={'loading-line'} data-screen-music-panel={''}>
                    <LoaderCircle size={15} className={'spin'} />
                    {t('working')}
                  </p>
                ) : null}
                {renderedArtistBatchFailure ? (
                  <p role={'alert'} className={'error-banner'} data-screen-music-panel={''}>
                    {errorMessage(renderedArtistBatchFailure)}
                  </p>
                ) : null}
                {renderedArtistBatchResult ? (
                  <section
                    aria-label={t('musicArtistBatchResults')}
                    className={'artist-batch-results'}
                    data-screen-music-panel={''}
                  >
                    <h3 data-screen-music-panel={''}>{t('musicArtistBatchResults')}</h3>
                    <p role={'status'} data-screen-music-panel={''}>
                      {t('musicArtistBatchSummary', {
                        created: renderedArtistBatchResult.created.length,
                        existing: renderedArtistBatchResult.existing.length,
                        failed: renderedArtistBatchResult.failures.length,
                      })}
                    </p>
                    <ul data-screen-music-panel={''}>
                      {renderedArtistBatchResult.created.map((subscription) => (
                        <li key={subscription.id} data-screen-music-panel={''}>
                          {subscription.target.album.title}
                          {' — '}
                          {t('musicArtistBatchCreated')}
                        </li>
                      ))}
                      {renderedArtistBatchResult.existing.map((subscription) => (
                        <li key={subscription.id} data-screen-music-panel={''}>
                          {subscription.target.album.title}
                          {' — '}
                          {t('musicArtistBatchExisting')}
                        </li>
                      ))}
                      {renderedArtistBatchResult.failures.map((failure) => (
                        <li key={failure.album_id} data-screen-music-panel={''}>
                          {renderedArtistBatchTitles.get(failure.album_id) || failure.album_id}
                          {' — '}
                          {failure.error_code === 'music_artist_album_mismatch'
                            ? t('musicArtistBatchMismatch')
                            : errorMessage({ code: failure.error_code, message: t('actionFailed') })}
                        </li>
                      ))}
                    </ul>
                    <button
                      type={'button'}
                      onClick={($event) => {
                        forwardEvent(openArtistSubscriptions, $event)
                      }}
                      className={'button secondary'}
                      data-screen-music-panel={''}
                    >
                      {t('musicArtistBatchOpen')}
                    </button>
                  </section>
                ) : null}
                {isMusicBrainz(renderedCurrentArtist.source) ? (
                  <ArtistCatalog
                    key={renderedDetailSession}
                    artistId={renderedCurrentArtist.id}
                    pending={renderedArtistBatchBusy}
                    onAlbum={openAlbum}
                    onSubscribe={subscribeArtist}
                  />
                ) : renderedArtist?.albums.length ? (
                  <section data-screen-music-panel={''}>
                    <h3 className={'music-section-title'} data-screen-music-panel={''}>
                      {t('musicAlbums')}
                    </h3>
                    <div className={'music-artist-list'} data-screen-music-panel={''}>
                      {renderedArtist.albums.map((item) => (
                        <button
                          key={item.id}
                          type={'button'}
                          onClick={() => {
                            openAlbum(item)
                          }}
                          className={'music-artist-card'}
                          data-screen-music-panel={''}
                        >
                          <span className={'music-artist-avatar'} data-screen-music-panel={''}>
                            <Disc3 size={22} />
                          </span>
                          <span data-screen-music-panel={''}>
                            <strong data-screen-music-panel={''}>{item.title}</strong>
                            {item.release_date ? (
                              <small data-screen-music-panel={''}>{release(item.release_date)}</small>
                            ) : null}
                          </span>
                        </button>
                      ))}
                    </div>
                  </section>
                ) : null}
                {renderedArtist?.related.length ? (
                  <section aria-label={t('musicRelatedArtists')} data-screen-music-panel={''}>
                    <h3 className={'music-section-title'} data-screen-music-panel={''}>
                      {t('musicRelatedArtists')}
                    </h3>
                    <div className={'music-artist-list'} data-screen-music-panel={''}>
                      {renderedArtist.related.map((item) => (
                        <button
                          key={item.id}
                          type={'button'}
                          onClick={() => {
                            openArtist(item)
                          }}
                          className={'music-artist-card'}
                          data-screen-music-panel={''}
                        >
                          <span className={'music-artist-avatar'} data-screen-music-panel={''}>
                            <UserRound size={22} />
                          </span>
                          <span data-screen-music-panel={''}>
                            <strong data-screen-music-panel={''}>{item.name}</strong>
                            <small data-screen-music-panel={''}>
                              {[item.country, item.disambiguation].filter(Boolean).join(' · ')}
                            </small>
                          </span>
                        </button>
                      ))}
                    </div>
                  </section>
                ) : null}
              </>
            ) : null}
          </dialog>
        </div>
        <div
          id={'music-library-panel'}
          role={'tabpanel'}
          aria-labelledby={'music-library-tab'}
          style={{ display: renderedView === 'library' ? undefined : 'none' }}
          data-screen-music-panel={''}
        >
          <MusicLibrary active={props.active && renderedView === 'library'} downloadSource={renderedDownloadSource} />
        </div>
        <div
          id={'music-lyrics-panel'}
          role={'tabpanel'}
          aria-labelledby={'music-lyrics-tab'}
          style={{ display: renderedView === 'lyrics' ? undefined : 'none' }}
          data-screen-music-panel={''}
        >
          <MusicLyricsPanel />
        </div>
        <div
          id={'music-subscriptions-panel'}
          role={'tabpanel'}
          aria-labelledby={'music-subscriptions-tab'}
          style={{ display: renderedView === 'subscriptions' ? undefined : 'none' }}
          data-screen-music-panel={''}
        >
          <MusicSubscriptions
            active={props.active && renderedView === 'subscriptions'}
            revision={props.revision + renderedSubscriptionRevision}
          />
        </div>
        <div
          id={'music-recording-subscriptions-panel'}
          role={'tabpanel'}
          aria-labelledby={'music-recording-subscriptions-tab'}
          style={{ display: renderedView === 'recording-subscriptions' ? undefined : 'none' }}
          data-screen-music-panel={''}
        >
          <RecordingSubscriptions
            active={props.active && renderedView === 'recording-subscriptions'}
            revision={props.revision + renderedSubscriptionRevision}
          />
        </div>
        {renderedAcquisitionSelection ? (
          <MusicAcquisition
            albumId={renderedAcquisitionSelection.albumId}
            releaseId={renderedAcquisitionSelection.releaseId}
            onClose={closeAcquisition}
            onSource={openDownloadedSource}
            onSubscribed={subscriptionSaved}
          />
        ) : null}
        {renderedRecordingAcquisitionSelection ? (
          <RecordingAcquisition
            key={renderedRecordingAcquisitionSelection.recordingId ?? 'history'}
            recordingId={renderedRecordingAcquisitionSelection.recordingId}
            subscribe={renderedRecordingAcquisitionSelection.subscribe}
            onSubscribed={recordingSubscriptionSaved}
            onClose={() => {
              recordingAcquisitionSelection.value = null
            }}
            onSource={openDownloadedSource}
          />
        ) : null}
      </section>
    )
  }
})
export default MusicPanel
