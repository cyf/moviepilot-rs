import { Button, MessageBar, MessageBarActions, MessageBarBody, Spinner } from '@fluentui/react-components'
import { ArrowClockwiseRegular, PlayRegular, StopRegular } from '@fluentui/react-icons'
import type { MusicBatchRecognitionPage, MusicBatchRecognitionRun } from '@/shared/api/generated'
import { MusicFeedback, MusicPagination, type TranslateMusic } from './DetailControls'
import { MusicDialog } from './MusicDialog'
import { RecognitionIdentity } from './RecognitionIdentity'

type BatchViewProps = {
  selection: readonly string[]
  run: MusicBatchRecognitionRun | null
  history: MusicBatchRecognitionPage | null
  counts: Record<'saved' | 'reused' | 'unresolved' | 'pending', number>
  runBusy: boolean
  historyBusy: boolean
  starting: boolean
  mutating: boolean
  cancelling: boolean
  manualBusy: boolean
  startError: string
  runError: string
  cancelError: string
  historyError: string
  runStatusError: string
  manualError: { id: string; message: string } | null
  date: (value: string) => string
  score: (value: number) => string
  start: (ids: readonly string[]) => void
  cancel: () => void
  review: (id: string) => void
  open: (id: string) => void
  refresh: () => void
  loadPage: (page: number) => void
  retryHistory: () => void
  retryRun: () => void
  close: () => void
  t: TranslateMusic
}

