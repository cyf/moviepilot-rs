import {
  Accordion,
  AccordionHeader,
  AccordionItem,
  AccordionPanel,
  Button,
  Checkbox,
  Field,
  Input,
  Spinner,
} from '@fluentui/react-components'
import { ArrowSyncRegular } from '@fluentui/react-icons'
import type { Site, SiteStatisticsPolicy } from '@/shared/api/generated'
import { SiteDialog, SiteError, type SiteTranslate } from './SiteDialog'

export function SiteStatistics({
  sites,
  aggregate,
  aggregateStatus,
  jobs,
  policy,
  selected,
  runningJob,
  eligible,
  busy,
  saved,
  error,
  interval,
  change,
  changeInterval,
  refresh,
  cancel,
  save,
  close,
  host,
  t,
}: {
  sites: Site[]
  aggregate: { label: string; value: string | number }[]
  aggregateStatus: string
  jobs: string[]
  policy: SiteStatisticsPolicy
  selected?: Site
  runningJob?: string | null
  eligible: string[]
  busy: boolean
  saved: boolean
  error: string
  interval: string
  change: (patch: Partial<SiteStatisticsPolicy>) => void
  changeInterval: (value: string) => void
  refresh: (siteIds: string[]) => void
  cancel: (job: string) => void
  save: () => void
  close: () => void
  host: (node: HTMLDivElement | null) => void
  t: SiteTranslate
}) {
  return (
    <>
      <section className="site-stats-overview" aria-label={t('siteStats')}>
        <header className="site-stats-heading">
          <h2>{t('siteStats')}</h2>
          <Button
            size="small"
            icon={<ArrowSyncRegular />}
            disabled={busy || !!jobs.length || !eligible.length}
            onClick={() => refresh(eligible)}
          >
            {t('siteStatsRefreshAll')}
          </Button>
        </header>
        {jobs.length > 0 && (
          <div className="site-row-actions">
            <div role="status">
              <Spinner size="tiny" label={t('siteStatsRunning')} />
            </div>
            {jobs.map((job) => (
              <Button key={job} size="small" disabled={busy} onClick={() => cancel(job)}>
                {t('cancelJob')}
              </Button>
            ))}
          </div>
        )}
        <section aria-label={t('siteStatsAggregate')} className="site-stats-summary">
          <h3>{t('siteStatsAggregate')}</h3>
          <dl className="aggregate-grid">
            {aggregate.map(({ label, value }) => (
              <div key={label}>
                <dt>{label}</dt>
                <dd>{value}</dd>
              </div>
            ))}
          </dl>
          {aggregateStatus && <p className="site-secondary">{aggregateStatus}</p>}
        </section>
        <Accordion collapsible>
          <AccordionItem value="schedule">
            <AccordionHeader as="h3">{t('siteStatsSchedule')}</AccordionHeader>
            <AccordionPanel>
              <form
                className="site-stats-policy"
                onSubmit={(event) => {
                  event.preventDefault()
                  save()
                }}
              >
                <Checkbox
                  checked={policy.enabled}
                  disabled={busy}
                  label={t('siteStatsScheduled')}
                  onChange={(_, { checked }) => change({ enabled: checked === true })}
                />
                <Field label={t('siteStatsInterval')}>
                  <Input
                    type="number"
                    min={30}
                    max={10080}
                    required
                    disabled={busy}
                    value={interval}
                    onChange={(_, { value }) => changeInterval(value)}
                  />
                </Field>
                <fieldset className="site-stats-targets" disabled={busy}>
                  <legend>{t('siteStatsTargets')}</legend>
                  {sites.map(({ config }) => (
                    <Checkbox
                      key={config.id}
                      checked={policy.site_ids.includes(config.id)}
                      label={config.enabled ? config.name : `${config.name} (${t('disabled')})`}
                      onChange={(_, { checked }) =>
                        change({
                          site_ids:
                            checked === true
                              ? [...policy.site_ids, config.id]
                              : policy.site_ids.filter((id) => id !== config.id),
                        })
                      }
                    />
                  ))}
                </fieldset>
                <Button size="small" type="submit" disabled={busy || (policy.enabled && !policy.site_ids.length)}>
                  {t('siteStatsSaveSchedule')}
                </Button>
                {saved && <p role="status">{t('siteStatsScheduleSaved')}</p>}
              </form>
            </AccordionPanel>
          </AccordionItem>
        </Accordion>
        {error && !selected && <SiteError>{error}</SiteError>}
      </section>
      {selected && (
        <SiteDialog title={t('siteStatsTitle', { name: selected.config.name })} close={close} t={t}>
          <div className="site-row-actions">
            <Button
              size="small"
              icon={<ArrowSyncRegular />}
              disabled={busy || !!jobs.length || !selected.config.enabled}
              onClick={() => refresh([selected.config.id])}
            >
              {t('siteStatsRefresh')}
            </Button>
            {runningJob && (
              <Button size="small" disabled={busy} onClick={() => cancel(runningJob)}>
                {t('cancelJob')}
              </Button>
            )}
          </div>
          {runningJob && <p role="status">{t('siteStatsRunning')}</p>}
          {error && <SiteError>{error}</SiteError>}
          <div className="site-stats-detail" ref={host} />
        </SiteDialog>
      )}
    </>
  )
}
