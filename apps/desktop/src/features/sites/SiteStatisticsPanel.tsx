import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { Site, SiteStatistics, SiteStatisticsPolicy } from '@/shared/api/generated'
import { localizedError } from '@/shared/i18n'
import { SiteStatistics as StatisticsView } from './SiteStatistics'
export type SiteStatisticsPanelHandle = { open: (site: Site) => void }

import type { Ref } from 'react'
import { createPortal } from 'react-dom'
import './SiteStatisticsPanel.css'
import { component, derived, desktopStrings, state as observableState, shallowState } from '@/shared/controller'

const SiteStatisticsPanel = component<{ sites: Site[] } & { ref?: Ref<SiteStatisticsPanelHandle> }>((scope, props) => {
  const { t, locale } = desktopStrings()
  const selected = observableState<string | null>(null)
  const records = observableState<SiteStatistics[]>([])
  const policy = observableState<SiteStatisticsPolicy>({
    revision: 'initial',
    enabled: false,
    interval_minutes: 360,
    site_ids: [],
  })
  const interval = observableState('360')
  const busy = observableState(false),
    saved = observableState(false),
    errorDetail = observableState<unknown>(null)
  const error = derived(() => (errorDetail.value ? errorMessage(errorDetail.value) : ''))
  const currentSite = derived(() => props.sites.find((site) => site.config.id === selected.value))
  const current = derived(() => records.value.find((record) => record.site_id === selected.value))
  const latest = derived(() => current.value?.latest)
  const account = derived(() => latest.value?.account)
  const activeJobs = derived(() => [
    ...new Set(records.value.flatMap((record) => (record.running_job ? [record.running_job] : []))),
  ])
  const eligible = derived(() => props.sites.filter((site) => site.config.enabled))
  const aggregate = derived(() => {
    const fresh = records.value.flatMap((record) =>
      !record.stale && record.latest?.account ? [record.latest.account] : [],
    )
    const sum = (field: 'uploaded' | 'downloaded' | 'unread_messages') => {
      const values = fresh
        .map((account) => account[field])
        .filter((value): value is number => value != null && Number.isFinite(value))
      return values.length ? values.reduce((total, value) => total + value, 0) : null
    }
    const unknown = fresh.filter(
      (account) =>
        account.uploaded == null ||
        account.downloaded == null ||
        account.ratio == null ||
        account.unread_messages == null,
    ).length
    return {
      sites: fresh.length,
      accounts: fresh.length,
      uploaded: sum('uploaded'),
      downloaded: sum('downloaded'),
      lowRatio: fresh.filter((account) => !account.ratio_infinite && account.ratio != null && account.ratio < 1).length,
      unread: sum('unread_messages'),
      stale: records.value.filter((record) => record.stale && record.latest).length,
      unknown,
    }
  })
  const previous = derived(() => {
    if (!latest.value) return undefined
    const day = new Date(Date.parse(`${latest.value.day}T00:00:00Z`) - 86400000).toISOString().slice(0, 10)
    return current.value?.history.find((snapshot) => snapshot.day === day)
  })
  const numeric = (value: number | null | undefined) =>
    value == null
      ? t('siteStatsUnknown')
      : new Intl.NumberFormat(locale.value, { maximumFractionDigits: 3 }).format(value)
  function bytes(value: number | null | undefined): string {
    if (value == null) return t('siteStatsUnknown')
    const power = value > 0 ? Math.min(5, Math.floor(Math.log(value) / Math.log(1024))) : 0
    return `${new Intl.NumberFormat(locale.value, { maximumFractionDigits: 2 }).format(value / 1024 ** power)} ${['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB'][power]}`
  }
  function delta(field: 'uploaded' | 'downloaded'): string {
    const value = account.value?.[field],
      before = previous.value?.account[field]
    return value == null || before == null
      ? t('siteStatsUnknown')
      : value < before
        ? t('siteStatsReset')
        : `+${bytes(value - before)}`
  }
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  const history = derived(() => current.value?.history ?? [])
  const trafficMax = derived(() =>
    Math.max(
      1,
      ...history.value.flatMap((snapshot) => [snapshot.account.uploaded ?? 0, snapshot.account.downloaded ?? 0]),
    ),
  )
  function points(field: 'uploaded' | 'downloaded'): string {
    return history.value
      .map((snapshot, index) => {
        const value = snapshot.account[field]
        return value == null
          ? ''
          : `${24 + (index * 552) / Math.max(1, history.value.length - 1)},${156 - (132 * value) / trafficMax.value}`
      })
      .filter(Boolean)
      .join(' ')
  }
  const samples = derived(() => account.value?.distribution ?? [])
  const seedersMax = derived(() => Math.max(1, ...samples.value.map((sample) => Math.log1p(sample.seeders))))
  const sizeMax = derived(() => Math.max(1, ...samples.value.map((sample) => Math.log1p(sample.bytes))))
  let disposed = false,
    timer: ReturnType<typeof setTimeout> | undefined,
    version = 0
  async function load() {
    const request = ++version
    const result = await api({ type: 'site_statistics', args: { site_id: null } })
    if (disposed || request !== version) return
    records.value = Array.isArray(result) ? result : []
    if (timer) clearTimeout(timer)
    if (activeJobs.value.length)
      timer = setTimeout(
        () =>
          void load().catch((reason) => {
            if (!disposed) errorDetail.value = reason
          }),
        500,
      )
  }
  async function task(action: () => Promise<void>) {
    if (busy.value) return
    busy.value = true
    errorDetail.value = null
    saved.value = false
    try {
      await action()
    } catch (reason) {
      if (!disposed) errorDetail.value = reason
    } finally {
      busy.value = false
    }
  }
  async function open(site: Site) {
    selected.value = site.config.id
    errorDetail.value = null
    await task(load)
  }
  async function refresh(siteIds: string[]) {
    await task(async () => {
      await api({ type: 'start_site_statistics', args: { site_ids: siteIds } })
      await load()
    })
  }
  async function cancel(job: string) {
    await task(async () => {
      await api({ type: 'cancel_job', args: { id: job } })
      await load()
    })
  }
  async function save() {
    await task(async () => {
      if (!interval.value) return
      policy.value = await api({
        type: 'save_site_statistics_policy',
        args: { policy: { ...policy.value, interval_minutes: Number(interval.value) } },
      })
      interval.value = String(policy.value.interval_minutes)
      saved.value = true
    })
  }
  function close() {
    selected.value = null
    errorDetail.value = null
  }
  scope.mount(
    () =>
      void task(async () => {
        const result = await api({ type: 'site_statistics_policy' })
        if (!disposed && typeof result?.enabled === 'boolean') {
          const existing = new Set(props.sites.map((site) => site.config.id))
          policy.value = { ...result, site_ids: result.site_ids.filter((id) => existing.has(id)) }
          interval.value = String(result.interval_minutes)
        }
        await load()
      }),
  )
  scope.dispose(() => {
    disposed = true
    version++
    if (timer) clearTimeout(timer)
  })
  scope.expose({ open })

  const statsHost = shallowState<HTMLDivElement | null>(null)
  const setStatsHost = (node: HTMLDivElement | null) => {
    statsHost.value = node
  }

  const renderContent = () => {
    const totals = aggregate.value
    return createElement(StatisticsView, {
      sites: props.sites,
      aggregate: [
        { label: t('siteStatsAggregateSites'), value: totals.sites },
        { label: t('siteStatsAggregateAccounts'), value: totals.accounts },
        { label: t('siteStatsAggregateUploaded'), value: bytes(totals.uploaded) },
        { label: t('siteStatsAggregateDownloaded'), value: bytes(totals.downloaded) },
        { label: t('siteStatsAggregateLowRatio'), value: totals.lowRatio },
        { label: t('siteStatsAggregateUnread'), value: numeric(totals.unread) },
      ],
      aggregateStatus:
        totals.stale || totals.unknown
          ? t('siteStatsAggregateStatus', { stale: totals.stale, unknown: totals.unknown })
          : '',
      jobs: activeJobs.value,
      policy: { ...policy.value, site_ids: [...policy.value.site_ids] },
      selected: currentSite.value,
      runningJob: current.value?.running_job,
      eligible: eligible.value.map((site) => site.config.id),
      busy: busy.value,
      saved: saved.value,
      interval: interval.value,
      error: error.value,
      change: (patch) => {
        Object.assign(policy.value, patch)
        saved.value = false
      },
      changeInterval: (value) => {
        interval.value = value
        saved.value = false
      },
      refresh,
      cancel,
      save,
      close,
      host: setStatsHost,
      t,
    })
  }
  return () => {
    const renderedStatsHost = statsHost.value
    const renderedCurrent = current.value
    const renderedLatest = latest.value
    const renderedAccount = account.value
    const renderedCurrentSite = currentSite.value
    const renderedHistory = history.value
    const renderedSamples = samples.value
    const renderedSeedersMax = seedersMax.value
    const renderedSizeMax = sizeMax.value
    const renderedBusy = busy.value
    return (
      <>
        <div className={'shell-component'} data-screen-site-statistics-panel={''}>
          {renderContent()}
        </div>
        {renderedStatsHost
          ? createPortal(
              <>
                {renderedCurrent?.last_error ? (
                  <p role={'alert'} className={'error-banner'} data-screen-site-statistics-panel={''}>
                    {localizedError(renderedCurrent.last_error, t('errorSiteStatsResponse'))}
                  </p>
                ) : null}
                {renderedLatest && renderedCurrent?.stale ? (
                  <p role={'status'} className={'info-note'} data-screen-site-statistics-panel={''}>
                    {t('siteStatsStale')}
                  </p>
                ) : null}
                {renderedCurrent?.last_attempt_at ? (
                  <p className={'helper'} data-screen-site-statistics-panel={''}>
                    {t('siteStatsAttempt', { date: date(renderedCurrent.last_attempt_at) })}
                  </p>
                ) : null}
                {renderedAccount && renderedLatest ? (
                  <>
                    <p className={'helper'} data-screen-site-statistics-panel={''}>
                      {t('siteStatsUpdated', { date: date(renderedLatest.observed_at) })}
                    </p>
                    <dl className={'statistics-grid'} data-screen-site-statistics-panel={''}>
                      <div data-screen-site-statistics-panel={''}>
                        <dt data-screen-site-statistics-panel={''}>{t('siteStatsUsername')}</dt>
                        <dd data-screen-site-statistics-panel={''}>{renderedAccount.username}</dd>
                      </div>
                      <div data-screen-site-statistics-panel={''}>
                        <dt data-screen-site-statistics-panel={''}>{t('siteStatsLevel')}</dt>
                        <dd data-screen-site-statistics-panel={''}>{renderedAccount.level ?? t('siteStatsUnknown')}</dd>
                      </div>
                      <div data-screen-site-statistics-panel={''}>
                        <dt data-screen-site-statistics-panel={''}>{t('siteStatsJoined')}</dt>
                        <dd data-screen-site-statistics-panel={''}>
                          {renderedAccount.joined_at ?? t('siteStatsUnknown')}
                        </dd>
                      </div>
                      <div data-screen-site-statistics-panel={''}>
                        <dt data-screen-site-statistics-panel={''}>{t('siteStatsUploaded')}</dt>
                        <dd data-screen-site-statistics-panel={''}>{bytes(renderedAccount.uploaded)}</dd>
                        <small data-screen-site-statistics-panel={''}>
                          {t('siteStatsDaily')}
                          {': '}
                          {delta('uploaded')}
                        </small>
                      </div>
                      <div data-screen-site-statistics-panel={''}>
                        <dt data-screen-site-statistics-panel={''}>{t('siteStatsDownloaded')}</dt>
                        <dd data-screen-site-statistics-panel={''}>{bytes(renderedAccount.downloaded)}</dd>
                        <small data-screen-site-statistics-panel={''}>
                          {t('siteStatsDaily')}
                          {': '}
                          {delta('downloaded')}
                        </small>
                      </div>
                      <div data-screen-site-statistics-panel={''}>
                        <dt data-screen-site-statistics-panel={''}>{t('siteStatsRatio')}</dt>
                        <dd data-screen-site-statistics-panel={''}>
                          {renderedAccount.ratio_infinite ? '∞' : numeric(renderedAccount.ratio)}
                        </dd>
                      </div>
                      <div data-screen-site-statistics-panel={''}>
                        <dt data-screen-site-statistics-panel={''}>{t('siteStatsBonus')}</dt>
                        <dd data-screen-site-statistics-panel={''}>{numeric(renderedAccount.bonus)}</dd>
                      </div>
                      <div data-screen-site-statistics-panel={''}>
                        <dt data-screen-site-statistics-panel={''}>{t('siteStatsSeeding')}</dt>
                        <dd data-screen-site-statistics-panel={''}>{numeric(renderedAccount.seeding)}</dd>
                      </div>
                      <div data-screen-site-statistics-panel={''}>
                        <dt data-screen-site-statistics-panel={''}>{t('siteStatsSeedSize')}</dt>
                        <dd data-screen-site-statistics-panel={''}>{bytes(renderedAccount.seeding_bytes)}</dd>
                      </div>
                      <div data-screen-site-statistics-panel={''}>
                        <dt data-screen-site-statistics-panel={''}>{t('siteStatsLeeching')}</dt>
                        <dd data-screen-site-statistics-panel={''}>{numeric(renderedAccount.leeching)}</dd>
                      </div>
                    </dl>
                    <section
                      aria-label={t('siteMessages')}
                      className={'site-messages'}
                      data-screen-site-statistics-panel={''}
                    >
                      <h3 data-screen-site-statistics-panel={''}>{t('siteMessages')}</h3>
                      <p className={'helper'} data-screen-site-statistics-panel={''}>
                        {t('siteUnreadCount', { count: numeric(renderedAccount.unread_messages) })}
                      </p>
                      {renderedAccount.messages_error ? (
                        <p role={'alert'} className={'info-note'} data-screen-site-statistics-panel={''}>
                          {localizedError(renderedAccount.messages_error, t('errorSiteMessagesResponse'))}
                        </p>
                      ) : null}
                      {renderedAccount.messages_ack_error ? (
                        <p role={'alert'} className={'info-note'} data-screen-site-statistics-panel={''}>
                          {localizedError(renderedAccount.messages_ack_error, t('errorSiteMessagesAck'))}
                        </p>
                      ) : null}
                      {!renderedCurrentSite?.config.collect_messages && !renderedAccount.messages?.length ? (
                        <p className={'helper'} data-screen-site-statistics-panel={''}>
                          {t('siteMessagesDisabled')}
                        </p>
                      ) : null}
                      {(renderedAccount.messages ?? []).map((message) => (
                        <details key={message.source_id} data-screen-site-statistics-panel={''}>
                          <summary data-screen-site-statistics-panel={''}>{message.title}</summary>
                          <small data-screen-site-statistics-panel={''}>{message.date}</small>
                          <p className={'site-message-body'} data-screen-site-statistics-panel={''}>
                            {message.body}
                          </p>
                        </details>
                      ))}
                    </section>
                    {renderedAccount.seeding_error ? (
                      <p role={'alert'} className={'info-note'} data-screen-site-statistics-panel={''}>
                        {localizedError(renderedAccount.seeding_error, t('errorSiteStatsResponse'))}
                      </p>
                    ) : null}
                    {renderedAccount.seeding_summary ? (
                      <p className={'helper'} data-screen-site-statistics-panel={''}>
                        {t('siteStatsReported')}
                      </p>
                    ) : null}
                    <h3 data-screen-site-statistics-panel={''}>{t('siteStatsHistory')}</h3>
                    <p className={'helper'} data-screen-site-statistics-panel={''}>
                      {t('siteStatsHistoryHint')}
                    </p>
                    {renderedHistory.length > 1 ? (
                      <svg
                        viewBox={'0 0 600 180'}
                        role={'img'}
                        aria-label={t('siteStatsHistory')}
                        className={'statistics-chart traffic-chart'}
                        data-screen-site-statistics-panel={''}
                      >
                        <title data-screen-site-statistics-panel={''}>{t('siteStatsHistory')}</title>
                        <path d={'M24 12V156H580'} className={'chart-axis'} data-screen-site-statistics-panel={''} />
                        <polyline
                          points={points('uploaded')}
                          className={'chart-upload'}
                          data-screen-site-statistics-panel={''}
                        />
                        <polyline
                          points={points('downloaded')}
                          className={'chart-download'}
                          data-screen-site-statistics-panel={''}
                        />
                        <text x={'24'} y={'175'} data-screen-site-statistics-panel={''}>
                          {renderedHistory[0]?.day}
                        </text>
                        <text x={'576'} y={'175'} text-anchor={'end'} data-screen-site-statistics-panel={''}>
                          {renderedHistory.at(-1)?.day}
                        </text>
                      </svg>
                    ) : null}
                    <div className={'statistics-table'} data-screen-site-statistics-panel={''}>
                      <table data-screen-site-statistics-panel={''}>
                        <caption className={'sr-only'} data-screen-site-statistics-panel={''}>
                          {t('siteStatsHistory')}
                        </caption>
                        <thead data-screen-site-statistics-panel={''}>
                          <tr data-screen-site-statistics-panel={''}>
                            <th data-screen-site-statistics-panel={''}>{t('siteStatsDay')}</th>
                            <th className={'upload-label'} data-screen-site-statistics-panel={''}>
                              {t('siteStatsUploaded')}
                            </th>
                            <th className={'download-label'} data-screen-site-statistics-panel={''}>
                              {t('siteStatsDownloaded')}
                            </th>
                          </tr>
                        </thead>
                        <tbody data-screen-site-statistics-panel={''}>
                          {renderedHistory.map((snapshot) => (
                            <tr key={snapshot.day} data-screen-site-statistics-panel={''}>
                              <td data-screen-site-statistics-panel={''}>{snapshot.day}</td>
                              <td data-screen-site-statistics-panel={''}>{bytes(snapshot.account.uploaded)}</td>
                              <td data-screen-site-statistics-panel={''}>{bytes(snapshot.account.downloaded)}</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>
                    {renderedSamples.length ? (
                      <>
                        <h3 data-screen-site-statistics-panel={''}>{t('siteStatsDistribution')}</h3>
                        <p className={'helper'} data-screen-site-statistics-panel={''}>
                          {t('siteStatsDistributionHint', { count: renderedSamples.length })}
                        </p>
                        <svg
                          viewBox={'0 0 600 180'}
                          role={'img'}
                          aria-label={t('siteStatsDistribution')}
                          className={'statistics-chart distribution-chart'}
                          data-screen-site-statistics-panel={''}
                        >
                          <title data-screen-site-statistics-panel={''}>{t('siteStatsDistribution')}</title>
                          <path d={'M24 12V156H580'} className={'chart-axis'} data-screen-site-statistics-panel={''} />
                          {renderedSamples.map((sample, index) => (
                            <circle
                              key={index}
                              cx={24 + (552 * Math.log1p(sample.seeders)) / renderedSeedersMax}
                              cy={156 - (132 * Math.log1p(sample.bytes)) / renderedSizeMax}
                              r={'3'}
                              data-screen-site-statistics-panel={''}
                            >
                              <title data-screen-site-statistics-panel={''}>
                                {t('siteStatsSeeders')}
                                {': '}
                                {numeric(sample.seeders)}
                                {' · '}
                                {bytes(sample.bytes)}
                              </title>
                            </circle>
                          ))}
                        </svg>
                        <details data-screen-site-statistics-panel={''}>
                          <summary data-screen-site-statistics-panel={''}>{t('siteStatsSeedRows')}</summary>
                          <div className={'statistics-table'} data-screen-site-statistics-panel={''}>
                            <table data-screen-site-statistics-panel={''}>
                              <thead data-screen-site-statistics-panel={''}>
                                <tr data-screen-site-statistics-panel={''}>
                                  <th data-screen-site-statistics-panel={''}>{t('siteStatsSeeders')}</th>
                                  <th data-screen-site-statistics-panel={''}>{t('siteStatsTorrentSize')}</th>
                                </tr>
                              </thead>
                              <tbody data-screen-site-statistics-panel={''}>
                                {renderedSamples.slice(0, 200).map((sample, index) => (
                                  <tr key={index} data-screen-site-statistics-panel={''}>
                                    <td data-screen-site-statistics-panel={''}>{numeric(sample.seeders)}</td>
                                    <td data-screen-site-statistics-panel={''}>{bytes(sample.bytes)}</td>
                                  </tr>
                                ))}
                              </tbody>
                            </table>
                          </div>
                        </details>
                      </>
                    ) : null}
                  </>
                ) : !renderedBusy ? (
                  <p className={'info-note'} data-screen-site-statistics-panel={''}>
                    {t('siteStatsEmpty')}
                  </p>
                ) : null}
              </>,
              renderedStatsHost,
            )
          : null}
      </>
    )
  }
})
export default SiteStatisticsPanel
