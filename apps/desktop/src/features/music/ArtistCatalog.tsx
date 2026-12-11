import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { MusicAlbum, MusicAlbumType, MusicArtistAlbumPage } from '@/shared/api/generated'
import { component, desktopStrings, state as observableState } from '@/shared/controller'
import { ArtistReleases } from './ArtistReleases'

const ArtistCatalog = component<
  { artistId: string; pending?: boolean } & { onAlbum?: (...args: [album: MusicAlbum]) => unknown } & {
    onSubscribe?: (...args: [albums: MusicAlbum[]]) => unknown
  }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const selectedType = observableState<MusicAlbumType>('all')
  const result = observableState<MusicArtistAlbumPage | null>(null)
  const busy = observableState(false)
  const failure = observableState<unknown>(null)
  const attempted = observableState<{ page: number; albumType: MusicAlbumType | null }>({ page: 1, albumType: null })
  const selected = observableState<Map<string, MusicAlbum>>(new Map())
  let version = 0

  function toggle(album: MusicAlbum, checked: boolean) {
    if (busy.value || props.pending) return
    const next = new Map(selected.value)
    if (!checked) next.delete(album.id)
    else if (next.size < 50) next.set(album.id, album)
    selected.value = next
  }

  async function load(page: number, albumType: MusicAlbumType | null) {
    if (props.pending) return
    const current = ++version
    attempted.value = { page, albumType }
    selectedType.value = albumType ?? 'all'
    busy.value = true
    failure.value = null
    try {
      const response = await api({
        type: 'music_artist_albums',
        args: { id: props.artistId, page, album_type: albumType },
      })
      if (current === version) result.value = response
    } catch (reason) {
      if (current === version) failure.value = reason
    } finally {
      if (current === version) busy.value = false
    }
  }
  scope.watch(
    () => props.artistId,
    () => {
      version++
      result.value = null
      busy.value = false
      failure.value = null
      selectedType.value = 'all'
      selected.value = new Map()
      void load(1, null)
    },
    { immediate: true },
  )
  scope.watch(
    () => props.pending,
    (pending) => {
      if (!pending && !result.value && !busy.value)
        void load(1, selectedType.value === 'all' ? null : selectedType.value)
    },
  )
  scope.dispose(() => {
    version++
  })
  const renderContent = () => {
    const language = locale.value
    return createElement(ArtistReleases, {
      result: result.value,
      type: selectedType.value,
      selected: selected.value,
      busy: busy.value,
      pending: props.pending,
      error: failure.value ? errorMessage(failure.value) : '',
      load,
      retry: () => void load(attempted.value.page, attempted.value.albumType),
      toggle,
      open: (album) => props.onAlbum?.(album),
      clear: () => {
        selected.value = new Map()
      },
      subscribe: () => props.onSubscribe?.([...selected.value.values()]),
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default ArtistCatalog
