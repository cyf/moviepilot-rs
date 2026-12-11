import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  MusicLyricsLookup,
  MusicLyricsPolicy,
  MusicLyricsQuery,
  MusicLyricsScrapeResult,
} from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { LyricsLookup } from './Lyrics'

const MusicLyricsPanel = component((scope) => {
  const { t, locale } = desktopStrings()
  const draft = observableState<MusicLyricsQuery>({
    title: '',
    artist: '',
    album: '',
    duration_seconds: null,
    isrc: '',
    version: '',
  })
  const audioPath = observableState('')
  const policy = observableState<MusicLyricsPolicy>('upgrade')
  const result = observableState<MusicLyricsLookup | null>(null)
  const scrapeResult = observableState<MusicLyricsScrapeResult | null>(null)
  const busy = observableState(false)
  const writing = observableState(false)
  const failure = observableState<unknown>(null)
  const failureText = derived(() => (failure.value ? errorMessage(failure.value) : ''))
  const query = (): MusicLyricsQuery => ({
    title: draft.value.title.trim(),
    artist: draft.value.artist.trim(),
    album: draft.value.album.trim(),
    duration_seconds: draft.value.duration_seconds,
    isrc: draft.value.isrc.trim(),
    version: draft.value.version.trim(),
  })

  async function lookup() {
    if (!desktop || busy.value || writing.value || !draft.value.title.trim() || !draft.value.artist.trim()) return
    busy.value = true
    failure.value = null
    result.value = null
    try {
      result.value = await api({
        type: 'lookup_music_lyrics',
        args: { query: query() },
      })
    } catch (reason) {
      failure.value = reason
    } finally {
      busy.value = false
    }
  }
  async function scrape() {
    if (busy.value || writing.value || !result.value?.lyrics || !audioPath.value.trim()) return
    if (!window.confirm(t('musicLyricsScrapeConfirm', { path: audioPath.value.trim() }))) return
    writing.value = true
    failure.value = null
    scrapeResult.value = null
    try {
      scrapeResult.value = await api({
        type: 'scrape_music_lyrics',
        args: {
          request: {
            audio_path: audioPath.value.trim(),
            query: query(),
            policy: policy.value,
          },
        },
      })
    } catch (reason) {
      failure.value = reason
    } finally {
      writing.value = false
    }
  }
  scope.watch(draft, () => {
    result.value = null
    scrapeResult.value = null
  })

  const renderContent = () => {
    const language = locale.value
    return createElement(LyricsLookup, {
      draft: draft.value,
      audioPath: audioPath.value,
      policy: policy.value,
      result: result.value,
      scrapeResult: scrapeResult.value,
      error: failureText.value,
      enabled: desktop,
      busy: busy.value,
      writing: writing.value,
      change: (patch) => {
        draft.value = { ...draft.value, ...patch }
      },
      changePath: (path) => {
        audioPath.value = path
      },
      changePolicy: (value) => {
        policy.value = value
      },
      lookup,
      save: scrape,
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default MusicLyricsPanel
