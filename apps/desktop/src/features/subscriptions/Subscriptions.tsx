import { Button, Checkbox, Input, MessageBar, MessageBarBody, Select } from '@fluentui/react-components'
import { useEffect, useRef, useState } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type {
  Job,
  Media,
  RssFeed,
  Subscription,
  SubscriptionAcquisition,
  SubscriptionOrder,
  SubscriptionProgress,
  SubscriptionSearchBatch,
} from '@/shared/api/generated'
import { messageText, stateKeys, type TranslationKey } from '@/shared/i18n'
import { Acquisitions } from './Acquisitions'
import { Activity, type TranslateActivity } from './Activity'
import { Calendar } from './Calendar'
import { Community } from './Community'
import { CompletionHistory } from './CompletionHistory'
import { Feeds } from './Feeds'
import { Files } from './Files'
import { JobHistory } from './JobHistory'
import { type SubscriptionAction, SubscriptionRows } from './SubscriptionRows'
import { type SearchBatchView, SubscriptionToolbar, type SubscriptionView } from './SubscriptionToolbar'
import { Transfer } from './Transfer'

export type SubscriptionData = {
  subscriptions: Subscription[]
  acquisitions: SubscriptionAcquisition[]
  feeds: RssFeed[]
  jobs: Job[]
  progress: SubscriptionProgress[]
  running: boolean
  mutating: boolean
  systemIntervalHours: number
}

const userBatchSources = new Set(['manual', 'batch'])
const activeBatchStates = new Set(['queued', 'running', 'cancelling'])
const recentBatchMs: Record<string, number> = { failed: 60_000, cancelled: 10_000, skipped: 10_000 }
const batchTitles = new Map<string, TranslationKey>([
  ['queued', 'subscriptionSearchBatch_queued'],
  ['running', 'subscriptionSearchBatch_running'],
  ['cancelling', 'subscriptionSearchBatch_cancelling'],
  ['failed', 'subscriptionSearchBatch_failed'],
  ['cancelled', 'subscriptionSearchBatch_cancelled'],
  ['skipped', 'subscriptionSearchBatch_skipped'],
])
const jobKinds = new Set(['subscription', 'subscription_metadata', 'subscription_calendar', 'rss'])
const batchSelectionLimit = 1000
const subscriptionStatuses = {
  '': 'subscriptionAllStatuses',
  watching: 'watching',
  paused: 'subscriptionChange_paused',
  upgrades: 'qualityUpgrades',
  searching: 'subscriptionProgress_searching',
  downloading: 'subscriptionProgress_downloading',
  upgrading: 'subscriptionProgress_upgrading',
  waiting: 'subscriptionProgress_waiting',
  complete: 'subscriptionProgress_complete',
  review: 'subscriptionProgress_review',
} as const satisfies Record<string, TranslationKey>
const subscriptionOrder = {
  '': 'subscriptionDefaultOrder',
  custom: 'subscriptionCustomOrder',
  last_search: 'subscriptionSearchLastStart',
  missing_episodes: 'subscriptionMostMissingEpisodes',
} as const satisfies Record<string, TranslationKey>

function canArchive(sub: Subscription, current?: SubscriptionProgress) {
  return (
    !!current &&
    current.total !== null &&
    current.total > 0 &&
    current.acquired === current.total &&
    !current.error_code &&
    !current.upcoming_episodes.length &&
    !current.upgrade_episodes.length &&
    (!sub.quality.allow_upgrades || sub.quality.upgrade_until > 0) &&
    (current.state === 'complete' || (sub.completion_policy === 'archive_acquired' && current.state === 'downloading'))
  )
}

