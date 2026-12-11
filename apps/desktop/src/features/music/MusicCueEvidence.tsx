import { ListMusic } from 'lucide-react'
import type { AudioCue } from '@/shared/api/generated'
import { joinClasses } from '@/shared/form-controls'
import './MusicCueEvidence.css'
import { component, derived, desktopStrings } from '@/shared/controller'

const MusicCueEvidence = component<{ cue: AudioCue; selectedTrackNumber?: number | null }>((_scope, props) => {
  const { t } = desktopStrings()
  const kind = derived(() => t(props.cue.kind === 'image' ? 'musicCueImage' : 'musicCueTracks'))
  const time = (frames: number | null) => {
    if (frames == null) return t('musicUnknown')
    const seconds = Math.floor(frames / 75)
    return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}.${String(frames % 75).padStart(2, '0')}`
  }
  return () => {
    const renderedKind = kind.value
    const renderedCue = props.cue
    const renderedSelectedTrackNumber = props.selectedTrackNumber
    return (
      <section aria-label={t('musicCueEvidence')} className={'cue-evidence'} data-screen-music-cue-evidence={''}>
        <div className={'cue-heading'} data-screen-music-cue-evidence={''}>
          <span data-screen-music-cue-evidence={''}>
            <ListMusic size={18} />
          </span>
          <div data-screen-music-cue-evidence={''}>
            <h3 data-screen-music-cue-evidence={''}>{t('musicCueEvidence')}</h3>
            <p data-screen-music-cue-evidence={''}>
              {renderedKind}
              {' · '}
              {t('musicCueTrackCount', { count: renderedCue.tracks.length })}
            </p>
          </div>
        </div>
        <dl className={'cue-album'} data-screen-music-cue-evidence={''}>
          <div data-screen-music-cue-evidence={''}>
            <dt data-screen-music-cue-evidence={''}>{t('musicCueAlbumTitle')}</dt>
            <dd data-screen-music-cue-evidence={''}>{renderedCue.title || t('musicUnknown')}</dd>
          </div>
          <div data-screen-music-cue-evidence={''}>
            <dt data-screen-music-cue-evidence={''}>{t('musicCueAlbumPerformer')}</dt>
            <dd data-screen-music-cue-evidence={''}>{renderedCue.performer || t('musicUnknown')}</dd>
          </div>
          <div data-screen-music-cue-evidence={''}>
            <dt data-screen-music-cue-evidence={''}>{t('musicCueFiles')}</dt>
            <dd data-screen-music-cue-evidence={''}>
              {renderedCue.files.map((file) => `${file.name} (${file.format})`).join(' · ')}
            </dd>
          </div>
        </dl>
        <div className={'cue-track-scroll'} data-screen-music-cue-evidence={''}>
          <table aria-label={t('musicCueTrackList')} className={'cue-track-table'} data-screen-music-cue-evidence={''}>
            <thead data-screen-music-cue-evidence={''}>
              <tr data-screen-music-cue-evidence={''}>
                <th data-screen-music-cue-evidence={''}>{t('musicCueTrackNumber')}</th>
                <th data-screen-music-cue-evidence={''}>{t('musicCueTrackTitle')}</th>
                <th data-screen-music-cue-evidence={''}>{t('musicCuePerformer')}</th>
                <th data-screen-music-cue-evidence={''}>{t('musicCueOffset')}</th>
                <th data-screen-music-cue-evidence={''}>{t('musicCueDuration')}</th>
                <th data-screen-music-cue-evidence={''}>{t('musicCueIsrc')}</th>
              </tr>
            </thead>
            <tbody data-screen-music-cue-evidence={''}>
              {renderedCue.tracks.map((track) => (
                <tr
                  key={track.number}
                  className={joinClasses({ selected: track.number === renderedSelectedTrackNumber })}
                  data-screen-music-cue-evidence={''}
                >
                  <td data-screen-music-cue-evidence={''}>{String(track.number).padStart(2, '0')}</td>
                  <td data-screen-music-cue-evidence={''}>{track.title}</td>
                  <td data-screen-music-cue-evidence={''}>
                    {track.performer || renderedCue.performer || t('musicUnknown')}
                  </td>
                  <td data-screen-music-cue-evidence={''}>{time(track.start_frames)}</td>
                  <td data-screen-music-cue-evidence={''}>{time(track.duration_frames)}</td>
                  <td data-screen-music-cue-evidence={''}>{track.isrc || t('musicUnknown')}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <p className={'info-note'} data-screen-music-cue-evidence={''}>
          {t('musicCueAutomationBlocked')}
        </p>
      </section>
    )
  }
})
export default MusicCueEvidence
