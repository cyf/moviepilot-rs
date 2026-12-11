import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { MusicRecognitionCachePage } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { RecognitionCacheView } from './RecognitionCacheView'

const MusicRecognitionCache = component<{ onClose?: (...args: []) => unknown }>((scope, props) => {
  const { t, locale } = desktopStrings()
  const page = observableState<MusicRecognitionCachePage | null>(null)
  const loading = observableState(false)
  const acting = observableState(false)
  const failure = observableState<unknown>(null)
  const actionFailure = observableState<unknown>(null)
  const attemptedKey = observableState<string | null>(null)
  let requestVersion = 0
  let disposed = false
  const error = derived(() => (failure.value ? errorMessage(failure.value) : ''))
  const actionError = derived(() => (actionFailure.value ? errorMessage(actionFailure.value) : ''))

  async function load() {
    if (!desktop || disposed) return
    const current = ++requestVersion
    loading.value = true
    failure.value = null
    try {
      const response = await api({ type: 'music_recognition_cache' })
      if (!disposed && current === requestVersion) page.value = response
    } catch (reason) {
      if (!disposed && current === requestVersion) failure.value = reason
    } finally {
      if (!disposed && current === requestVersion) loading.value = false
    }
  }

  async function remove(key: string) {
    if (!desktop || acting.value) return
    acting.value = true
    actionFailure.value = null
    attemptedKey.value = key
    try {
      await api({ type: 'delete_music_recognition_cache', args: { key } })
      if (!disposed) await load()
    } catch (reason) {
      if (!disposed) actionFailure.value = reason
    } finally {
      if (!disposed) acting.value = false
    }
  }

  async function clearAll() {
    if (!desktop || acting.value || !page.value?.count) return
    acting.value = true
    actionFailure.value = null
    attemptedKey.value = null
    try {
      await api({ type: 'clear_music_recognition_cache' })
      if (!disposed) await load()
    } catch (reason) {
      if (!disposed) actionFailure.value = reason
    } finally {
      if (!disposed) acting.value = false
    }
  }

  function close() {
    props.onClose?.()
  }

  scope.mount(() => {
    void load()
  })
  scope.dispose(() => {
    disposed = true
    requestVersion++
  })
  const renderContent = () => {
    const key = attemptedKey.value
    const language = locale.value
    return createElement(RecognitionCacheView, {
      page: page.value,
      loading: loading.value,
      acting: acting.value,
      available: desktop,
      error: error.value,
      actionError: actionError.value,
      refresh: load,
      remove,
      clear: clearAll,
      retry: () => (key ? remove(key) : clearAll()),
      close,
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default MusicRecognitionCache
