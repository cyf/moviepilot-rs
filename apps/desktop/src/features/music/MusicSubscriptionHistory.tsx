import { History, LoaderCircle, Music2, RefreshCw, RotateCcw, Trash2 } from 'lucide-react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  MusicSubscriptionHistory,
  MusicSubscriptionHistoryPage,
  MusicSubscriptionHistoryRequest,
} from '@/shared/api/generated'
import { localizedError } from '@/shared/i18n'
import MusicResourcePolicy from './MusicResourcePolicy'
import MusicServerPresence from './MusicServerPresence'
import './MusicSubscriptionHistory.css'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'

const MusicSubscriptionHistoryPanel = component<
  { active: boolean; revision: number; disabled?: boolean } & { onChanged?: (...args: []) => unknown } & {
    onPending?: (...args: [value: boolean]) => unknown
  } & { onRuns?: (...args: [subscription: { id: string; title: string }]) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const result = observableState<MusicSubscriptionHistoryPage | null>(null)
  const query = observableState('')
  const queryInvalid = derived(() => Array.from(query.value.trim()).length > 160)
  const unavailableImages = observableState(new Set<string>())
  const applied = observableState<MusicSubscriptionHistoryRequest>({ page: 1, query: '' })
  const attempted = observableState<MusicSubscriptionHistoryRequest>({ page: 1, query: '' })
  const loading = observableState(false)
  const busy = observableState<string | null>(null)
  const failure = observableState<unknown>(null)
  const notice = observableState<{ key: string; count?: number } | null>(null)
  const unavailable = derived(() => !desktop || !props.active || !!props.disabled || !!busy.value)
  let disposed = false
  let generation = 0
  let mutationGeneration = 0
  let timer: ReturnType<typeof setTimeout> | undefined
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  const cover = (record: MusicSubscriptionHistory) =>
    [record.subscription.target.release.cover, record.subscription.target.album.cover].find(
      (url) => url && !unavailableImages.value.has(url),
    )
  function markUnavailable(url: string | null | undefined) {
    if (url) unavailableImages.value.add(url)
  }

  function clearPoll() {
    if (timer) clearTimeout(timer)
    timer = undefined
  }
  function schedulePoll() {
    clearPoll()
    if (!disposed && !unavailable.value && !failure.value)
      timer = setTimeout(() => void load(applied.value, true), 5000)
  }
  async function load(request: MusicSubscriptionHistoryRequest = applied.value, silent = false) {
    if (disposed || unavailable.value) return
    clearPoll()
    const current = ++generation
    const snapshot = { ...request }
    attempted.value = snapshot
    if (Array.from(snapshot.query).length > 160) {
      loading.value = false
      failure.value = { code: 'music_subscription_history_query' }
      return
    }
    if (!silent) {
      loading.value = true
      failure.value = null
    }
    try {
      const response = await api({ type: 'music_subscription_history', args: { request: snapshot } })
      if (disposed || current !== generation) return
      if (response.page > Math.max(1, response.pages)) {
        await load({ ...snapshot, page: Math.max(1, response.pages) })
        return
      }
      result.value = response
      applied.value = snapshot
      failure.value = null
    } catch (reason) {
      if (!disposed && current === generation) failure.value = reason
    } finally {
      if (!disposed && current === generation) {
        loading.value = false
        schedulePoll()
      }
    }
  }
  function finishMutation(current: number) {
    if (disposed || current !== mutationGeneration) return false
    busy.value = null
    props.onPending?.(false)
    return true
  }
  async function mutate(record: MusicSubscriptionHistory | null, action: 'check' | 'restore' | 'delete') {
    if (unavailable.value || loading.value) return
    if (record) {
      if (!result.value?.items.some((item) => item.id === record.id && item.revision === record.revision)) return
      if (
        !window.confirm(
          t(
            action === 'restore'
              ? 'musicSubscriptionCompletionRestoreConfirm'
              : 'musicSubscriptionCompletionDeleteConfirm',
            {
              title: record.subscription.target.release.title,
            },
          ),
        )
      )
        return
    }
    const current = ++mutationGeneration
    generation++
    clearPoll()
    busy.value = record?.id ?? 'check'
    failure.value = null
    notice.value = null
    props.onPending?.(true)
    try {
      if (action === 'check') {
        const count = await api({ type: 'reconcile_music_subscription_completions' })
        if (disposed || current !== mutationGeneration) return
        notice.value = { key: 'musicSubscriptionCompletionChecked', count }
      } else if (record) {
        const args = { id: record.id, expected_revision: record.revision, confirmed: true }
        if (action === 'restore') await api({ type: 'restore_music_subscription_history', args })
        else await api({ type: 'delete_music_subscription_history', args })
        if (disposed || current !== mutationGeneration) return
        notice.value = {
          key:
            action === 'restore'
              ? 'musicSubscriptionCompletionRestoredNotice'
              : 'musicSubscriptionCompletionDeletedNotice',
        }
      }
      if (finishMutation(current)) {
        props.onChanged?.()
        await load(applied.value)
      }
    } catch (reason) {
      if (!disposed && current === mutationGeneration) failure.value = reason
    } finally {
      if (!disposed && current === mutationGeneration) {
        if (busy.value) finishMutation(current)
        schedulePoll()
      }
    }
  }
  scope.watch(
    [() => props.active, () => props.disabled],
    ([active, disabled]) => {
      generation++
      loading.value = false
      clearPoll()
      if (!active) {
        mutationGeneration++
        if (busy.value) {
          busy.value = null
          props.onPending?.(false)
        }
      } else if (!disabled && !busy.value) void load()
    },
    { immediate: true },
  )
  scope.watch(
    () => props.revision,
    () => void load(),
  )
  scope.dispose(() => {
    disposed = true
    generation++
    mutationGeneration++
    clearPoll()
    if (busy.value) props.onPending?.(false)
  })
  return () => {
    const renderedLoading = loading.value
    const renderedBusy = busy.value
    const renderedUnavailable = unavailable.value
    const renderedQuery = query.value
    const renderedQueryInvalid = queryInvalid.value
    const renderedFailure = failure.value
    const renderedAttempted = attempted.value
    const renderedNotice = notice.value
    const renderedResult = result.value
    const renderedApplied = applied.value
    return (
      <section
        aria-label={t('musicSubscriptionCompletionHistory')}
        aria-busy={renderedLoading || !!renderedBusy}
        className={'music-completion-history'}
        data-screen-music-subscription-history={''}
      >
        <div className={'section-heading'} data-screen-music-subscription-history={''}>
          <h3 data-screen-music-subscription-history={''}>{t('musicSubscriptionCompletionHistory')}</h3>
          <button
            type={'button'}
            disabled={renderedUnavailable || renderedLoading}
            onClick={() => {
              mutate(null, 'check')
            }}
            className={'button secondary small-button'}
            data-screen-music-subscription-history={''}
          >
            <RefreshCw size={14} />
            {t('musicSubscriptionCompletionCheck')}
          </button>
        </div>
        <p className={'helper'} data-screen-music-subscription-history={''}>
          {t('musicSubscriptionCompletionHint')}
        </p>
        <form
          onSubmit={($event) => {
            $event.preventDefault()
            load({ page: 1, query: renderedQuery.trim() })
          }}
          className={'completion-filters'}
          data-screen-music-subscription-history={''}
        >
          <label data-screen-music-subscription-history={''}>
            {t('musicSubscriptionCompletionSearch')}
            <input
              type={'search'}
              aria-invalid={renderedQueryInvalid || undefined}
              disabled={renderedUnavailable}
              data-screen-music-subscription-history={''}
              value={renderedQuery ?? ''}
              onChange={($event) => {
                query.value = $event.currentTarget.value
              }}
            />
          </label>
          <button
            type={'submit'}
            disabled={renderedUnavailable}
            className={'button secondary'}
            data-screen-music-subscription-history={''}
          >
            <RefreshCw size={15} />
            {t('musicSubscriptionCompletionReload')}
          </button>
        </form>
        {renderedFailure ? (
          <div role={'alert'} className={'error-banner'} data-screen-music-subscription-history={''}>
            <p data-screen-music-subscription-history={''}>{errorMessage(renderedFailure)}</p>
            <button
              type={'button'}
              disabled={renderedUnavailable || renderedLoading}
              onClick={() => {
                load(renderedAttempted)
              }}
              className={'text-button'}
              data-screen-music-subscription-history={''}
            >
              {t('browseRetry')}
            </button>
          </div>
        ) : null}
        {renderedNotice ? (
          <p role={'status'} className={'info-note'} data-screen-music-subscription-history={''}>
            {t(renderedNotice.key, { count: renderedNotice.count ?? 0 })}
          </p>
        ) : null}
        {renderedLoading || renderedBusy ? (
          <p role={'status'} className={'loading-line'} data-screen-music-subscription-history={''}>
            <LoaderCircle size={15} className={'spin'} />
            {t('loading')}
          </p>
        ) : null}
        {renderedResult ? (
          <>
            <p className={'helper'} data-screen-music-subscription-history={''}>
              {t('musicSubscriptionCompletionCount', { count: renderedResult.total })}
            </p>
            {!renderedResult.items.length ? (
              <div className={'panel empty-state'} data-screen-music-subscription-history={''}>
                <h4 data-screen-music-subscription-history={''}>{t('musicSubscriptionCompletionEmpty')}</h4>
                <p data-screen-music-subscription-history={''}>{t('musicSubscriptionCompletionEmptyHint')}</p>
              </div>
            ) : (
              <div className={'completion-grid'} data-screen-music-subscription-history={''}>
                {renderedResult.items.map((record) => (
                  <article
                    key={record.id}
                    data-completion-id={record.id}
                    data-revision={record.revision}
                    className={'panel completion-card'}
                    data-screen-music-subscription-history={''}
                  >
                    <div className={'completion-title'} data-screen-music-subscription-history={''}>
                      {cover(record) ? (
                        <img
                          src={cover(record) || undefined}
                          alt={''}
                          width={64}
                          height={64}
                          loading={'lazy'}
                          onError={() => {
                            markUnavailable(cover(record))
                          }}
                          data-screen-music-subscription-history={''}
                        />
                      ) : (
                        <span
                          aria-hidden={'true'}
                          className={'completion-cover-placeholder'}
                          data-screen-music-subscription-history={''}
                        >
                          <Music2 size={26} />
                        </span>
                      )}
                      <div data-screen-music-subscription-history={''}>
                        <h4 data-screen-music-subscription-history={''}>{record.subscription.target.release.title}</h4>
                        <p data-screen-music-subscription-history={''}>
                          {record.subscription.target.release.artist_name ||
                            record.subscription.target.album.artist_name}
                        </p>
                      </div>
                    </div>
                    <span className={'badge'} data-screen-music-subscription-history={''}>
                      {t(`musicSubscriptionCompletionBasis_${record.basis}`)}
                    </span>
                    <p className={'helper'} data-screen-music-subscription-history={''}>
                      {t('musicEditionId')}
                      {': '}
                      {record.subscription.target.release.id}
                    </p>
                    <p data-screen-music-subscription-history={''}>
                      <time dateTime={record.completed_at} data-screen-music-subscription-history={''}>
                        {t('musicSubscriptionCompletionDate', { date: date(record.completed_at) })}
                      </time>
                    </p>
                    {record.restored_at ? (
                      <p className={'helper'} data-screen-music-subscription-history={''}>
                        <time dateTime={record.restored_at} data-screen-music-subscription-history={''}>
                          {t('musicSubscriptionCompletionRestored', { date: date(record.restored_at) })}
                        </time>
                      </p>
                    ) : null}
                    {record.progress.coverage ? (
                      <p data-screen-music-subscription-history={''}>
                        {t('musicSubscriptionVerified', {
                          present: record.progress.coverage.present_tracks,
                          missing: record.progress.coverage.missing_tracks,
                        })}
                      </p>
                    ) : (
                      <p className={'helper'} data-screen-music-subscription-history={''}>
                        {t('musicSubscriptionCoverageUnknown')}
                      </p>
                    )}
                    <details data-screen-music-subscription-history={''}>
                      <summary data-screen-music-subscription-history={''}>
                        {t('musicSubscriptionCompletionSnapshot')}
                      </summary>
                      <p data-screen-music-subscription-history={''}>
                        {t('musicSubscriptionHistoryRevision')}
                        {': '}
                        {record.subscription.revision}
                      </p>
                      <p data-screen-music-subscription-history={''}>
                        {t(record.subscription.config.enabled ? 'musicSubscriptionEnabled' : 'musicSubscriptionPaused')}
                      </p>
                      <p data-screen-music-subscription-history={''}>
                        {t('musicSubscriptionRunQuery')}
                        {': '}
                        {record.subscription.config.query || t('musicSubscriptionQueryHint')}
                      </p>
                      <p data-screen-music-subscription-history={''}>
                        {t('musicSubscriptionRunSource')}
                        {': '}
                        {t(`source_${record.subscription.config.source}`)}
                      </p>
                      <p data-screen-music-subscription-history={''}>
                        {t('musicSubscriptionInterval')}
                        {': '}
                        {record.subscription.config.interval_minutes ?? t('musicSubscriptionInherited')}
                      </p>
                      <p data-screen-music-subscription-history={''}>
                        {t('musicServerPolicy')}
                        {': '}
                        {t(`musicServerPolicy_${record.subscription.config.server_policy ?? 'ignore'}`)}
                      </p>
                      <dl data-screen-music-subscription-history={''}>
                        <div data-screen-music-subscription-history={''}>
                          <dt data-screen-music-subscription-history={''}>{t('subscriptionSites')}</dt>
                          <dd data-screen-music-subscription-history={''}>
                            {record.subscription.config.source_policy.site_ids === null
                              ? t('subscriptionAllSites')
                              : record.subscription.config.source_policy.site_ids.join(' · ') ||
                                t('musicSubscriptionNone')}
                          </dd>
                        </div>
                        <div data-screen-music-subscription-history={''}>
                          <dt data-screen-music-subscription-history={''}>{t('subscriptionProwlarr')}</dt>
                          <dd data-screen-music-subscription-history={''}>
                            {t(record.subscription.config.source_policy.include_prowlarr ? 'enabled' : 'disabled')}
                          </dd>
                        </div>
                        <div data-screen-music-subscription-history={''}>
                          <dt data-screen-music-subscription-history={''}>{t('subscriptionPartial')}</dt>
                          <dd data-screen-music-subscription-history={''}>
                            {t(record.subscription.config.source_policy.allow_partial ? 'enabled' : 'disabled')}
                          </dd>
                        </div>
                        <div data-screen-music-subscription-history={''}>
                          <dt data-screen-music-subscription-history={''}>{t('subscriptionFeeds')}</dt>
                          <dd data-screen-music-subscription-history={''}>
                            {record.subscription.config.source_policy.rss_feed_ids === null
                              ? t('subscriptionAllFeeds')
                              : record.subscription.config.source_policy.rss_feed_ids.join(' · ') ||
                                t('musicSubscriptionNone')}
                          </dd>
                        </div>
                      </dl>
                      <MusicResourcePolicy modelValue={record.subscription.config.audio_policy} readonly={true} />
                      <p data-screen-music-subscription-history={''}>
                        {t('musicSubscriptionRequired')}
                        {': '}
                        {record.subscription.config.required || t('musicResourceUnrestricted')}
                      </p>
                      <p data-screen-music-subscription-history={''}>
                        {t('musicSubscriptionExcluded')}
                        {': '}
                        {record.subscription.config.excluded || t('musicResourceUnrestricted')}
                      </p>
                      <p data-screen-music-subscription-history={''}>
                        {t('musicSubscriptionTextMode')}
                        {': '}
                        {t(
                          record.subscription.config.text_match_mode === 'regex'
                            ? 'musicSubscriptionRegex'
                            : 'musicSubscriptionTerms',
                        )}
                      </p>
                      <p data-screen-music-subscription-history={''}>
                        {t('musicSubscriptionSeeders')}
                        {': '}
                        {record.subscription.config.min_seeders}
                      </p>
                      <p data-screen-music-subscription-history={''}>
                        {t('musicSubscriptionUpgrades')}
                        {': '}
                        {t(record.subscription.config.allow_upgrades ? 'enabled' : 'disabled')}
                        {record.subscription.config.allow_upgrades ? (
                          <span data-screen-music-subscription-history={''}>
                            {' · '}
                            {record.subscription.config.upgrade_until_score ?? 100}
                          </span>
                        ) : null}
                      </p>
                      <p data-screen-music-subscription-history={''}>
                        {t('downloaderTarget')}
                        {': '}
                        {record.subscription.config.downloader_id ?? t('downloaderSiteInherit')}
                      </p>
                      <p data-screen-music-subscription-history={''}>
                        {t('downloadDirectory')}
                        {': '}
                        {record.subscription.config.download_directory ?? t('downloadDirectoryRoutedDefault')}
                      </p>
                      {record.progress.quality ? (
                        <>
                          <p data-screen-music-subscription-history={''}>
                            {t('musicSubscriptionQuality', {
                              measured: record.progress.quality.measured_tracks,
                              unknown: record.progress.quality.unknown_tracks,
                            })}
                          </p>
                          <p data-screen-music-subscription-history={''}>
                            {t('musicSubscriptionQualityScores', {
                              lowest: record.progress.quality.lowest_score ?? t('musicUnknown'),
                              highest: record.progress.quality.highest_score ?? t('musicUnknown'),
                            })}
                          </p>
                          <p data-screen-music-subscription-history={''}>
                            {t(
                              record.progress.quality.policy_satisfied
                                ? 'musicSubscriptionPolicySatisfied'
                                : 'musicSubscriptionPolicyUnsatisfied',
                            )}
                          </p>
                        </>
                      ) : null}
                      <p data-screen-music-subscription-history={''}>
                        {t('musicSubscriptionPending', { count: record.progress.active_task_ids.length })}
                      </p>
                      {record.progress.error_code ? (
                        <p className={'completion-error'} data-screen-music-subscription-history={''}>
                          {localizedError(record.progress.error_code, t('musicSubscriptionError'))}
                        </p>
                      ) : null}
                      {record.progress.server_presence ? (
                        <MusicServerPresence presence={record.progress.server_presence} />
                      ) : null}
                    </details>
                    <div className={'card-actions'} data-screen-music-subscription-history={''}>
                      <button
                        type={'button'}
                        disabled={renderedUnavailable || renderedLoading}
                        onClick={() => {
                          props.onRuns?.({
                            id: record.subscription.id,
                            title: record.subscription.target.release.title,
                          })
                        }}
                        className={'button secondary small-button'}
                        data-screen-music-subscription-history={''}
                      >
                        <History size={14} />
                        {t('musicSubscriptionViewHistory')}
                      </button>
                      <button
                        type={'button'}
                        disabled={renderedUnavailable || renderedLoading}
                        onClick={() => {
                          mutate(record, 'restore')
                        }}
                        className={'button secondary small-button'}
                        data-screen-music-subscription-history={''}
                      >
                        <RotateCcw size={14} />
                        {t('musicSubscriptionCompletionRestore')}
                      </button>
                      <button
                        type={'button'}
                        aria-label={t('musicSubscriptionCompletionDelete')}
                        disabled={renderedUnavailable || renderedLoading}
                        onClick={() => {
                          mutate(record, 'delete')
                        }}
                        className={'icon-button danger'}
                        data-screen-music-subscription-history={''}
                      >
                        <Trash2 size={16} />
                      </button>
                    </div>
                  </article>
                ))}
              </div>
            )}
            {renderedResult.pages > 1 ? (
              <nav
                aria-label={t('musicSubscriptionCompletionHistory')}
                className={'library-pagination'}
                data-screen-music-subscription-history={''}
              >
                <button
                  type={'button'}
                  disabled={renderedUnavailable || renderedLoading || renderedResult.page <= 1}
                  onClick={() => {
                    load({ ...renderedApplied, page: renderedResult.page - 1 })
                  }}
                  className={'button secondary'}
                  data-screen-music-subscription-history={''}
                >
                  {t('previousPage')}
                </button>
                <span data-screen-music-subscription-history={''}>
                  {t('browsePage', { page: renderedResult.page, pages: renderedResult.pages })}
                </span>
                <button
                  type={'button'}
                  disabled={renderedUnavailable || renderedLoading || renderedResult.page >= renderedResult.pages}
                  onClick={() => {
                    load({ ...renderedApplied, page: renderedResult.page + 1 })
                  }}
                  className={'button secondary'}
                  data-screen-music-subscription-history={''}
                >
                  {t('nextPage')}
                </button>
              </nav>
            ) : null}
          </>
        ) : null}
      </section>
    )
  }
})
export default MusicSubscriptionHistoryPanel
