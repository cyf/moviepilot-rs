import { Badge, Button, Text } from '@fluentui/react-components'
import { ArrowDownloadRegular, ArrowRightRegular, FolderOpenRegular, VideoClipRegular } from '@fluentui/react-icons'
import type { Dashboard, Job } from '@/shared/api/generated'
import { jobTitle, type TranslationKey } from '@/shared/i18n'
import type { Page } from './navigation'
import './overview.css'

const highlights = [
  { field: 'subscriptions', label: 'subscribedTitles', page: 'subscriptions', icon: VideoClipRegular },
  { field: 'library_items', label: 'libraryFiles', page: 'library', icon: FolderOpenRegular },
  { field: 'active_jobs', label: 'activeJobs', page: 'downloads', icon: ArrowDownloadRegular },
] as const

export type OverviewService = { name: string; ready: boolean }

export function OverviewDetails({
  jobs,
  services,
  date,
  state,
  t,
}: {
  jobs: Dashboard['recent_jobs']
  services: OverviewService[]
  date: (value: string) => string
  state: (value: Job['state']) => string
  t: (key: TranslationKey) => string
}) {
  return (
    <div className="overview-details">
      <section className="overview-detail">
        <h2>{t('recentActivity')}</h2>
        {jobs.length ? (
          <ul>
            {jobs.map((job) => (
              <li key={job.id}>
                <div className="overview-activity">
                  <Text weight="semibold">{jobTitle(job)}</Text>
                  <Text size={200}>{date(job.created_at)}</Text>
                </div>
                <Badge
                  appearance="tint"
                  color={job.state === 'failed' ? 'danger' : job.state === 'completed' ? 'success' : 'informative'}
                >
                  {state(job.state)}
                </Badge>
              </li>
            ))}
          </ul>
        ) : (
          <Text className="overview-empty">{t('noActivity')}</Text>
        )}
      </section>
      <section className="overview-detail">
        <h2>{t('services')}</h2>
        <ul>
          {services.map(({ name, ready }) => (
            <li key={name}>
              <Text>{name}</Text>
              <Badge appearance="tint" color={ready ? 'success' : 'subtle'}>
                {ready ? t('connectionConfigured') : t('credentialMissing')}
              </Badge>
            </li>
          ))}
        </ul>
      </section>
    </div>
  )
}

export function OverviewSummary({
  dashboard,
  configured,
  navigate,
  t,
}: {
  dashboard: Dashboard
  configured: boolean
  navigate: (page: Page) => void
  t: (key: TranslationKey) => string
}) {
  return (
    <section className="overview-summary" aria-label={t('overview')}>
      <div className="overview-metrics">
        {highlights.map(({ field, label, page, icon: Icon }) => (
          <div key={field} className="overview-metric">
            <Button appearance="subtle" icon={<Icon />} onClick={() => navigate(page)}>
              {t(label)}
            </Button>
            <strong>{dashboard[field] ?? 0}</strong>
          </div>
        ))}
      </div>
      {configured ? (
        <Button
          className="overview-browse"
          appearance="primary"
          iconPosition="after"
          icon={<ArrowRightRegular />}
          onClick={() => navigate('discover')}
        >
          {t('browse')}
        </Button>
      ) : (
        <div className="overview-connect">
          <h2>{t('connectionSetup')}</h2>
          <Button
            appearance="primary"
            iconPosition="after"
            icon={<ArrowRightRegular />}
            onClick={() => navigate('settingsConnections')}
          >
            {t('openSettings')}
          </Button>
        </div>
      )}
    </section>
  )
}
