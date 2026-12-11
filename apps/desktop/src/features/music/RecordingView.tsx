import {
  Button,
  Dialog,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  useRestoreFocusSource,
} from '@fluentui/react-components'
import { ChevronRightRegular, DismissRegular, MusicNote2Regular, RecordRegular } from '@fluentui/react-icons'
import type { MusicAlbum, MusicRecording, MusicRecordingReleasePage, MusicRelease } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { MusicFeedback, MusicPagination, type TranslateMusic } from './DetailControls'

export function RecordingView({
  detail,
  duration,
  loading,
  error,
  releases,
  releasesLoading,
  releasesError,
  close,
  artist,
  edition,
  retry,
  retryReleases,
  changePage,
  acquire,
  subscribe,
  t,
}: {
  detail: MusicRecording
  duration: string
  loading: boolean
  error: string
  releases: MusicRecordingReleasePage | null
  releasesLoading: boolean
  releasesError: string
  close: () => void
  artist: (id: string | null, name: string) => void
  edition: (release: { album: MusicAlbum; release: MusicRelease }) => void
  retry: () => void
  retryReleases: () => void
  changePage: (page: number) => void
  acquire: () => void
  subscribe: () => void
  t: TranslateMusic
}) {
  const title = t('musicRecordingReleases')
  const restoreFocus = useRestoreFocusSource()
  const unknown = t('musicUnknown')
  const facts: [TranslationKey, string | null][] = [
    ['musicRecordingDuration', duration],
    ['musicRecordingFirstRelease', detail.first_release_date || unknown],
    [
      'musicRecordingKind',
      detail.video == null ? unknown : t(detail.video ? 'musicRecordingVideo' : 'musicRecordingAudio'),
    ],
    ['musicRecordingVersion', detail.disambiguation],
    ['musicRecordingGenres', detail.genres.join(' · ')],
    ['musicRecordingAliases', detail.aliases.join(' · ')],
    ['musicRecordingIsrc', detail.metadata.isrcs.join(' · ') || unknown],
    ['musicRecordingId', detail.id],
  ]

  return (
    <Dialog
      open
      onOpenChange={(_, data) => {
        if (!data.open && data.type !== 'backdropClick') close()
      }}
    >
      <DialogSurface
        {...restoreFocus}
        className="recording-dialog fluent-recording-dialog"
        backdrop={{ className: 'fluent-recording-backdrop' }}
        aria-label={t('musicRecordingDetails')}
      >
        <DialogBody>
          <DialogTitle
            action={<Button appearance="subtle" icon={<DismissRegular />} aria-label={t('close')} onClick={close} />}
          >
            {detail.title}
          </DialogTitle>
          <DialogContent className="music-recording-content">
            <div className="music-recording-commands">
              {detail.artist_id ? (
                <Button appearance="subtle" size="small" onClick={() => artist(detail.artist_id, detail.artist_name)}>
                  {detail.artist_name || unknown}
                </Button>
              ) : (
                <span>{detail.artist_name || unknown}</span>
              )}
              <Button appearance="primary" icon={<MusicNote2Regular />} disabled={loading || !!error} onClick={acquire}>
                {t('recordingAcquisitionOpen')}
              </Button>
              <Button disabled={loading || !!error} onClick={subscribe}>
                {t('recordingSubscriptionCreate')}
              </Button>
            </div>
            <MusicFeedback loading={loading} error={error} retry={retry} t={t} />
            <dl className="recording-facts">
              {facts
                .filter(([, value]) => value)
                .map(([label, value]) => (
                  <div key={label}>
                    <dt>{t(label)}</dt>
                    <dd>{value}</dd>
                  </div>
                ))}
            </dl>
            {detail.metadata.artist_credits.length > 0 && (
              <section className="music-detail-section" aria-label={t('musicRecordingCredits')}>
                <h3>{t('musicRecordingCredits')}</h3>
                <ul className="music-credit-list">
                  {detail.metadata.artist_credits.map((credit, index) => (
                    <li key={`${credit.id ?? credit.name}-${index}`}>
                      {credit.id ? (
                        <Button appearance="subtle" size="small" onClick={() => artist(credit.id, credit.name)}>
                          {credit.name}
                        </Button>
                      ) : (
                        <span>{credit.name}</span>
                      )}
                      {credit.joinphrase}
                    </li>
                  ))}
                </ul>
              </section>
            )}
            {detail.metadata.contributors.length > 0 && (
              <section className="music-detail-section" aria-label={t('musicRecordingContributors')}>
                <h3>{t('musicRecordingContributors')}</h3>
                <ul className="music-contributor-list">
                  {detail.metadata.contributors.map((credit, index) => (
                    <li key={`${credit.artist_id ?? credit.name}-${credit.role}-${index}`}>
                      <span>{t(`musicRecordingRole_${credit.role}`)}</span>
                      {credit.artist_id ? (
                        <Button appearance="subtle" size="small" onClick={() => artist(credit.artist_id, credit.name)}>
                          {credit.name}
                        </Button>
                      ) : (
                        <span>{credit.name}</span>
                      )}
                      {credit.attributes.length > 0 && <small>{credit.attributes.join(' · ')}</small>}
                    </li>
                  ))}
                </ul>
              </section>
            )}
            <section className="music-detail-section" aria-label={title} aria-busy={releasesLoading}>
              <h3>{title}</h3>
              <MusicFeedback loading={releasesLoading} error={releasesError} retry={retryReleases} t={t} />
              {releases && <p className="music-detail-muted">{t('browseTotal', { count: releases.total })}</p>}
              {releases?.releases.length ? (
                <ul className="music-detail-list">
                  {releases.releases.map((context) => {
                    const { album, release } = context
                    const description = [album.title, release.date, release.country, ...release.formats, release.id]
                      .filter(Boolean)
                      .join(' · ')
                    const summary = [
                      album.artist_name,
                      release.date,
                      release.country,
                      ...release.formats,
                      release.status,
                    ].filter(Boolean)
                    return (
                      <li key={release.id}>
                        <Button
                          className="recording-release music-recording-row-button"
                          appearance="subtle"
                          aria-label={t('musicRecordingOpenRelease', { name: description })}
                          onClick={() => edition(context)}
                        >
                          <RecordRegular className="music-detail-row-icon" aria-hidden />
                          <span className="music-detail-row-copy">
                            <strong>{album.title}</strong>
                            {!!summary.length && <small>{summary.join(' · ')}</small>}
                            <small className="music-detail-id">{release.id}</small>
                          </span>
                          <ChevronRightRegular aria-hidden />
                        </Button>
                      </li>
                    )
                  })}
                </ul>
              ) : (
                !releasesLoading &&
                !releasesError && <p className="music-detail-muted">{t('musicRecordingNoReleases')}</p>
              )}
              {releases && (
                <MusicPagination
                  page={releases.page}
                  pages={releases.pages}
                  label={title}
                  disabled={releasesLoading}
                  change={changePage}
                  t={t}
                />
              )}
            </section>
          </DialogContent>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  )
}
