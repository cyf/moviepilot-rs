import { Button, Field, Select } from '@fluentui/react-components'
import { AddRegular, DeleteRegular } from '@fluentui/react-icons'
import type { WorkflowCondition, WorkflowEdge } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import type { Translate } from './WorkflowList'

const conditions = {
  success: 'workflowSuccess',
  failure: 'workflowFailure',
  always: 'workflowAlways',
} satisfies Record<WorkflowCondition, TranslationKey>

export function WorkflowConnections({
  edges,
  nodes,
  add,
  remove,
  change,
  t,
}: {
  edges: WorkflowEdge[]
  nodes: { id: string; label: string }[]
  add: () => void
  remove: (index: number) => void
  change: (index: number, patch: Partial<WorkflowEdge>) => void
  t: Translate
}) {
  const options = nodes.map(({ id, label }) => (
    <option key={id} value={id}>
      {label}
    </option>
  ))
  return (
    <section className="workflow-connections">
      <div className="workflow-controls workflow-connections-heading">
        <h3>{t('workflowConnections')}</h3>
        <Button
          appearance="subtle"
          icon={<AddRegular />}
          disabled={nodes.length < 2 || edges.length >= 256}
          onClick={add}
        >
          {t('workflowAddConnection')}
        </Button>
      </div>
      {edges.map((edge, index) => (
        <div className="workflow-edge-editor" key={index}>
          <Field label={t('workflowFrom')}>
            <Select value={edge.source} onChange={(_, data) => change(index, { source: data.value })}>
              {options}
            </Select>
          </Field>
          <Field label={t('workflowTo')}>
            <Select value={edge.target} onChange={(_, data) => change(index, { target: data.value })}>
              {options}
            </Select>
          </Field>
          <Field label={t('workflowCondition')}>
            <Select
              value={edge.condition}
              onChange={(_, data) => change(index, { condition: data.value as WorkflowCondition })}
            >
              {Object.entries(conditions).map(([condition, name]) => (
                <option key={condition} value={condition}>
                  {t(name)}
                </option>
              ))}
            </Select>
          </Field>
          <Button
            appearance="subtle"
            icon={<DeleteRegular />}
            aria-label={t('remove')}
            title={t('remove')}
            onClick={() => remove(index)}
          />
        </div>
      ))}
    </section>
  )
}
