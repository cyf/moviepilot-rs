import { Text } from '@fluentui/react-components'
import type { ClassificationSnapshot } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'

const origins = {
  automatic: 'classificationAutomaticOrigin',
  fallback: 'classificationFallbackOrigin',
  manual: 'classificationManualOrigin',
} satisfies Record<string, TranslationKey>

export function ClassificationDetails({
  snapshot,
  t,
}: {
  snapshot?: ClassificationSnapshot | null
  t: (key: TranslationKey) => string
}) {
  if (!snapshot) return null
  const { effective, recommended, labels, policy_revision: revision } = snapshot
  return (
    <div className="download-classification">
      <Text size={200}>
        {t('classificationEffective')} · <strong>{effective?.name ?? t('classificationNone')}</strong>
        {effective && <> · {t(origins[effective.origin])}</>}
      </Text>
      {recommended?.category_id !== effective?.category_id && (
        <Text size={200}>
          {t('classificationRecommended')} · {recommended?.name ?? t('classificationNone')}
        </Text>
      )}
      {!!effective?.path.length && (
        <Text size={200} font="monospace">
          {effective.path.join('/')}
        </Text>
      )}
      {!!labels.length && <Text size={200}>{labels.join(' · ')}</Text>}
      {revision && (
        <Text size={200} title={revision}>
          {t('classificationRevision')} · {revision.slice(0, 8)}
        </Text>
      )}
    </div>
  )
}
