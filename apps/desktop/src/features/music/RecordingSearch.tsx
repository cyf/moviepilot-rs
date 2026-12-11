import { Button, Input, useRestoreFocusTarget } from '@fluentui/react-components'
import { ChevronRightRegular, HistoryRegular, MusicNote2Regular, SearchRegular } from '@fluentui/react-icons'
import type { MusicRecording, MusicRecordingPage } from '@/shared/api/generated'
import { MusicFeedback, MusicPagination, type TranslateMusic } from './DetailControls'
import './music-controls.css'

export function RecordingSearch({
  query,
  appliedQuery,
  result,
  busy,
  error,
  desktop,
  edit,
  search,
  retry,
  changePage,
  open,
  history,
  t,
}: {
  query: string
  appliedQuery: string
  result: MusicRecordingPage | null
  busy: boolean
  error: string
  desktop: boolean
  edit: (query: string) => void
  search: () => void
  retry: () => void
  changePage: (page: number) => void
  open: (recording: MusicRecording) => void
  history: () => void
  t: TranslateMusic
}) {
  const title = t('musicRecordings')
  const restoreFocus = useRestoreFocusTarget()
  return (
    <section className="music-recording-search" aria-label={title} aria-busy={busy}>
      <div className="music-search-actions">
        <form
          onSubmit={(event) => {
            event.preventDefault()
            search()
          }}
        >
          <Input
            value={query}
            aria-label={t('musicRecordingSearch')}
            placeholder={t('musicRecordingSearch')}
            maxLength={200}
            required
            onChange={(_, { value }) => edit(value)}
          />
          <Button
            type="submit"
            appearance="subtle"
            icon={<SearchRegular />}
            aria-label={t('searchAction')}
            disabled={busy || !desktop || !query.trim()}
          />
        </form>
        <Button appearance="subtle" icon={<HistoryRegular />} disabled={!desktop} onClick={history}>
          {t('recordingAcquisitionHistory')}
        </Button>
      </div>
      <MusicFeedback loading={busy} error={error} retry={retry} t={t} />
      {result && (
        <div className="music-detail-heading-row">
          <h2>{t('musicResults', { query: appliedQuery })}</h2>
          <span className="music-detail-muted">{t('browseTotal', { count: result.total })}</span>
        </div>
      )}
      {result?.recordings.length ? (
        <ul className="music-detail-list">
          {result.recordings.map((recording) => {
            const duration = recording.length_seconds
            const artist = recording.artist_name || t('musicUnknown')
            const name = [recording.title, recording.artist_name, recording.disambiguation, recording.id]
              .filter(Boolean)
              .join(' · ')
            return (
              <li key={recording.id}>
                <Button
                  {...restoreFocus}
                  className="recording-result music-recording-row-button"
                  appearance="subtle"
                  aria-label={t('musicRecordingOpen', { name })}
                  onClick={() => open(recording)}
                >
                  <MusicNote2Regular className="music-detail-row-icon" aria-hidden />
                  <span className="music-detail-row-copy">
                    <strong>{recording.title}</strong>
                    <small>{[artist, recording.disambiguation].filter(Boolean).join(' · ')}</small>
                  </span>
                  <span className="music-recording-row-meta">
                    {duration != null && (
                      <small>
                        {Math.floor(duration / 60)}:{String(duration % 60).padStart(2, '0')}
                      </small>
                    )}
                    {recording.first_release_date && <small>{recording.first_release_date}</small>}
                  </span>
                  <ChevronRightRegular aria-hidden />
                </Button>
              </li>
            )
          })}
        </ul>
      ) : (
        !busy &&
        !error &&
        (result ? (
          <h3 className="music-recording-empty">{t('musicRecordingEmpty')}</h3>
        ) : (
          <p className="music-detail-muted">{t(desktop ? 'musicRecordingStartHint' : 'previewNotice')}</p>
        ))
      )}
      {result && (
        <MusicPagination
          page={result.page}
          pages={result.pages}
          label={title}
          disabled={busy}
          change={changePage}
          t={t}
        />
      )}
    </section>
  )
}
