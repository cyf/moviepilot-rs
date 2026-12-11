import type { MusicRecognitionReview } from '@/shared/api/generated'
import './MusicIdentity.css'
import { component, desktopStrings } from '@/shared/controller'

const MusicIdentity = component<{ candidate: MusicRecognitionReview['candidate']; compact?: boolean }>(
  (_scope, props) => {
    const { t } = desktopStrings()
    return () => {
      const renderedCandidate = props.candidate
      const renderedCompact = props.compact
      return (
        <div className={'music-identity'} data-screen-music-identity={''}>
          <strong data-screen-music-identity={''}>{renderedCandidate.track.title}</strong>
          <p data-screen-music-identity={''}>
            {renderedCandidate.album.title}
            {' · '}
            {renderedCandidate.release.title}
          </p>
          <p className={'helper'} data-screen-music-identity={''}>
            {[renderedCandidate.release.date, renderedCandidate.release.country, ...renderedCandidate.release.formats]
              .filter(Boolean)
              .join(' · ') || t('musicUnknown')}
          </p>
          <p className={'helper'} data-screen-music-identity={''}>
            {t('musicDisc', { number: renderedCandidate.track.disc_number })}
            {' · '}
            {renderedCandidate.track.number}
            {' · '}
            {renderedCandidate.track.artist_name || renderedCandidate.album.artist_name || t('musicUnknown')}
          </p>
          {!renderedCompact ? (
            <dl className={'identity-facts'} data-screen-music-identity={''}>
              <div data-screen-music-identity={''}>
                <dt data-screen-music-identity={''}>{t('musicRecognitionSource')}</dt>
                <dd data-screen-music-identity={''}>
                  {t(`musicRecognitionSource_${renderedCandidate.source}`)}
                  {' · '}
                  {t(`musicRecognitionReason_${renderedCandidate.reason}`)}
                </dd>
              </div>
              <div data-screen-music-identity={''}>
                <dt data-screen-music-identity={''}>{t('musicRecognitionEditionArtist')}</dt>
                <dd data-screen-music-identity={''}>{renderedCandidate.release.artist_name || t('musicUnknown')}</dd>
              </div>
              <div data-screen-music-identity={''}>
                <dt data-screen-music-identity={''}>{t('musicRecognitionAlbumArtist')}</dt>
                <dd data-screen-music-identity={''}>{renderedCandidate.album.artist_name || t('musicUnknown')}</dd>
              </div>
              <div data-screen-music-identity={''}>
                <dt data-screen-music-identity={''}>{t('musicRecognitionTrackArtist')}</dt>
                <dd data-screen-music-identity={''}>{renderedCandidate.track.artist_name || t('musicUnknown')}</dd>
              </div>
              <div data-screen-music-identity={''}>
                <dt data-screen-music-identity={''}>{t('musicLibraryRecordingIds')}</dt>
                <dd data-screen-music-identity={''}>{renderedCandidate.track.recording_id || t('musicUnknown')}</dd>
              </div>
              <div data-screen-music-identity={''}>
                <dt data-screen-music-identity={''}>{t('musicLibraryReleaseTrackIds')}</dt>
                <dd data-screen-music-identity={''}>{renderedCandidate.track.id}</dd>
              </div>
              <div data-screen-music-identity={''}>
                <dt data-screen-music-identity={''}>{t('musicLibraryReleaseIds')}</dt>
                <dd data-screen-music-identity={''}>{renderedCandidate.release.id}</dd>
              </div>
              <div data-screen-music-identity={''}>
                <dt data-screen-music-identity={''}>{t('musicLibraryReleaseGroupIds')}</dt>
                <dd data-screen-music-identity={''}>{renderedCandidate.album.id}</dd>
              </div>
            </dl>
          ) : null}
        </div>
      )
    }
  },
)
export default MusicIdentity
