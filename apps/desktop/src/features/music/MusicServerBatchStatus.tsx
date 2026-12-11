import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  MusicServerAlbumStatusPage,
  MusicServerPresence,
  MusicServerRecordingPresence,
  MusicServerRecordingStatusPage,
} from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { BatchServerStatus } from './ServerStatusViews'

type Kind = 'album' | 'recording'
type Target = { id: string; title: string; subtitle: string }
const MusicServerBatchStatus = component<{
  active: boolean
  kind: Kind
  revision: number
  targets: Target[]
}>((scope, props) => {
  const { t, locale } = desktopStrings()
  const albumPage = observableState<MusicServerAlbumStatusPage | null>(null)
  const recordingPage = observableState<MusicServerRecordingStatusPage | null>(null)
  const busy = observableState(false)
  const failure = observableState<unknown>(null)
  const uniqueTargets = derived(() => {
    const seen = new Set<string>()
    return props.targets.filter((target) => target.id && !seen.has(target.id) && seen.add(target.id)).slice(0, 500)
  })
  const targetIds = derived(() => uniqueTargets.value.map((target) => target.id))
  const targetKey = derived(() => targetIds.value.join('\u0000'))
  const items = derived<Array<MusicServerPresence | MusicServerRecordingPresence>>(() =>
    props.kind === 'album' ? (albumPage.value?.items ?? []) : (recordingPage.value?.items ?? []),
  )
  const itemsById = derived(() => new Map(items.value.map((item) => [item.target_id, item])))
  const currentItems = derived(() =>
    targetIds.value
      .map((targetId) => itemsById.value.get(targetId))
      .filter((item): item is MusicServerPresence | MusicServerRecordingPresence => item !== undefined),
  )
  const checkedAt = derived(() =>
    props.kind === 'album' ? (albumPage.value?.checked_at ?? null) : (recordingPage.value?.checked_at ?? null),
  )
  const available = derived(() => currentItems.value.filter((item) => item.current && item.reported_present).length)
  const stale = derived(() => currentItems.value.filter((item) => !item.current).length)
  const exact = derived(() =>
    props.kind === 'album'
      ? currentItems.value.filter(
          (item): item is MusicServerPresence =>
            'exact_edition_present' in item && item.current && item.exact_edition_present,
        ).length
      : 0,
  )
  const heading = derived(() =>
    t(props.kind === 'album' ? 'musicServerBatchAlbumHeading' : 'musicServerBatchRecordingHeading'),
  )
  const date = (value: string | null) => (value ? new Date(value).toLocaleString(locale.value) : t('never'))
  let generation = 0
  let disposed = false

  function status(item: MusicServerPresence | MusicServerRecordingPresence | undefined) {
    if (!item) return { key: 'musicServerBatchUnchecked', state: 'unchecked' }
    if (!item.current) return { key: 'musicServerBatchNeedsSync', state: 'stale' }
    if (item.reported_present) return { key: 'musicServerBatchAvailable', state: 'available' }
    return { key: 'musicServerBatchAbsent', state: 'absent' }
  }

  function sourceSummary(item: MusicServerPresence | MusicServerRecordingPresence | undefined) {
    if (!item?.sources.length) return t('musicServerPresenceNone')
    const current = item.sources.filter((source) => source.current).length
    return t('musicServerBatchSources', {
      current,
      total: item.sources.length,
      names: item.sources.map((source) => source.name || source.kind).join(' · '),
    })
  }

  async function load() {
    if (!desktop || disposed || !props.active || !targetIds.value.length) return
    const current = ++generation
    const ids = [...targetIds.value]
    busy.value = true
    failure.value = null
    try {
      if (props.kind === 'album') {
        const response = await api({
          type: 'music_server_album_status',
          args: { request: { target_ids: ids } },
        })
        if (!disposed && current === generation) albumPage.value = response
      } else {
        const response = await api({
          type: 'music_server_recording_status',
          args: { request: { target_ids: ids } },
        })
        if (!disposed && current === generation) recordingPage.value = response
      }
    } catch (reason) {
      if (!disposed && current === generation) failure.value = reason
    } finally {
      if (!disposed && current === generation) busy.value = false
    }
  }

  scope.watch(
    [() => props.active, () => props.kind, () => props.revision, targetKey],
    ([active]) => {
      generation++
      failure.value = null
      if (active && targetIds.value.length) void load()
      else busy.value = false
    },
    { immediate: true },
  )
  scope.dispose(() => {
    disposed = true
    generation++
  })
  const renderContent = () => {
    const language = locale.value
    return createElement(BatchServerStatus, {
      heading: heading.value,
      busy: busy.value,
      error: failure.value ? errorMessage(failure.value) : '',
      available: desktop,
      refresh: load,
      counts: items.value.length
        ? [
            { label: t('musicServerBatchAvailableCount'), value: available.value },
            ...(props.kind === 'album' ? [{ label: t('musicServerBatchExactCount'), value: exact.value }] : []),
            { label: t('musicServerBatchStaleCount'), value: stale.value },
          ]
        : [],
      rows: uniqueTargets.value.map((target) => {
        const item = itemsById.value.get(target.id)
        const { state, key } = status(item)
        return {
          ...target,
          state,
          status: t(key),
          exact: !!item?.current && 'exact_edition_present' in item && item.exact_edition_present,
          sources: sourceSummary(item),
        }
      }),
      checked: checkedAt.value ? t('musicServerBatchChecked', { date: date(checkedAt.value) }) : '',
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default MusicServerBatchStatus
