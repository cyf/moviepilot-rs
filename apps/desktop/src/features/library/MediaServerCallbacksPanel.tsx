import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { CallbackConfig, CallbackReceiptPage, CallbackStatus } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { localizedError, type TranslationKey } from '@/shared/i18n'
import { CallbackReceipts, CallbackSettings } from './CallbackSettings'

const MediaServerCallbacksPanel = component((scope) => {
  const { t, locale } = desktopStrings()
  const status = observableState<CallbackStatus | null>(null)
  const draft = observableState<CallbackConfig | null>(null)
  const baseline = observableState('')
  const token = observableState('')
  const returnedToken = observableState('')
  const receipts = observableState<CallbackReceiptPage>({ items: [], page: 1, pages: 0, total: 0 })
  const page = observableState(1)
  const statusLoading = observableState(false)
  const receiptsLoading = observableState(false)
  const busy = observableState(false)
  const failure = observableState<unknown>(null)
  const statusFailure = observableState<unknown>(null)
  const receiptsFailure = observableState<unknown>(null)
  const notice = observableState<'callbacksSaved' | 'callbacksRotated' | ''>('')
  const rotateRevision = observableState<string | null>(null)
  const discardRequested = observableState(false)
  const dirty = derived(() => !!draft.value && (JSON.stringify(draft.value) !== baseline.value || !!token.value))
  const stale = derived(() => !!draft.value && !!status.value && draft.value.revision !== status.value.config.revision)
  const listenerState = derived(() =>
    status.value?.running ? 'callbacksRunning' : status.value?.config.enabled ? 'callbacksPaused' : 'callbacksDisabled',
  )
  let disposed = false
  let statusVersion = 0
  let receiptsVersion = 0
  let actionVersion = 0
  let timer: ReturnType<typeof setTimeout> | undefined
  const clone = (config: CallbackConfig): CallbackConfig => ({ ...config })
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  const receiptError = (code: string) => localizedError(code, t('actionFailed'))

  function apply(result: CallbackStatus, reset = false) {
    if (status.value && status.value.config.revision !== result.config.revision) returnedToken.value = ''
    if (reset || !dirty.value) {
      draft.value = clone(result.config)
      baseline.value = JSON.stringify(result.config)
    }
    status.value = result
  }
  function clearTimer() {
    if (timer !== undefined) clearTimeout(timer)
    timer = undefined
  }
  function schedule() {
    clearTimer()
    if (!disposed && desktop)
      timer = setTimeout(() => {
        if (busy.value || document.hidden) schedule()
        else void refresh()
      }, 5000)
  }
  async function loadStatus(reset = false) {
    const current = ++statusVersion
    statusLoading.value = true
    try {
      const result = await api({ type: 'media_server_callbacks' })
      if (disposed || current !== statusVersion || !result?.config) return
      apply(result, reset)
      statusFailure.value = null
    } catch (error) {
      if (!disposed && current === statusVersion) statusFailure.value = error
    } finally {
      if (!disposed && current === statusVersion) statusLoading.value = false
    }
  }
  async function loadReceipts(number = page.value) {
    const current = ++receiptsVersion
    receiptsLoading.value = true
    page.value = number
    try {
      const result = await api({ type: 'media_server_callback_receipts', args: { page: number } })
      if (disposed || current !== receiptsVersion || !Array.isArray(result?.items)) return
      receipts.value = result
      receiptsFailure.value = null
    } catch (error) {
      if (!disposed && current === receiptsVersion) receiptsFailure.value = error
    } finally {
      if (!disposed && current === receiptsVersion) receiptsLoading.value = false
    }
  }
  async function refresh(manual = false) {
    if (!desktop || disposed || busy.value) return
    clearTimer()
    if (manual) {
      returnedToken.value = ''
      rotateRevision.value = null
    }
    await Promise.all([loadStatus(), loadReceipts()])
    schedule()
  }
  function invalidateStatus() {
    statusVersion++
    statusLoading.value = false
    clearTimer()
  }
  async function save() {
    if (!draft.value || busy.value || !desktop) return
    const config = clone(draft.value)
    const credential = token.value || null
    const current = ++actionVersion
    invalidateStatus()
    busy.value = true
    failure.value = null
    notice.value = ''
    returnedToken.value = ''
    rotateRevision.value = null
    try {
      const result = await api({ type: 'save_media_server_callbacks', args: { config, token: credential } })
      if (disposed || current !== actionVersion) return
      token.value = ''
      apply(result, true)
      notice.value = 'callbacksSaved'
    } catch (error) {
      if (!disposed && current === actionVersion) {
        failure.value = error
        await loadStatus()
      }
    } finally {
      if (!disposed && current === actionVersion) {
        busy.value = false
        schedule()
      }
    }
  }
  function requestRotation() {
    if (!status.value || dirty.value || busy.value) return
    returnedToken.value = ''
    rotateRevision.value = status.value.config.revision
    discardRequested.value = false
  }
  async function rotate() {
    if (rotateRevision.value === null || busy.value || dirty.value || !desktop) return
    const revision = rotateRevision.value
    const current = ++actionVersion
    invalidateStatus()
    busy.value = true
    failure.value = null
    notice.value = ''
    returnedToken.value = ''
    try {
      const result = await api({ type: 'rotate_media_server_callback_token', args: { revision } })
      if (disposed || current !== actionVersion) return
      token.value = ''
      apply(result.status, true)
      returnedToken.value = result.token
      notice.value = 'callbacksRotated'
    } catch (error) {
      if (!disposed && current === actionVersion) {
        failure.value = error
        await loadStatus()
      }
    } finally {
      if (!disposed && current === actionVersion) {
        rotateRevision.value = null
        busy.value = false
        schedule()
      }
    }
  }
  async function reloadDraft() {
    if (busy.value || disposed) return
    if (dirty.value && !discardRequested.value) {
      discardRequested.value = true
      rotateRevision.value = null
      return
    }
    discardRequested.value = false
    returnedToken.value = ''
    token.value = ''
    failure.value = null
    notice.value = ''
    const current = ++actionVersion
    invalidateStatus()
    busy.value = true
    try {
      await loadStatus(true)
    } finally {
      if (!disposed && current === actionVersion) {
        busy.value = false
        schedule()
      }
    }
  }
  scope.mount(() => void refresh())
  scope.dispose(() => {
    disposed = true
    statusVersion++
    receiptsVersion++
    actionVersion++
    token.value = ''
    returnedToken.value = ''
    clearTimer()
  })
  const renderContent = () => {
    const language = locale.value
    const translate = (key: TranslationKey, params: Record<string, string | number> = {}) =>
      t(key, params, { locale: language })
    const listener = status.value
    return createElement(CallbackSettings, {
      status: listener,
      draft: draft.value,
      stateLabel: t(listenerState.value),
      action: {
        busy: busy.value,
        available: desktop,
        healthLoading: statusLoading.value,
        receiptsLoading: receiptsLoading.value,
        dirty: dirty.value,
        stale: stale.value,
        refresh: () => void refresh(true),
        save,
        reload: reloadDraft,
        discarding: discardRequested.value,
        keepDraft: () => {
          discardRequested.value = false
        },
      },
      credentials: {
        token: token.value,
        changeToken: (value) => {
          token.value = value
        },
        returned: returnedToken.value,
        hide: () => {
          returnedToken.value = ''
        },
        confirm: rotateRevision.value !== null,
        request: requestRotation,
        cancel: () => {
          rotateRevision.value = null
        },
        rotate,
      },
      receipts: createElement(CallbackReceipts, {
        receipts: receipts.value,
        loading: receiptsLoading.value,
        error: receiptsFailure.value ? errorMessage(receiptsFailure.value) : '',
        page: page.value,
        load: loadReceipts,
        date,
        reason: receiptError,
        t: translate,
      }),
      errors: [
        ...new Set(
          [
            statusFailure.value ? errorMessage(statusFailure.value) : '',
            listener?.error_code ? receiptError(listener.error_code) : '',
            failure.value ? errorMessage(failure.value) : '',
          ].filter(Boolean),
        ),
      ],
      notice: notice.value ? t(notice.value) : '',
      update: (values) => {
        if (draft.value) draft.value = { ...draft.value, ...values }
      },
      t: translate,
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default MediaServerCallbacksPanel
