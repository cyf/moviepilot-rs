import { Badge, Button } from '@fluentui/react-components'
import { ChevronRightRegular } from '@fluentui/react-icons'
import type { ReactNode } from 'react'
import type { MusicRecordingResourceCandidate, MusicResourceCandidate } from '@/shared/api/generated'
import type { TranslateMusic } from './DetailControls'
import './music-acquisition.css'

type Candidate = MusicResourceCandidate | MusicRecordingResourceCandidate

export function AcquireResults<T extends Candidate>({
  candidates,
  selectable,
  select,
  size,
  matchStatus,
  matchReason,
  policyReason,
  audioConflict,
  t,
}: {
  candidates: readonly T[]
  selectable: (candidate: T) => boolean
  select: (candidate: T) => void
  size: (bytes: number) => string
  matchStatus: (status: T['matching']['status']) => string
  matchReason: (reason: T['matching']['reasons'][number]) => string
  policyReason: (reason: T['policy_evaluation']['reasons'][number]) => string
  audioConflict: (conflict: T['audio']['conflicts'][number]) => string
  t: TranslateMusic
}) {
  const unknown = t('musicAcquisitionUnknown')
  return (
    <div className="music-acquire-results">
      {candidates.map((candidate) => {
        const { release, matching, audio, policy_evaluation: policy } = candidate
        const album = 'edition' in candidate
        const audioFacts: [string, ReactNode][] = [
          [t('musicAcquisitionCodecs'), audio.codecs.join(' · ') || unknown],
          [
            t('musicResourceListedQuality'),
            audio.quality == null ? unknown : t(`musicResourceQuality_${audio.quality}`),
          ],
          [t('musicResourceListedBitrate'), audio.bitrate_bps == null ? unknown : `${audio.bitrate_bps / 1000} kbps`],
          [t('musicAcquisitionSampleRate'), audio.sample_rate_hz == null ? unknown : `${audio.sample_rate_hz} Hz`],
          [t('musicAcquisitionBitDepth'), audio.bit_depth ?? unknown],
        ]
        if (album) {
          audioFacts.push([
            t('musicAcquisitionLossless'),
            audio.lossless == null
              ? unknown
              : t(audio.lossless ? 'musicAcquisitionLosslessYes' : 'musicAcquisitionLosslessNo'),
          ])
        }
        const reasons = [
          ...(album && !matching.title_matches ? [t('musicAcquisitionTitleUnknown')] : []),
          ...(album && !matching.artist_matches ? [t('musicAcquisitionArtistUnknown')] : []),
          ...matching.reasons.map(matchReason),
          ...policy.reasons.map(policyReason),
          ...audio.conflicts.map(audioConflict),
        ]
        return (
          <article
            key={release.guid}
            className={album ? 'music-acquire-result' : 'music-acquire-result recording-resource'}
            data-resource-id={release.guid}
            data-match-status={matching.status}
            data-policy-accepted={policy.accepted}
          >
            <header className="music-acquire-result-heading">
              <div>
                <h4>{release.title}</h4>
                <p className="music-acquire-meta">
                  {release.indexer} · {size(release.size)} · {release.seeders} {t('seeders')}
                </p>
              </div>
              <Button
                size="small"
                icon={<ChevronRightRegular />}
                iconPosition="after"
                disabled={!selectable(candidate)}
                aria-label={t('musicAcquisitionReview', { title: release.title })}
                onClick={() => select(candidate)}
              >
                {t(album ? 'musicAcquisitionDownloadReview' : 'recordingAcquisitionReview')}
              </Button>
            </header>
            <div className="music-acquire-result-status">
              <Badge
                appearance="tint"
                color={
                  matching.status === 'matched' ? 'success' : matching.status === 'candidate' ? 'warning' : 'danger'
                }
              >
                {matchStatus(matching.status)}
              </Badge>
              {album && (
                <span>
                  {t(
                    candidate.edition === 'exact' ? 'musicAcquisitionEditionExact' : 'musicAcquisitionEditionUnproven',
                  )}
                </span>
              )}
              {album && (
                <span>{t(policy.accepted ? 'musicResourcePolicyAccepted' : 'musicResourcePolicyRejected')}</span>
              )}
            </div>
            {reasons.length > 0 && (
              <ul className="music-acquire-reasons">
                {[...new Set(reasons)].map((reason) => (
                  <li key={reason}>{reason}</li>
                ))}
              </ul>
            )}
            <dl className="music-acquire-audio-facts">
              {audioFacts.map(([label, value]) => (
                <div key={label}>
                  <dt>{label}</dt>
                  <dd>{value}</dd>
                </div>
              ))}
            </dl>
            <p className="music-acquire-meta">{t('musicAcquisitionListingFacts')}</p>
          </article>
        )
      })}
    </div>
  )
}
