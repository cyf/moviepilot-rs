import { Checkbox, Field, Input, Select } from '@fluentui/react-components'
import type { Workflow, WorkflowTrigger } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import type { Translate } from './WorkflowList'

const kinds = {
  manual: 'workflowManual',
  interval: 'workflowInterval',
  cron: 'workflowCron',
  event: 'workflowEvent',
  webhook: 'workflowWebhook',
} satisfies Record<Exclude<WorkflowTrigger['kind'], 'filtered_event'>, TranslationKey>

const events = [
  'download_completed',
  'files_organized',
  'subscription_completed',
  'site_refreshed',
  'media_server_webhook',
] as const
export type TriggerKind = keyof typeof kinds

export function WorkflowTriggerFields({
  name,
  maxWorkers,
  enabled,
  trigger,
  change,
  setKind,
  setTrigger,
  t,
}: {
  name: string
  maxWorkers?: number
  enabled: boolean
  trigger: WorkflowTrigger
  change: (value: Partial<Pick<Workflow, 'name' | 'max_workers' | 'enabled'>>) => void
  setKind: (kind: TriggerKind) => void
  setTrigger: (trigger: WorkflowTrigger) => void
  t: Translate
}) {
  return (
    <div className="workflow-trigger-fields">
      <Field label={t('workflowName')} required>
        <Input value={name} maxLength={120} onChange={(_, data) => change({ name: data.value })} />
      </Field>
      <Field label={t('workflowTrigger')}>
        <Select
          value={trigger.kind === 'filtered_event' ? 'event' : trigger.kind}
          onChange={(_, data) => setKind(data.value as TriggerKind)}
        >
          {Object.entries(kinds).map(([value, label]) => (
            <option key={value} value={value}>
              {t(label)}
            </option>
          ))}
        </Select>
      </Field>
      {trigger.kind === 'interval' && (
        <Field label={t('workflowMinutes')} required>
          <Input
            type="number"
            min={1}
            max={10080}
            value={Number.isNaN(trigger.minutes) ? '' : String(trigger.minutes)}
            onChange={(event) => setTrigger({ ...trigger, minutes: event.currentTarget.valueAsNumber })}
          />
        </Field>
      )}
      {trigger.kind === 'cron' && (
        <Field label={t('workflowCronExpression')} hint={t('workflowCronHint')} required>
          <Input
            value={trigger.expression}
            placeholder="0 3 * * *"
            onChange={(_, data) => setTrigger({ ...trigger, expression: data.value })}
          />
        </Field>
      )}
      {(trigger.kind === 'event' || trigger.kind === 'filtered_event') && (
        <Field label={t('workflowEvent')} hint={t('workflowEventHint')}>
          <Select
            value={trigger.event}
            disabled={trigger.kind === 'filtered_event'}
            onChange={(_, data) => setTrigger({ ...trigger, event: data.value as (typeof events)[number] })}
          >
            {events.map((event) => (
              <option key={event} value={event}>
                {t(`event_${event}`)}
              </option>
            ))}
          </Select>
        </Field>
      )}
      {trigger.kind === 'webhook' && <p className="workflow-trigger-hint">{t('workflowWebhookHint')}</p>}
      <Field label={t('workflowConcurrentActions')}>
        <Input
          type="number"
          min={1}
          max={64}
          value={maxWorkers === undefined || Number.isNaN(maxWorkers) ? '' : String(maxWorkers)}
          placeholder="4"
          onChange={(event, data) =>
            change({ max_workers: data.value === '' ? undefined : event.currentTarget.valueAsNumber })
          }
        />
      </Field>
      <Checkbox
        label={t('workflowEnabled')}
        checked={enabled}
        onChange={(_, data) => change({ enabled: data.checked === true })}
      />
    </div>
  )
}
