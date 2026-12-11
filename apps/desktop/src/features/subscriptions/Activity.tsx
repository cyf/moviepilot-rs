import { Badge, Button, MessageBar, MessageBarBody } from '@fluentui/react-components'
import { ArrowDownloadRegular, ArrowSyncRegular } from '@fluentui/react-icons'
import { useEffect, useRef, useState } from 'react'
import type { TranslateEpisodes } from '@/features/discovery/EpisodeOrder'
import { api, errorMessage } from '@/shared/api/client'
import type { Job, SubscriptionActivityPage } from '@/shared/api/generated'
import { localizedError, messageText, stateKeys } from '@/shared/i18n'
import { SubscriptionDialog, SubscriptionLoading } from './SubscriptionDialog'

export type TranslateActivity = (
  key: Parameters<TranslateEpisodes>[0],
  values?: Parameters<TranslateEpisodes>[1] | number,
) => string
type Request = { before: string | null }
type Response = { request: Request; data?: SubscriptionActivityPage; error?: unknown }

function latestSearches(searches: Job[], current: Map<string, Job>) {
  return searches.map((job) => current.get(job.id) ?? job)
}

function SearchActivity({ job, date, t }: { job: Job; date: (value: string) => string; t: TranslateActivity }) {
  const search = job.subscription_search
  const info = job.localized_detail
  const detail =
    info?.kind === 'subscription_search_deferred'
      ? t('subscriptionSearchDeferred', { sites: info.sites, retryAt: date(info.retry_at) })
      : messageText(job.detail, info)
  const state = stateKeys[job.state]
  return (
    <>
      <div className="activity-heading">
        <strong>{search ? t(`subscriptionSearch_${search.trigger}`) : t('subscriptionActivity')}</strong>
        <Badge className="badge" appearance="tint" color={job.state === 'completed' ? 'success' : 'informative'}>
          {state ? t(state) : job.state}
        </Badge>
      </div>
      {search?.started_at ? (
        <p>
          {t('subscriptionSearchStarted')} · <time dateTime={search.started_at}>{date(search.started_at)}</time>
        </p>
      ) : (
        <time dateTime={job.created_at}>{date(job.created_at)}</time>
      )}
      {search?.finished_at && (
        <p>
          {t('subscriptionSearchFinished')} · <time dateTime={search.finished_at}>{date(search.finished_at)}</time>
        </p>
      )}
      {detail && <p>{detail}</p>}
      {!!search?.sources?.length && (
        <details className="source-details">
          <summary>{t('subscriptionSearchSources')}</summary>
          <ul>
            {search.sources.map((source) => {
              const error = source.error_code && localizedError(source.error_code, '')
              return (
                <li key={source.site_id ?? 'prowlarr'}>
                  <div className="activity-heading">
                    <strong>{source.name}</strong>
                    <Badge appearance="tint" color={source.state === 'failed' ? 'danger' : 'informative'}>
                      {t(`subscriptionSearchSource_${source.state}`)}
                    </Badge>
                  </div>
                  {source.candidates != null && <p>{t('subscriptionSearchCandidates', source.candidates)}</p>}
                  {error && <p>{error}</p>}
                  {source.retry_at && <p>{t('subscriptionSearchSourceRetry', { date: date(source.retry_at) })}</p>}
                </li>
              )
            })}
          </ul>
        </details>
      )}
    </>
  )
}

