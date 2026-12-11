import { createElement, Fragment } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  MusicProcessingPage,
  MusicProcessingPolicy,
  MusicProcessingSettings,
  MusicProcessingTask,
} from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import type { TranslateMusic } from './DetailControls'
import { musicProcessingErrorKeys } from './locales/processing'
import { ProcessingAttempt } from './ProcessingAttempt'
import { ProcessingHistory } from './ProcessingHistory'

const MusicProcessingPanel = component<
  { revision: number } & { onSettings?: (...args: []) => unknown } & { onRefresh?: (...args: []) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const history = observableState<MusicProcessingPage | null>(null)
  const settings = observableState<MusicProcessingSettings | null>(null)
  const detail = observableState<MusicProcessingTask | null>(null)
  const selectedId = observableState<string | null>(null)
  const loading = observableState(false)
  const policyLoading = observableState(false)
  const detailLoading = observableState(false)
  const busy = observableState(false)
  const approved = observableState(false)
  const skipApproved = observableState(false)
  const invalidated = observableState(false)
  const cancelRequested = observableState<string | null>(null)
  const historyFailure = observableState<unknown>(null)
  const policyFailure = observableState<unknown>(null)
  const detailFailure = observableState<unknown>(null)
  const actionFailure = observableState<unknown>(null)
  const runAccepted = observableState(false)
  const attemptedPage = observableState(1)
  let listVersion = 0,
    policyVersion = 0,
    detailVersion = 0,
    actionVersion = 0,
    observationVersion = 0
  let disposed = false
  let pollTimer: ReturnType<typeof setTimeout> | undefined
  const observed = new Map<string, { version: number; task: MusicProcessingTask }>()
  const enabled = derived(() => !!settings.value?.policy.enabled && !policyFailure.value && !policyLoading.value)
  const canDecide = derived(
    () => !!detail.value && !busy.value && !detailLoading.value && !detailFailure.value && !invalidated.value,
  )
  const canRetry = derived(() => canDecide.value && enabled.value && detail.value?.state === 'review' && approved.value)
  function policyKey(policy: MusicProcessingPolicy) {
    return JSON.stringify({
      enabled: policy.enabled,
      source_roots: [...policy.source_roots].sort(),
      destination_root: policy.destination_root,
      template: policy.template,
      include_companions: policy.include_companions,
      tag_policy: policy.tag_policy,
      refresh_media_servers: policy.refresh_media_servers,
    })
  }
  const samePolicy = derived(
    () => !!settings.value && !!detail.value && policyKey(settings.value.policy) === policyKey(detail.value.policy),
  )
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  function reasonText(reason: unknown) {
    const code = reason && typeof reason === 'object' && 'code' in reason ? String(reason.code) : ''
    return musicProcessingErrorKeys[code] ? t(musicProcessingErrorKeys[code]) : errorMessage(reason)
  }
  function taskError(code: string) {
    return reasonText({ code, message: t('musicProcessingReviewHint') })
  }
  function validTask(value: MusicProcessingTask): boolean {
    return (
      !!value?.task_id &&
      !!value.revision &&
      typeof value.policy?.enabled === 'boolean' &&
      Array.isArray(value.policy.source_roots) &&
      Array.isArray(value.tagging_plan_ids) &&
      Array.isArray(value.destination_ids)
    )
  }
  function clearPoll() {
    if (pollTimer !== undefined) clearTimeout(pollTimer)
    pollTimer = undefined
  }
  function schedulePoll() {
    clearPoll()
    if (!disposed && !busy.value && history.value?.items.some((task) => ['queued', 'running'].includes(task.state)))
      pollTimer = setTimeout(() => {
        if (document.hidden) schedulePoll()
        else void refresh()
      }, 1500)
  }
  function observe(task: MusicProcessingTask) {
    observed.set(task.task_id, { version: ++observationVersion, task })
    if (history.value)
      history.value = {
        ...history.value,
        items: history.value.items.map((item) => (item.task_id === task.task_id ? task : item)),
      }
  }
  function adopt(task: MusicProcessingTask) {
    if (detail.value?.revision !== task.revision || detail.value?.state !== task.state) {
      approved.value = false
      skipApproved.value = false
    }
    detail.value = task
    invalidated.value = false
    if (task.state !== 'running') cancelRequested.value = null
    observe(task)
  }
  async function loadPolicy() {
    if (!desktop || disposed) return
    const version = ++policyVersion
    policyLoading.value = true
    try {
      const response = await api({ type: 'music_processing_policy' })
      if (disposed || version !== policyVersion) return
      if (!response?.revision || typeof response.policy?.enabled !== 'boolean') {
        if (settings.value) throw new Error(t('musicProcessingUnavailable'))
        return
      }
      settings.value = response
      policyFailure.value = null
    } catch (reason) {
      if (!disposed && version === policyVersion) policyFailure.value = reason
    } finally {
      if (!disposed && version === policyVersion) policyLoading.value = false
    }
  }
  async function loadHistory(page = attemptedPage.value) {
    if (!desktop || disposed) return
    const version = ++listVersion
    const observedAtStart = observationVersion
    attemptedPage.value = page
    loading.value = true
    historyFailure.value = null
    try {
      const response = await api({ type: 'music_processing_tasks', args: { page } })
      if (disposed || version !== listVersion) return
      if (!Array.isArray(response?.items)) {
        if (history.value) throw new Error(t('musicProcessingUnavailable'))
        return
      }
      if (page > Math.max(1, response.pages)) {
        void loadHistory(Math.max(1, response.pages))
        return
      }
      history.value = {
        ...response,
        items: response.items.map((item) => {
          const newer = observed.get(item.task_id)
          return newer && newer.version > observedAtStart ? newer.task : item
        }),
      }
    } catch (reason) {
      if (!disposed && version === listVersion) historyFailure.value = reason
    } finally {
      if (!disposed && version === listVersion) {
        loading.value = false
        schedulePoll()
      }
    }
  }
  async function loadDetail(id: string, polling = false) {
    if (!desktop || busy.value || disposed) return
    const version = ++detailVersion
    detailLoading.value = true
    detailFailure.value = null
    if (!polling) {
      approved.value = false
      skipApproved.value = false
    }
    try {
      const response = await api({ type: 'music_processing_task', args: { task_id: id } })
      if (disposed || version !== detailVersion || selectedId.value !== id) return
      if (!validTask(response) || response.task_id !== id) throw new Error(t('musicProcessingUnavailable'))
      adopt(response)
    } catch (reason) {
      if (!disposed && version === detailVersion && selectedId.value === id) detailFailure.value = reason
    } finally {
      if (!disposed && version === detailVersion) detailLoading.value = false
    }
  }
  async function refresh() {
    if (busy.value || disposed) return
    await Promise.allSettled([
      loadPolicy(),
      loadHistory(),
      selectedId.value ? loadDetail(selectedId.value, true) : Promise.resolve(),
    ])
  }
  function inspect(task: MusicProcessingTask) {
    if (busy.value) return
    selectedId.value = task.task_id
    detail.value = null
    actionFailure.value = null
    invalidated.value = false
    approved.value = false
    skipApproved.value = false
    void loadDetail(task.task_id)
  }
  async function reloadDetail() {
    if (!selectedId.value || busy.value) return
    await Promise.allSettled([loadPolicy(), loadDetail(selectedId.value)])
  }
  function close() {
    selectedId.value = null
    detail.value = null
    detailVersion++
    detailLoading.value = false
    detailFailure.value = null
    actionFailure.value = null
    approved.value = false
    skipApproved.value = false
  }
  async function act(kind: 'run' | 'resume' | 'rebuild' | 'skip' | 'cancel') {
    if (busy.value || disposed) return
    const task = detail.value
    if (kind === 'run' ? !enabled.value || !history.value : !task || !canDecide.value) return
    if (['resume', 'rebuild'].includes(kind) && (!canRetry.value || (kind === 'resume' && !samePolicy.value))) return
    if (kind === 'skip' && (!skipApproved.value || !['review', 'queued'].includes(task?.state ?? ''))) return
    if (kind === 'cancel' && (task?.state !== 'running' || !task.job_id || cancelRequested.value === task.task_id))
      return
    clearPoll()
    const version = ++actionVersion
    listVersion++
    detailVersion++
    loading.value = false
    detailLoading.value = false
    busy.value = true
    actionFailure.value = null
    runAccepted.value = false
    approved.value = false
    skipApproved.value = false
    try {
      let result: MusicProcessingTask | null = null
      if (kind === 'run') await api({ type: 'run_music_processing' })
      else {
        if (!task) return
        if (kind === 'resume' || kind === 'rebuild')
          result = await api({
            type: 'retry_music_processing',
            args: {
              task_id: task.task_id,
              expected_revision: task.revision,
              confirmed: true,
              rebuild: kind === 'rebuild',
            },
          })
        else if (kind === 'skip')
          await api({
            type: 'skip_music_processing',
            args: { task_id: task.task_id, expected_revision: task.revision },
          })
        else if (task.job_id) await api({ type: 'cancel_job', args: { id: task.job_id } })
      }
      if (disposed || version !== actionVersion) return
      if (result) {
        if (!validTask(result) || result.task_id !== task?.task_id) throw new Error(t('musicProcessingUnavailable'))
        observe(result)
        if (selectedId.value === result.task_id) adopt(result)
      }
      if (kind === 'cancel' && task) cancelRequested.value = task.task_id
      if (kind === 'skip' && selectedId.value === task?.task_id) close()
      if (kind === 'run') runAccepted.value = true
      props.onRefresh?.()
    } catch (reason) {
      if (!disposed && version === actionVersion) {
        actionFailure.value = reason
        invalidated.value = kind !== 'run'
      }
    } finally {
      if (!disposed && version === actionVersion) {
        busy.value = false
        if (!actionFailure.value) await refresh()
        else schedulePoll()
      }
    }
  }
  scope.watch(
    () => props.revision,
    () => void refresh(),
    { immediate: true },
  )
  scope.watch(
    () => settings.value?.revision,
    () => {
      approved.value = false
    },
  )
  scope.dispose(() => {
    disposed = true
    listVersion++
    policyVersion++
    detailVersion++
    actionVersion++
    clearPoll()
  })
  const renderContent = () => {
    const language = locale.value
    const translate: TranslateMusic = (key, params = {}) => t(key, params, { locale: language })
    const current = detail.value
    const selected = selectedId.value
    const actionError = actionFailure.value ? reasonText(actionFailure.value) : ''
    return createElement(
      Fragment,
      null,
      createElement(ProcessingHistory, {
        history: history.value,
        settings: settings.value,
        errors: [
          ...new Set(
            [
              policyFailure.value ? reasonText(policyFailure.value) : '',
              historyFailure.value ? reasonText(historyFailure.value) : '',
              selected ? '' : actionError,
            ].filter(Boolean),
          ),
        ],
        accepted: runAccepted.value,
        loading: loading.value,
        busy: busy.value,
        enabled: enabled.value,
        refresh,
        run: () => void act('run'),
        openSettings: () => props.onSettings?.(),
        inspect,
        loadPage: loadHistory,
        taskError,
        date,
        t: translate,
      }),
      selected &&
        createElement(ProcessingAttempt, {
          task: current,
          settings: settings.value,
          loading: detailLoading.value,
          busy: busy.value,
          cancelling: cancelRequested.value === selected,
          decision: {
            enabled: enabled.value,
            ready: canDecide.value,
            retry: canRetry.value,
            samePolicy: samePolicy.value,
            resume: () => void act('resume'),
            rebuild: () => void act('rebuild'),
            skip: () => void act('skip'),
            cancel: () => void act('cancel'),
          },
          approval: {
            checked: approved.value,
            change: (value) => {
              approved.value = value
            },
          },
          skipApproval: {
            checked: skipApproved.value,
            change: (value) => {
              skipApproved.value = value
            },
          },
          errors: [
            ...new Set([detailFailure.value ? reasonText(detailFailure.value) : '', actionError].filter(Boolean)),
          ],
          taskError: current?.error_code ? taskError(current.error_code) : '',
          reload: reloadDetail,
          close,
          t: translate,
        }),
    )
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default MusicProcessingPanel
