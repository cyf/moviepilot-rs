import type { MusicRecognitionField, MusicRecognitionReview } from '@/shared/api/generated'
import { joinClasses } from '@/shared/form-controls'
import './MusicEvidenceComparison.css'
import { component, desktopStrings } from '@/shared/controller'

const MusicEvidenceComparison = component<{ diagnostics: MusicRecognitionReview['diagnostics'] }>((_scope, props) => {
  const { t } = desktopStrings()
  const statusKey = {
    match: 'musicRecognitionMatch',
    conflict: 'musicRecognitionConflict',
    unknown: 'musicRecognitionUnknown',
  }
  const valueKeys: Partial<Record<MusicRecognitionField, Record<string, string>>> = {
    stream: {
      read: 'musicAudioStatus_read',
      partial: 'musicAudioStatus_partial',
      unsupported: 'musicAudioStatus_unsupported',
      failed: 'musicAudioStatus_failed',
      readable_audio: 'musicRecognitionReadableAudio',
    },
    tracklist: { complete: 'musicRecognitionTrackListComplete', incomplete: 'musicRecognitionTrackListIncomplete' },
  }
  function evidenceValue(field: MusicRecognitionField, value: string) {
    const keys = valueKeys[field]
    return keys && Object.hasOwn(keys, value) ? t(keys[value]) : value
  }
  return () => {
    const renderedDiagnostics = props.diagnostics
    return (
      <section
        aria-label={t('musicRecognitionField')}
        className={'evidence-comparison'}
        data-screen-music-evidence-comparison={''}
      >
        <table aria-label={t('musicRecognitionReview')} data-screen-music-evidence-comparison={''}>
          <thead data-screen-music-evidence-comparison={''}>
            <tr data-screen-music-evidence-comparison={''}>
              <th scope={'col'} data-screen-music-evidence-comparison={''}>
                {t('musicRecognitionField')}
              </th>
              <th scope={'col'} data-screen-music-evidence-comparison={''}>
                {t('musicRecognitionStatus')}
              </th>
              <th scope={'col'} data-screen-music-evidence-comparison={''}>
                {t('musicRecognitionObserved')}
              </th>
              <th scope={'col'} data-screen-music-evidence-comparison={''}>
                {t('musicRecognitionCatalog')}
              </th>
            </tr>
          </thead>
          <tbody data-screen-music-evidence-comparison={''}>
            {renderedDiagnostics.map((item, index) => (
              <tr key={index} data-field={item.field} data-screen-music-evidence-comparison={''}>
                <th scope={'row'} data-screen-music-evidence-comparison={''}>
                  {t(`musicRecognitionField_${item.field}`)}
                </th>
                <td data-screen-music-evidence-comparison={''}>
                  <span
                    className={joinClasses(['comparison-status', item.status])}
                    data-screen-music-evidence-comparison={''}
                  >
                    {t(statusKey[item.status])}
                  </span>
                </td>
                <td data-screen-music-evidence-comparison={''}>
                  {item.observed.map((value, valueIndex) => (
                    <span key={valueIndex} data-screen-music-evidence-comparison={''}>
                      {evidenceValue(item.field, value)}
                    </span>
                  ))}
                  {!item.observed.length ? (
                    <span data-screen-music-evidence-comparison={''}>{t('musicUnknown')}</span>
                  ) : null}
                </td>
                <td data-screen-music-evidence-comparison={''}>
                  {item.candidate.map((value, valueIndex) => (
                    <span key={valueIndex} data-screen-music-evidence-comparison={''}>
                      {evidenceValue(item.field, value)}
                    </span>
                  ))}
                  {!item.candidate.length ? (
                    <span data-screen-music-evidence-comparison={''}>{t('musicUnknown')}</span>
                  ) : null}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
    )
  }
})
export default MusicEvidenceComparison
