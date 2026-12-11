import { ArrowLeft, Disc3, ExternalLink, Film, LoaderCircle, Monitor, Music2, RefreshCw, Search, X } from 'lucide-react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  ServerAudioProperties,
  ServerBrowseRequest,
  ServerLibraryStatus,
  ServerMedia,
  ServerMediaPage,
  ServerMediaPlaybackLink,
} from '@/shared/api/generated'
import { fieldValue, forwardEvent, optionValue } from '@/shared/form-controls'
import { localizedError } from '@/shared/i18n'
import { mediaServers } from './server-connections'
import './ServerLibraryPanel.css'
import {
  afterRender,
  component,
  derived,
  desktopStrings,
  elementRef,
  state as observableState,
} from '@/shared/controller'

const ServerLibraryPanel = component<
  { configured: boolean; revision: number } & { onSettings?: (...args: []) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const status = observableState<ServerLibraryStatus | null>(null),
    result = observableState<ServerMediaPage | null>(null),
    query = observableState(''),
    library = observableState(''),
    selected = observableState<ServerMedia | null>(null),
    parent = observableState<ServerMedia | null>(null),
    playback = observableState<ServerMediaPlaybackLink | null>(null),
    artworkSrc = observableState(''),
    playbackError = observableState('')
  const server = observableState('legacy')
  const available = derived(() =>
    server.value === 'legacy'
      ? props.configured
      : !!mediaServers.value.find((item) => item.config.id === server.value)?.config.enabled,
  )
  const canScanLibrary = derived(
    () =>
      status.value?.current &&
      ['jellyfin', 'emby', 'plex', 'vyo', 'trimemedia', 'ugreen_internal', 'zspace'].includes(status.value.server_kind),
  )
  const request = observableState<ServerBrowseRequest>({
    server_id: null,
    library_id: null,
    series_id: null,
    album_id: null,
    query: '',
    page: 1,
  })
  const loading = observableState(false),
    busy = observableState(false),
    errorDetail = observableState<unknown>(null),
    dialog = elementRef<HTMLDialogElement | null>(null)
  const error = derived(() => (errorDetail.value ? errorMessage(errorDetail.value) : ''))
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  const unknown = () => t('musicUnknown')
  const artists = (item: ServerMedia) =>
    item.music?.album_artists.length
      ? item.music.album_artists.join(' · ')
      : item.music?.artists.join(' · ') || unknown()
  function audio(properties: ServerAudioProperties) {
    return [
      properties.codec || unknown(),
      properties.sample_rate_hz == null ? '' : t('musicServerSampleRate', { value: properties.sample_rate_hz }),
      properties.bit_depth == null ? '' : t('musicServerBitDepth', { value: properties.bit_depth }),
      properties.bitrate_bps == null
        ? ''
        : t('musicServerBitrate', {
            value: new Intl.NumberFormat(locale.value, { maximumFractionDigits: 1 }).format(
              properties.bitrate_bps / 1000,
            ),
          }),
      properties.channels == null ? '' : t('musicServerChannels', { value: properties.channels }),
    ]
      .filter(Boolean)
      .join(' · ')
  }
  let generation = 0,
    actionVersion = 0,
    detailVersion = 0,
    disposed = false
  async function load(next = request.value) {
    if (!desktop) return
    const current = ++generation
    loading.value = true
    try {
      const target = server.value
      next = { ...next, server_id: target === 'legacy' ? null : target }
      const [inventory, items] = await Promise.all([
        target === 'legacy'
          ? api({ type: 'server_library_status' })
          : api({ type: 'server_library_status_on', args: { server_id: target } }),
        api({ type: 'server_library_items', args: { request: next } }),
      ])
      if (current === generation && !disposed) {
        status.value = inventory
        result.value = items
        request.value = { ...next }
        errorDetail.value = null
      }
    } catch (error) {
      if (current === generation && !disposed) errorDetail.value = error
    } finally {
      if (current === generation && !disposed) loading.value = false
    }
  }
  async function action(kind: 'sync' | 'refresh', libraryId?: string) {
    if (busy.value) return
    const target = server.value,
      version = actionVersion
    busy.value = true
    errorDetail.value = null
    try {
      if (kind === 'sync')
        await (target === 'legacy'
          ? api({ type: 'sync_server_library' })
          : api({ type: 'sync_server_library_on', args: { server_id: target } }))
      else await api({ type: 'refresh_server_library_on', args: { server_id: target, library_id: libraryId } })
      if (version === actionVersion && !disposed) await load()
    } catch (error) {
      if (version === actionVersion && !disposed) errorDetail.value = error
    } finally {
      if (version === actionVersion && !disposed) busy.value = false
    }
  }
  function sync() {
    return action('sync')
  }
  function refresh() {
    return action('refresh')
  }
  function scanLibrary() {
    if (canScanLibrary.value && library.value) return action('refresh', library.value)
  }
  function changeServer() {
    generation++
    actionVersion++
    busy.value = false
    status.value = null
    result.value = null
    errorDetail.value = null
    library.value = ''
    query.value = ''
    parent.value = null
    selected.value = null
    artworkSrc.value = ''
    playback.value = null
    playbackError.value = ''
    dialog.value?.close()
    void load({
      server_id: server.value === 'legacy' ? null : server.value,
      library_id: null,
      series_id: null,
      album_id: null,
      query: '',
      page: 1,
    })
  }
  async function cancel() {
    const job = status.value?.job_id,
      version = actionVersion
    if (!job) return
    try {
      await api({ type: 'cancel_job', args: { id: job } })
      if (version === actionVersion && !disposed) await load()
    } catch (error) {
      if (version === actionVersion && !disposed) errorDetail.value = error
    }
  }
  function search() {
    void load({ ...request.value, query: query.value.trim(), page: 1 })
  }
  function changeLibrary() {
    parent.value = null
    query.value = ''
    void load({
      server_id: request.value.server_id,
      library_id: library.value || null,
      series_id: null,
      album_id: null,
      query: '',
      page: 1,
    })
  }
  function showChildren(item: ServerMedia) {
    parent.value = item
    query.value = ''
    void load({
      server_id: request.value.server_id,
      library_id: item.library_id,
      series_id: item.kind === 'tv' ? item.id : null,
      album_id: item.kind === 'album' ? item.id : null,
      query: '',
      page: 1,
    })
  }
  function back() {
    parent.value = null
    query.value = ''
    void load({
      server_id: request.value.server_id,
      library_id: library.value || null,
      series_id: null,
      album_id: null,
      query: '',
      page: 1,
    })
  }
  async function details(item: ServerMedia) {
    const version = ++detailVersion
    selected.value = item
    artworkSrc.value = ''
    playback.value = null
    playbackError.value = ''
    await afterRender()
    dialog.value?.showModal()
    if (!['jellyfin', 'emby', 'plex'].includes(status.value?.server_kind ?? '')) return
    const serverId = server.value === 'legacy' ? null : server.value
    const isCurrent = () => version === detailVersion && selected.value?.id === item.id && !disposed
    if (status.value?.current) {
      void api({
        type: 'server_media_artwork',
        args: { request: { server_id: serverId, library_id: item.library_id, item_id: item.id } },
      })
        .then((artwork) => {
          if (artwork?.mime === 'image/jpeg' && isCurrent()) artworkSrc.value = `data:image/jpeg;base64,${artwork.data}`
        })
        .catch(() => {})
    }
    try {
      const link = await api({
        type: 'server_media_playback_link',
        args: {
          request: {
            server_id: serverId,
            item_id: item.id,
          },
        },
      })
      if (isCurrent()) playback.value = link
    } catch (error) {
      if (isCurrent()) playbackError.value = errorMessage(error)
    }
  }
  function closeDetails() {
    detailVersion++
    selected.value = null
    artworkSrc.value = ''
  }
  scope.watch(
    () => props.revision,
    () => void load(),
    { immediate: true },
  )
  scope.watch(mediaServers, () => {
    if (server.value !== 'legacy' && !mediaServers.value.some((item) => item.config.id === server.value)) {
      server.value = 'legacy'
      changeServer()
    } else void load()
  })
  const timer = setInterval(() => {
    if (status.value?.syncing && !document.hidden) void load()
  }, 1500)
  scope.dispose(() => {
    disposed = true
    generation++
    actionVersion++
    clearInterval(timer)
    dialog.value?.close()
  })
  return () => {
    const renderedMediaServers = mediaServers.value
    const renderedServer = server.value
    const renderedAvailable = available.value
    const renderedBusy = busy.value
    const renderedStatus = status.value
    const renderedError = error.value
    const renderedParent = parent.value
    const renderedLoading = loading.value
    const renderedLibrary = library.value
    const renderedCanScanLibrary = canScanLibrary.value
    const renderedQuery = query.value
    const renderedResult = result.value
    const renderedRequest = request.value
    const renderedSelected = selected.value
    const renderedDialog = dialog.value
    const renderedArtworkSrc = artworkSrc.value
    const renderedPlayback = playback.value
    const renderedPlaybackError = playbackError.value
    return (
      <>
        <section aria-label={t('serverLibrary')} data-screen-server-library-panel={''}>
          {renderedMediaServers.length ? (
            <label data-screen-server-library-panel={''}>
              {t('serverSelect')}
              <select
                data-screen-server-library-panel={''}
                value={renderedServer ?? ''}
                onChange={($event) => {
                  server.value = fieldValue($event.currentTarget, 'text')
                  ;(($event) => {
                    forwardEvent(changeServer, $event)
                  })($event)
                }}
              >
                <option value={'legacy'} data-screen-server-library-panel={''}>
                  {t('serverLegacy')}
                </option>
                {renderedMediaServers.map((item) => (
                  <option key={item.config.id} data-screen-server-library-panel={''} {...optionValue(item.config.id)}>
                    {item.config.name}
                    {item.config.enabled ? '' : ` · ${t('disabled')}`}
                  </option>
                ))}
              </select>
            </label>
          ) : null}
          <div className={'section-heading library-actions'} data-screen-server-library-panel={''}>
            <p className={'helper'} data-screen-server-library-panel={''}>
              {t('serverLibraryIntro')}
            </p>
            <div className={'card-actions'} data-screen-server-library-panel={''}>
              <button
                type={'button'}
                disabled={!desktop || !renderedAvailable || renderedBusy}
                onClick={($event) => {
                  forwardEvent(refresh, $event)
                }}
                className={'button secondary'}
                data-screen-server-library-panel={''}
              >
                <RefreshCw size={15} />
                {t('refreshServer')}
              </button>
              <button
                type={'button'}
                disabled={!desktop || !renderedAvailable || renderedBusy || renderedStatus?.syncing}
                onClick={($event) => {
                  forwardEvent(sync, $event)
                }}
                className={'button primary'}
                data-screen-server-library-panel={''}
              >
                {renderedStatus?.syncing ? <LoaderCircle size={15} className={'spin'} /> : <RefreshCw size={15} />}{' '}
                {t('syncServerLibrary')}
              </button>
            </div>
          </div>
          {renderedError ? (
            <div role={'alert'} className={'error-banner'} data-screen-server-library-panel={''}>
              {renderedError}
            </div>
          ) : null}
          {renderedStatus?.error_code ? (
            <div role={'alert'} className={'error-banner'} data-screen-server-library-panel={''}>
              <p data-screen-server-library-panel={''}>{t('serverSyncFailed')}</p>
              <p data-screen-server-library-panel={''}>
                {localizedError(renderedStatus.error_code, t('errorService'))}
              </p>
            </div>
          ) : null}
          {renderedStatus?.synced_at && !renderedStatus.current ? (
            <p role={'status'} className={'info-note'} data-screen-server-library-panel={''}>
              {t('serverOldConnection')}
            </p>
          ) : null}
          {renderedStatus?.syncing ? (
            <div role={'status'} className={'loading-line'} data-screen-server-library-panel={''}>
              <LoaderCircle size={15} className={'spin'} />
              {t('serverSyncing')}
              <button
                type={'button'}
                onClick={($event) => {
                  forwardEvent(cancel, $event)
                }}
                className={'text-button'}
                data-screen-server-library-panel={''}
              >
                {t('cancelJob')}
              </button>
            </div>
          ) : null}
          {renderedStatus?.synced_at ? (
            <section className={'panel library-scan-report'} data-screen-server-library-panel={''}>
              <strong data-screen-server-library-panel={''}>{t('serverSummary', renderedStatus)}</strong>
              {renderedStatus.albums != null || renderedStatus.tracks != null ? (
                <p data-screen-server-library-panel={''}>
                  {t('musicServerSummary', { albums: renderedStatus.albums ?? 0, tracks: renderedStatus.tracks ?? 0 })}
                </p>
              ) : null}
              <p data-screen-server-library-panel={''}>
                {t('serverSyncedAt', { date: date(renderedStatus.synced_at) })}
                {' · '}
                {renderedStatus.server_kind}
              </p>
              <small data-screen-server-library-panel={''}>{t('serverSyncOffline')}</small>
            </section>
          ) : null}
          {renderedStatus?.enabled ? (
            <p className={'helper'} data-screen-server-library-panel={''}>
              {t(renderedServer === 'legacy' ? 'serverSyncHint' : 'serverCoverageHint')}
            </p>
          ) : null}
          {renderedParent ? (
            <button
              type={'button'}
              onClick={($event) => {
                forwardEvent(back, $event)
              }}
              className={'text-button server-back'}
              data-screen-server-library-panel={''}
            >
              <ArrowLeft size={16} />
              {t('serverBack')}
              {' · '}
              {renderedParent.title}
            </button>
          ) : null}
          {renderedStatus?.synced_at ? (
            <form
              onSubmit={($event) => {
                $event.preventDefault()
                forwardEvent(search, $event)
              }}
              className={'toolbar server-filters'}
              data-screen-server-library-panel={''}
            >
              <label data-screen-server-library-panel={''}>
                {t('serverLibraries')}
                <select
                  disabled={renderedLoading}
                  data-screen-server-library-panel={''}
                  value={renderedLibrary ?? ''}
                  onChange={($event) => {
                    library.value = fieldValue($event.currentTarget, 'text')
                    ;(($event) => {
                      forwardEvent(changeLibrary, $event)
                    })($event)
                  }}
                >
                  <option value={''} data-screen-server-library-panel={''}>
                    {t('serverAllLibraries')}
                  </option>
                  {renderedStatus.libraries.map((item) => (
                    <option key={item.id} data-screen-server-library-panel={''} {...optionValue(item.id)}>
                      {item.name}
                    </option>
                  ))}
                </select>
              </label>
              {renderedCanScanLibrary ? (
                <button
                  type={'button'}
                  disabled={!renderedAvailable || renderedBusy || renderedLoading || !renderedLibrary}
                  onClick={($event) => {
                    forwardEvent(scanLibrary, $event)
                  }}
                  className={'button secondary'}
                  data-screen-server-library-panel={''}
                >
                  <RefreshCw size={15} />
                  {t('scanSelectedServerLibrary')}
                </button>
              ) : null}
              <div className={'search-field'} data-screen-server-library-panel={''}>
                <Search size={17} />
                <input
                  maxLength={200}
                  aria-label={t('serverSearch')}
                  placeholder={t('serverSearch')}
                  data-screen-server-library-panel={''}
                  value={renderedQuery ?? ''}
                  onChange={($event) => {
                    query.value = $event.currentTarget.value
                  }}
                />
                <button
                  type={'submit'}
                  aria-label={t('searchAction')}
                  className={'icon-button'}
                  data-screen-server-library-panel={''}
                >
                  <Search size={16} />
                </button>
              </div>
            </form>
          ) : null}
          {renderedLoading ? (
            <p role={'status'} className={'loading-line'} data-screen-server-library-panel={''}>
              {t('loading')}
            </p>
          ) : null}
          {renderedResult?.items.length ? (
            <div className={'panel'} data-screen-server-library-panel={''}>
              {renderedResult.items.map((item) => (
                <article
                  key={`${item.library_id}:${item.id}`}
                  className={'library-row server-item'}
                  data-screen-server-library-panel={''}
                >
                  {item.kind === 'tv' ? (
                    <Monitor size={25} />
                  ) : item.kind === 'album' ? (
                    <Disc3 size={25} />
                  ) : item.kind === 'track' ? (
                    <Music2 size={25} />
                  ) : (
                    <Film size={25} />
                  )}
                  <div data-screen-server-library-panel={''}>
                    <h3 data-screen-server-library-panel={''}>
                      {item.title} <span data-screen-server-library-panel={''}>{item.year}</span>
                    </h3>
                    {item.kind === 'episode' ? (
                      <p className={'helper'} data-screen-server-library-panel={''}>
                        {item.series_title}
                        {' · '}
                        {t('serverSeasonEpisode', {
                          season: item.season ?? '?',
                          episodes: item.episodes.join(', ') || '?',
                        })}
                      </p>
                    ) : null}
                    {item.music ? (
                      <>
                        <p className={'helper'} data-screen-server-library-panel={''}>
                          {artists(item)}
                          {item.kind === 'album' ? (
                            <span data-screen-server-library-panel={''}>
                              {' · '}
                              {t('musicServerReportedTracks', { count: item.music.track_count ?? unknown() })}
                            </span>
                          ) : null}
                        </p>
                        {item.kind === 'track' ? (
                          <p className={'helper'} data-screen-server-library-panel={''}>
                            {item.music.album_title}
                            {' · '}
                            {t('musicServerTrackPosition', {
                              disc: item.music.disc ?? unknown(),
                              position: item.music.position ?? unknown(),
                            })}
                          </p>
                        ) : null}
                        <p className={'helper'} data-screen-server-library-panel={''}>
                          {item.music.release_id
                            ? `${t('musicServerRelease')}: ${item.music.release_id}`
                            : t('musicServerEdition_unknown')}
                        </p>
                      </>
                    ) : (
                      <p className={'helper'} data-screen-server-library-panel={''}>
                        {item.tmdb_id ? `TMDB ${item.tmdb_id}` : t('serverUnmatched')}
                        {item.recognition.resolution ? (
                          <span data-screen-server-library-panel={''}>
                            {' · '}
                            {item.recognition.resolution}
                            {'p'}
                          </span>
                        ) : null}
                      </p>
                    )}
                    {!item.paths.length ? (
                      <p className={'helper'} data-screen-server-library-panel={''}>
                        {t('serverMetadataOnly')}
                      </p>
                    ) : null}
                  </div>
                  {item.kind === 'tv' || item.kind === 'album' ? (
                    <button
                      type={'button'}
                      onClick={() => {
                        showChildren(item)
                      }}
                      className={'button secondary small-button'}
                      data-screen-server-library-panel={''}
                    >
                      {t(item.kind === 'album' ? 'musicServerTracks' : 'serverEpisodes')}
                    </button>
                  ) : null}
                  <button
                    type={'button'}
                    onClick={() => {
                      details(item)
                    }}
                    className={'button secondary small-button'}
                    data-screen-server-library-panel={''}
                  >
                    {t('serverItemDetails')}
                  </button>
                </article>
              ))}
            </div>
          ) : !renderedLoading ? (
            <div className={'panel empty-state'} data-screen-server-library-panel={''}>
              <span className={'empty-icon'} data-screen-server-library-panel={''}>
                <Monitor size={34} />
              </span>
              <h3 data-screen-server-library-panel={''}>
                {renderedStatus?.synced_at
                  ? renderedParent
                    ? t(renderedParent.kind === 'album' ? 'musicServerNoTracks' : 'serverNoEpisodes')
                    : t('serverNoResults')
                  : t('serverLibrary')}
              </h3>
              <p data-screen-server-library-panel={''}>{t('serverNoSnapshot')}</p>
              {!renderedAvailable ? (
                <button
                  type={'button'}
                  onClick={() => {
                    props.onSettings?.()
                  }}
                  className={'button secondary'}
                  data-screen-server-library-panel={''}
                >
                  {t('openSettings')}
                </button>
              ) : null}
            </div>
          ) : null}
          {renderedResult && renderedResult.pages > 1 ? (
            <div className={'library-pagination'} data-screen-server-library-panel={''}>
              <button
                type={'button'}
                disabled={renderedLoading || renderedResult.page <= 1}
                onClick={() => {
                  load({ ...renderedRequest, page: renderedResult.page - 1 })
                }}
                className={'button secondary'}
                data-screen-server-library-panel={''}
              >
                {t('previousPage')}
              </button>
              <span data-screen-server-library-panel={''}>
                {t('libraryPage', { page: renderedResult.page, pages: renderedResult.pages })}
              </span>
              <button
                type={'button'}
                disabled={renderedLoading || renderedResult.page >= renderedResult.pages}
                onClick={() => {
                  load({ ...renderedRequest, page: renderedResult.page + 1 })
                }}
                className={'button secondary'}
                data-screen-server-library-panel={''}
              >
                {t('nextPage')}
              </button>
            </div>
          ) : null}
        </section>
        <dialog
          ref={dialog.attach}
          aria-label={t('serverItemDetails')}
          onClose={($event) => {
            forwardEvent(closeDetails, $event)
          }}
          className={'modal library-dialog'}
          data-screen-server-library-panel={''}
        >
          {renderedSelected ? (
            <>
              <button
                type={'button'}
                aria-label={t('close')}
                onClick={() => {
                  renderedDialog?.close()
                }}
                className={'icon-button modal-close'}
                data-screen-server-library-panel={''}
              >
                <X size={19} />
              </button>
              <div className={'server-detail-heading'} data-screen-server-library-panel={''}>
                {renderedArtworkSrc ? (
                  <img
                    src={renderedArtworkSrc}
                    alt={''}
                    onError={() => {
                      artworkSrc.value = ''
                    }}
                    data-screen-server-library-panel={''}
                  />
                ) : null}
                <div data-screen-server-library-panel={''}>
                  <h2 data-screen-server-library-panel={''}>{renderedSelected.title}</h2>
                  <p data-screen-server-library-panel={''}>{renderedSelected.overview || t('noOverview')}</p>
                </div>
              </div>
              {renderedPlayback || renderedPlaybackError ? (
                <div className={'server-playback'} data-screen-server-library-panel={''}>
                  {renderedPlayback ? (
                    <a
                      href={renderedPlayback.url}
                      target={'_blank'}
                      rel={'noopener noreferrer'}
                      className={'button primary'}
                      data-screen-server-library-panel={''}
                    >
                      <ExternalLink size={15} />
                      {t('serverOpenPlayback')}
                    </a>
                  ) : (
                    <p role={'status'} className={'helper'} data-screen-server-library-panel={''}>
                      {renderedPlaybackError}
                    </p>
                  )}
                </div>
              ) : null}
              {renderedSelected.music ? (
                <>
                  <dl className={'server-music-facts'} data-screen-server-library-panel={''}>
                    <div data-screen-server-library-panel={''}>
                      <dt data-screen-server-library-panel={''}>{t('musicServerArtists')}</dt>
                      <dd data-screen-server-library-panel={''}>
                        {renderedSelected.music.artists.join(' · ') || unknown()}
                      </dd>
                    </div>
                    <div data-screen-server-library-panel={''}>
                      <dt data-screen-server-library-panel={''}>{t('musicServerAlbumArtists')}</dt>
                      <dd data-screen-server-library-panel={''}>
                        {renderedSelected.music.album_artists.join(' · ') || unknown()}
                      </dd>
                    </div>
                    <div data-screen-server-library-panel={''}>
                      <dt data-screen-server-library-panel={''}>{t('musicServerAlbum')}</dt>
                      <dd data-screen-server-library-panel={''}>{renderedSelected.music.album_title || unknown()}</dd>
                    </div>
                    {renderedSelected.kind === 'album' ? (
                      <div data-screen-server-library-panel={''}>
                        <dt data-screen-server-library-panel={''}>
                          {t('musicServerReportedTracks', { count: renderedSelected.music.track_count ?? unknown() })}
                        </dt>
                      </div>
                    ) : (
                      <div data-screen-server-library-panel={''}>
                        <dt data-screen-server-library-panel={''}>
                          {t('musicServerTrackPosition', {
                            disc: renderedSelected.music.disc ?? unknown(),
                            position: renderedSelected.music.position ?? unknown(),
                          })}
                        </dt>
                      </div>
                    )}
                    {[
                      { key: 'release_id', label: 'musicServerRelease' },
                      { key: 'release_group_id', label: 'musicServerReleaseGroup' },
                      { key: 'recording_id', label: 'musicServerRecording' },
                      { key: 'release_track_id', label: 'musicServerReleaseTrack' },
                    ].map((identity) => (
                      <div key={identity.key} data-screen-server-library-panel={''}>
                        <dt data-screen-server-library-panel={''}>{t(identity.label)}</dt>
                        <dd data-screen-server-library-panel={''}>
                          {renderedSelected.music?.[
                            identity.key as 'release_id' | 'release_group_id' | 'recording_id' | 'release_track_id'
                          ] ?? unknown()}
                        </dd>
                      </div>
                    ))}
                  </dl>
                  <h3 data-screen-server-library-panel={''}>{t('musicServerAudio')}</h3>
                  {renderedSelected.music.audio.map((properties, index) => (
                    <p key={index} data-screen-server-library-panel={''}>
                      {audio(properties)}
                    </p>
                  ))}
                  {!renderedSelected.music.audio.length ? (
                    <p className={'helper'} data-screen-server-library-panel={''}>
                      {t('musicServerAudioUnknown')}
                    </p>
                  ) : null}
                  <p className={'info-note'} data-screen-server-library-panel={''}>
                    {t('musicServerAudioHint')}
                  </p>
                </>
              ) : null}
              <h3 data-screen-server-library-panel={''}>{t('serverPaths')}</h3>
              {renderedSelected.paths.map((path) => (
                <p key={path} className={'file-path'} data-screen-server-library-panel={''}>
                  {path}
                </p>
              ))}
              {!renderedSelected.paths.length ? (
                <p className={'helper'} data-screen-server-library-panel={''}>
                  {t('serverMetadataOnly')}
                </p>
              ) : null}
              <p className={'helper'} data-screen-server-library-panel={''}>
                {t('serverPathHint')}
              </p>
            </>
          ) : null}
        </dialog>
      </>
    )
  }
})
export default ServerLibraryPanel
