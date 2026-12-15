import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { MusicAlbum, MusicArtist, MusicRecording, MusicRecordingPage, MusicRelease } from '@/shared/api/generated'
import { component, desktopStrings, state as observableState } from '@/shared/controller'
import RecordingDetails from './RecordingDetails'
import { RecordingSearch } from './RecordingSearch'

const MusicRecordings = component<
  { active: boolean; revision: number } & {
    onEdition?: (...args: [context: { album: MusicAlbum; release: MusicRelease }]) => unknown
  } & { onArtist?: (...args: [artist: MusicArtist]) => unknown } & {
    onAcquire?: (...args: [recording: MusicRecording | null]) => unknown
  } & { onSubscribe?: (...args: [recording: MusicRecording]) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const query = observableState('')
  const result = observableState<MusicRecordingPage | null>(null)
  const appliedQuery = observableState('')
  const attempted = observableState({ query: '', page: 1 })
  const busy = observableState(false)
  const failure = observableState<unknown>(null)
  const selected = observableState<MusicRecording | null>(null)
  let version = 0

  async function load(searchQuery: string, page = 1) {
    if (!desktop || !searchQuery.trim()) return
    const current = ++version
    attempted.value = { query: searchQuery, page }
    busy.value = true
    failure.value = null
    try {
      const response = await api({ type: 'music_recordings', args: { query: searchQuery, page } })
      if (current !== version) return
      result.value = response
      appliedQuery.value = searchQuery
    } catch (reason) {
      if (current === version) failure.value = reason
    } finally {
      if (current === version) busy.value = false
    }
  }
  function openEdition(context: { album: MusicAlbum; release: MusicRelease }) {
    selected.value = null
    props.onEdition?.(context)
  }
  function openArtist(artist: MusicArtist) {
    selected.value = null
    props.onArtist?.(artist)
  }
  function acquireRecording() {
    if (!selected.value) return
    const recording = selected.value
    selected.value = null
    props.onAcquire?.(recording)
  }
  function subscribeRecording() {
    if (!selected.value) return
    const recording = selected.value
    selected.value = null
    props.onSubscribe?.(recording)
  }
  scope.watch(
    () => props.active,
    (active) => {
      if (!active) {
        selected.value = null
        version++
        busy.value = false
      }
    },
  )
  scope.watch(
    () => props.revision,
    () => {
      const request = busy.value ? attempted.value : { query: appliedQuery.value, page: result.value?.page ?? 1 }
      selected.value = null
      version++
      if (props.active && request.query) void load(request.query, request.page)
      else busy.value = false
    },
  )
  scope.dispose(() => {
    version++
  })
  const renderContent = () => {
    const language = locale.value
    return createElement(RecordingSearch, {
      query: query.value,
      appliedQuery: appliedQuery.value,
      result: result.value,
      busy: busy.value,
      desktop,
      error: failure.value ? errorMessage(failure.value) : '',
      edit: (value) => {
        query.value = value
      },
      search: () => void load(query.value.trim()),
      retry: () => void load(attempted.value.query, attempted.value.page),
      changePage: (page) => void load(appliedQuery.value, page),
      open: (recording) => {
        selected.value = recording
      },
      history: () => props.onAcquire?.(null),
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    const renderedSelected = selected.value
    return (
      <div>
        <div className={'shell-component'}>{renderContent()}</div>
        {renderedSelected ? (
          <RecordingDetails
            key={renderedSelected.id}
            recording={renderedSelected}
            onClose={() => {
              selected.value = null
            }}
            onEdition={openEdition}
            onArtist={openArtist}
            onAcquire={acquireRecording}
            onSubscribe={subscribeRecording}
          />
        ) : null}
      </div>
    )
  }
})
export default MusicRecordings
