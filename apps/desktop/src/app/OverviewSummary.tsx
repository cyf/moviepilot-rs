import { Badge, Button, Text } from '@fluentui/react-components'
import {
  ArrowDownloadRegular,
  ArrowRightRegular,
  ChevronRightRegular,
  FolderOpenRegular,
  HistoryRegular,
  VideoClipRegular,
} from '@fluentui/react-icons'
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
          <div className="overview-empty">
            <HistoryRegular aria-hidden />
            <Text>{t('noActivity')}</Text>
          </div>
        )}
      </section>
      <section className="overview-detail">
        <h2>{t('services')}</h2>
        <ul>
          {services.map(({ name, ready }) => (
            <li key={name}>
              <Text>{name}</Text>
              <span className={ready ? 'service-state ready' : 'service-state'}>
                {ready ? t('connectionConfigured') : t('credentialMissing')}
              </span>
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
      {!configured && (
        <div className="overview-connect">
          <div>
            <h2>{t('connectionSetup')}</h2>
            <p>{t('connectionSetupHint')}</p>
            <Button
              appearance="primary"
              iconPosition="after"
              icon={<ArrowRightRegular />}
              onClick={() => navigate('settingsConnections')}
            >
              {t('openSettings')}
            </Button>
          </div>
          <svg className="overview-landscape" aria-hidden viewBox="0 0 430 180" fill="currentColor">
            <circle cx="300" cy="100" r="90" opacity=".09" />
            <circle cx="300" cy="77" r="39" opacity=".28" />
            <path d="M0 180 124 97l39 22 62-53 78 60 85-75 42 31v98Z" opacity=".16" />
            <path d="M56 180 183 99l57 40 87-51 26 16 77-57v133Z" opacity=".3" />
            <path d="m154 180 92-46 41 14 101-63 42 25v70Z" opacity=".58" />
            <path d="m258 180 100-43 20 3 52-24v64Z" />
            <g
              transform="translate(130 34) rotate(-9 60 42)"
              stroke="currentColor"
              strokeWidth="3"
              strokeLinejoin="round"
            >
              <rect width="120" height="84" rx="10" fill="var(--surface)" />
              <path d="M0 17h120M0 67h120M53 29v26l21-13Z" />
              <path d="M8 9h104M8 75h104" strokeWidth="6" strokeDasharray="9 10" />
            </g>
          </svg>
        </div>
      )}
      <div className="overview-metrics">
        {highlights.map(({ field, label, page, icon: Icon }) => (
          <Button key={field} className="overview-metric" appearance="subtle" onClick={() => navigate(page)}>
            <Icon aria-hidden className="metric-icon" />
            <span>{t(label)}</span>
            <strong>{dashboard[field] ?? 0}</strong>
            <ChevronRightRegular aria-hidden />
          </Button>
        ))}
      </div>
      {configured && (
        <Button
          className="overview-browse"
          appearance="primary"
          iconPosition="after"
          icon={<ArrowRightRegular />}
          onClick={() => navigate('discover')}
        >
          {t('browse')}
        </Button>
      )}
    </section>
  )
}
