import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { MusicRelease, MusicReleasePage } from '@/shared/api/generated'
import { component, desktopStrings, state as observableState } from '@/shared/controller'
import { Editions } from './Editions'

const AlbumEditions = component<
  { albumId: string; selected: MusicRelease | null } & { onSelect?: (...args: [release: MusicRelease]) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const result = observableState<MusicReleasePage | null>(null)
  const busy = observableState(false)
  const failure = observableState<unknown>(null)
  const attemptedPage = observableState(1)
  let version = 0

  async function load(page = 1) {
    const current = ++version
    attemptedPage.value = page
    busy.value = true
    failure.value = null
    try {
      const response = await api({ type: 'music_album_releases', args: { id: props.albumId, page } })
      if (current === version) result.value = response
    } catch (reason) {
      if (current === version) failure.value = reason
    } finally {
      if (current === version) busy.value = false
    }
  }
  scope.watch(
    () => props.albumId,
    () => {
      result.value = null
      void load()
    },
    { immediate: true },
  )
  scope.dispose(() => {
    version++
  })
  const renderContent = () => {
    const language = locale.value
    return createElement(Editions, {
      selected: props.selected,
      result: result.value,
      busy: busy.value,
      error: failure.value ? errorMessage(failure.value) : '',
      load,
      retry: () => void load(attemptedPage.value),
      select: (release) => props.onSelect?.(release),
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default AlbumEditions
