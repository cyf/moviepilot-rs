import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { MusicBatchRecognitionPage, MusicBatchRecognitionRun, MusicLibraryFile } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { localizedError } from '@/shared/i18n'
import { BatchRecognitionView } from './BatchRecognitionView'

const MusicBatchRecognition = component<
  { fileIds: readonly string[] } & { onClose?: (...args: []) => unknown } & { onChanged?: (...args: []) => unknown } & {
    onReview?: (...args: [file: MusicLibraryFile]) => unknown
  }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const selection = [...new Set(props.fileIds)]
  const history = observableState<MusicBatchRecognitionPage | null>(null)
  const historyBusy = observableState(false)
  const historyFailure = observableState<unknown>(null)
  const attemptedPage = observableState(1)
  const run = observableState<MusicBatchRecognitionRun | null>(null)
  const runBusy = observableState(false)
  const runFailure = observableState<unknown>(null)
  const attemptedRun = observableState('')
  const starting = observableState(false)
  const startFailure = observableState<unknown>(null)
  const cancelling = observableState(false)
  const cancelFailure = observableState<unknown>(null)
  const cancelRequested = observableState<string | null>(null)
  const manualBusy = observableState<string | null>(null)
  const manualFailure = observableState<{ id: string; reason: unknown } | null>(null)
  let disposed = false
  let historyVersion = 0,
    runVersion = 0,
    actionVersion = 0,
    manualVersion = 0
  let pollTimer: ReturnType<typeof setTimeout> | undefined
  const running = derived(() => run.value?.status === 'running')
  const mutating = derived(() => starting.value || cancelling.value)
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  const score = (value: number) => new Intl.NumberFormat(locale.value, { maximumFractionDigits: 3 }).format(value)
  const counts = derived(() => {
    const files = run.value?.files ?? []
    return {
      saved: files.filter((file) => file.status === 'identified').length,
      reused: files.filter((file) => file.status === 'reused').length,
      unresolved: files.filter((file) => file.status === 'unresolved').length,
      pending: files.filter((file) => file.status === 'pending').length,
    }
  })

  function clearPoll() {
    if (pollTimer !== undefined) clearTimeout(pollTimer)
    pollTimer = undefined
  }
  function schedulePoll() {
    clearPoll()
    if (disposed || mutating.value || runBusy.value || runFailure.value) return
    if (running.value)
      pollTimer = setTimeout(() => {
        if (run.value) void loadRun(run.value.id)
      }, 1500)
    else if (
      !historyBusy.value &&
      !historyFailure.value &&
      history.value?.items.some((item) => item.status === 'running')
    )
      pollTimer = setTimeout(() => void loadHistory(history.value?.page ?? 1), 1500)
  }
  function invalidateManual() {
    manualVersion++
    manualBusy.value = null
    manualFailure.value = null
  }
  function adoptRun(value: MusicBatchRecognitionRun) {
    const previous = run.value
    run.value = value
    if (history.value)
      history.value = {
        ...history.value,
        items: history.value.items.map((item) => (item.id === value.id ? value : item)),
      }
    if (value.status !== 'running' && cancelRequested.value === value.id) cancelRequested.value = null
    if (value.status === 'matched' && (previous?.id !== value.id || previous.status !== 'matched')) props.onChanged?.()
  }
  async function loadHistory(page = 1) {
    clearPoll()
    const current = ++historyVersion
    const observedRunVersion = runVersion
    const observedRun = run.value
    attemptedPage.value = page
    historyBusy.value = true
    historyFailure.value = null
    try {
      const response = await api({ type: 'music_batch_recognitions', args: { page } })
      if (disposed || current !== historyVersion) return
      const currentRun = run.value
      const detailChanged = observedRunVersion !== runVersion || observedRun !== currentRun
      history.value = {
        ...response,
        items: response.items.map((item) =>
          currentRun && detailChanged && item.id === currentRun.id ? currentRun : item,
        ),
      }
      const updated = response.items.find((item) => item.id === run.value?.id)
      // A concurrent detail read owns the selected run; a list snapshot must not
      // replace a newer detail response with an earlier running state.
      if (updated && !detailChanged && !runBusy.value && !runFailure.value && run.value?.status === 'running')
        adoptRun(updated)
    } catch (reason) {
      if (!disposed && current === historyVersion) historyFailure.value = reason
    } finally {
      if (!disposed && current === historyVersion) {
        historyBusy.value = false
        schedulePoll()
      }
    }
  }
  async function loadRun(id: string) {
    clearPoll()
    invalidateManual()
    const current = ++runVersion
    attemptedRun.value = id
    runBusy.value = true
    runFailure.value = null
    if (id !== run.value?.id) cancelFailure.value = null
    try {
      const response = await api({ type: 'music_batch_recognition', args: { id } })
      if (!disposed && current === runVersion) adoptRun(response)
    } catch (reason) {
      if (!disposed && current === runVersion) runFailure.value = reason
    } finally {
      if (!disposed && current === runVersion) {
        runBusy.value = false
        schedulePoll()
      }
    }
  }
  async function start(fileIds: readonly string[]) {
    if (mutating.value || running.value || !fileIds.length || fileIds.length > 100) return
    clearPoll()
    invalidateManual()
    const current = ++actionVersion
    runVersion++
    runBusy.value = false
    runFailure.value = null
    historyVersion++
    historyBusy.value = false
    starting.value = true
    startFailure.value = null
    cancelFailure.value = null
    try {
      const response = await api({ type: 'recognize_music_batch', args: { file_ids: [...fileIds] } })
      if (disposed || current !== actionVersion) return
      attemptedRun.value = response.id
      adoptRun(response)
      await loadHistory(1)
    } catch (reason) {
      if (!disposed && current === actionVersion) startFailure.value = reason
    } finally {
      if (!disposed && current === actionVersion) {
        starting.value = false
        schedulePoll()
      }
    }
  }
  async function cancel() {
    const selected = run.value
    if (!selected || !running.value || mutating.value) return
    clearPoll()
    const current = ++actionVersion
    runVersion++
    runBusy.value = false
    historyVersion++
    historyBusy.value = false
    cancelling.value = true
    cancelFailure.value = null
    try {
      await api({ type: 'cancel_job', args: { id: selected.job.id } })
      if (disposed || current !== actionVersion) return
      cancelRequested.value = selected.id
      await loadRun(selected.id)
    } catch (reason) {
      if (!disposed && current === actionVersion) cancelFailure.value = reason
    } finally {
      if (!disposed && current === actionVersion) {
        cancelling.value = false
        schedulePoll()
      }
    }
  }
  async function reviewFile(fileId: string) {
    if (manualBusy.value || running.value || mutating.value) return
    const current = ++manualVersion
    const runId = run.value?.id
    manualBusy.value = fileId
    manualFailure.value = null
    try {
      const state = await api({ type: 'music_recognition', args: { file_id: fileId } })
      if (!disposed && current === manualVersion && run.value?.id === runId) props.onReview?.(state.file)
    } catch (reason) {
      if (!disposed && current === manualVersion) manualFailure.value = { id: fileId, reason }
    } finally {
      if (!disposed && current === manualVersion) manualBusy.value = null
    }
  }
  function close() {
    props.onClose?.()
  }
  scope.mount(() => {
    void loadHistory()
  })
  scope.dispose(() => {
    disposed = true
    historyVersion++
    runVersion++
    actionVersion++
    manualVersion++
    clearPoll()
  })
  const renderContent = () => {
    const language = locale.value
    const active = run.value
    const attempted = attemptedRun.value
    const page = attemptedPage.value
    const manual = manualFailure.value
    return createElement(BatchRecognitionView, {
      selection,
      run: active,
      history: history.value,
      counts: counts.value,
      runBusy: runBusy.value,
      historyBusy: historyBusy.value,
      starting: starting.value,
      mutating: mutating.value,
      cancelling: !!active && cancelRequested.value === active.id,
      manualBusy: !!manualBusy.value,
      startError: startFailure.value ? errorMessage(startFailure.value) : '',
      runError: runFailure.value
        ? [
            t('musicBatchReadFailed', { id: attempted }),
            errorMessage(runFailure.value),
            running.value ? t('musicBatchPollStopped') : '',
          ]
            .filter(Boolean)
            .join(' ')
        : '',
      cancelError: cancelFailure.value ? errorMessage(cancelFailure.value) : '',
      historyError: historyFailure.value ? errorMessage(historyFailure.value) : '',
      runStatusError: active?.error_code ? localizedError(active.error_code, t('actionFailed')) : '',
      manualError: manual ? { id: manual.id, message: errorMessage(manual.reason) } : null,
      date,
      score,
      start,
      cancel,
      review: reviewFile,
      open: loadRun,
      refresh: () => void loadHistory(history.value?.page ?? 1),
      loadPage: loadHistory,
      retryHistory: () => void loadHistory(page),
      retryRun: () => void loadRun(attempted),
      close,
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default MusicBatchRecognition
