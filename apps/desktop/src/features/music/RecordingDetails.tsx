import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type {
  MusicAlbum,
  MusicArtist,
  MusicRecording,
  MusicRecordingReleasePage,
  MusicRelease,
} from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { RecordingView } from './RecordingView'

const RecordingDetails = component<
  { recording: MusicRecording } & { onClose?: (...args: []) => unknown } & {
    onEdition?: (...args: [context: { album: MusicAlbum; release: MusicRelease }]) => unknown
  } & { onArtist?: (...args: [artist: MusicArtist]) => unknown } & { onAcquire?: (...args: []) => unknown } & {
    onSubscribe?: (...args: []) => unknown
  }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const detail = observableState(props.recording)
  const detailBusy = observableState(false)
  const detailFailure = observableState<unknown>(null)
  const releases = observableState<MusicRecordingReleasePage | null>(null)
  const releasesBusy = observableState(false)
  const releasesFailure = observableState<unknown>(null)
  const attemptedPage = observableState(1)
  let detailVersion = 0,
    releasesVersion = 0
  const duration = derived(() => {
    const seconds = detail.value.length_seconds
    return seconds == null ? t('musicUnknown') : `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
  })

  async function loadDetail() {
    const current = ++detailVersion
    detailBusy.value = true
    detailFailure.value = null
    try {
      const response = await api({ type: 'music_recording', args: { id: props.recording.id } })
      if (current === detailVersion) detail.value = response
    } catch (reason) {
      if (current === detailVersion) detailFailure.value = reason
    } finally {
      if (current === detailVersion) detailBusy.value = false
    }
  }
  async function loadReleases(page = 1) {
    const current = ++releasesVersion
    attemptedPage.value = page
    releasesBusy.value = true
    releasesFailure.value = null
    try {
      const response = await api({ type: 'music_recording_releases', args: { id: props.recording.id, page } })
      if (current === releasesVersion) releases.value = response
    } catch (reason) {
      if (current === releasesVersion) releasesFailure.value = reason
    } finally {
      if (current === releasesVersion) releasesBusy.value = false
    }
  }
  function openArtist(id: string | null, name: string) {
    if (!id) return
    props.onArtist?.({ id, name, sort_name: name, country: null, disambiguation: null, image: null })
  }
  scope.mount(() => {
    void loadDetail()
    void loadReleases()
  })
  scope.dispose(() => {
    detailVersion++
    releasesVersion++
  })

  const renderContent = () => {
    const language = locale.value
    return createElement(RecordingView, {
      detail: detail.value,
      duration: duration.value,
      loading: detailBusy.value,
      error: detailFailure.value ? errorMessage(detailFailure.value) : '',
      releases: releases.value,
      releasesLoading: releasesBusy.value,
      releasesError: releasesFailure.value ? errorMessage(releasesFailure.value) : '',
      close: () => props.onClose?.(),
      artist: openArtist,
      edition: (edition) => props.onEdition?.(edition),
      retry: loadDetail,
      retryReleases: () => void loadReleases(attemptedPage.value),
      changePage: loadReleases,
      acquire: () => props.onAcquire?.(),
      subscribe: () => props.onSubscribe?.(),
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default RecordingDetails
