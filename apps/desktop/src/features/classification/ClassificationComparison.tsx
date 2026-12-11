import type { ClassificationChangeField, ClassificationSnapshot } from '@/shared/api/generated'
import ClassificationSummary from './ClassificationSummary'
import { fieldKey } from './facts'
import './ClassificationComparison.css'
import { component, desktopStrings } from '@/shared/controller'

const ClassificationComparison = component<{
  before: ClassificationSnapshot | null
  after: ClassificationSnapshot | null
  fields: ClassificationChangeField[]
  draft?: boolean
}>((_scope, props) => {
  const { t } = desktopStrings()
  return () => {
    const renderedBefore = props.before
    const renderedAfter = props.after
    const renderedDraft = props.draft
    const renderedFields = props.fields
    return (
      <>
        <div className={'classification-comparison'} data-screen-classification-comparison={''}>
          {[renderedBefore, renderedAfter].map((snapshot, index) => (
            <div key={index} data-screen-classification-comparison={''}>
              <h4 data-screen-classification-comparison={''}>
                {t(
                  renderedDraft
                    ? index === 0
                      ? 'impactBefore'
                      : 'impactAfter'
                    : index === 0
                      ? 'impactSavedBefore'
                      : 'impactSavedAfter',
                )}
              </h4>
              {snapshot ? (
                <ClassificationSummary snapshot={snapshot} />
              ) : (
                <p className={'helper'} data-screen-classification-comparison={''}>
                  {t('classificationNone')}
                </p>
              )}
              {snapshot?.missing_fields.length ? (
                <p className={'helper'} data-screen-classification-comparison={''}>
                  {t('impactMissing', {
                    fields: snapshot.missing_fields.map((field) => t(fieldKey(field))).join(', '),
                  })}
                </p>
              ) : null}
            </div>
          ))}
        </div>
        <p className={'helper'} data-screen-classification-comparison={''}>
          {renderedFields.length
            ? renderedFields.map((field) => t(`change_${field}`)).join(' · ')
            : t('impactNoChanges')}
        </p>
      </>
    )
  }
})
export default ClassificationComparison
