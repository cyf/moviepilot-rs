import { Badge, Button, ProgressBar } from '@fluentui/react-components'
import { ArrowClockwiseRegular, FolderOpenRegular } from '@fluentui/react-icons'
import type {
  DownloadTaskState,
  MusicAcquisition,
  MusicAudioPolicyReason,
  MusicRecordingAcquisition,
  MusicResourceMatchReason,
} from '@/shared/api/generated'
import { localizedError } from '@/shared/i18n'
import { AppliedAudioRequirements } from './AudioRequirements'
import { MusicFeedback, MusicPagination, type TranslateMusic } from './DetailControls'
import './music-acquisition.css'

type Entry = MusicAcquisition | MusicRecordingAcquisition

export function AcquireHistory<T extends Entry>({
  recording,
  history,
  loading,
  checking,
  submitting,
  targetBusy,
  sourceBusy,
  error,
  sourceError,
  locale,
  load,
  retry,
  check,
  adopt,
  openSource,
  needsReview,
  matchReason,
  policyReason,
  t,
}: {
  recording?: boolean
  history: { items: readonly T[]; page: number; pages: number } | null
  loading: boolean
  checking: boolean
  submitting: boolean
  targetBusy: boolean
  sourceBusy: boolean
  error: string
  sourceError: { id: string; message: string } | null
  locale: string
  load: (page: number) => void
  retry: () => void
  check: () => void
  adopt: (entry: T) => void
  openSource: (id: string) => void
  needsReview: (state: DownloadTaskState) => boolean
  matchReason: (reason: MusicResourceMatchReason) => string
  policyReason: (reason: MusicAudioPolicyReason) => string
  t: TranslateMusic
}) {
  const title = t(recording ? 'recordingAcquisitionHistory' : 'musicAcquisitionHistory')
  const date = (value: string) => new Date(value).toLocaleString(locale)
  const unknown = t('musicAcquisitionUnknown')
  return (
    <section className={recording ? 'recording-acquisition-history' : 'acquisition-history'} aria-label={title}>
      <header className="music-acquire-history-heading">
        <h3>{title}</h3>
        <div>
          <Button
            size="small"
            icon={<ArrowClockwiseRegular />}
            disabled={loading || checking || submitting}
            onClick={() => load(history?.page ?? 1)}
          >
            {t(recording ? 'recordingAcquisitionRefresh' : 'musicAcquisitionRefresh')}
          </Button>
          <Button size="small" disabled={checking || submitting} onClick={check}>
            {t(recording ? 'recordingAcquisitionCheck' : 'musicAcquisitionCheck')}
          </Button>
        </div>
      </header>
      <MusicFeedback loading={loading || checking} error={error} retry={retry} t={t} />
      {history?.items.map((entry) => {
        const { task, target, review } = entry
        const track = 'recording' in target ? target.recording : null
        const album = 'release' in target ? target : null
        const targetTitle = track?.title ?? album?.release.title ?? ''
        const artist = track?.artist_name ?? (album?.release.artist_name || album?.album.artist_name)
        const percent = Math.round(Math.max(0, Math.min(1, Number.isFinite(task.progress) ? task.progress : 0)) * 100)
        const progressLabel = t('musicAcquisitionProgress', { progress: percent })
        const snapshot = review?.candidate
        const snapshotTitle = t('musicResourceReviewSnapshot')
        const reasons = snapshot
          ? [
              ...snapshot.matching.reasons.map(matchReason),
              ...(album ? snapshot.policy_evaluation.reasons.map(policyReason) : []),
            ]
          : []
        return (
          <article
            className={recording ? 'recording-history-row music-acquire-history-row' : 'music-acquire-history-row'}
            data-acquisition-id={entry.id}
            key={entry.id}
          >
            <header className="music-acquire-history-heading">
              <h4>{task.release_title}</h4>
              <Badge
                appearance="tint"
                color={task.state === 'completed' ? 'success' : needsReview(task.state) ? 'warning' : 'informative'}
              >
                {t(`downloadTask_${task.state}`)}
              </Badge>
            </header>
            <Button
              size="small"
              appearance="subtle"
              className="music-acquire-target-link"
              disabled={submitting || (!recording && targetBusy)}
              aria-label={t(recording ? 'recordingAcquisitionReopen' : 'musicAcquisitionOpenTarget', {
                title: targetTitle,
              })}
              onClick={() => adopt(entry)}
            >
              {[artist, targetTitle, track?.id ?? album?.release.id].filter(Boolean).join(' · ')}
            </Button>
            <div className="music-acquire-history-progress">
              <ProgressBar value={percent} max={100} aria-label={progressLabel} />
              <span className="music-acquire-meta">{progressLabel}</span>
            </div>
            <p className="music-acquire-meta">
              {[date(task.created_at), task.requested_directory].filter(Boolean).join(' · ')}
            </p>
            {review && snapshot && (
              <details className="music-acquire-history-snapshot" aria-label={snapshotTitle}>
                <summary>{snapshotTitle}</summary>
                <div>
                  <strong>{snapshot.release.title}</strong>
                  {album && <p>{snapshot.release.indexer}</p>}
                  <p>
                    {t('musicResourceSearchId')}: {review.search_id}
                  </p>
                  <p>
                    {t('musicResourceMatchingVersion')}: {review.matching_version}
                  </p>
                  {album && <p>{t(`musicResourceMatch_${snapshot.matching.status}`)}</p>}
                  <p>{t(review.allow_candidate ? 'musicResourceCandidateAllowed' : 'musicResourceMatchedReviewed')}</p>
                  <p>{t('musicResourceReviewedAt', { date: date(review.reviewed_at) })}</p>
                  {reasons.length > 0 && (
                    <ul className="music-acquire-reasons">
                      {[...new Set(reasons)].map((reason) => (
                        <li key={reason}>{reason}</li>
                      ))}
                    </ul>
                  )}
                  {album && (
                    <>
                      <p>
                        {t(
                          snapshot.policy_evaluation.accepted
                            ? 'musicResourcePolicyAccepted'
                            : 'musicResourcePolicyRejected',
                        )}
                      </p>
                      <dl className="music-acquire-audio-facts">
                        <div>
                          <dt>{t('musicAcquisitionCodecs')}</dt>
                          <dd>{snapshot.audio.codecs.join(' · ') || unknown}</dd>
                        </div>
                        <div>
                          <dt>{t('musicResourceListedQuality')}</dt>
                          <dd>
                            {snapshot.audio.quality == null
                              ? unknown
                              : t(`musicResourceQuality_${snapshot.audio.quality}`)}
                          </dd>
                        </div>
                        <div>
                          <dt>{t('musicResourceListedBitrate')}</dt>
                          <dd>
                            {snapshot.audio.bitrate_bps == null ? unknown : `${snapshot.audio.bitrate_bps / 1000} kbps`}
                          </dd>
                        </div>
                        <div>
                          <dt>{t('musicAcquisitionSampleRate')}</dt>
                          <dd>
                            {snapshot.audio.sample_rate_hz == null ? unknown : `${snapshot.audio.sample_rate_hz} Hz`}
                          </dd>
                        </div>
                        <div>
                          <dt>{t('musicAcquisitionBitDepth')}</dt>
                          <dd>{snapshot.audio.bit_depth ?? unknown}</dd>
                        </div>
                      </dl>
                    </>
                  )}
                  <AppliedAudioRequirements policy={review.policy} locale={locale} t={t} />
                  <p className="music-acquire-meta">
                    {t(recording ? 'recordingAcquisitionIdentityHint' : 'musicAcquisitionListingFacts')}
                  </p>
                </div>
              </details>
            )}
            {task.error_code && (
              <p className="music-acquire-error">{localizedError(task.error_code, t('actionFailed'))}</p>
            )}
            {needsReview(task.state) && <p className="music-acquire-meta">{t('musicAcquisitionReviewNeeded')}</p>}
            {task.state === 'completed' && (
              <Button
                size="small"
                icon={<FolderOpenRegular />}
                className="music-acquire-open-source"
                disabled={sourceBusy || (!!recording && submitting)}
                onClick={() => openSource(task.id)}
              >
                {t('musicAcquisitionOpenSource')}
              </Button>
            )}
            {sourceError?.id === task.id && (
              <MusicFeedback
                loading={false}
                error={sourceError.message}
                retry={() => openSource(task.id)}
                disabled={sourceBusy}
                t={t}
              />
            )}
          </article>
        )
      })}
      {!loading && !history?.items.length && !error && (
        <p className="music-acquire-meta">
          {t(recording ? 'recordingAcquisitionEmpty' : 'musicAcquisitionEmptyHistory')}
        </p>
      )}
      {history && (
        <MusicPagination
          page={history.page}
          pages={history.pages}
          label={title}
          disabled={loading || (!!recording && checking)}
          change={load}
          t={t}
        />
      )}
    </section>
  )
}
