import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { MusicSubscription, MusicSubscriptionProgress, MusicSubscriptionRunPage } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { localizedError } from '@/shared/i18n'
import MusicResourcePolicy from './MusicResourcePolicy'
import MusicServerBatchStatus from './MusicServerBatchStatus'
import MusicServerPresence from './MusicServerPresence'
import MusicSubscriptionEditor from './MusicSubscriptionEditor'
import MusicSubscriptionHistory from './MusicSubscriptionHistory'
import { type SubscriptionAction, SubscriptionToolbar } from './SubscriptionActions'
import SubscriptionRowActions from './SubscriptionRowActions'

const MusicSubscriptions = component<{ active: boolean; revision: number }>((scope, props) => {
  const { t, locale } = desktopStrings()
  const subscriptions = observableState<MusicSubscription[]>([])
  const progress = observableState<MusicSubscriptionProgress[]>([])
  const loading = observableState(false)
  const failure = observableState<unknown>(null)
  const progressFailure = observableState<unknown>(null)
  const mutationFailure = observableState<unknown>(null)
  const busy = observableState<string | null>(null)
  const editing = observableState<MusicSubscription | null>(null)
  const editorPending = observableState(false)
  const completionPending = observableState(false)
  const batchPending = observableState(false)
  const batchNotice = observableState(false)
  const completionRevision = observableState(0)
  const saved = observableState(false)
  const loaded = observableState(false)
  const runs = observableState<MusicSubscriptionRunPage | null>(null)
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
              (subscription) => subscription.id === item.subscription_id && subscription.revision === item.revision,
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
      title: subscription.target.release.title,
      subtitle:
        subscription.target.release.artist_name ||
        subscription.target.album.artist_name ||
        subscription.target.release.id,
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
      const response = await api({ type: 'music_subscriptions' })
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
      const response = await api({ type: 'music_subscription_progress' })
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
      const response = await api({ type: 'music_subscription_runs', args: { subscription_id: id, page } })
      if (!disposed && current === runsGeneration && id === historySubscription.value) runs.value = response
    } catch (reason) {
      if (!disposed && current === runsGeneration) runsFailure.value = reason
    } finally {
      if (!disposed && current === runsGeneration) runsBusy.value = false
    }
  }
  function refresh() {
    completionRevision.value++
    void load()
    void loadProgress()
    void loadRuns(runs.value?.page ?? 1)
  }
  function showHistory(id: string | null, title: string | null = null) {
    historySubscription.value = id
    historyTitle.value = title ?? subscriptions.value.find((item) => item.id === id)?.target.release.title ?? null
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
  function edit(subscription: MusicSubscription) {
    if (pending.value || loading.value) return
    editing.value = clone(subscription)
    saved.value = false
    mutationFailure.value = null
  }
  function editorSaved(value: MusicSubscription) {
    generation++
    subscriptions.value = [value, ...subscriptions.value.filter((item) => item.id !== value.id)]
    editing.value = null
    editorPending.value = false
    saved.value = true
    refresh()
  }
  async function mutate(subscription: MusicSubscription, action: 'toggle' | 'remove' | 'search' | 'cancel') {
    if (pending.value || loading.value || editing.value) return
    const currentSubscription = subscriptions.value.find((item) => item.id === subscription.id)
    if (!currentSubscription || currentSubscription.revision !== subscription.revision) return
    const activeJob = progressById.value.get(subscription.id)?.active_job_id
    if (action === 'search' && (!subscription.config.enabled || subscription.config.source === 'rss' || activeJob))
      return
    if (action === 'cancel' && !activeJob) return
    if (
      action === 'remove' &&
      !window.confirm(t('musicSubscriptionRemoveConfirm', { title: subscription.target.release.title }))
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
          type: 'save_music_subscription',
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
          type: 'delete_music_subscription',
          args: { id: subscription.id, expected_revision: subscription.revision },
        })
        if (!disposed && current === mutationGeneration) {
          subscriptions.value = subscriptions.value.filter((item) => item.id !== subscription.id)
        }
      } else if (action === 'cancel' && activeJob) await api({ type: 'cancel_job', args: { id: activeJob } })
      else await api({ type: 'start_music_subscription_search', args: { id: subscription.id } })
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
    if (!window.confirm(t('musicSubscriptionRunAllConfirm'))) return
    generation++
    progressGeneration++
    runsGeneration++
    loading.value = false
    batchPending.value = true
    batchNotice.value = false
    mutationFailure.value = null
    clearPoll()
    try {
      await api({ type: 'run_music_subscriptions' })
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
  scope.dispose(() => {
    disposed = true
    generation++
    progressGeneration++
    runsGeneration++
    mutationGeneration++
    clearPoll()
  })
  function rowAction(subscription: MusicSubscription, action: SubscriptionAction) {
    if (action === 'edit') edit(subscription)
    else if (action === 'history') showHistory(subscription.id)
    else void mutate(subscription, action)
  }

  const renderContent = () => {
    const language = locale.value
    return createElement(SubscriptionToolbar, {
      title: 'musicSubscriptions',
      runLabel: batchPending.value ? 'musicSubscriptionRunningAll' : 'musicSubscriptionRunAll',
      refreshLabel: 'musicSubscriptionRefresh',
      busy: batchPending.value,
      loading: loading.value,
      disabled: loading.value || pending.value || !!editing.value || !desktop,
      canRun: canRunAll.value,
      error: failure.value || progressFailure.value ? errorMessage(failure.value || progressFailure.value) : '',
      mutationError: mutationFailure.value ? errorMessage(mutationFailure.value) : '',
      saved: saved.value ? t('musicSubscriptionSaved') : '',
      runNotice: batchNotice.value ? t('musicSubscriptionRunAllDone') : '',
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
        aria-label={t('musicSubscriptions')}
        aria-busy={renderedLoading || renderedPending}
        className={'music-subscriptions'}
      >
        <div className={'shell-component'}>{renderContent()}</div>
        {renderedEditing ? (
          <MusicSubscriptionEditor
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
            <h3>{t('musicSubscriptionsEmpty')}</h3>
            <p>{t('musicSubscriptionsEmptyHint')}</p>
          </div>
        ) : null}
        {renderedSubscriptions.length ? (
          <MusicServerBatchStatus
            kind={'album'}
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
                  <h3>{subscription.target.release.title}</h3>
                  <span className={'badge'}>
                    {t(subscription.config.enabled ? 'musicSubscriptionEnabled' : 'musicSubscriptionPaused')}
                  </span>
                </div>
                <p className={'music-subscription-artist'}>
                  {subscription.target.release.artist_name || subscription.target.album.artist_name}
                </p>
                <p className={'helper'}>
                  {t('musicEditionId')}
                  {': '}
                  {subscription.target.release.id}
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
                    {localizedError(subscription.last_error, t('musicSubscriptionError'))}
                  </p>
                ) : null}
                {currentProgress ? (
                  <section
                    aria-label={t('musicAcquisitionCoverage')}
                    data-progress-state={currentProgress.state}
                    className={'subscription-progress'}
                  >
                    <span className={'badge'}>{t(`musicSubscription_state_${currentProgress.state}`)}</span>
                    {currentProgress.coverage ? (
                      <p>
                        {t('musicSubscriptionVerified', {
                          present: currentProgress.coverage.present_tracks,
                          missing: currentProgress.coverage.missing_tracks,
                        })}
                      </p>
                    ) : (
                      <p>{t('musicSubscriptionCoverageUnknown')}</p>
                    )}
                    {currentProgress.coverage && !currentProgress.coverage.catalog_complete ? (
                      <p className={'helper'}>{t('musicAcquisitionCoverageUnknown')}</p>
                    ) : null}
                    <p>{t('musicSubscriptionPending', { count: currentProgress.active_task_ids.length })}</p>
                    {currentProgress.quality ? (
                      <>
                        <p>
                          {t('musicSubscriptionQuality', {
                            measured: currentProgress.quality.measured_tracks,
                            unknown: currentProgress.quality.unknown_tracks,
                          })}
                        </p>
                        <p className={'helper'}>
                          {t('musicSubscriptionQualityScores', {
                            lowest: currentProgress.quality.lowest_score ?? t('musicUnknown'),
                            highest: currentProgress.quality.highest_score ?? t('musicUnknown'),
                          })}
                        </p>
                        <p>
                          {t(
                            currentProgress.quality.policy_satisfied
                              ? 'musicSubscriptionPolicySatisfied'
                              : 'musicSubscriptionPolicyUnsatisfied',
                          )}
                        </p>
                      </>
                    ) : null}
                    {currentProgress.error_code ? (
                      <p className={'subscription-error'}>
                        {localizedError(currentProgress.error_code, t('musicSubscriptionError'))}
                      </p>
                    ) : null}
                    {currentProgress.active_job_id ? (
                      <p className={'helper'}>
                        {t('musicSubscriptionActiveJob', { id: currentProgress.active_job_id })}
                      </p>
                    ) : null}
                  </section>
                ) : null}
                {currentProgress?.server_presence ? (
                  <MusicServerPresence presence={currentProgress.server_presence} />
                ) : null}
                <SubscriptionRowActions
                  kind={'album'}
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
        <MusicSubscriptionHistory
          active={renderedActive}
          revision={renderedRevision + renderedCompletionRevision}
          disabled={!!renderedBusy || renderedEditorPending || !!renderedEditing}
          onPending={completionBusy}
          onChanged={refresh}
          onRuns={($event) => {
            showHistory($event.id, $event.title)
          }}
        />
        <section aria-label={t('musicSubscriptionHistory')} className={'music-subscription-history'}>
          <div className={'section-heading'}>
            <h3>{t('musicSubscriptionHistory')}</h3>
            <button
              type={'button'}
              disabled={renderedRunsBusy || renderedPending}
              onClick={() => {
                showHistory(null)
              }}
              className={'button secondary small-button'}
            >
              {t('musicSubscriptionAllHistory')}
            </button>
          </div>
          <p className={'helper'}>{t('musicSubscriptionHistoryHint')}</p>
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
                {run.subscription.target.release.artist_name || run.subscription.target.album.artist_name}
                {' · '}
                {run.subscription.target.release.title}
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
              <p>{t(run.upgrade ? 'musicSubscriptionUpgradeRun' : 'musicSubscriptionInitialRun')}</p>
              {run.baseline_highest_score !== null ? (
                <p className={'helper'}>{t('musicSubscriptionBaselineScore', { score: run.baseline_highest_score })}</p>
              ) : null}
              <p className={'helper'}>
                {t('musicSubscriptionRunTimes', {
                  created: date(run.created_at),
                  started: date(run.started_at),
                  finished: date(run.finished_at),
                })}
              </p>
              {run.error_code ? (
                <p className={'subscription-error'}>{localizedError(run.error_code, t('musicSubscriptionError'))}</p>
              ) : null}
              <details aria-label={t('musicSubscriptionHistoryRevision')}>
                <summary>
                  {t('musicSubscriptionHistoryRevision')}
                  {': '}
                  {run.revision}
                </summary>
                <p>
                  {t('musicEditionId')}
                  {': '}
                  {run.subscription.target.release.id}
                </p>
                <p>{t(run.subscription.config.enabled ? 'musicSubscriptionEnabled' : 'musicSubscriptionPaused')}</p>
                <p>
                  {t('musicSubscriptionInterval')}
                  {': '}
                  {run.subscription.config.interval_minutes ?? t('musicSubscriptionInherited')}
                </p>
                <p>
                  {t('musicSubscriptionRunQuery')}
                  {': '}
                  {run.subscription.config.query || t('musicSubscriptionQueryHint')}
                </p>
                <p>
                  {t('musicSubscriptionRunSource')}
                  {': '}
                  {t(`source_${run.subscription.config.source}`)}
                </p>
                <p>
                  {t('musicServerPolicy')}
                  {': '}
                  {t(`musicServerPolicy_${run.subscription.config.server_policy ?? 'ignore'}`)}
                </p>
                <dl>
                  <div>
                    <dt>{t('subscriptionSites')}</dt>
                    <dd>
                      {run.subscription.config.source_policy.site_ids === null
                        ? t('subscriptionAllSites')
                        : run.subscription.config.source_policy.site_ids.join(' · ') || t('musicSubscriptionNone')}
                    </dd>
                  </div>
                  <div>
                    <dt>{t('subscriptionProwlarr')}</dt>
                    <dd>{t(run.subscription.config.source_policy.include_prowlarr ? 'enabled' : 'disabled')}</dd>
                  </div>
                  <div>
                    <dt>{t('subscriptionPartial')}</dt>
                    <dd>{t(run.subscription.config.source_policy.allow_partial ? 'enabled' : 'disabled')}</dd>
                  </div>
                  <div>
                    <dt>{t('subscriptionFeeds')}</dt>
                    <dd>
                      {run.subscription.config.source_policy.rss_feed_ids === null
                        ? t('subscriptionAllFeeds')
                        : run.subscription.config.source_policy.rss_feed_ids.join(' · ') || t('musicSubscriptionNone')}
                    </dd>
                  </div>
                </dl>
                <MusicResourcePolicy modelValue={run.subscription.config.audio_policy} readonly={true} />
                <p>
                  {t('musicSubscriptionTextMode')}
                  {': '}
                  {t(
                    run.subscription.config.text_match_mode === 'regex'
                      ? 'musicSubscriptionRegex'
                      : 'musicSubscriptionTerms',
                  )}
                </p>
                <p>
                  {t('musicSubscriptionRequired')}
                  {': '}
                  {run.subscription.config.required || t('musicResourceUnrestricted')}
                </p>
                <p>
                  {t('musicSubscriptionExcluded')}
                  {': '}
                  {run.subscription.config.excluded || t('musicResourceUnrestricted')}
                </p>
                <p>
                  {t('musicSubscriptionSeeders')}
                  {': '}
                  {run.subscription.config.min_seeders}
                </p>
                <p>
                  {t('musicSubscriptionUpgrades')}
                  {': '}
                  {t(run.subscription.config.allow_upgrades ? 'enabled' : 'disabled')}
                  {run.subscription.config.upgrade_until_score !== null ? (
                    <span>
                      {' · '}
                      {run.subscription.config.upgrade_until_score}
                    </span>
                  ) : null}
                </p>
                <p>
                  {t('downloaderTarget')}
                  {': '}
                  {run.subscription.config.downloader_id ?? t('downloaderSiteInherit')}
                </p>
                <p>
                  {t('downloadDirectory')}
                  {': '}
                  {run.subscription.config.download_directory ?? t('downloadDirectoryRoutedDefault')}
                </p>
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
            <nav aria-label={t('musicSubscriptionHistory')} className={'library-pagination'}>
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
export default MusicSubscriptions
