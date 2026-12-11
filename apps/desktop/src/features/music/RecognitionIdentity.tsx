import type { MusicRecognitionReview } from '@/shared/api/generated'
import type { TranslateMusic } from './DetailControls'

export function RecognitionIdentity({
  candidate: { track, album, release, source, reason },
  compact,
  t,
}: {
  candidate: MusicRecognitionReview['candidate']
  compact?: boolean
  t: TranslateMusic
}) {
  const unknown = t('musicUnknown')
  const facts = [
    [
      t('musicRecognitionSource'),
      `${t(`musicRecognitionSource_${source}`)} · ${t(`musicRecognitionReason_${reason}`)}`,
    ],
    [t('musicRecognitionEditionArtist'), release.artist_name || unknown],
    [t('musicRecognitionAlbumArtist'), album.artist_name || unknown],
    [t('musicRecognitionTrackArtist'), track.artist_name || unknown],
    [t('musicLibraryRecordingIds'), track.recording_id || unknown],
    [t('musicLibraryReleaseTrackIds'), track.id],
    [t('musicLibraryReleaseIds'), release.id],
    [t('musicLibraryReleaseGroupIds'), album.id],
  ]
  return (
    <div className="recognition-identity">
      <strong>{track.title}</strong>
      <p>
        {album.title} · {release.title}
      </p>
      <p className="recognition-muted">
        {[release.date, release.country, ...release.formats].filter(Boolean).join(' · ') || unknown}
      </p>
      <p className="recognition-muted">
        {t('musicDisc', { number: track.disc_number })} · {track.number} ·{' '}
        {track.artist_name || album.artist_name || unknown}
      </p>
      {!compact && (
        <dl className="recognition-facts">
          {facts.map(([label, value]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
      )}
    </div>
  )
}
