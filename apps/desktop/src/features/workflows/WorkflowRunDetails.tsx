import { Badge, Button, Field, MessageBar, MessageBarBody, Select } from '@fluentui/react-components'
import { DismissRegular } from '@fluentui/react-icons'
import type { ReactNode } from 'react'
import type { WorkflowNodeRun, WorkflowResolution, WorkflowReview, WorkflowRun } from '@/shared/api/generated'
import { localizedError } from '@/shared/i18n'
import type { Translate } from './WorkflowList'

const resolutions = {
  retry: 'workflowRetry',
  mark_succeeded: 'workflowMarkSucceeded',
  skip: 'workflowSkip',
} as const

function RunAttempts({
  node,
  reviews,
  date,
  t,
}: {
  node: WorkflowNodeRun
  reviews: WorkflowReview[]
  date: (date: string | null) => string
  t: Translate
}) {
  if (!node.history?.length && !reviews.length) return null
  return (
    <details className="workflow-attempts">
      <summary>{t('workflowAttemptHistory')}</summary>
      {!!node.history?.length && (
        <div className="workflow-attempt-table">
          <table>
            <thead>
              <tr>
                <th scope="col">{t('workflowAttempt')}</th>
                <th scope="col">{t('state')}</th>
                <th scope="col">{t('workflowCreated')}</th>
                <th scope="col">{t('workflowFinished')}</th>
              </tr>
            </thead>
            <tbody>
              {node.history.map((attempt) => (
                <tr key={attempt.attempt}>
                  <td>{t('workflowAttemptNumber', { number: attempt.attempt })}</td>
                  <td>
                    {t(`nodeState_${attempt.state}`)}
                    {attempt.error_code && (
                      <p className="workflow-run-error">
                        {localizedError(attempt.error_code, t('errorWorkflowFailed'))}
                      </p>
                    )}
                  </td>
                  <td>{date(attempt.started_at)}</td>
                  <td>{date(attempt.finished_at)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {!!reviews.length && (
        <>
          <h4>{t('workflowReviewHistory')}</h4>
          {reviews.map((review, index) => (
            <p key={`${review.reviewed_at}-${index}`} className="workflow-muted">
              {t('workflowReviewRecorded', {
                decision: t(resolutions[review.resolution]),
                date: date(review.reviewed_at),
              })}
            </p>
          ))}
        </>
      )}
    </details>
  )
}

export function WorkflowRunDetails({
  run,
  graph,
  trigger,
  decisions,
  change,
  reviewable,
  reviewed,
  error,
  working,
  close,
  abandon,
  resume,
  stop,
  date,
  t,
}: {
  run: WorkflowRun
  graph: ReactNode
  trigger: string
  decisions: Record<string, WorkflowResolution | ''>
  change: (id: string, value: WorkflowResolution) => void
  reviewable: boolean
  reviewed: boolean
  error: string
  working: (key: string) => boolean
  close: () => void
  abandon: () => void
  resume: () => void
  stop: () => void
  date: (date: string | null) => string
  t: Translate
}) {
  const running = run.state === 'queued' || run.state === 'running'
  const definitions = new Map(run.definition.nodes.map((node) => [node.id, node]))
  return (
    <div className="workflow-editor-form">
      <header className="workflow-editor-title">
        <h2>{run.definition.name}</h2>
        <Button appearance="subtle" icon={<DismissRegular />} aria-label={t('close')} onClick={close} />
      </header>
      <div className="workflow-editor-content workflow-run-details">
        {error && (
          <MessageBar intent="error" role="alert">
            <MessageBarBody>{error}</MessageBarBody>
          </MessageBar>
        )}
        <p className="workflow-muted">
          {t(`workflowState_${run.state}`)} · {t('workflowTriggeredBy')} · {trigger}
        </p>
        <p className="workflow-muted">
          {t('workflowCreated')} · {date(run.created_at)} · {t('workflowFinished')} · {date(run.finished_at)}
        </p>
        {run.event && <p>{run.event.title}</p>}
        {graph}
        <ol className="workflow-node-history">
          {run.nodes.map((node, index) => {
            const definition = definitions.get(node.node_id)
            const title = definition
              ? definition.name || `${index + 1}. ${t(`action_${definition.action.kind}`)}`
              : String(index + 1)
            const needsReview = ['failed', 'interrupted'].includes(node.state)
            return (
              <li key={node.node_id}>
                <div className="workflow-controls workflow-history-node-title">
                  <strong>{title}</strong>
                  <Badge
                    className="badge"
                    appearance="tint"
                    color={node.state === 'failed' ? 'danger' : node.state === 'interrupted' ? 'warning' : 'subtle'}
                  >
                    {t(`nodeState_${node.state}`)}
                  </Badge>
                </div>
                <p className="workflow-muted">
                  {t('workflowAttemptCount', { count: node.attempts })} · {date(node.started_at)}
                </p>
                {node.error_code && (
                  <p className="workflow-run-error">{localizedError(node.error_code, t('errorWorkflowFailed'))}</p>
                )}
                {node.output && (
                  <details className="workflow-output">
                    <summary>{t('workflowOutput')}</summary>
                    <pre>{JSON.stringify(node.output.value, null, 2)}</pre>
                  </details>
                )}
                <RunAttempts
                  node={node}
                  reviews={run.reviews?.filter((review) => review.node_id === node.node_id) ?? []}
                  date={date}
                  t={t}
                />
                {reviewable && needsReview && (
                  <Field className="workflow-review-choice" label={t('workflowReviewChoice')}>
                    <Select
                      value={decisions[node.node_id] ?? ''}
                      onChange={(_, data) => change(node.node_id, data.value as WorkflowResolution)}
                    >
                      <option value="" disabled>
                        {t('workflowChoose')}
                      </option>
                      {Object.entries(resolutions).map(([value, label]) => (
                        <option key={value} value={value}>
                          {t(label)}
                        </option>
                      ))}
                    </Select>
                  </Field>
                )}
              </li>
            )
          })}
        </ol>
        {reviewable && <p className="workflow-muted">{t('workflowReviewHint')}</p>}
        {running && <p className="workflow-muted">{t('workflowCancelHint')}</p>}
      </div>
      {(reviewable || running) && (
        <footer className="workflow-controls workflow-editor-footer workflow-run-footer">
          {running && (
            <Button disabled={working('stop')} onClick={stop}>
              {t('workflowStop')}
            </Button>
          )}
          {reviewable && (
            <>
              <Button disabled={working('abandon')} onClick={abandon}>
                {t('workflowCloseRun')}
              </Button>
              <Button appearance="primary" disabled={!reviewed || working('resume')} onClick={resume}>
                {t('workflowResume')}
              </Button>
            </>
          )}
        </footer>
      )}
    </div>
  )
}
