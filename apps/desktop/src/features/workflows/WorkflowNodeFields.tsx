import { Field, Input, Select } from '@fluentui/react-components'
import type { WorkflowAction, WorkflowNode } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import type { Translate } from './WorkflowList'

const joins = {
  all: 'workflowJoinAll',
  any: 'workflowJoinAny',
  any_success: 'workflowJoinFirstSuccess',
  all_done: 'workflowJoinAllDone',
  fail_fast: 'workflowJoinFailFast',
} satisfies Record<WorkflowNode['join'], TranslationKey>

const failures = {
  stop: 'workflowFailStop',
  continue: 'workflowFailContinue',
  ignore: 'workflowFailIgnore',
} satisfies Record<NonNullable<WorkflowNode['fail_policy']>, TranslationKey>

const retryable = new Set<WorkflowAction['kind']>([
  'fetch_media',
  'fetch_media_charts',
  'search_resources',
  'scan_library',
  'reconcile_downloads',
  'await_downloads',
])

export function WorkflowNodeFields({
  node,
  kinds,
  change,
  setKind,
  t,
}: {
  node: WorkflowNode
  kinds: WorkflowAction['kind'][]
  change: (patch: Partial<WorkflowNode>) => void
  setKind: (value: WorkflowAction['kind']) => void
  t: Translate
}) {
  function timing(field: 'timeout_seconds' | 'retry_backoff', value: number | null) {
    const next = { timeout_seconds: null, retry_backoff: null, ...node.timing, [field]: value }
    change({ timing: next.timeout_seconds === null && next.retry_backoff === null ? null : next })
  }
  const showRetry = retryable.has(node.action.kind)
  return (
    <div className="workflow-node-fields">
      <Field label={t('workflowAction')}>
        <Select value={node.action.kind} onChange={(_, data) => setKind(data.value as WorkflowAction['kind'])}>
          {kinds.map((value) => (
            <option key={value} value={value}>
              {t(`action_${value}`)}
            </option>
          ))}
        </Select>
      </Field>
      <Field label={t('workflowActionName')}>
        <Input value={node.name} maxLength={120} onChange={(_, data) => change({ name: data.value })} />
      </Field>
      <Field label={t('workflowConcurrencyGroup')} hint={t('workflowConcurrencyHint')}>
        <Input
          value={node.concurrency_key ?? ''}
          maxLength={128}
          pattern="[A-Za-z0-9_\-]+"
          onChange={(_, data) => change({ concurrency_key: data.value })}
        />
      </Field>
      <Field label={t('workflowJoin')}>
        <Select value={node.join} onChange={(_, data) => change({ join: data.value as WorkflowNode['join'] })}>
          {Object.entries(joins).map(([value, label]) => (
            <option key={value} value={value}>
              {t(label)}
            </option>
          ))}
        </Select>
      </Field>
      <Field label={t('workflowFailPolicy')}>
        <Select
          value={node.fail_policy ?? 'continue'}
          onChange={(_, data) => change({ fail_policy: data.value as WorkflowNode['fail_policy'] })}
        >
          {Object.entries(failures).map(([value, label]) => (
            <option key={value} value={value}>
              {t(label)}
            </option>
          ))}
        </Select>
      </Field>
      <Field label={t('workflowActionTimeout')}>
        <Input
          type="number"
          min={1}
          max={3600}
          defaultValue={node.timing?.timeout_seconds == null ? '' : String(node.timing.timeout_seconds)}
          onChange={(event) => timing('timeout_seconds', event.target.value ? event.target.valueAsNumber : null)}
        />
      </Field>
      {showRetry && (
        <Field label={t('workflowAttempts')} required>
          <Input
            type="number"
            min={1}
            max={3}
            value={Number.isNaN(node.max_attempts) ? '' : String(node.max_attempts)}
            onChange={(event) => change({ max_attempts: event.currentTarget.valueAsNumber })}
          />
        </Field>
      )}
      {showRetry && node.max_attempts > 1 && (
        <>
          <Field label={t('workflowRetryDelay')} required>
            <Input
              type="number"
              min={1}
              max={30}
              value={Number.isNaN(node.retry_delay_seconds) ? '' : String(node.retry_delay_seconds)}
              onChange={(event) => change({ retry_delay_seconds: event.currentTarget.valueAsNumber })}
            />
          </Field>
          <Field label={t('workflowRetryBackoff')}>
            <Input
              type="number"
              min={1}
              max={10}
              step="any"
              defaultValue={String(node.timing?.retry_backoff ?? 1)}
              onChange={(event) => timing('retry_backoff', event.target.value ? event.target.valueAsNumber : null)}
            />
          </Field>
        </>
      )}
    </div>
  )
}
