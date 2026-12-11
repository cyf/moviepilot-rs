import { Field, Textarea } from '@fluentui/react-components'
import type { Translate } from './WorkflowList'

export function WorkflowData({
  id,
  when,
  bindings,
  changeCondition,
  changeBinding,
  t,
}: {
  id: string
  when: string
  bindings: { target: string; value: string; hint: string }[]
  changeCondition: (value: string) => void
  changeBinding: (target: string, value: string) => void
  t: Translate
}) {
  return (
    <details className="workflow-data-editor">
      <summary>{t('workflowData')}</summary>
      <div className="workflow-expression-fields">
        <p className="workflow-muted">
          {t('workflowActionId')} · <code>{id}</code>
        </p>
        <Field label={t('workflowWhen')} hint={t('workflowWhenHint')}>
          <Textarea
            value={when}
            onChange={(_, data) => changeCondition(data.value)}
            rows={2}
            maxLength={4096}
            spellCheck={false}
            placeholder="event is not none"
            resize="vertical"
          />
        </Field>
        {bindings.map(({ target, value, hint }) => (
          <Field
            key={target}
            label={bindings.length === 1 ? t('workflowInputExpression') : t('workflowInputBinding', { name: target })}
            hint={hint}
          >
            <Textarea
              value={value}
              onChange={(_, data) => changeBinding(target, data.value)}
              rows={3}
              maxLength={4096}
              spellCheck={false}
              resize="vertical"
            />
          </Field>
        ))}
        <p className="workflow-muted">{t('workflowContextHint')}</p>
        <p className="workflow-muted">{t('workflowExpressionHint')}</p>
      </div>
    </details>
  )
}
