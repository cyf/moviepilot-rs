import { LoaderCircle, RefreshCw, Server } from 'lucide-react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { MusicServerPresence } from '@/shared/api/generated'
import { forwardEvent } from '@/shared/form-controls'
import { localizedError } from '@/shared/i18n'
import './MusicServerPresence.css'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'

const MusicServerPresencePanel = component<{ targetId?: string; presence?: MusicServerPresence | null }>(
  (scope, props) => {
    const { t, locale } = desktopStrings()
    const saved = observableState<MusicServerPresence | null>(null)
    const busy = observableState(false)
    const failure = observableState<unknown>(null)
    const value = derived(() => props.presence ?? saved.value)
    const date = (timestamp: string) => new Date(timestamp).toLocaleString(locale.value)
    let generation = 0
    let disposed = false
    async function load() {
      if (!desktop || !props.targetId) return
      const targetId = props.targetId
      const current = ++generation
      busy.value = true
      failure.value = null
      try {
        const response = await api({ type: 'music_server_presence', args: { target_id: targetId } })
        if (disposed || current !== generation || targetId !== props.targetId) return
        saved.value = response?.target_id === targetId && Array.isArray(response.sources) ? response : null
      } catch (reason) {
        if (!disposed && current === generation) failure.value = reason
      } finally {
        if (!disposed && current === generation) busy.value = false
      }
    }
    scope.watch(
      () => props.targetId,
      () => {
        generation++
        saved.value = null
        failure.value = null
        busy.value = false
        void load()
      },
      { immediate: true },
    )
    scope.dispose(() => {
      disposed = true
      generation++
    })
    return () => {
      const renderedBusy = busy.value
      const renderedTargetId = props.targetId
      const renderedFailure = failure.value
      const renderedValue = value.value
      return (
        <section
          aria-label={t('musicServerPresenceHeading')}
          aria-busy={renderedBusy}
          className={'music-server-presence'}
          data-screen-music-server-presence={''}
        >
          <div className={'section-heading'} data-screen-music-server-presence={''}>
            <h3 data-screen-music-server-presence={''}>
              <Server size={16} />
              {t('musicServerPresenceHeading')}
            </h3>
            {renderedTargetId ? (
              <button
                type={'button'}
                disabled={renderedBusy || !desktop}
                onClick={($event) => {
                  forwardEvent(load, $event)
                }}
                className={'button secondary small-button'}
                data-screen-music-server-presence={''}
              >
                <RefreshCw size={14} />
                {t('musicServerPresenceRefresh')}
              </button>
            ) : null}
          </div>
          <p className={'helper'} data-screen-music-server-presence={''}>
            {t('musicServerPresenceHint')}
          </p>
          {renderedBusy ? (
            <p role={'status'} className={'loading-line'} data-screen-music-server-presence={''}>
              <LoaderCircle size={14} className={'spin'} />
              {t('loading')}
            </p>
          ) : null}
          {renderedFailure ? (
            <p role={'alert'} className={'error-banner'} data-screen-music-server-presence={''}>
              {errorMessage(renderedFailure)}
            </p>
          ) : null}
          {renderedValue ? (
            <>
              {!renderedValue.current ? (
                <p role={'status'} className={'info-note'} data-screen-music-server-presence={''}>
                  {t('musicServerPresenceStale')}
                </p>
              ) : renderedValue.sources.length ? (
                <p role={'status'} className={'info-note'} data-screen-music-server-presence={''}>
                  {t(
                    renderedValue.exact_edition_present
                      ? 'musicServerPresenceExact'
                      : renderedValue.reported_present
                        ? 'musicServerPresencePresent'
                        : 'musicServerPresenceAbsent',
                  )}
                </p>
              ) : null}
              {!renderedValue.sources.length ? (
                <p className={'helper'} data-screen-music-server-presence={''}>
                  {t('musicServerPresenceNone')}
                </p>
              ) : null}
              {renderedValue.sources.map((source) => (
                <article
                  key={source.server_id}
                  data-server-id={source.server_id}
                  className={'music-server-source'}
                  data-screen-music-server-presence={''}
                >
                  <h4 data-screen-music-server-presence={''}>
                    {source.name}{' '}
                    <span className={'helper'} data-screen-music-server-presence={''}>
                      {source.kind}
                    </span>
                  </h4>
                  {source.error_code ? (
                    <p className={'music-server-error'} data-screen-music-server-presence={''}>
                      {localizedError(source.error_code, t('errorService'))}
                    </p>
                  ) : null}
                  {source.synced_at ? (
                    <p className={'helper'} data-screen-music-server-presence={''}>
                      {t('musicServerPresenceSavedAt', { date: date(source.synced_at) })}
                    </p>
                  ) : null}
                  {source.albums.length ? (
                    <ul data-screen-music-server-presence={''}>
                      {source.albums.map((album) => (
                        <li
                          key={`${album.library_id}:${album.item_id}`}
                          data-server-album-id={album.item_id}
                          data-screen-music-server-presence={''}
                        >
                          <strong data-screen-music-server-presence={''}>{album.title}</strong>
                          <p data-screen-music-server-presence={''}>{album.artists.join(' · ')}</p>
                          <p data-screen-music-server-presence={''}>
                            {t('musicServerPresenceCounts', {
                              reported: album.reported_tracks ?? t('musicUnknown'),
                              expected: album.expected_tracks,
                            })}
                          </p>
                          <span className={'badge'} data-screen-music-server-presence={''}>
                            {t(album.reported_present ? 'musicServerPresenceMatched' : 'musicServerPresenceIncomplete')}
                          </span>
                          <p className={'helper'} data-screen-music-server-presence={''}>
                            {t(`musicServerEdition_${album.edition}`)}
                          </p>
                        </li>
                      ))}
                    </ul>
                  ) : source.current ? (
                    <p className={'helper'} data-screen-music-server-presence={''}>
                      {t('musicServerPresenceNoMatch')}
                    </p>
                  ) : null}
                </article>
              ))}
              <p className={'helper'} data-screen-music-server-presence={''}>
                {t('musicServerPresenceChecked', { date: date(renderedValue.checked_at) })}
              </p>
            </>
          ) : !renderedBusy && !renderedFailure ? (
            <p className={'helper'} data-screen-music-server-presence={''}>
              {t('musicServerPresenceUnavailable')}
            </p>
          ) : null}
        </section>
      )
    }
  },
)
export default MusicServerPresencePanel
