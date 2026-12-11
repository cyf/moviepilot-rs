import { Badge, Button, MessageBar, MessageBarBody, Select } from '@fluentui/react-components'
import {
  AddRegular,
  DeleteRegular,
  FlowRegular,
  PauseRegular,
  PlayRegular,
  SettingsRegular,
} from '@fluentui/react-icons'
import type { Workflow, WorkflowRun, WorkflowRunPage, WorkflowRuntime, WorkflowTrigger } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './workflow.css'

export type Translate = (key: TranslationKey, params?: Record<string, string | number>) => string

export function WorkflowList({
  workflows,
  runtime,
  history,
  filter,
  error,
  working,
  date,
  triggerLabel,
  commands,
  t,
}: {
  workflows: Workflow[]
  runtime: WorkflowRuntime[]
  history: WorkflowRunPage
  filter: string
  error: string
  working: (key: string) => boolean
  date: (value: string | null) => string
  triggerLabel: (trigger: WorkflowTrigger) => string
  commands: {
    monitor: () => void
    edit: (workflow?: Workflow) => void
    start: (workflow: Workflow) => void
    toggle: (workflow: Workflow) => void
    remove: (workflow: Workflow) => void
    viewRun: (run: WorkflowRun) => void
    filter: (id: string) => void
    paginate: (page: number) => void
  }
  t: Translate
}) {
  const schedules = new Map(runtime.map((schedule) => [schedule.workflow_id, schedule]))
  return (
    <div className="workflow-list">
      <div className="workflow-controls workflow-page-actions">
        <Button appearance="subtle" onClick={commands.monitor}>
          {t('workflowMonitorFolder')}
        </Button>
        <Button appearance="primary" icon={<AddRegular />} onClick={() => commands.edit()}>
          {t('newWorkflow')}
        </Button>
      </div>
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
      {workflows.length ? (
        workflows.map((workflow) => {
          const schedule = schedules.get(workflow.id)
          const active = !!schedule?.active_state
          const busy = working(workflow.id)
          const trigger = workflow.trigger
          return (
            <article className="workflow-list-row workflow-card" key={workflow.id}>
              <FlowRegular className="workflow-list-icon" aria-hidden="true" />
              <div className="workflow-list-copy">
                <h3>{workflow.name}</h3>
                <p className="workflow-muted">
                  {triggerLabel(trigger)}
                  {trigger.kind === 'interval' && (
                    <>
                      {' '}
                      · {trigger.minutes} {t('minutesShort')}
                    </>
                  )}
                  {trigger.kind === 'cron' && <> · {trigger.expression}</>}
                  {!workflow.enabled && (
                    <>
                      {' '}
                      · <span>{t('workflowPaused')}</span>
                    </>
                  )}
                  {schedule?.next_run_at && (
                    <> · {t('dashboardWorkflowNextRun', { date: date(schedule.next_run_at) })}</>
                  )}
                </p>
                {!!workflow.nodes.length && (
                  <ol className="workflow-list-actions">
                    {workflow.nodes.map((node) => (
                      <li key={node.id}>{node.name || t(`action_${node.action.kind}`)}</li>
                    ))}
                  </ol>
                )}
                {active && <p className="workflow-muted">{t('workflowBlocked')}</p>}
              </div>
              <div className="workflow-controls">
                <Button
                  size="small"
                  icon={<PlayRegular />}
                  disabled={busy || active}
                  onClick={() => commands.start(workflow)}
                >
                  {t('runNow')}
                </Button>
                <Button
                  size="small"
                  appearance="subtle"
                  title={t(workflow.enabled ? 'pause' : 'resume')}
                  aria-label={t(workflow.enabled ? 'pause' : 'resume')}
                  icon={workflow.enabled ? <PauseRegular /> : <PlayRegular />}
                  disabled={busy}
                  onClick={() => commands.toggle(workflow)}
                />
                <Button
                  size="small"
                  appearance="subtle"
                  title={t('workflowEdit')}
                  aria-label={t('workflowEdit')}
                  icon={<SettingsRegular />}
                  onClick={() => commands.edit(workflow)}
                />
                <Button
                  size="small"
                  appearance="subtle"
                  title={t('remove')}
                  aria-label={t('remove')}
                  icon={<DeleteRegular />}
                  disabled={busy || active}
                  onClick={() => commands.remove(workflow)}
                />
              </div>
            </article>
          )
        })
      ) : (
        <div className="workflow-list-empty">
          <FlowRegular className="workflow-list-icon" aria-hidden="true" />
          <h3>{t('noWorkflows')}</h3>
        </div>
      )}
      <section className="workflow-history" aria-label={t('workflowHistory')}>
        <div className="workflow-controls workflow-history-heading">
          <h2>{t('workflowHistory')}</h2>
          <Select aria-label={t('workflowHistory')} value={filter} onChange={(_, data) => commands.filter(data.value)}>
            <option value="">{t('workflowAll')}</option>
            {workflows.map((workflow) => (
              <option key={workflow.id} value={workflow.id}>
                {workflow.name}
              </option>
            ))}
          </Select>
        </div>
        {history.items.length ? (
          history.items.map((run) => (
            <article className="workflow-run-row" key={run.id}>
              <div className="workflow-list-copy">
                <h3>{run.definition.name}</h3>
                <p className="workflow-muted">
                  {date(run.created_at)} · {triggerLabel(run.trigger)}
                </p>
                <p className="workflow-muted">
                  {t('workflowProgress', {
                    completed: run.nodes.filter((node) => !['pending', 'running'].includes(node.state)).length,
                    total: run.nodes.length,
                  })}
                </p>
              </div>
              <div className="workflow-controls">
                <Badge
                  appearance="tint"
                  color={run.state === 'failed' ? 'danger' : run.state === 'interrupted' ? 'warning' : 'subtle'}
                >
                  {t(`workflowState_${run.state}`)}
                </Badge>
                <Button size="small" onClick={() => commands.viewRun(run)}>
                  {t('workflowViewRun')}
                </Button>
              </div>
            </article>
          ))
        ) : (
          <p className="workflow-muted">{t('workflowNoRuns')}</p>
        )}
        {history.pages > 1 && (
          <nav className="workflow-controls workflow-history-pages" aria-label={t('workflowHistory')}>
            <Button
              size="small"
              disabled={working('history') || history.page <= 1}
              onClick={() => commands.paginate(history.page - 1)}
            >
              {t('previousPage')}
            </Button>
            <span>{t('libraryPage', { page: history.page, pages: history.pages })}</span>
            <Button
              size="small"
              disabled={working('history') || history.page >= history.pages}
              onClick={() => commands.paginate(history.page + 1)}
            >
              {t('nextPage')}
            </Button>
          </nav>
        )}
      </section>
    </div>
  )
}
