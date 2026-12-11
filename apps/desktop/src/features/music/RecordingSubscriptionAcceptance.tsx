import type { MusicRecordingDownloadAcceptance } from '@/shared/api/generated'
import './RecordingSubscriptionAcceptance.css'
import { component, desktopStrings } from '@/shared/controller'

const RecordingSubscriptionAcceptance = component<{ acceptance: MusicRecordingDownloadAcceptance }>((_scope, props) => {
  const { t, locale } = desktopStrings()
  return () => {
    const renderedAcceptance = props.acceptance
    const renderedLocale = locale.value
    return (
      <section
        aria-label={t('recordingSubscriptionAcceptance')}
        data-accepted-task={renderedAcceptance.task.id}
        className={'recording-acceptance'}
        data-screen-recording-subscription-acceptance={''}
      >
        <span className={'badge'} data-screen-recording-subscription-acceptance={''}>
          {t('recordingSubscriptionAcceptance')}
        </span>
        <p data-screen-recording-subscription-acceptance={''}>{renderedAcceptance.review.candidate.release.title}</p>
        <p data-screen-recording-subscription-acceptance={''}>
          {t('recordingSubscriptionListingScore', { score: renderedAcceptance.listing_score })}
        </p>
        <p className={'helper'} data-screen-recording-subscription-acceptance={''}>
          <time dateTime={renderedAcceptance.accepted_at} data-screen-recording-subscription-acceptance={''}>
            {t('recordingSubscriptionAcceptedAt', {
              date: new Date(renderedAcceptance.accepted_at).toLocaleString(renderedLocale),
            })}
          </time>
        </p>
        <details data-screen-recording-subscription-acceptance={''}>
          <summary data-screen-recording-subscription-acceptance={''}>
            {t('recordingSubscriptionListingClaims')}
          </summary>
          <p data-screen-recording-subscription-acceptance={''}>
            {t('recordingSubscriptionTask')}
            {': '}
            {renderedAcceptance.task.id}
          </p>
          <p data-screen-recording-subscription-acceptance={''}>
            {renderedAcceptance.review.candidate.audio.codecs.join(' · ') || t('musicUnknown')}
            {renderedAcceptance.review.candidate.audio.bit_depth != null ? (
              <span data-screen-recording-subscription-acceptance={''}>
                {' · '}
                {renderedAcceptance.review.candidate.audio.bit_depth}
                {' bit'}
              </span>
            ) : null}
            {renderedAcceptance.review.candidate.audio.sample_rate_hz != null ? (
              <span data-screen-recording-subscription-acceptance={''}>
                {' · '}
                {renderedAcceptance.review.candidate.audio.sample_rate_hz}
                {' Hz'}
              </span>
            ) : null}
            {renderedAcceptance.review.candidate.audio.bitrate_bps != null ? (
              <span data-screen-recording-subscription-acceptance={''}>
                {' · '}
                {renderedAcceptance.review.candidate.audio.bitrate_bps}
                {' bit/s'}
              </span>
            ) : null}
          </p>
          <p className={'helper'} data-screen-recording-subscription-acceptance={''}>
            {t('recordingSubscriptionEvidenceHint')}
          </p>
        </details>
      </section>
    )
  }
})
export default RecordingSubscriptionAcceptance