export function Subscriptions({
  subscriptions,
  acquisitions,
  feeds,
  jobs,
  progress,
  running,
  mutating,
  systemIntervalHours,
  locale,
  t,
  edit,
  review,
  toggle,
  remove,
  run,
  browse,
  refresh,
  details,
  search,
}: SubscriptionData & {
  locale: string
  t: TranslateActivity
  edit: (subscription: Subscription) => void
  review: (subscription: Subscription, shareId: number) => void
  toggle: (subscription: Subscription) => void
  remove: (subscription: Subscription) => void
  run: () => void
  browse: () => void
  refresh: () => unknown
  details: (media: Media) => void
  search: (media: Media) => void
}) {
  const [view, setView] = useState<SubscriptionView>('titles')
  const [filesFor, setFilesFor] = useState<Subscription | null>(null)
  const [activityFor, setActivityFor] = useState<Subscription | null>(null)
  const [completionNotice, setCompletionNotice] = useState<number>()
  const [error, setError] = useState<unknown>(null)
  const [busy, setBusy] = useState(false)
  const [selecting, setSelecting] = useState(false)
  const [selectedIds, setSelectedIds] = useState(() => new Set<string>())
  const [titleQuery, setTitleQuery] = useState('')
  const [mediaKind, setMediaKind] = useState('')
  const [status, setStatus] = useState('')
  const [order, setOrder] = useState<string | null>(null)
  const [savedOrder, setSavedOrder] = useState<SubscriptionOrder | null>(null)
  const [draftOrder, setDraftOrder] = useState<SubscriptionOrder | null>(null)
  const [batches, setBatches] = useState<SubscriptionSearchBatch[]>([])
  const [dismissed, setDismissed] = useState(() => new Set<string>())
  const mounted = useRef(false)
  const pending = useRef(false)
  const batchGeneration = useRef(0)

  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
    }
  }, [])

  useEffect(() => {
    let active = true
    void api({ type: 'subscription_order' })
      .then((value) => {
        if (active) setSavedOrder((loaded) => loaded ?? value)
      })
      .catch(() => {})
    return () => {
      active = false
    }
  }, [])

  useEffect(() => {
    let current = true
    const generation = ++batchGeneration.current
    void api({ type: 'subscription_search_batches', args: { limit: 10 } })
      .then((value) => {
        if (current && generation === batchGeneration.current) setBatches(value)
      })
      .catch(() => {})
    return () => {
      current = false
    }
  }, [jobs])

  const date = (value: string) =>
    new Date(value).toLocaleString(locale, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' })
  const stateLabel = (state: string) => t(stateKeys[state] ?? `acquisition_${state}`)
  function jobDetail(job: Job) {
    if (job.localized_detail?.kind === 'subscription_search_deferred') {
      const { sites, retry_at } = job.localized_detail
      return t('subscriptionSearchDeferred', { sites, retryAt: date(retry_at) })
    }
    return messageText(job.detail, job.localized_detail)
  }

  const searches = new Map<string, Job>()
  for (const job of jobs) {
    const id = job.subscription_search?.subscription_id
    if (id && !searches.has(id)) searches.set(id, job)
  }
  const progressMap = new Map(progress.map((value) => [value.subscription_id, value]))
  const keyword = titleQuery.trim().toLocaleLowerCase(locale)
  const visible = subscriptions.filter((sub) => {
    if (mediaKind && sub.media.kind !== mediaKind) return false
    if (
      keyword &&
      ![sub.media.title, sub.media.original_title].some((title) => title.toLocaleLowerCase(locale).includes(keyword))
    )
      return false
    if (!status) return true
    if (status === 'paused') return !sub.enabled
    if (status === 'upgrades') return sub.quality.allow_upgrades
    return sub.enabled && (status === 'watching' || progressMap.get(sub.id)?.state === status)
  })
  const currentOrder = order ?? (savedOrder?.ids?.length ? 'custom' : '')
  if (draftOrder || currentOrder === 'custom') {
    const positions = new Map((draftOrder?.ids ?? savedOrder?.ids ?? []).map((id, index) => [id, index]))
    visible.sort((a, b) => (positions.get(a.id) ?? positions.size) - (positions.get(b.id) ?? positions.size))
  } else if (currentOrder === 'last_search') {
    const started = (sub: Subscription) => {
      const timestamp = Date.parse(sub.last_run ?? '')
      return Number.isNaN(timestamp) ? Number.MIN_SAFE_INTEGER : timestamp
    }
    visible.sort((a, b) => started(b) - started(a))
  } else if (currentOrder === 'missing_episodes') {
    const missing = (sub: Subscription) => {
      const current = progressMap.get(sub.id)
      return sub.media.kind === 'tv' && current?.total != null ? current.missing_episodes.length : -1
    }
    visible.sort((a, b) => missing(b) - missing(a))
  }
  const selected = visible.filter((sub) => selectedIds.has(sub.id))
  const selectionBusy = busy || mutating
  const rows = visible.map((sub) => {
    const searchJob = searches.get(sub.id)
    const code = searchJob?.subscription_search?.error_code
    const currentProgress = progressMap.get(sub.id)
    return {
      sub,
      searchJob,
      currentProgress,
      canArchive: canArchive(sub, currentProgress),
      searchDetail: searchJob?.localized_detail
        ? jobDetail(searchJob)
        : code
          ? errorMessage({ code, message: '' })
          : '',
    }
  })

  function recentBatch(batch: SubscriptionSearchBatch) {
    const duration = recentBatchMs[batch.state]
    if (!duration || dismissed.has(batch.id)) return false
    const updated = Date.parse(batch.updated_at)
    return !Number.isFinite(updated) || Date.now() - updated < duration
  }

  const requested = batches.filter((batch) => userBatchSources.has(batch.source))
  const visibleBatch = requested.find((batch) => activeBatchStates.has(batch.state)) ?? requested.find(recentBatch)
  const batch: SearchBatchView | null = visibleBatch
    ? {
        title: t(batchTitles.get(visibleBatch.state) ?? 'statusUnknown'),
        label: t('subscriptionSearchBatchProgress', {
          processed: visibleBatch.processed_count,
          total: visibleBatch.total_count,
        }),
        progress: visibleBatch.total_count
          ? Math.min(100, Math.round((visibleBatch.processed_count / visibleBatch.total_count) * 100))
          : 0,
        detail: visibleBatch.last_error ? errorMessage({ code: visibleBatch.last_error, message: '' }) : '',
        canCancel: visibleBatch.can_cancel,
        canDismiss: recentBatch(visibleBatch),
      }
    : null

  async function task(action: () => Promise<unknown>, refreshOnFailure = false) {
    if (pending.current) return
    pending.current = true
    setBusy(true)
    setError(null)
    try {
      await action()
      await refresh()
    } catch (reason) {
      if (mounted.current) setError(reason)
      if (refreshOnFailure) await refresh()
    } finally {
      pending.current = false
      if (mounted.current) setBusy(false)
    }
  }

  async function editOrder() {
    if (pending.current || selectionBusy) return
    pending.current = true
    setBusy(true)
    setError(null)
    try {
      const current = await api({ type: 'subscription_order' })
      if (!mounted.current) return
      setSavedOrder(current)
      const ids = new Set(subscriptions.map((sub) => sub.id))
      const saved = current.ids.filter((id) => ids.delete(id))
      setDraftOrder({ revision: current.revision, ids: [...saved, ...ids] })
      setSelecting(false)
      setSelectedIds(new Set())
    } catch (reason) {
      if (mounted.current) setError(reason)
    } finally {
      pending.current = false
      if (mounted.current) setBusy(false)
    }
  }

  function moveSubscription(from: number, to: number) {
    if (!draftOrder || selectionBusy) return
    const ids = visible.map((sub) => sub.id)
    if (from < 0 || to < 0 || from >= ids.length || to >= ids.length) return
    const visibleIds = new Set(ids)
    const [moved] = ids.splice(from, 1)
    ids.splice(to, 0, moved)
    const draftIds = new Set(draftOrder.ids)
    const all = [...draftOrder.ids, ...subscriptions.filter((sub) => !draftIds.has(sub.id)).map((sub) => sub.id)]
    let index = 0
    setDraftOrder({ ...draftOrder, ids: all.map((id) => (visibleIds.has(id) ? ids[index++] : id)) })
  }

  function saveOrder() {
    if (!draftOrder || selectionBusy) return
    const existing = new Set(subscriptions.map((sub) => sub.id))
    void task(async () => {
      const saved = await api({
        type: 'save_subscription_order',
        args: { revision: draftOrder.revision, ids: draftOrder.ids.filter((id) => existing.has(id)) },
      })
      if (mounted.current) {
        setSavedOrder(saved)
        setDraftOrder(null)
        setOrder('custom')
      }
    })
  }

  function archive(sub: Subscription) {
    if (!window.confirm(t('subscriptionArchiveConfirm', { title: sub.media.title }))) return
    void task(async () => {
      await api({
        type: 'complete_subscription',
        args: {
          id: sub.id,
          revision: sub.revision,
          basis: sub.completion_policy === 'archive_acquired' ? 'acquired' : 'available',
        },
      })
      if (mounted.current) setView('completed')
    })
  }

  function applySelection(action: 'resume' | 'pause' | 'remove') {
    if (selectionBusy || pending.current) return
    const enabled = action === 'resume'
    const removing = action === 'remove'
    const targets = removing ? selected : selected.filter((sub) => sub.enabled !== enabled)
    const confirmation = {
      resume: 'subscriptionBatchResumeConfirm',
      pause: 'subscriptionBatchPauseConfirm',
      remove: 'subscriptionBatchRemoveConfirm',
    } as const
    if (!targets.length || !window.confirm(t(confirmation[action], { count: targets.length }))) return
    void task(async () => {
      const revisions = Object.fromEntries(targets.map(({ id, revision }) => [id, revision]))
      if (removing) await api({ type: 'delete_subscriptions', args: { revisions } })
      else await api({ type: 'set_subscriptions_enabled', args: { revisions, enabled } })
      if (mounted.current) {
        setSelectedIds(new Set())
        if (removing) setSelecting(false)
      }
    }, true)
  }

  const actions: Record<SubscriptionAction, (sub: Subscription) => void> = {
    files: setFilesFor,
    activity: setActivityFor,
    cancelSearch: (sub) => {
      const job = searches.get(sub.id)
      if (job && (job.state === 'running' || job.state === 'queued')) {
        void task(() => api({ type: 'cancel_job', args: { id: job.id } }))
      }
    },
    search: (sub) => void task(() => api({ type: 'start_subscription_search', args: { id: sub.id } })),
    archive,
    metadata: (sub) => void task(() => api({ type: 'refresh_subscription_metadata', args: { id: sub.id } }), true),
    toggle,
    edit,
    remove,
  }

  return (
    <>
      <SubscriptionToolbar
        view={view}
        count={subscriptions.length}
        uncertain={acquisitions.filter((item) => item.state === 'uncertain').length}
        busy={running || busy || mutating}
        refreshing={jobs.some((job) => job.kind === 'subscription_refresh' && job.state === 'running')}
        batch={batch}
        t={t}
        changeView={setView}
        selecting={selecting}
        toggleSelecting={() => {
          setDraftOrder(null)
          setSelecting(!selecting)
          setSelectedIds(new Set())
        }}
        browse={browse}
        run={run}
        refresh={() => void task(() => api({ type: 'refresh_subscriptions', args: { kind: null } }))}
        reconcile={() => {
          if (
            running ||
            pending.current ||
            mutating ||
            !subscriptions.length ||
            !window.confirm(t('subscriptionReconcileConfirm'))
          )
            return
          setCompletionNotice(undefined)
          void task(async () => {
            const count = await api({ type: 'reconcile_subscription_completions' })
            if (mounted.current) setCompletionNotice(count)
          })
        }}
        cancelBatch={() => {
          if (!visibleBatch) return
          const { id } = visibleBatch
          void task(async () => {
            const result = await api({ type: 'cancel_subscription_search_batch', args: { id } })
            if (mounted.current) {
              batchGeneration.current++
              setBatches((current) => [result, ...current.filter((entry) => entry.id !== id)])
            }
          })
        }}
        dismissBatch={() => {
          if (visibleBatch) setDismissed((current) => new Set([...current, visibleBatch.id]))
        }}
      />
      {error != null && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{errorMessage(error)}</MessageBarBody>
        </MessageBar>
      )}
      {view === 'titles' && (
        <section id="subscription-panel-titles" role="tabpanel" aria-labelledby="subscription-tab-titles">
          {completionNotice !== undefined && (
            <MessageBar intent="success" role="status">
              <MessageBarBody>{t('subscriptionReconcileDone', { count: completionNotice })}</MessageBarBody>
            </MessageBar>
          )}
          {subscriptions.length > 0 && (
            <div className="subscription-commands subscription-filters">
              <Input
                aria-label={t('subscriptionTitleSearch')}
                placeholder={t('subscriptionTitleSearch')}
                value={titleQuery}
                disabled={!!draftOrder}
                onChange={(_, data) => {
                  setTitleQuery(data.value)
                  setSelectedIds(new Set())
                }}
              />
              <Select
                aria-label={t('calendarKind')}
                value={mediaKind}
                disabled={!!draftOrder}
                onChange={(_, data) => {
                  setMediaKind(data.value)
                  setSelectedIds(new Set())
                }}
              >
                <option value="">{t('calendarAllKinds')}</option>
                <option value="movie">{t('movies')}</option>
                <option value="tv">{t('tv')}</option>
              </Select>
              <Select
                aria-label={t('subscriptionStatusFilter')}
                value={status}
                disabled={!!draftOrder}
                onChange={(_, data) => {
                  setStatus(data.value)
                  setSelectedIds(new Set())
                }}
              >
                {Object.entries(subscriptionStatuses).map(([value, label]) => (
                  <option key={value} value={value}>
                    {t(label)}
                  </option>
                ))}
              </Select>
              <Select
                aria-label={t('browseSort')}
                value={draftOrder ? 'custom' : currentOrder}
                disabled={!!draftOrder}
                onChange={(_, data) => setOrder(data.value)}
              >
                {Object.entries(subscriptionOrder).map(([value, label]) => (
                  <option key={value} value={value}>
                    {t(label)}
                  </option>
                ))}
              </Select>
              {draftOrder ? (
                <>
                  <Button appearance="primary" disabled={selectionBusy} onClick={saveOrder}>
                    {t('subscriptionSaveOrder')}
                  </Button>
                  <Button
                    disabled={selectionBusy}
                    onClick={() => {
                      setDraftOrder(null)
                      setError(null)
                    }}
                  >
                    {t('cancel')}
                  </Button>
                </>
              ) : (
                <Button
                  disabled={
                    selectionBusy || visible.length < 2 || subscriptions.length > 10_000 || !!(keyword || status)
                  }
                  onClick={() => void editOrder()}
                >
                  {t('subscriptionEditOrder')}
                </Button>
              )}
            </div>
          )}
          {selecting && visible.length > 0 && (
            <div className="subscription-commands subscription-selection">
              {visible.length <= batchSelectionLimit ? (
                <Checkbox
                  aria-label={t('subscriptionSelectAll')}
                  label={t('subscriptionSelected', { count: selected.length })}
                  checked={selected.length === 0 ? false : selected.length === visible.length ? true : 'mixed'}
                  disabled={selectionBusy}
                  onChange={(_, data) => setSelectedIds(new Set(data.checked ? visible.map((sub) => sub.id) : []))}
                />
              ) : (
                <span>{t('subscriptionSelected', { count: selected.length })}</span>
              )}
              <Button
                size="small"
                disabled={selectionBusy || !selected.some((sub) => !sub.enabled)}
                onClick={() => applySelection('resume')}
              >
                {t('resume')}
              </Button>
              <Button
                size="small"
                disabled={selectionBusy || !selected.some((sub) => sub.enabled)}
                onClick={() => applySelection('pause')}
              >
                {t('pause')}
              </Button>
              <Button
                size="small"
                disabled={selectionBusy || !selected.length}
                onClick={() => applySelection('remove')}
              >
                {t('remove')}
              </Button>
            </div>
          )}
          <SubscriptionRows
            rows={rows}
            filtered={!!(keyword || mediaKind || status)}
            systemInterval={systemIntervalHours}
            locale={locale}
            busy={busy}
            running={running}
            mutating={mutating}
            t={t}
            stateLabel={stateLabel}
            perform={(action, sub) => actions[action](sub)}
            move={draftOrder ? moveSubscription : undefined}
            selection={
              selecting
                ? {
                    ids: selectedIds,
                    full: selected.length >= batchSelectionLimit,
                    change: (id, checked) =>
                      setSelectedIds((previous) => {
                        const next = new Set(previous)
                        if (checked) next.add(id)
                        else next.delete(id)
                        return next
                      }),
                  }
                : undefined
            }
          />
          <Transfer count={subscriptions.length} refresh={refresh} t={t} />
          <Community subscriptions={subscriptions} review={review} refresh={refresh} locale={locale} t={t} />
          {filesFor && <Files key={filesFor.id} subscription={filesFor} close={() => setFilesFor(null)} t={t} />}
          {activityFor && (
            <Activity
              key={activityFor.id}
              id={activityFor.id}
              title={activityFor.media.title}
              jobs={jobs}
              close={() => setActivityFor(null)}
              locale={locale}
              t={t}
            />
          )}
        </section>
      )}
      {view === 'calendar' && (
        <section id="subscription-panel-calendar" role="tabpanel" aria-labelledby="subscription-tab-calendar">
          <Calendar
            subscriptions={subscriptions}
            jobs={jobs}
            edit={edit}
            details={details}
            search={search}
            refresh={refresh}
            locale={locale}
            t={t}
          />
        </section>
      )}
      {view === 'completed' && (
        <section id="subscription-panel-completed" role="tabpanel" aria-labelledby="subscription-tab-completed">
          <CompletionHistory refresh={refresh} details={details} locale={locale} t={t} />
        </section>
      )}
      <section
        id="subscription-panel-feeds"
        role="tabpanel"
        aria-labelledby="subscription-tab-feeds"
        hidden={view !== 'feeds'}
      >
        <Feeds feeds={feeds} busy={busy} task={task} date={date} t={t} />
      </section>
      <section
        id="subscription-panel-history"
        role="tabpanel"
        aria-labelledby="subscription-tab-history"
        hidden={view !== 'history'}
      >
        <Acquisitions acquisitions={acquisitions} busy={busy} task={task} date={date} stateLabel={stateLabel} t={t} />
      </section>
      <JobHistory
        jobs={jobs.filter((entry) => jobKinds.has(entry.kind)).slice(0, 20)}
        busy={busy}
        task={task}
        date={date}
        stateLabel={stateLabel}
        jobDetail={jobDetail}
        t={t}
      />
    </>
  )
}
