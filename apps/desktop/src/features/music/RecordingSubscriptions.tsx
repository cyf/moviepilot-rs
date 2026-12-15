import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { createElement } from 'react'
import { api, currentServerGeneration, desktop, errorMessage } from '@/shared/api/client'
import type {
  EngineEvent,
  MusicRecordingSubscription,
  MusicRecordingSubscriptionProgress,
  MusicRecordingSubscriptionRunPage,
} from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { localizedError } from '@/shared/i18n'
import MusicServerBatchStatus from './MusicServerBatchStatus'
import RecordingSubscriptionAcceptance from './RecordingSubscriptionAcceptance'
import RecordingSubscriptionEditor from './RecordingSubscriptionEditor'
import RecordingSubscriptionHistory from './RecordingSubscriptionHistory'
import RecordingSubscriptionRequirements from './RecordingSubscriptionRequirements'
import { type SubscriptionAction, SubscriptionToolbar } from './SubscriptionActions'
import SubscriptionRowActions from './SubscriptionRowActions'

const RecordingSubscriptions = component<{ active: boolean; revision: number }>((scope, props) => {
  const { t, locale } = desktopStrings()
  const subscriptions = observableState<MusicRecordingSubscription[]>([])
  const progress = observableState<MusicRecordingSubscriptionProgress[]>([])
  const loading = observableState(false)
  const failure = observableState<unknown>(null)
  const progressFailure = observableState<unknown>(null)
  const mutationFailure = observableState<unknown>(null)
  const busy = observableState<string | null>(null)
  const editing = observableState<MusicRecordingSubscription | null>(null)
  const editorPending = observableState(false)
  const completionPending = observableState(false)
  const batchPending = observableState(false)
  const batchNotice = observableState(false)
  const completionRevision = observableState(0)
  const saved = observableState(false)
  const loaded = observableState(false)
  const runs = observableState<MusicRecordingSubscriptionRunPage | null>(null)
  const runsBusy = observableState(false)
  const runsFailure = observableState<unknown>(null)
  const historySubscription = observableState<string | null>(null)
  const historyTitle = observableState<string | null>(null)
  const attemptedPage = observableState(1)
  let disposed = false
  let generation = 0,
    progressGeneration = 0,
    runsGeneration = 0,
    mutationGeneration = 0
  let timer: ReturnType<typeof setTimeout> | undefined
  let eventTimer: ReturnType<typeof setTimeout> | undefined
  let unlisten: UnlistenFn | undefined
  let refreshRequested = false
  const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value))
  const pending = derived(() => !!busy.value || editorPending.value || completionPending.value || batchPending.value)
  const canRunAll = derived(() =>
    subscriptions.value.some((subscription) => subscription.config.enabled && subscription.config.source !== 'rss'),
  )
  const progressById = derived(
    () =>
      new Map(
        progress.value
          .filter((item) =>
            subscriptions.value.some(
              (subscription) =>
                subscription.id === item.subscription_id &&
                subscription.revision === item.revision &&
                subscription.activation === item.activation,
            ),
          )
          .map((item) => [item.subscription_id, item]),
      ),
  )
  const subscriptionRows = derived(() =>
    subscriptions.value.map((subscription) => ({
      subscription,
      currentProgress: progressById.value.get(subscription.id),
    })),
  )
  const serverBatchTargets = derived(() =>
    subscriptions.value.map((subscription) => ({
      id: subscription.target.id,
      title: subscription.target.recording.title,
      subtitle: subscription.target.recording.artist_name || subscription.target.recording.id,
    })),
  )
  const date = (value: string | null) => (value ? new Date(value).toLocaleString(locale.value) : t('never'))
  function clearPoll() {
    if (timer) clearTimeout(timer)
    timer = undefined
  }
  function schedulePoll() {
    clearPoll()
    if (!disposed && props.active && desktop)
      timer = setTimeout(() => {
        if (!pending.value && !editing.value) {
          void load()
          void loadProgress()
          void loadRuns(runs.value?.page ?? 1, true)
        } else schedulePoll()
      }, 5000)
  }
  async function load() {
    if (!desktop || pending.value) return
    const current = ++generation
    loading.value = true
    failure.value = null
    try {
      const response = await api({ type: 'music_recording_subscriptions' })
      if (!disposed && current === generation) {
        subscriptions.value = response
        loaded.value = true
      }
    } catch (reason) {
      if (!disposed && current === generation) failure.value = reason
    } finally {
      if (!disposed && current === generation) loading.value = false
    }
  }
  async function loadProgress() {
    if (!desktop) return
    const current = ++progressGeneration
    progressFailure.value = null
    try {
      const response = await api({ type: 'music_recording_subscription_progresses' })
      if (!disposed && current === progressGeneration) progress.value = response
    } catch (reason) {
      if (!disposed && current === progressGeneration) progressFailure.value = reason
    } finally {
      if (!disposed && current === progressGeneration) schedulePoll()
    }
  }
  async function loadRuns(page = 1, silent = false) {
    if (!desktop) return
    const current = ++runsGeneration
    const id = historySubscription.value
    attemptedPage.value = page
    if (!silent) runsBusy.value = true
    runsFailure.value = null
    try {
      const response = await api({ type: 'music_recording_subscription_runs', args: { id, page } })
      if (!disposed && current === runsGeneration && id === historySubscription.value) runs.value = response
    } catch (reason) {
      if (!disposed && current === runsGeneration) runsFailure.value = reason
    } finally {
      if (!disposed && current === runsGeneration) runsBusy.value = false
    }
  }
  function refresh() {
    if (!props.active || pending.value || editing.value) {
      refreshRequested = true
      return
    }
    refreshRequested = false
    completionRevision.value++
    void load()
    void loadProgress()
    void loadRuns(runs.value?.page ?? 1)
  }
  function showHistory(id: string | null, title: string | null = null) {
    historySubscription.value = id
    historyTitle.value = title ?? subscriptions.value.find((item) => item.id === id)?.target.recording.title ?? null
    runs.value = null
    void loadRuns()
  }
  function completionBusy(value: boolean) {
    completionPending.value = value
    if (value) {
      generation++
      progressGeneration++
      runsGeneration++
      loading.value = false
      runsBusy.value = false
      clearPoll()
    } else schedulePoll()
  }
  function edit(subscription: MusicRecordingSubscription) {
    if (pending.value || loading.value) return
    editing.value = clone(subscription)
    saved.value = false
    mutationFailure.value = null
  }
  function editorSaved(value: MusicRecordingSubscription) {
    generation++
    subscriptions.value = [value, ...subscriptions.value.filter((item) => item.id !== value.id)]
    editing.value = null
    editorPending.value = false
    saved.value = true
    refresh()
  }
  async function mutate(subscription: MusicRecordingSubscription, action: 'toggle' | 'remove' | 'search' | 'cancel') {
    if (pending.value || loading.value || editing.value) return
    const currentSubscription = subscriptions.value.find((item) => item.id === subscription.id)
    if (!currentSubscription || currentSubscription.revision !== subscription.revision) return
    const activeJob = progressById.value.get(subscription.id)?.active_job_id
    if (action === 'search' && (!subscription.config.enabled || subscription.config.source === 'rss' || activeJob))
      return
    if (action === 'cancel' && !activeJob) return
    if (
      action === 'remove' &&
      !window.confirm(t('recordingSubscriptionRemoveConfirm', { title: subscription.target.recording.title }))
    )
      return
    const current = ++mutationGeneration
    generation++
    progressGeneration++
    runsGeneration++
    loading.value = false
    runsBusy.value = false
    busy.value = subscription.id
    mutationFailure.value = null
    clearPoll()
    try {
      if (action === 'toggle') {
        const response = await api({
          type: 'save_music_recording_subscription',
          args: {
            request: {
              id: subscription.id,
              expected_revision: subscription.revision,
              target_id: subscription.target.id,
              config: { ...clone(subscription.config), enabled: !subscription.config.enabled },
            },
          },
        })
        if (!disposed && current === mutationGeneration)
          subscriptions.value = subscriptions.value.map((item) => (item.id === response.id ? response : item))
      } else if (action === 'remove') {
        await api({
          type: 'delete_music_recording_subscription',
          args: { id: subscription.id, expected_revision: subscription.revision },
        })
        if (!disposed && current === mutationGeneration) {
          subscriptions.value = subscriptions.value.filter((item) => item.id !== subscription.id)
        }
      } else if (action === 'cancel' && activeJob) await api({ type: 'cancel_job', args: { id: activeJob } })
      else await api({ type: 'start_music_recording_subscription_search', args: { id: subscription.id } })
    } catch (reason) {
      if (!disposed && current === mutationGeneration) mutationFailure.value = reason
    } finally {
      if (!disposed && current === mutationGeneration) {
        busy.value = null
        refresh()
      }
    }
  }
  async function runAll() {
    if (pending.value || loading.value || editing.value || !canRunAll.value) return
    if (!window.confirm(t('recordingSubscriptionRunAllConfirm'))) return
    generation++
    progressGeneration++
    runsGeneration++
    loading.value = false
    batchPending.value = true
    batchNotice.value = false
    mutationFailure.value = null
    clearPoll()
    try {
      await api({ type: 'run_music_recording_subscriptions' })
      if (!disposed) batchNotice.value = true
    } catch (reason) {
      if (!disposed) mutationFailure.value = reason
    } finally {
      if (!disposed) {
        batchPending.value = false
        refresh()
      }
    }
  }
  scope.watch(
    () => props.active,
    (active) => {
      clearPoll()
      if (active) refresh()
      else {
        generation++
        progressGeneration++
        runsGeneration++
        loading.value = false
        runsBusy.value = false
      }
    },
    { immediate: true },
  )
  scope.watch(
    () => props.revision,
    () => {
      if (props.active && !pending.value) refresh()
    },
  )
  scope.watch([pending, editing], () => {
    if (props.active && !pending.value && !editing.value && refreshRequested) refresh()
  })
  scope.mount(async () => {
    if (!desktop) return
    const stop = await listen<EngineEvent & { generation: number }>('engine-event', ({ payload }) => {
      if (payload.generation !== currentServerGeneration()) return
      if (!['music_recording_subscriptions', 'downloads', 'jobs'].includes(payload.topic)) return
      refreshRequested = true
      if (eventTimer) clearTimeout(eventTimer)
      eventTimer = setTimeout(() => {
        if (!disposed && props.active && !pending.value && !editing.value) refresh()
      }, 150)
    }).catch(() => undefined)
    if (disposed) stop?.()
    else unlisten = stop
  })
  scope.dispose(() => {
    disposed = true
    generation++
    progressGeneration++
    runsGeneration++
    mutationGeneration++
    clearPoll()
    if (eventTimer) clearTimeout(eventTimer)
    unlisten?.()
  })
  function rowAction(subscription: MusicRecordingSubscription, action: SubscriptionAction) {
    if (action === 'edit') edit(subscription)
    else if (action === 'history') showHistory(subscription.id)
    else void mutate(subscription, action)
  }

  const renderContent = () => {
    const language = locale.value
    return createElement(SubscriptionToolbar, {
      title: 'recordingSubscriptions',
      runLabel: batchPending.value ? 'recordingSubscriptionRunningAll' : 'recordingSubscriptionRunAll',
      refreshLabel: 'recordingSubscriptionRefresh',
      busy: batchPending.value,
      loading: loading.value,
      disabled: loading.value || pending.value || !!editing.value || !desktop,
      canRun: canRunAll.value,
      error: failure.value || progressFailure.value ? errorMessage(failure.value || progressFailure.value) : '',
      mutationError: mutationFailure.value ? errorMessage(mutationFailure.value) : '',
      saved: saved.value ? t('recordingSubscriptionSaved') : '',
      runNotice: batchNotice.value ? t('recordingSubscriptionRunAllDone') : '',
      onRun: runAll,
      onRefresh: refresh,
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    const renderedLoading = loading.value
    const renderedPending = pending.value
    const renderedEditing = editing.value
    const renderedLoaded = loaded.value
    const renderedSubscriptions = subscriptions.value
    const renderedActive = props.active
    const renderedRevision = props.revision
    const renderedServerBatchTargets = serverBatchTargets.value
    const renderedSubscriptionRows = subscriptionRows.value
    const renderedCompletionRevision = completionRevision.value
    const renderedBusy = busy.value
    const renderedEditorPending = editorPending.value
    const renderedRunsBusy = runsBusy.value
    const renderedHistorySubscription = historySubscription.value
    const renderedHistoryTitle = historyTitle.value
    const renderedRunsFailure = runsFailure.value
    const renderedAttemptedPage = attemptedPage.value
    const renderedRuns = runs.value
    return (
      <section
        aria-label={t('recordingSubscriptions')}
        aria-busy={renderedLoading || renderedPending}
        className={'recording-subscriptions'}
      >
        <div className={'shell-component'}>{renderContent()}</div>
        {renderedEditing ? (
          <RecordingSubscriptionEditor
            key={renderedEditing.id + renderedEditing.revision}
            target={renderedEditing.target}
            subscription={renderedEditing}
            onPending={($event) => {
              editorPending.value = $event
            }}
            onSaved={editorSaved}
            onCancel={() => {
              editing.value = null
            }}
          />
        ) : null}
        {renderedLoaded && !renderedSubscriptions.length ? (
          <div className={'music-subscription-empty'}>
            <h3>{t('recordingSubscriptionsEmpty')}</h3>
            <p>{t('recordingSubscriptionsEmptyHint')}</p>
          </div>
        ) : null}
        {renderedSubscriptions.length ? (
          <MusicServerBatchStatus
            kind={'recording'}
            active={renderedActive}
            revision={renderedRevision}
            targets={renderedServerBatchTargets}
          />
        ) : null}
        {renderedSubscriptionRows.length ? (
          <div className={'music-subscription-list'}>
            {renderedSubscriptionRows.map(({ subscription, currentProgress }) => (
              <article
                key={subscription.id}
                data-subscription-id={subscription.id}
                data-revision={subscription.revision}
                className={'music-subscription-card'}
              >
                <div className={'music-subscription-row-heading'}>
                  <h3>{subscription.target.recording.title}</h3>
                  <span className={'badge'}>
                    {t(subscription.config.enabled ? 'musicSubscriptionEnabled' : 'musicSubscriptionPaused')}
                  </span>
                </div>
                <p className={'music-subscription-artist'}>{subscription.target.recording.artist_name}</p>
                <p className={'helper'}>
                  {t('musicRecordingId')}
                  {': '}
                  {subscription.target.recording.id}
                </p>
                <p className={'helper'}>
                  {t(`source_${subscription.config.source}`)}
                  {' · '}
                  {subscription.config.interval_minutes === null
                    ? t('musicSubscriptionInherited')
                    : `${subscription.config.interval_minutes} ${t('minutesShort')}`}
                </p>
                <p className={'helper'}>{t('musicSubscriptionLastRun', { date: date(subscription.last_run) })}</p>
                {subscription.last_error ? (
                  <p className={'subscription-error'}>
                    {localizedError(subscription.last_error, t('recordingSubscriptionError'))}
                  </p>
                ) : null}
                {currentProgress ? (
                  <section
                    aria-label={t('recordingSubscriptionAcceptance')}
                    data-progress-state={currentProgress.state}
                    className={'subscription-progress'}
                  >
                    <span className={'badge'}>{t(`recordingSubscription_state_${currentProgress.state}`)}</span>
                    {currentProgress.best_accepted ? (
                      <RecordingSubscriptionAcceptance acceptance={currentProgress.best_accepted} />
                    ) : (
                      <p>{t('recordingSubscriptionNoAcceptance')}</p>
                    )}
                    <p>{t('recordingSubscriptionPending', { count: currentProgress.active_task_ids.length })}</p>
                    {currentProgress.error_code ? (
                      <p className={'subscription-error'}>
                        {localizedError(currentProgress.error_code, t('recordingSubscriptionError'))}
                      </p>
                    ) : null}
                    {currentProgress.active_job_id ? (
                      <p className={'helper'}>
                        {t('musicSubscriptionActiveJob', { id: currentProgress.active_job_id })}
                      </p>
                    ) : null}
                  </section>
                ) : null}
                <SubscriptionRowActions
                  kind={'recording'}
                  enabled={subscription.config.enabled}
                  activeJob={!!currentProgress?.active_job_id}
                  disabled={renderedPending || renderedLoading || !!renderedEditing}
                  searchDisabled={!subscription.config.enabled || subscription.config.source === 'rss'}
                  historyDisabled={renderedPending}
                  onAction={($event) => {
                    rowAction(subscription, $event)
                  }}
                />
              </article>
            ))}
          </div>
        ) : null}
        <RecordingSubscriptionHistory
          active={renderedActive}
          revision={renderedRevision + renderedCompletionRevision}
          disabled={!!renderedBusy || renderedEditorPending || !!renderedEditing}
          onPending={completionBusy}
          onChanged={refresh}
          onRuns={($event) => {
            showHistory($event.id, $event.title)
          }}
        />
        <section aria-label={t('recordingSubscriptionHistory')} className={'music-subscription-history'}>
          <div className={'section-heading'}>
            <h3>{t('recordingSubscriptionHistory')}</h3>
            <button
              type={'button'}
              disabled={renderedRunsBusy || renderedPending}
              onClick={() => {
                showHistory(null)
              }}
              className={'button secondary small-button'}
            >
              {t('recordingSubscriptionAllHistory')}
            </button>
          </div>
          <p className={'helper'}>{t('recordingSubscriptionHistoryHint')}</p>
          {renderedHistorySubscription ? (
            <p data-history-subscription-title={true} className={'helper'}>
              {renderedHistoryTitle ?? renderedHistorySubscription}
            </p>
          ) : null}
          {renderedRunsBusy ? (
            <p role={'status'} className={'loading-line'}>
              {t('loading')}
            </p>
          ) : null}
          {renderedRunsFailure ? (
            <div role={'alert'} className={'error-banner'}>
              <p>{errorMessage(renderedRunsFailure)}</p>
              <button
                type={'button'}
                disabled={renderedRunsBusy || renderedPending}
                onClick={() => {
                  loadRuns(renderedAttemptedPage)
                }}
                className={'text-button'}
              >
                {t('browseRetry')}
              </button>
            </div>
          ) : null}
          {(renderedRuns?.items ?? []).map((run) => (
            <article key={run.id} data-run-id={run.id} className={'music-subscription-run'}>
              <h4>
                {run.subscription.target.recording.artist_name}
                {' · '}
                {run.subscription.target.recording.title}
              </h4>
              <p>
                <span className={'badge'}>{t(`musicSubscription_run_${run.state}`)}</span>
                {' · '}
                {t(`musicSubscription_trigger_${run.trigger}`)}
              </p>
              <p>
                {t('musicSubscriptionRunCounts', {
                  considered: run.considered,
                  submitted: run.submitted_task_ids.length,
                })}
              </p>
              {run.baseline_listing_score !== null ? (
                <p className={'helper'}>{t('recordingSubscriptionBaseline', { score: run.baseline_listing_score })}</p>
              ) : null}
              <p className={'helper'}>
                {t('musicSubscriptionRunTimes', {
                  created: date(run.created_at),
                  started: date(run.started_at),
                  finished: date(run.finished_at),
                })}
              </p>
              {run.error_code ? (
                <p className={'subscription-error'}>
                  {localizedError(run.error_code, t('recordingSubscriptionError'))}
                </p>
              ) : null}
              <details aria-label={t('musicSubscriptionHistoryRevision')}>
                <summary>
                  {t('musicSubscriptionHistoryRevision')}
                  {': '}
                  {run.revision}
                </summary>
                <p>
                  {t('musicRecordingId')}
                  {': '}
                  {run.subscription.target.recording.id}
                </p>
                <p>
                  {t('recordingSubscriptionActivation')}
                  {': '}
                  {run.activation}
                </p>
                <RecordingSubscriptionRequirements config={run.subscription.config} />
                {run.search_id ? (
                  <p>
                    {t('musicSubscriptionRunSearch')}
                    {': '}
                    {run.search_id}
                  </p>
                ) : null}
                {run.submitted_task_ids.length ? (
                  <p>
                    {t('musicSubscriptionRunTasks')}
                    {': '}
                    {run.submitted_task_ids.join(' · ')}
                  </p>
                ) : null}
              </details>
            </article>
          ))}
          {!renderedRunsBusy && !renderedRunsFailure && !renderedRuns?.items.length ? (
            <p className={'helper'}>{t('musicSubscriptionHistoryEmpty')}</p>
          ) : null}
          {renderedRuns && renderedRuns.pages > 1 ? (
            <nav aria-label={t('recordingSubscriptionHistory')} className={'library-pagination'}>
              <button
                type={'button'}
                disabled={renderedRunsBusy || renderedPending || renderedRuns.page <= 1}
                onClick={() => {
                  loadRuns(renderedRuns.page - 1)
                }}
                className={'button secondary'}
              >
                {t('previousPage')}
              </button>
              <span>{t('browsePage', { page: renderedRuns.page, pages: renderedRuns.pages })}</span>
              <button
                type={'button'}
                disabled={renderedRunsBusy || renderedPending || renderedRuns.page >= renderedRuns.pages}
                onClick={() => {
                  loadRuns(renderedRuns.page + 1)
                }}
                className={'button secondary'}
              >
                {t('nextPage')}
              </button>
            </nav>
          ) : null}
        </section>
      </section>
    )
  }
})
export default RecordingSubscriptions
