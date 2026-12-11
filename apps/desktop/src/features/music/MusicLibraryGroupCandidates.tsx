import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { MusicLibraryGroup, MusicLibraryGroupPage } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { LibraryGroupView } from './LibraryGroupView'

const MusicLibraryGroupCandidates = component<
  { active: boolean; revision: string } & { onSelect?: (...args: [fileIds: string[]]) => unknown } & {
    onIdentify?: (...args: [fileIds: string[]]) => unknown
  }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const page = observableState<MusicLibraryGroupPage | null>(null)
  const loading = observableState(false)
  const failure = observableState<unknown>(null)
  const attemptedPage = observableState(1)
  const displayPath = (value: string) => value.replace(/^\\\\\?\\/, '')
  const stale = derived(() => !!page.value?.revision && !!props.revision && page.value.revision !== props.revision)
  let generation = 0
  let disposed = false

  async function load(requestedPage = 1) {
    if (!desktop || disposed || !props.active || !props.revision) return
    const current = ++generation
    attemptedPage.value = requestedPage
    loading.value = true
    failure.value = null
    try {
      const response = await api({ type: 'music_library_groups', args: { page: requestedPage } })
      if (!disposed && current === generation) page.value = response
    } catch (reason) {
      if (!disposed && current === generation) failure.value = reason
    } finally {
      if (!disposed && current === generation) loading.value = false
    }
  }

  function select(group: MusicLibraryGroup, identify = false) {
    if (!group.file_ids.length || stale.value) return
    const fileIds = [...group.file_ids]
    if (identify) props.onIdentify?.(fileIds)
    else props.onSelect?.(fileIds)
  }

  scope.watch(
    [() => props.active, () => props.revision],
    ([active]) => {
      generation++
      loading.value = false
      if (active && props.revision) void load(1)
    },
    { immediate: true },
  )
  scope.dispose(() => {
    disposed = true
    generation++
  })
  const renderContent = () => {
    const language = locale.value
    const attempted = attemptedPage.value
    return createElement(LibraryGroupView, {
      page: page.value,
      busy: loading.value,
      stale: stale.value,
      error: failure.value ? errorMessage(failure.value) : '',
      available: desktop,
      load,
      retry: () => void load(attempted),
      select: (group) => select(group),
      identify: (group) => select(group, true),
      displayPath,
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default MusicLibraryGroupCandidates
