import { X } from 'lucide-react'
import { Fragment, createElement as h } from 'react'
import LibraryClassificationPanel from '@/features/library/LibraryClassificationPanel'
import LibraryMatchingPanel from '@/features/library/LibraryMatchingPanel'
import NfoImportPanel from '@/features/library/NfoImportPanel'
import RemoteLibraryPanel from '@/features/library/RemoteLibraryPanel'
import ScrapeBatchPanel from '@/features/library/ScrapeBatchPanel'
import ScrapeDialog from '@/features/library/ScrapeDialog'
import SubtitleSearchPanel from '@/features/library/SubtitleSearchPanel'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  Job,
  LibraryFile,
  LibraryInventory,
  LibraryItem,
  Media,
  RemoteLibraryFile,
  ScrapePlan,
  ScrapeResult,
  Site,
} from '@/shared/api/generated'
import {
  afterRender,
  component,
  derived,
  desktopStrings,
  elementRef,
  state as observableState,
} from '@/shared/controller'
import { joinClasses } from '@/shared/form-controls'
import { messageText, stateKeys, type TranslationKey } from '@/shared/i18n'
import { IdentifyFile } from './IdentifyFile'
import { type InventoryRow, type InventoryTab, LibraryInventoryView } from './LibraryInventory'

const LibraryPanel = component<
  {
    items: LibraryItem[]
    inventory: LibraryInventory
    jobs: Job[]
    plans: ScrapePlan[]
    history: ScrapeResult[]
    libraryPath: string
    serverConfigured: boolean
    subtitleLanguage: string
    subtitlesConfigured: boolean
    subtitleSites?: Site[]
  } & { onRefresh?: (...args: []) => unknown } & { onSettings?: (...args: []) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const tab = observableState<InventoryTab>('identified'),
    query = observableState(''),
    availability = observableState('all'),
    page = observableState(1)
  const busy = observableState(false),
    errorDetail = observableState<unknown>(null),
    notice = observableState<TranslationKey | null>(null)
  const error = derived(() => (errorDetail.value ? errorMessage(errorDetail.value) : ''))
  const selectedFile = observableState<LibraryFile | RemoteLibraryFile | null>(null),
    chosen = observableState<Media | null>(null),
    candidates = observableState<Media[]>([])
  const selectedPath = derived(() => {
    const file = selectedFile.value
    return file && ('file' in file ? file.file.path : file.path)
  })
  const remoteMatch = derived(() => selectedFile.value !== null && 'file' in selectedFile.value)
  const remoteLibrary = elementRef<import('./RemoteLibraryPanel').RemoteLibraryPanelHandle | null>(null)
  const searched = observableState(false)
  const mediaQuery = observableState(''),
    kind = observableState('movie'),
    season = observableState(1),
    episodesText = observableState('')
  const scrapeItem = observableState<LibraryItem | null>(null),
    resumePlan = observableState<ScrapePlan | null>(null)
  const subtitleItem = observableState<LibraryItem | RemoteLibraryFile>()
  const subtitleDialog = elementRef<HTMLDialogElement | null>(null)
  async function openSubtitleSearch(item: LibraryItem | RemoteLibraryFile) {
    subtitleItem.value = item
    await afterRender()
    subtitleDialog.value?.showModal()
  }
  const scanJobs = derived(() =>
    props.jobs.filter((j) => ['library_scan', 'scrape_preview', 'scrape'].includes(j.kind)).slice(0, 15),
  )
  const jobLabel = (kind: string) =>
    t(kind === 'library_scan' ? 'scanLibrary' : kind === 'scrape_preview' ? 'previewSidecars' : 'scrapeMetadata')
  const itemsById = derived(() => new Map(props.items.map((item) => [item.id, item])))
  const filesByItem = derived(
    () =>
      new Map(props.inventory.files.filter((file) => file.library_item_id).map((file) => [file.library_item_id, file])),
  )
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  const listed = derived(() => {
    const rows: InventoryRow[] =
      tab.value === 'identified'
        ? props.items.map((item) => ({
            id: item.id,
            path: item.path,
            title: item.media.title,
            item,
            file: filesByItem.value.get(item.id),
            availability: item.availability ?? 'unchecked',
          }))
        : props.inventory.files
            .filter(
              (file) => tab.value !== 'unidentified' || (file.availability === 'present' && !file.library_item_id),
            )
            .map((file) => {
              const item = file.library_item_id ? itemsById.value.get(file.library_item_id) : undefined
              return {
                id: file.id,
                path: file.path,
                title: item?.media.title ?? file.recognition.title,
                item,
                file,
                availability: file.availability,
              }
            })
    const text = query.value.toLocaleLowerCase()
    return rows.filter(
      (row) =>
        (availability.value === 'all' || row.availability === availability.value) &&
        `${row.title} ${row.path}`.toLocaleLowerCase().includes(text),
    )
  })
  const pages = derived(() => Math.max(1, Math.ceil(listed.value.length / 50)))
  const currentPage = derived(() => Math.min(page.value, pages.value))
  const visible = derived(() => listed.value.slice((currentPage.value - 1) * 50, currentPage.value * 50))
  scope.watch([tab, query, availability], () => {
    page.value = 1
  })
  scope.watch(kind, () => {
    chosen.value = null
    candidates.value = []
    searched.value = false
  })
  async function task(fn: () => Promise<unknown>) {
    if (busy.value) return
    busy.value = true
    errorDetail.value = null
    notice.value = null
    try {
      await fn()
    } catch (e) {
      errorDetail.value = e
    } finally {
      busy.value = false
    }
  }
  async function scan() {
    await task(async () => {
      await api({ type: 'scan_library' })
      props.onRefresh?.()
    })
  }
  async function refreshServer() {
    await task(async () => {
      await api({ type: 'refresh_library' })
      notice.value = 'connectionSuccess'
    })
  }
  function identify(file: LibraryFile | RemoteLibraryFile, item?: LibraryItem) {
    selectedFile.value = file
    chosen.value = null
    candidates.value = []
    searched.value = false
    errorDetail.value = null
    notice.value = null
    const recognition = item?.recognition ?? file.recognition
    const media = 'file' in file ? file.media : item?.media
    kind.value = media?.kind ?? (recognition.season !== null ? 'tv' : 'movie')
    season.value = recognition.season ?? 1
    episodesText.value = recognition.episodes.join(',')
    mediaQuery.value = media?.title ?? `${recognition.title} ${recognition.year ?? ''}`.trim()
  }
  function closeDialog() {
    selectedFile.value = null
  }
  async function findMedia() {
    await task(async () => {
      chosen.value = null
      candidates.value = []
      searched.value = false
      candidates.value = await api({
        type: 'discover',
        args: { query: mediaQuery.value.trim(), kind: kind.value, provider: 'tmdb' },
      })
      searched.value = true
    })
  }
  async function confirmMatch() {
    const media = chosen.value
    const file = selectedFile.value
    if (!media || !file || media.kind !== kind.value) return
    if ('file' in file) {
      await task(async () => {
        const updated = await api({ type: 'identify_remote_library_file', args: { file: file.file, media } })
        remoteLibrary.value?.applyIdentification(updated)
        closeDialog()
      })
      return
    }
    const episodes = kind.value === 'tv' ? episodesText.value.split(',').map((s) => Number(s.trim())) : []
    if (
      kind.value === 'tv' &&
      (!/^\s*\d+(\s*,\s*\d+)*\s*$/.test(episodesText.value) ||
        !Number.isInteger(season.value) ||
        season.value < 0 ||
        season.value > 99 ||
        episodes.length > 500 ||
        episodes.some((n) => n < 1 || n > 999))
    ) {
      errorDetail.value = { code: 'library_episodes', message: '' }
      return
    }
    await task(async () => {
      await api({
        type: 'identify_library_file',
        args: {
          file_id: file.id,
          media_id: media.id,
          kind: kind.value,
          season: kind.value === 'tv' ? season.value : null,
          episodes,
        },
      })
      closeDialog()
      notice.value = 'libraryMatched'
      props.onRefresh?.()
    })
  }
  async function cancelScan(id: string) {
    try {
      await api({ type: 'cancel_job', args: { id } })
    } catch (e) {
      errorDetail.value = e
    }
  }
  async function discardPlan(plan: ScrapePlan) {
    if (window.confirm(t('discardScrapePrompt')))
      await task(async () => {
        await api({ type: 'discard_scrape_plan', args: { plan_id: plan.id } })
        props.onRefresh?.()
      })
  }
  const renderContent = () => {
    const language = locale.value
    const inventory = h(LibraryInventoryView, {
      busy: busy.value,
      available: desktop,
      libraryPath: props.libraryPath,
      serverConfigured: props.serverConfigured,
      subtitlesConfigured:
        props.subtitlesConfigured ||
        !!props.subtitleSites?.some(
          ({ config, credential_saved }) => config.kind === 'mtorrent' && config.enabled && credential_saved,
        ),
      scanReport: props.inventory.last_scan,
      tab: tab.value,
      query: query.value,
      availability: availability.value,
      rows: visible.value,
      page: currentPage.value,
      pages: pages.value,
      error: selectedFile.value ? '' : error.value,
      notice: notice.value ? t(notice.value, {}, { locale: language }) : '',
      date,
      commands: {
        scan,
        refresh: refreshServer,
        settings: () => props.onSettings?.(),
        selectTab: (value) => {
          tab.value = value
        },
        filter: (value) => {
          query.value = value
        },
        setAvailability: (value) => {
          availability.value = value
        },
        setPage: (value) => {
          page.value = value
        },
        identify,
        scrape: (item) => {
          scrapeItem.value = item
        },
        subtitles: openSubtitleSearch,
      },
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
    const identification =
      selectedFile.value &&
      h(IdentifyFile, {
        path: selectedPath.value ?? '',
        query: mediaQuery.value,
        kind: kind.value,
        season: season.value,
        episodes: episodesText.value,
        remote: remoteMatch.value,
        busy: busy.value,
        searched: searched.value,
        candidates: candidates.value,
        selected: chosen.value?.id,
        error: error.value,
        setQuery: (value) => {
          mediaQuery.value = value
        },
        setKind: (value) => {
          kind.value = value
        },
        setSeason: (value) => {
          season.value = value
        },
        setEpisodes: (value) => {
          episodesText.value = value
        },
        search: findMedia,
        choose: (media) => {
          chosen.value = media
        },
        confirm: confirmMatch,
        close: closeDialog,
        t: (key) => t(key, {}, { locale: language }),
      })
    return h(Fragment, null, inventory, identification)
  }
  return () => {
    const renderedSubtitlesConfigured = props.subtitlesConfigured
    const renderedSubtitleLanguage = props.subtitleLanguage
    const renderedSubtitleSites = props.subtitleSites
    const renderedInventory = props.inventory
    const renderedJobs = props.jobs
    const renderedItems = props.items
    const renderedPlans = props.plans
    const renderedBusy = busy.value
    const renderedScanJobs = scanJobs.value
    const renderedHistory = props.history
    const renderedScrapeItem = scrapeItem.value
    const renderedResumePlan = resumePlan.value
    const renderedSubtitleItem = subtitleItem.value
    const renderedSubtitleDialog = subtitleDialog.value
    return (
      <>
        <div>{renderContent()}</div>
        <section className="library-tools" aria-labelledby="library-tools-title">
          <h2 id="library-tools-title">{t('libraryTools')}</h2>
          <div className="library-tool-list">
            <SubtitleSearchPanel
              configured={renderedSubtitlesConfigured}
              language={renderedSubtitleLanguage}
              sites={renderedSubtitleSites}
              onSettings={() => {
                props.onSettings?.()
              }}
            />
            <LibraryMatchingPanel
              files={renderedInventory.files}
              jobs={renderedJobs}
              onRefresh={() => {
                props.onRefresh?.()
              }}
            />
            <LibraryClassificationPanel
              items={renderedItems}
              jobs={renderedJobs}
              onRefresh={() => {
                props.onRefresh?.()
              }}
            />
            <NfoImportPanel
              files={renderedInventory.files}
              jobs={renderedJobs}
              onRefresh={() => {
                props.onRefresh?.()
              }}
            />
            <ScrapeBatchPanel
              items={renderedItems}
              jobs={renderedJobs}
              onRefresh={() => {
                props.onRefresh?.()
              }}
            />
            <RemoteLibraryPanel
              ref={remoteLibrary.attach}
              jobs={renderedJobs}
              onIdentify={identify}
              onSubtitles={openSubtitleSearch}
            />
          </div>
        </section>
        {renderedPlans.length ? (
          <section className={'panel history-panel'}>
            <div className={'section-heading'}>
              <h2>{t('pendingScrapes')}</h2>
            </div>
            {renderedPlans.map((pending) => (
              <div key={pending.id} className={'activity-row'}>
                <div className={'job-detail'}>
                  <strong>{pending.media.title}</strong>
                  <small className={'file-path'}>{pending.source}</small>
                </div>
                <button
                  type={'button'}
                  disabled={renderedBusy}
                  onClick={() => {
                    resumePlan.value = pending
                  }}
                  className={'button secondary small-button'}
                >
                  {t('resumeScrape')}
                </button>
                <button
                  type={'button'}
                  disabled={renderedBusy}
                  aria-label={t('discardScrape')}
                  onClick={() => {
                    discardPlan(pending)
                  }}
                  className={'icon-button'}
                >
                  <X size={16} />
                </button>
              </div>
            ))}
          </section>
        ) : null}
        {renderedScanJobs.length ? (
          <section className={'panel history-panel'}>
            <div className={'section-heading'}>
              <h2>{t('jobHistory')}</h2>
            </div>
            {renderedScanJobs.map((job) => (
              <div key={job.id} className={'activity-row'}>
                <div className={'job-detail'}>
                  <strong>
                    {jobLabel(job.kind)}
                    {' · '}
                    {job.title}
                  </strong>
                  <small>
                    {messageText(job.detail, job.localized_detail)}
                    {' · '}
                    {date(job.created_at)}
                  </small>
                </div>
                <span className={joinClasses(['badge', job.state])}>
                  {stateKeys[job.state] ? t(stateKeys[job.state]) : job.state}
                </span>
                {job.state === 'running' ? (
                  <button
                    type={'button'}
                    aria-label={t('cancelJob')}
                    onClick={() => {
                      cancelScan(job.id)
                    }}
                    className={'icon-button'}
                  >
                    <X size={16} />
                  </button>
                ) : null}
              </div>
            ))}
          </section>
        ) : null}
        {renderedHistory.length ? (
          <section className={'panel history-panel'}>
            <div className={'section-heading'}>
              <h2>{t('scrapeHistory')}</h2>
            </div>
            {renderedHistory.slice(0, 10).map((entry) => (
              <details key={entry.id} className={'scrape-history'}>
                <summary>
                  {t('scrapeResult', { created: entry.created.length, preserved: entry.preserved.length })}
                  {' · '}
                  {date(entry.completed_at)}
                </summary>
                {[...entry.created, ...entry.preserved].map((path) => (
                  <p key={path} className={'file-path'}>
                    {path}
                  </p>
                ))}
              </details>
            ))}
          </section>
        ) : null}
        <ScrapeDialog
          item={renderedScrapeItem}
          plan={renderedResumePlan}
          jobs={renderedJobs}
          onClose={() => {
            scrapeItem.value = null
            resumePlan.value = null
          }}
          onRefresh={() => {
            props.onRefresh?.()
          }}
        />
        {renderedSubtitleItem ? (
          <dialog
            ref={subtitleDialog.attach}
            aria-labelledby={'library-subtitle-title'}
            onClose={() => {
              subtitleItem.value = undefined
            }}
            className={'modal library-dialog'}
          >
            <button
              type={'button'}
              aria-label={t('close')}
              onClick={() => {
                renderedSubtitleDialog?.close()
              }}
              className={'icon-button modal-close'}
            >
              <X size={19} />
            </button>
            <h2 id={'library-subtitle-title'}>{t('subtitleSearchTitle')}</h2>
            <p className={'file-path'}>
              {'file' in renderedSubtitleItem ? renderedSubtitleItem.file.path : renderedSubtitleItem.path}
            </p>
            <SubtitleSearchPanel
              configured={renderedSubtitlesConfigured}
              language={renderedSubtitleLanguage}
              sites={renderedSubtitleSites}
              libraryItem={renderedSubtitleItem}
              onSettings={() => {
                props.onSettings?.()
              }}
            />
          </dialog>
        ) : null}
      </>
    )
  }
})
export default LibraryPanel
