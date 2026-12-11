import { History, LoaderCircle, Music2, RefreshCw, RotateCcw, Trash2 } from 'lucide-react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  MusicRecordingSubscriptionHistory,
  MusicRecordingSubscriptionHistoryPage,
  MusicSubscriptionHistoryRequest,
} from '@/shared/api/generated'
import RecordingSubscriptionAcceptance from './RecordingSubscriptionAcceptance'
import RecordingSubscriptionRequirements from './RecordingSubscriptionRequirements'
import './RecordingSubscriptionHistory.css'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'

const RecordingSubscriptionHistory = component<
  { active: boolean; revision: number; disabled?: boolean } & { onChanged?: (...args: []) => unknown } & {
    onPending?: (...args: [value: boolean]) => unknown
  } & { onRuns?: (...args: [subscription: { id: string; title: string }]) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const result = observableState<MusicRecordingSubscriptionHistoryPage | null>(null)
  const query = observableState('')
  const queryInvalid = derived(() => Array.from(query.value.trim()).length > 160)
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
      failure.value = { code: 'music_recording_subscription_history_query' }
      return
    }
    if (!silent) {
      loading.value = true
      failure.value = null
    }
    try {
      const response = await api({ type: 'music_recording_subscription_history', args: { request: snapshot } })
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
  async function mutate(record: MusicRecordingSubscriptionHistory | null, action: 'check' | 'restore' | 'delete') {
    if (unavailable.value || loading.value) return
    if (record) {
      if (!result.value?.items.some((item) => item.id === record.id && item.revision === record.revision)) return
      if (
        !window.confirm(
          t(
            action === 'restore'
              ? 'recordingSubscriptionCompletionRestoreConfirm'
              : 'recordingSubscriptionCompletionDeleteConfirm',
            {
              title: record.subscription.target.recording.title,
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
        const count = await api({ type: 'reconcile_music_recording_subscription_completions' })
        if (disposed || current !== mutationGeneration) return
        notice.value = { key: 'recordingSubscriptionCompletionChecked', count }
      } else if (record) {
        const args = { id: record.id, expected_revision: record.revision, confirmed: true }
        if (action === 'restore') await api({ type: 'restore_music_recording_subscription_history', args })
        else await api({ type: 'delete_music_recording_subscription_history', args })
        if (disposed || current !== mutationGeneration) return
        notice.value = {
          key:
            action === 'restore'
              ? 'recordingSubscriptionCompletionRestoredNotice'
              : 'recordingSubscriptionCompletionDeletedNotice',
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
        aria-label={t('recordingSubscriptionCompletionHistory')}
        aria-busy={renderedLoading || !!renderedBusy}
        className={'recording-completion-history'}
        data-screen-recording-subscription-history={''}
      >
        <div className={'section-heading'} data-screen-recording-subscription-history={''}>
          <h3 data-screen-recording-subscription-history={''}>{t('recordingSubscriptionCompletionHistory')}</h3>
          <button
            type={'button'}
            disabled={renderedUnavailable || renderedLoading}
            onClick={() => {
              mutate(null, 'check')
            }}
            className={'button secondary small-button'}
            data-screen-recording-subscription-history={''}
          >
            <RefreshCw size={14} />
            {t('musicSubscriptionCompletionCheck')}
          </button>
        </div>
        <p className={'helper'} data-screen-recording-subscription-history={''}>
          {t('recordingSubscriptionCompletionHint')}
        </p>
        <form
          onSubmit={($event) => {
            $event.preventDefault()
            load({ page: 1, query: renderedQuery.trim() })
          }}
          className={'completion-filters'}
          data-screen-recording-subscription-history={''}
        >
          <label data-screen-recording-subscription-history={''}>
            {t('recordingSubscriptionCompletionSearch')}
            <input
              type={'search'}
              aria-invalid={renderedQueryInvalid || undefined}
              disabled={renderedUnavailable}
              data-screen-recording-subscription-history={''}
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
            data-screen-recording-subscription-history={''}
          >
            <RefreshCw size={15} />
            {t('musicSubscriptionCompletionReload')}
          </button>
        </form>
        {renderedFailure ? (
          <div role={'alert'} className={'error-banner'} data-screen-recording-subscription-history={''}>
            <p data-screen-recording-subscription-history={''}>{errorMessage(renderedFailure)}</p>
            <button
              type={'button'}
              disabled={renderedUnavailable || renderedLoading}
              onClick={() => {
                load(renderedAttempted)
              }}
              className={'text-button'}
              data-screen-recording-subscription-history={''}
            >
              {t('browseRetry')}
            </button>
          </div>
        ) : null}
        {renderedNotice ? (
          <p role={'status'} className={'info-note'} data-screen-recording-subscription-history={''}>
            {t(renderedNotice.key, { count: renderedNotice.count ?? 0 })}
          </p>
        ) : null}
        {renderedLoading || renderedBusy ? (
          <p role={'status'} className={'loading-line'} data-screen-recording-subscription-history={''}>
            <LoaderCircle size={15} className={'spin'} />
            {t('loading')}
          </p>
        ) : null}
        {renderedResult ? (
          <>
            <p className={'helper'} data-screen-recording-subscription-history={''}>
              {t('musicSubscriptionCompletionCount', { count: renderedResult.total })}
            </p>
            {!renderedResult.items.length ? (
              <div className={'panel empty-state'} data-screen-recording-subscription-history={''}>
                <h4 data-screen-recording-subscription-history={''}>{t('recordingSubscriptionCompletionEmpty')}</h4>
                <p data-screen-recording-subscription-history={''}>{t('recordingSubscriptionCompletionEmptyHint')}</p>
              </div>
            ) : (
              <div className={'completion-grid'} data-screen-recording-subscription-history={''}>
                {renderedResult.items.map((record) => (
                  <article
                    key={record.id}
                    data-completion-id={record.id}
                    data-revision={record.revision}
                    className={'panel completion-card'}
                    data-screen-recording-subscription-history={''}
                  >
                    <div className={'completion-title'} data-screen-recording-subscription-history={''}>
                      <span
                        aria-hidden={'true'}
                        className={'completion-cover-placeholder'}
                        data-screen-recording-subscription-history={''}
                      >
                        <Music2 size={26} />
                      </span>
                      <div data-screen-recording-subscription-history={''}>
                        <h4 data-screen-recording-subscription-history={''}>
                          {record.subscription.target.recording.title}
                        </h4>
                        <p data-screen-recording-subscription-history={''}>
                          {record.subscription.target.recording.artist_name}
                        </p>
                      </div>
                    </div>
                    <RecordingSubscriptionAcceptance acceptance={record.acceptance} />
                    <p className={'helper'} data-screen-recording-subscription-history={''}>
                      {t('musicRecordingId')}
                      {': '}
                      {record.subscription.target.recording.id}
                    </p>
                    <p data-screen-recording-subscription-history={''}>
                      <time dateTime={record.completed_at} data-screen-recording-subscription-history={''}>
                        {t('musicSubscriptionCompletionDate', { date: date(record.completed_at) })}
                      </time>
                    </p>
                    {record.restored_at ? (
                      <p className={'helper'} data-screen-recording-subscription-history={''}>
                        <time dateTime={record.restored_at} data-screen-recording-subscription-history={''}>
                          {t('musicSubscriptionCompletionRestored', { date: date(record.restored_at) })}
                        </time>
                      </p>
                    ) : null}
                    <details data-screen-recording-subscription-history={''}>
                      <summary data-screen-recording-subscription-history={''}>
                        {t('musicSubscriptionCompletionSnapshot')}
                      </summary>
                      <p data-screen-recording-subscription-history={''}>
                        {t('musicSubscriptionHistoryRevision')}
                        {': '}
                        {record.subscription.revision}
                      </p>
                      <p data-screen-recording-subscription-history={''}>
                        {t('recordingSubscriptionActivation')}
                        {': '}
                        {record.subscription.activation}
                      </p>
                      <RecordingSubscriptionRequirements config={record.subscription.config} />
                    </details>
                    <div className={'card-actions'} data-screen-recording-subscription-history={''}>
                      <button
                        type={'button'}
                        disabled={renderedUnavailable || renderedLoading}
                        onClick={() => {
                          props.onRuns?.({
                            id: record.subscription.id,
                            title: record.subscription.target.recording.title,
                          })
                        }}
                        className={'button secondary small-button'}
                        data-screen-recording-subscription-history={''}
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
                        data-screen-recording-subscription-history={''}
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
                        data-screen-recording-subscription-history={''}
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
                aria-label={t('recordingSubscriptionCompletionHistory')}
                className={'library-pagination'}
                data-screen-recording-subscription-history={''}
              >
                <button
                  type={'button'}
                  disabled={renderedUnavailable || renderedLoading || renderedResult.page <= 1}
                  onClick={() => {
                    load({ ...renderedApplied, page: renderedResult.page - 1 })
                  }}
                  className={'button secondary'}
                  data-screen-recording-subscription-history={''}
                >
                  {t('previousPage')}
                </button>
                <span data-screen-recording-subscription-history={''}>
                  {t('browsePage', { page: renderedResult.page, pages: renderedResult.pages })}
                </span>
                <button
                  type={'button'}
                  disabled={renderedUnavailable || renderedLoading || renderedResult.page >= renderedResult.pages}
                  onClick={() => {
                    load({ ...renderedApplied, page: renderedResult.page + 1 })
                  }}
                  className={'button secondary'}
                  data-screen-recording-subscription-history={''}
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
export default RecordingSubscriptionHistory
