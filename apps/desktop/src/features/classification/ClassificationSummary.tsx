import type { ClassificationSnapshot } from '@/shared/api/generated'
import './ClassificationSummary.css'
import { component, desktopStrings } from '@/shared/controller'

const ClassificationSummary = component<{ snapshot?: ClassificationSnapshot | null }>((_scope, props) => {
  const { t } = desktopStrings()
  return () => {
    const renderedSnapshot = props.snapshot
    return (
      <>
        {renderedSnapshot ? (
          <div className={'classification-summary'} data-screen-classification-summary={''}>
            <span data-screen-classification-summary={''}>
              {t('classificationEffective')}
              {': '}
              <strong data-screen-classification-summary={''}>
                {renderedSnapshot.effective?.name ?? t('classificationNone')}
              </strong>
              {renderedSnapshot.effective ? (
                <>
                  {' · '}
                  {t(
                    {
                      automatic: 'classificationAutomaticOrigin',
                      fallback: 'classificationFallbackOrigin',
                      manual: 'classificationManualOrigin',
                    }[renderedSnapshot.effective.origin],
                  )}
                </>
              ) : null}
            </span>
            {renderedSnapshot.recommended?.category_id !== renderedSnapshot.effective?.category_id ? (
              <span data-screen-classification-summary={''}>
                {t('classificationRecommended')}
                {': '}
                {renderedSnapshot.recommended?.name ?? t('classificationNone')}
              </span>
            ) : null}
            {renderedSnapshot.effective?.path.length ? (
              <span data-screen-classification-summary={''}>
                <code data-screen-classification-summary={''}>{renderedSnapshot.effective.path.join('/')}</code>
              </span>
            ) : null}
            {renderedSnapshot.labels.length ? (
              <span data-screen-classification-summary={''}>{renderedSnapshot.labels.join(' · ')}</span>
            ) : null}
            {renderedSnapshot.policy_revision ? (
              <small title={renderedSnapshot.policy_revision} data-screen-classification-summary={''}>
                {t('classificationRevision')}
                {': '}
                {renderedSnapshot.policy_revision.slice(0, 8)}
              </small>
            ) : null}
          </div>
        ) : null}
      </>
    )
  }
})
export default ClassificationSummary
