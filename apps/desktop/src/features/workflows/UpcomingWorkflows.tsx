import { Badge, Button } from '@fluentui/react-components'
import { ArrowRightRegular } from '@fluentui/react-icons'
import { useDesktopSnapshot } from '@/app/use-desktop-snapshot'
import { api } from '@/shared/api/client'
import type { TranslationKey } from '@/shared/i18n'
import './upcoming-workflows.css'

async function readSchedule() {
  const [workflows, runtime] = await Promise.all([api({ type: 'workflows' }), api({ type: 'workflow_runtime' })])
  const names = new Map(workflows.filter(({ enabled }) => enabled).map(({ id, name }) => [id, name]))
  return runtime
    .flatMap((item) => {
      const name = names.get(item.workflow_id)
      return name && (item.next_run_at || item.active_state) ? [{ ...item, name }] : []
    })
    .sort(
      (left, right) =>
        Number(!!right.active_state) - Number(!!left.active_state) ||
        (left.next_run_at ?? '').localeCompare(right.next_run_at ?? ''),
    )
    .slice(0, 10)
}

export function UpcomingWorkflows({
  revision,
  open,
  locale,
  t,
}: {
  revision: number
  open: () => void
  locale: string
  t: (key: TranslationKey, values?: Record<string, string>) => string
}) {
  const scheduled = useDesktopSnapshot(readSchedule, { revision })
  if (!scheduled?.length) return null
  const date = new Intl.DateTimeFormat(locale, { dateStyle: 'short', timeStyle: 'short' })

  return (
    <section className="dashboard-section scheduled-workflows">
      <header>
        <h2>{t('dashboardScheduledWorkflows')}</h2>
        <Button appearance="subtle" iconPosition="after" icon={<ArrowRightRegular />} onClick={open}>
          {t('workflows')}
        </Button>
      </header>
      <ul>
        {scheduled.map(({ workflow_id, name, next_run_at, active_state }) => (
          <li key={workflow_id} className="activity-row">
            <div>
              <strong>{name}</strong>
              {next_run_at && (
                <small>{t('dashboardWorkflowNextRun', { date: date.format(new Date(next_run_at)) })}</small>
              )}
            </div>
            {active_state && (
              <Badge appearance="tint" color="informative">
                {t(`workflowState_${active_state}`)}
              </Badge>
            )}
          </li>
        ))}
      </ul>
    </section>
  )
}