export function BatchRecognitionView(props: BatchViewProps) {
  const { selection, run, history, t, mutating, date, score } = props
  const running = run?.status === 'running'
  const historyTitle = t('musicBatchHistory')
  const candidatesTitle = t('musicBatchCandidates')
  return (
    <MusicDialog title={t('musicBatchRecognition')} closeLabel={t('close')} close={props.close}>
      <p className="recognition-muted">{t('musicBatchRecognitionHint')}</p>
      {!!selection.length && (
        <section className="recognition-heading" aria-label={t('musicBatchSelection')}>
          <div>
            <strong>{t('musicBatchSelected', { count: selection.length })}</strong>
            {(selection.length === 1 || selection.length > 100) && (
              <p className="recognition-muted">{t('musicBatchSelectionRequired')}</p>
            )}
          </div>
          <Button
            appearance="primary"
            icon={props.starting ? <Spinner size="tiny" /> : <PlayRegular />}
            disabled={mutating || running || selection.length > 100}
            onClick={() => props.start(selection)}
          >
            {t('musicBatchStart')}
          </Button>
        </section>
      )}
      {props.startError && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>
            {props.startError} {t('musicBatchStartFailed')}
          </MessageBarBody>
          <MessageBarActions>
            <Button size="small" disabled={props.historyBusy} onClick={props.refresh}>
              {t('musicBatchRefresh')}
            </Button>
          </MessageBarActions>
        </MessageBar>
      )}
      <MusicFeedback loading={props.runBusy && !run} error={props.runError} retry={props.retryRun} t={t} />
      {run && (
        <section className="recognition-section" aria-label={t('musicBatchRun')} data-run-id={run.id}>
          <div className="recognition-heading">
            <div>
              <h3>{t(`musicBatchState_${run.status}`)}</h3>
              <p className="recognition-muted" role="status">
                {t('musicBatchCounts', props.counts)}
              </p>
            </div>
            <div className="recognition-actions">
              <Button
                size="small"
                icon={<ArrowClockwiseRegular />}
                disabled={props.runBusy || mutating}
                onClick={() => props.open(run.id)}
              >
                {t('musicBatchReload')}
              </Button>
              {running ? (
                <Button
                  size="small"
                  icon={<StopRegular />}
                  disabled={mutating || props.cancelling}
                  onClick={props.cancel}
                >
                  {t('musicBatchCancel')}
                </Button>
              ) : (
                <Button
                  size="small"
                  icon={<PlayRegular />}
                  disabled={mutating || !run.files.length}
                  onClick={() => props.start(run.files.map((file) => file.file_id))}
                >
                  {t('musicBatchRetry')}
                </Button>
              )}
            </div>
          </div>
          <p className="recognition-muted">
            {t('musicBatchCreated', { date: date(run.job.created_at) })}
            {run.finished_at && ` · ${t('musicBatchFinished', { date: date(run.finished_at) })}`}
          </p>
          <p className="recognition-muted">
            {t('musicBatchRunId')} · {run.id}
          </p>
          {props.cancelling && <p role="status">{t('musicBatchCancelling')}</p>}
          {props.runStatusError && <p>{props.runStatusError}</p>}
          <MusicFeedback loading={false} error={props.cancelError} retry={props.cancel} t={t} />
          {run.selected && (
            <section aria-label={t('musicBatchSelectedEdition')}>
              <h4>{t('musicBatchSelectedEdition')}</h4>
              <div className="recognition-row">
                <div>
                  <strong>{run.selected.release.title}</strong>
                  <p className="recognition-muted">
                    {run.selected.release.artist_name || run.selected.album.artist_name}
                  </p>
                  <p className="recognition-muted">
                    {run.selected.release.id} · {run.selected.album.id}
                  </p>
                </div>
                <span>{t('musicBatchScore', { score: score(run.selected.score) })}</span>
              </div>
            </section>
          )}
          <section aria-label={candidatesTitle}>
            <h4>{candidatesTitle}</h4>
            <ul className="recognition-list">
              {run.candidates.map(({ release, album, score: value }) => (
                <li key={release.id} className="recognition-row" data-release-id={release.id}>
                  <div>
                    <strong>{release.title}</strong>
                    <p className="recognition-muted">{release.artist_name || album.artist_name}</p>
                    <p className="recognition-muted">
                      {[release.date, release.country, ...release.formats].filter(Boolean).join(' · ')}
                    </p>
                    <p className="recognition-muted">
                      {t('musicLibraryReleaseIds')} · {release.id}
                    </p>
                    <p className="recognition-muted">
                      {t('musicLibraryReleaseGroupIds')} · {album.id}
                    </p>
                  </div>
                  <span>{t('musicBatchScore', { score: score(value) })}</span>
                </li>
              ))}
            </ul>
            {!run.candidates.length && <p className="recognition-muted">{t('musicBatchNoCandidates')}</p>}
          </section>
          <section aria-label={t('musicBatchFiles')}>
            <h4>{t('musicBatchFiles')}</h4>
            <ul className="recognition-list">
              {run.files.map((file) => (
                <li key={file.file_id} className="recognition-row" data-file-id={file.file_id}>
                  <div>
                    <strong>{file.path}</strong>
                    <p className="recognition-muted">{t(`musicBatchFile_${file.status}`)}</p>
                  </div>
                  <Button
                    size="small"
                    disabled={running || mutating}
                    disabledFocusable={props.manualBusy}
                    aria-label={t('musicBatchReviewFile', { path: file.path })}
                    onClick={() => props.review(file.file_id)}
                  >
                    {t('musicBatchManual')}
                  </Button>
                  {file.binding && (
                    <details>
                      <summary>{t('musicRecognitionCurrent')}</summary>
                      <RecognitionIdentity candidate={file.binding.candidate} t={t} />
                    </details>
                  )}
                  {props.manualError?.id === file.file_id && (
                    <MusicFeedback
                      loading={false}
                      error={props.manualError.message}
                      retry={() => props.review(file.file_id)}
                      t={t}
                    />
                  )}
                </li>
              ))}
            </ul>
          </section>
        </section>
      )}
      <section className="recognition-section" aria-label={historyTitle}>
        <div className="recognition-heading">
          <h3>{historyTitle}</h3>
          <Button
            size="small"
            icon={<ArrowClockwiseRegular />}
            disabled={props.historyBusy || mutating}
            onClick={props.refresh}
          >
            {t('musicBatchRefresh')}
          </Button>
        </div>
        <MusicFeedback
          loading={props.historyBusy && !history}
          error={props.historyError}
          retry={props.retryHistory}
          t={t}
        />
        <ul className="recognition-list">
          {history?.items.map((item) => (
            <li className="recognition-row" key={item.id} data-history-id={item.id}>
              <div>
                <Button
                  appearance="transparent"
                  className="recognition-run-link"
                  aria-label={t('musicBatchOpenRun', { id: item.id })}
                  disabled={mutating}
                  onClick={() => props.open(item.id)}
                >
                  {item.selected?.release.title || item.id}
                </Button>
                <p className="recognition-muted">
                  {t('musicBatchCreated', { date: date(item.job.created_at) })} ·{' '}
                  {t('musicBatchSelected', { count: item.files.length })}
                </p>
              </div>
              <span>{t(`musicBatchState_${item.status}`)}</span>
            </li>
          ))}
        </ul>
        {!props.historyBusy && !history?.items.length && !props.historyError && (
          <p className="recognition-muted">{t('musicBatchEmpty')}</p>
        )}
        {history && (
          <MusicPagination
            page={history.page}
            pages={history.pages}
            label={historyTitle}
            disabled={props.historyBusy || mutating}
            change={props.loadPage}
            t={t}
          />
        )}
      </section>
    </MusicDialog>
  )
}
