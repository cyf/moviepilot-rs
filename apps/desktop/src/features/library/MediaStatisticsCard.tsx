import { Button, Spinner } from '@fluentui/react-components'
import { useState } from 'react'
import { useDesktopSnapshot } from '@/app/use-desktop-snapshot'
import { api, desktop } from '@/shared/api/client'
import type { TranslationKey } from '@/shared/i18n'
import './media-statistics.css'

const categories = [
  ['movies', 'serverStatisticMovies'],
  ['shows', 'serverStatisticShows'],
  ['episodes', 'serverStatisticEpisodes'],
  ['music', 'serverStatisticMusic'],
] as const

async function readStatistics() {
  const result = await api({ type: 'server_media_counts', args: { server_id: null } }).catch(() => null)
  return result?.totals && result.monthly && Array.isArray(result.week) ? result : null
}

export function MediaStatisticsCard({
  revision,
  locale,
  t,
  history,
}: {
  revision: string
  locale: string
  t: (key: TranslationKey, values?: Record<string, string>) => string
  history: (day: string) => void
}) {
  const [attempt, setAttempt] = useState(0)
  const data = useDesktopSnapshot(readStatistics, { revision: `${revision}:${attempt}` })
  if (!desktop) return null

  const number = new Intl.NumberFormat(locale)
  const weekday = new Intl.DateTimeFormat(locale, { weekday: 'short' })
  const largestDay = Math.max(1, ...(data?.week.map(({ count }) => count) ?? []))
  return (
    <section className="dashboard-section media-statistics">
      <header>
        <h2>{t('serverMediaStatistics')}</h2>
        {data === null && (
          <Button appearance="subtle" onClick={() => setAttempt((value) => value + 1)}>
            {t('browseRetry')}
          </Button>
        )}
      </header>
      {data === undefined && (
        <div role="status">
          <Spinner size="small" label={t('loading')} labelPosition="after" />
        </div>
      )}
      {data === null && <p role="status">{t('serverStatisticFailed')}</p>}
      {data && (
        <>
          <dl className="system-counters">
            {categories.map(([kind, label]) => (
              <div key={kind}>
                <dt>{t(label)}</dt>
                <dd>
                  {data.totals[kind] == null ? t('serverStatisticUnavailable') : number.format(data.totals[kind])}
                </dd>
                <dd className="helper">
                  {t('serverStatisticMonthly', { count: number.format(data.monthly[kind] ?? 0) })}
                </dd>
              </div>
            ))}
          </dl>
          <section className="organization-week" aria-label={t('serverStatisticWeek')}>
            <h3>{t('serverStatisticWeek')}</h3>
            <ol>
              {data.week.map(({ count, date }) => (
                <li key={date}>
                  {count ? (
                    <Button
                      size="small"
                      appearance="subtle"
                      aria-label={t('organizationHistoryForDay', { day: date })}
                      onClick={() => history(date)}
                    >
                      {number.format(count)}
                    </Button>
                  ) : (
                    <span>{number.format(count)}</span>
                  )}
                  <meter value={count} max={largestDay} aria-hidden="true" />
                  <time dateTime={date}>{weekday.format(new Date(`${date}T12:00:00`))}</time>
                </li>
              ))}
            </ol>
          </section>
        </>
      )}
    </section>
  )
}
