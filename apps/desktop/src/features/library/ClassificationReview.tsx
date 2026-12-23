import { Button, Checkbox } from '@fluentui/react-components'
import { ClassificationDetails } from '@/features/classification/ClassificationDetails'
import { fieldKey } from '@/features/classification/facts'
import { errorMessage } from '@/shared/api/client'
import type { LibraryClassificationPlan } from '@/shared/api/generated'
import { en, type TranslationKey } from '@/shared/i18n'
import { displayPath } from '@/shared/path'
import { BatchFeedback, SelectionLabel, type Translate } from './LibraryBatch'
import { LibraryReview } from './LibraryReview'

export function ClassificationReview({
  plan,
  approved,
  approve,
  busy,
  doneCount,
  error,
  close,
  execute,
  t,
}: {
  plan: LibraryClassificationPlan
  approved: string[]
  approve: (id: string, value: boolean) => void
  busy: boolean
  doneCount?: number
  error: string
  close: () => void
  execute: () => void
  t: Translate
}) {
  const done = doneCount !== undefined
  return (
    <LibraryReview
      title={t('reclassReview')}
      busy={busy}
      close={close}
      actions={
        <>
          <Button disabledFocusable={busy} onClick={close}>
            {t('close')}
          </Button>
          {!done && (
            <Button appearance="primary" disabledFocusable={busy} disabled={!approved.length} onClick={execute}>
              {busy ? t('working') : t('reclassConfirm', { count: approved.length })}
            </Button>
          )}
        </>
      }
    >
      <p className="library-review-muted">{displayPath(plan.root)}</p>
      <BatchFeedback error={error} success={done ? t('reclassDone', { count: doneCount }) : undefined} />
      <div>
        {plan.entries.map((entry) => (
          <article className="library-review-entry library-batch-entry" key={entry.item_id}>
            <Checkbox
              aria-label={t('reclassApprove', { path: entry.path })}
              label={<SelectionLabel title={entry.title} path={entry.path} />}
              checked={approved.includes(entry.item_id)}
              disabled={busy || done || !!entry.error}
              onChange={(_, data) => approve(entry.item_id, data.checked === true)}
            />
            <div className="library-entry-fields">
              {entry.error ? (
                <p className="library-review-error">{errorMessage(entry.error)}</p>
              ) : (
                <>
                  <div className="library-classification-comparison">
                    {(
                      [
                        ['impactSavedBefore', entry.previous],
                        ['impactSavedAfter', entry.proposed],
                      ] as const
                    ).map(([label, snapshot]) => (
                      <div key={label}>
                        <h4>{t(label)}</h4>
                        {snapshot ? (
                          <ClassificationDetails snapshot={snapshot} t={t} />
                        ) : (
                          <p className="library-review-muted">{t('classificationNone')}</p>
                        )}
                        {!!snapshot?.missing_fields.length && (
                          <p className="library-review-muted">
                            {t('impactMissing', {
                              fields: snapshot.missing_fields
                                .map((field) => {
                                  const key = fieldKey(field) as TranslationKey
                                  return Object.hasOwn(en, key) ? t(key) : field
                                })
                                .join(', '),
                            })}
                          </p>
                        )}
                      </div>
                    ))}
                  </div>
                  <p className="library-review-muted">
                    {entry.changed_fields.length
                      ? entry.changed_fields.map((field) => t(`change_${field}`)).join(' · ')
                      : t('impactNoChanges')}
                  </p>
                </>
              )}
            </div>
          </article>
        ))}
      </div>
    </LibraryReview>
  )
}