export function Activity({
  id,
  title,
  history = false,
  jobs,
  locale,
  close,
  t,
}: {
  id: string
  title: string
  history?: boolean
  jobs?: Job[]
  locale: string
  close: () => void
  t: TranslateActivity
}) {
  const mounted = useRef(false)
  const currentJobs = useRef(new Map<string, Job>())
  const exportInFlight = useRef(false)
  const [request, setRequest] = useState<Request>({ before: null })
  const [response, setResponse] = useState<Response>()
  const [exporting, setExporting] = useState(false)
  const [exportError, setExportError] = useState<unknown>(null)
  const [logOpen, setLogOpen] = useState(false)
  const [logRefresh, setLogRefresh] = useState(0)
  const [log, setLog] = useState<string>()
  const [logError, setLogError] = useState<unknown>(null)
  const date = (value: string) => new Date(value).toLocaleString(locale)
  const newestJobs = jobs?.filter((job) => job.subscription_search?.subscription_id === id) ?? []
  const logRevision = logOpen
    ? JSON.stringify(
        newestJobs.map(({ id, state, detail, subscription_search: search, created_at }) => [
          id,
          state,
          detail,
          search?.finished_at ?? search?.started_at ?? created_at,
        ]),
      )
    : ''
  const loading = response?.request !== request
  const activity = response?.data
  const error = exportError ?? (loading ? null : response?.error)

  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
    }
  }, [])

  useEffect(() => {
    const latest = new Map(
      (jobs ?? []).filter((job) => job.subscription_search?.subscription_id === id).map((job) => [job.id, job]),
    )
    currentJobs.current = latest
    setResponse((previous) => {
      const data = previous?.data
      if (!previous || !data?.searches.some((job) => latest.has(job.id))) return previous
      return { ...previous, data: { ...data, searches: latestSearches(data.searches, latest) } }
    })
  }, [id, jobs])

  useEffect(() => {
    let active = true
    const { before } = request
    void api({ type: 'subscription_activity', args: { id, history, before } }).then(
      (page) => {
        if (!active) return
        setResponse((previous) => ({
          request,
          data: {
            ...page,
            searches: latestSearches(
              before ? [...(previous?.data?.searches ?? []), ...page.searches] : page.searches,
              currentJobs.current,
            ),
            changes: before ? [...(previous?.data?.changes ?? []), ...(page.changes ?? [])] : page.changes,
          },
        }))
      },
      (error: unknown) => {
        if (active) setResponse((previous) => ({ request, data: previous?.data, error }))
      },
    )
    return () => {
      active = false
    }
  }, [history, id, request])

  useEffect(() => {
    if (!logOpen) return
    let active = true
    setLogError(null)
    void api({ type: 'subscription_search_log', args: { id } }).then(
      (text) => {
        if (active) setLog(text)
      },
      (error: unknown) => {
        if (active) setLogError(error)
      },
    )
    return () => {
      active = false
    }
  }, [id, logOpen, logRefresh, logRevision])

  const entries = [...(activity?.searches ?? []), ...(activity?.changes ?? [])].sort((left, right) => {
    const leftTime = 'at' in left ? left.at : left.created_at
    const rightTime = 'at' in right ? right.at : right.created_at
    return rightTime.localeCompare(leftTime) || right.id.localeCompare(left.id)
  })

  async function downloadLog() {
    if (exportInFlight.current) return
    exportInFlight.current = true
    setExporting(true)
    setExportError(null)
    try {
      const text = await api({ type: 'subscription_search_log', args: { id } })
      if (!mounted.current) return
      const url = URL.createObjectURL(new Blob([text], { type: 'text/plain;charset=utf-8' }))
      const link = document.createElement('a')
      link.href = url
      link.download = 'moviepilot-subscription.log'
      link.click()
      setTimeout(() => URL.revokeObjectURL(url), 1000)
    } catch (reason) {
      if (mounted.current) setExportError(reason)
    } finally {
      exportInFlight.current = false
      if (mounted.current) setExporting(false)
    }
  }

  return (
    <SubscriptionDialog title={`${t('subscriptionActivity')} · ${title}`} closeLabel={t('close')} close={close}>
      <div className="subscription-dialog-actions">
        <Button
          type="button"
          icon={<ArrowSyncRegular />}
          disabled={loading}
          onClick={() => {
            setExportError(null)
            setLogRefresh((value) => value + 1)
            setRequest({ before: null })
          }}
        >
          {t('refresh')}
        </Button>
        {!history && !!activity?.searches.length && (
          <Button type="button" icon={<ArrowDownloadRegular />} disabled={exporting} onClick={() => void downloadLog()}>
            {t('subscriptionDownloadLog')}
          </Button>
        )}
      </div>
      {!history && (
        <details
          className="subscription-log"
          onToggle={(event) => {
            setLogOpen(event.currentTarget.open)
            if (!event.currentTarget.open) {
              setLog(undefined)
              setLogError(null)
            }
          }}
        >
          <summary>{t('subscriptionSearchLog')}</summary>
          {logError != null && (
            <MessageBar intent="error" role="alert">
              <MessageBarBody>{errorMessage(logError)}</MessageBarBody>
            </MessageBar>
          )}
          {logOpen && log === undefined && !logError && <SubscriptionLoading label={t('loading')} />}
          {log === '' && <p>{t('subscriptionSearchLogEmpty')}</p>}
          {log && (
            <section className="subscription-log-text" aria-label={t('subscriptionSearchLog')}>
              <pre>{log}</pre>
            </section>
          )}
        </details>
      )}
      {error != null && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{errorMessage(error)}</MessageBarBody>
        </MessageBar>
      )}
      {loading && <SubscriptionLoading label={t('loading')} />}
      {!loading && activity && !activity.completion && !entries.length && <p>{t('subscriptionActivityEmpty')}</p>}
      {activity && (
        <ol className="activity-list">
          {activity.completion && (
            <li>
              <strong>{t('subscriptionCompletionHistory')}</strong>
              <p>{t(`subscriptionBasis_${activity.completion.basis}`)}</p>
              <time dateTime={activity.completion.completed_at}>{date(activity.completion.completed_at)}</time>
            </li>
          )}
          {entries.map((entry) => (
            <li key={entry.id}>
              {'at' in entry ? (
                <>
                  <strong>{t(`subscriptionChange_${entry.kind}`)}</strong>
                  <time dateTime={entry.at}>{date(entry.at)}</time>
                </>
              ) : (
                <SearchActivity job={entry} date={date} t={t} />
              )}
            </li>
          ))}
        </ol>
      )}
      {activity?.next_cursor && (
        <div className="subscription-dialog-actions">
          <Button
            type="button"
            disabled={loading}
            onClick={() => {
              setExportError(null)
              setRequest({ before: activity.next_cursor })
            }}
          >
            {t('subscriptionActivityMore')}
          </Button>
        </div>
      )}
    </SubscriptionDialog>
  )
}
