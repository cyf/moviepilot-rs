import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { MusicServerRecordingPresence } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { localizedError } from '@/shared/i18n'
import { RecordingServerStatus } from './ServerStatusViews'

const MusicRecordingServerPresence = component<{ targetId: string }>((scope, props) => {
  const { t, locale } = desktopStrings()
  const value = observableState<MusicServerRecordingPresence | null>(null)
  const busy = observableState(false)
  const failure = observableState<unknown>(null)
  const date = (timestamp: string) => new Date(timestamp).toLocaleString(locale.value)
  const state = derived(() => {
    if (!value.value) return ''
    if (!value.value.current) return t('musicServerRecordingPresenceStale')
    return t(
      value.value.reported_present ? 'musicServerRecordingPresencePresent' : 'musicServerRecordingPresenceAbsent',
    )
  })
  let generation = 0
  let disposed = false

  async function load() {
    if (!desktop || disposed) return
    const targetId = props.targetId
    const current = ++generation
    busy.value = true
    failure.value = null
    value.value = null
    try {
      const response = await api({
        type: 'music_server_recording_presence',
        args: { target_id: targetId },
      })
      if (disposed || current !== generation || props.targetId !== targetId) return
      value.value = response?.target_id === targetId && Array.isArray(response.sources) ? response : null
    } catch (reason) {
      if (!disposed && current === generation) failure.value = reason
    } finally {
      if (!disposed && current === generation) busy.value = false
    }
  }

  scope.watch(
    () => props.targetId,
    () => void load(),
    { immediate: true },
  )
  scope.dispose(() => {
    disposed = true
    generation++
  })
  const renderContent = () => {
    const language = locale.value
    return createElement(RecordingServerStatus, {
      heading: t('musicServerRecordingPresenceHeading'),
      busy: busy.value,
      error: failure.value ? errorMessage(failure.value) : '',
      available: desktop,
      refresh: load,
      result: value.value,
      state: state.value,
      date,
      reason: (code) => localizedError(code, t('errorService')),
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default MusicRecordingServerPresence
