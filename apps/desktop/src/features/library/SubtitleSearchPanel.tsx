import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  LibraryItem,
  LibrarySubtitleSource,
  RemoteLibraryFile,
  Site,
  SubtitleResult,
} from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { SubtitleSearchView } from './SubtitleSearchView'
import { saveSubtitle } from './subtitleDownload'

const SubtitleSearchPanel = component<
  { configured: boolean; language: string; sites?: Site[]; libraryItem?: LibraryItem | RemoteLibraryFile } & {
    onSettings?: (...args: []) => unknown
  }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  function initialQuery(item?: LibraryItem | RemoteLibraryFile, titleOverride?: string) {
    if (!item) return ''
    const { media, recognition } = item
    if (!media) return recognition?.title ?? ''
    const title = titleOverride ?? media.title
    if (media.kind !== 'tv' || media.episode_group || !recognition || recognition.season_conflict) return title
    const episode = recognition.episodes.length === 1 ? recognition.episodes[0] : undefined
    const season = recognition.season ?? (recognition.episodes.length ? 1 : null)
    if (season == null) return title
    const seasonNumber = String(season).padStart(2, '0')
    if (episode == null) return `${title} S${seasonNumber}`
    return `${title} S${seasonNumber}E${String(episode).padStart(2, '0')}`
  }

  function openSubtitlesQuery(text: string) {
    const item = props.libraryItem
    const imdb = item?.media?.imdb_id
    if (!imdb || !/^tt\d{7,12}$/.test(imdb) || text !== initialQuery(item).trim()) return text
    const identified = initialQuery(item, imdb)
    return item?.media?.kind === 'tv' && identified === imdb ? text : identified
  }

  const query = observableState(initialQuery(props.libraryItem))
  const language = observableState(props.language)
  const page = observableState(1)
  const results = observableState<SubtitleResult[]>([])
  const searched = observableState('')
  const downloaded = observableState('')
  const busy = observableState<number | null>(null)
  const failure = observableState<unknown>(null)
  const failureText = derived(() => (failure.value ? errorMessage(failure.value) : ''))
  const mtorrentSites = derived(() =>
    (props.sites ?? []).filter(
      ({ config, credential_saved }) => config.kind === 'mtorrent' && config.enabled && credential_saved,
    ),
  )
  const source = observableState('')
  const site = derived(() => mtorrentSites.value.find(({ config }) => config.id === source.value))
  const canSearch = derived(() => !!site.value || (source.value === '' && props.configured))
  const pageSize = derived(() => (site.value ? 20 : 50))
  let generation = 0

  scope.watch(
    mtorrentSites,
    (sites) => {
      if ((!source.value && !props.configured) || (source.value && !site.value)) {
        source.value = sites[0]?.config.id ?? ''
      }
    },
    { immediate: true },
  )

  scope.watch([source, () => site.value?.revision], () => {
    generation++
    busy.value = null
    results.value = []
    searched.value = ''
    downloaded.value = ''
    failure.value = null
    page.value = 1
  })

  scope.watch(
    () => props.language,
    (value) => {
      if (!language.value) language.value = value
    },
  )

  async function search(target = page.value) {
    const text = query.value.trim()
    if (!canSearch.value || !text || busy.value !== null) return
    const request = ++generation
    busy.value = 0
    failure.value = null
    downloaded.value = ''
    try {
      const selected = site.value
      const response = selected
        ? await api({
            type: 'search_site_subtitles',
            args: { site_id: selected.config.id, revision: selected.revision, query: text, page: target },
          })
        : await api({
            type: 'search_subtitles',
            args: {
              query: openSubtitlesQuery(text),
              language: language.value.trim() || null,
              page: target,
            },
          })
      if (request !== generation) return
      results.value = response
      page.value = target
      searched.value = text
    } catch (reason) {
      if (request === generation) failure.value = reason
    } finally {
      if (request === generation) busy.value = null
    }
  }

  async function download(item: SubtitleResult) {
    if (busy.value !== null) return
    const request = ++generation
    busy.value = item.file_id
    failure.value = null
    downloaded.value = ''
    try {
      const selected = site.value
      if (props.libraryItem) {
        const source: LibrarySubtitleSource = selected
          ? {
              provider: 'site',
              site_id: selected.config.id,
              revision: selected.revision,
              file_id: item.file_id,
              file_name: item.file_name,
            }
          : { provider: 'open_subtitles', file_id: item.file_id }
        const language = /^[a-z\d-]{1,16}$/i.test(item.language) ? item.language : null
        const saved =
          'file' in props.libraryItem
            ? await api({
                type: 'save_remote_library_subtitle',
                args: { file: props.libraryItem.file, source, language },
              })
            : await api({ type: 'save_library_subtitle', args: { item_id: props.libraryItem.id, source, language } })
        if (request === generation) downloaded.value = saved.split(/[\\/]/).pop() ?? saved
        return
      }
      const response = selected
        ? await api({
            type: 'download_site_subtitle',
            args: {
              site_id: selected.config.id,
              revision: selected.revision,
              file_id: item.file_id,
              file_name: item.file_name,
            },
          })
        : await api({ type: 'download_subtitle', args: { file_id: item.file_id } })
      if (request !== generation) return
      saveSubtitle(response)
      downloaded.value = response.file_name
    } catch (reason) {
      if (request === generation) failure.value = reason
    } finally {
      if (request === generation) busy.value = null
    }
  }

  const renderContent = () => {
    const uiLanguage = locale.value
    return createElement(SubtitleSearchView, {
      inLibrary: !!props.libraryItem,
      desktop,
      configured: props.configured,
      canSearch: canSearch.value,
      providers: mtorrentSites.value.map(({ config }) => ({ id: config.id, name: config.name })),
      provider: source.value,
      language: language.value,
      site: !!site.value,
      query: query.value,
      applied: searched.value,
      downloaded: downloaded.value,
      results: results.value,
      error: failureText.value,
      busy: busy.value,
      page: page.value,
      pageSize: pageSize.value,
      setProvider: (value) => {
        source.value = value
      },
      setQuery: (value) => {
        query.value = value
      },
      setLanguage: (value) => {
        language.value = value
      },
      settings: () => props.onSettings?.(),
      search,
      download,
      t: (key, params = {}) => t(key, params, { locale: uiLanguage }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default SubtitleSearchPanel
