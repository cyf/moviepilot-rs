import { Badge, MessageBar, MessageBarBody } from '@fluentui/react-components'
import type { OrganizationPlan } from '@/shared/api/generated'
import { messageText, type TranslationKey } from '@/shared/i18n'
import { displayPath } from '@/shared/path'
import './plan-review.css'

const fileLabels = {
  video: 'organizationVideo',
  subtitle: 'organizationSubtitle',
  audio_track: 'organizationAudioTrack',
  bluray_file: 'organizationBlurayFile',
} as const

export function PlanReview({
  plan,
  t,
}: {
  plan: OrganizationPlan
  t: (key: TranslationKey, values?: Record<string, string | number>) => string
}) {
  const subtitles = plan.entries.filter(({ kind }) => kind === 'subtitle').length
  const videos = plan.entries.filter(({ kind }) => !kind || kind === 'video').length
  return (
    <section className="organization-review" aria-label={t('organizationPreview')}>
      <p className="organization-counts">{t('organizationFileCounts', { videos, subtitles })}</p>
      {plan.warnings.length > 0 && (
        <MessageBar intent="warning">
          <MessageBarBody>
            <ul>
              {plan.warnings.map((warning, index) => (
                <li key={`${index}:${warning}`}>{messageText(warning, plan.localized_warnings?.[index])}</li>
              ))}
            </ul>
          </MessageBarBody>
        </MessageBar>
      )}
      <ul className="organization-files">
        {plan.entries.map((entry) => (
          <li key={entry.source} className="organization-file" data-kind={entry.kind ?? 'video'}>
            <header>
              <h3>{t(fileLabels[entry.kind ?? 'video'])}</h3>
              {entry.collision && (
                <Badge appearance="tint" color="danger">
                  {t('collision')}
                </Badge>
              )}
            </header>
            <dl>
              <dt>{t('source')}</dt>
              <dd>{displayPath(entry.source)}</dd>
              {(entry.kind === 'subtitle' || entry.kind === 'audio_track') && entry.video_source && (
                <>
                  <dt>{t('subtitleVideo')}</dt>
                  <dd>{displayPath(entry.video_source)}</dd>
                </>
              )}
              <dt>{t('destination')}</dt>
              <dd>{displayPath(entry.destination)}</dd>
            </dl>
          </li>
        ))}
      </ul>
    </section>
  )
}
