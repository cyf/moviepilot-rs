import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { ArrowRight, Check, LoaderCircle, Monitor, Music2, Plus, Trash2, X } from 'lucide-react'
import { createElement } from 'react'
import { animatePage } from '@/app/motion'
import { allPages, isSettingsPage, type Page, readSidebarCollapsed, rememberSidebarCollapsed } from '@/app/navigation'
import { OverviewWorkspace } from '@/app/OverviewWorkspace'
import { PageHeader } from '@/app/PageHeader'
import { WorkspaceSidebar, WorkspaceToolbar } from '@/app/WorkspaceNavigation'
import { useWindowChrome } from '@/app/window-chrome'
import AssistantPanel from '@/features/assistant/AssistantPanel'
import ModelSettings from '@/features/assistant/ModelSettings'
import DatabaseBackupPanel from '@/features/backups/DatabaseBackupPanel'
import ClassificationPanel from '@/features/classification/ClassificationPanel'
import DiscoveryPanel from '@/features/discovery/DiscoveryPanel'
import MediaDetailPanel from '@/features/discovery/MediaDetailPanel'
import BatchRemovalDialog from '@/features/downloads/BatchRemovalDialog'
import {
  connectionDirectory,
  connections,
  effectiveDownloader,
  loadConnections,
} from '@/features/downloads/connections'
import DownloadDirectory from '@/features/downloads/DownloadDirectory'
import DownloaderConnectionsPanel from '@/features/downloads/DownloaderConnectionsPanel'
import DownloaderSelector from '@/features/downloads/DownloaderSelector'
import DownloaderSettings from '@/features/downloads/DownloaderSettings'
import DownloadHistoryPanel from '@/features/downloads/DownloadHistoryPanel'
import DownloadLinkPanel from '@/features/downloads/DownloadLinkPanel'
import type { QueueView } from '@/features/downloads/DownloadQueue'
import DownloadRemovalPanel from '@/features/downloads/DownloadRemovalPanel'
import DownloadReviewPanel from '@/features/downloads/DownloadReviewPanel'
import PostProcessingPanel from '@/features/downloads/PostProcessingPanel'
import QueuePanel from '@/features/downloads/QueuePanel'
import TorrentFilesDialog from '@/features/downloads/TorrentFilesDialog'
import TorrentSettingsPanel from '@/features/downloads/TorrentSettingsPanel'
import ReleaseRulesPanel from '@/features/filters/ReleaseRulesPanel'
import IntakePanel from '@/features/intake/IntakePanel'
import LibraryPanel from '@/features/library/LibraryPanel'
import MediaServerCallbacksPanel from '@/features/library/MediaServerCallbacksPanel'
import MediaServerConnectionsPanel from '@/features/library/MediaServerConnectionsPanel'
import OrganizationHistoryPanel from '@/features/library/OrganizationHistoryPanel'
import ScanPaths from '@/features/library/ScanPaths'
import ServerLibraryPanel from '@/features/library/ServerLibraryPanel'
import { loadMediaServers, mediaServers } from '@/features/library/server-connections'
import Accounts from '@/features/mcp/Accounts'
import McpClientsSettings from '@/features/mcp/McpClientsSettings'
import McpSettings from '@/features/mcp/McpSettings'
import MusicPanel from '@/features/music/MusicPanel'
import MusicProcessingPanel from '@/features/music/MusicProcessingPanel'
import MusicProcessingSettings from '@/features/music/MusicProcessingSettings'
import { Notifications } from '@/features/notifications/Notifications'
import NamingPanel from '@/features/organization/NamingPanel'
import OrganizeDownloadPanel from '@/features/organization/OrganizeDownloadPanel'
import PluginsPanel from '@/features/plugins/PluginsPanel'
import RecognitionWords from '@/features/recognition/RecognitionWords'
import type { QueryMode, SearchQueryView } from '@/features/search/ResourceQuery'
import { ResourceWorkspace } from '@/features/search/ResourceWorkspace'
import { AppearanceFields } from '@/features/settings/AppearanceFields'
import { AutomationFields } from '@/features/settings/AutomationFields'
import { ConnectionMenu } from '@/features/settings/ConnectionMenu'
import { MemoryCache, SaveSettings } from '@/features/settings/SettingsControls'
import SitesPanel from '@/features/sites/SitesPanel'
import StoragePanel from '@/features/storage/StoragePanel'
import SubscriptionEditorPanel from '@/features/subscriptions/SubscriptionEditorPanel'
import SubscriptionsPanel from '@/features/subscriptions/SubscriptionsPanel'
import WorkflowsPanel from '@/features/workflows/WorkflowsPanel'
import { api, currentServerGeneration, desktop, errorMessage } from '@/shared/api/client'
import type {
  Dashboard,
  Download,
  DownloadBatchControlResult,
  DownloadDestination,
  DownloadHistory,
  DownloadQueueAction,
  DownloadRemovalBatchPreview,
  EngineEvent,
  Job,
  LibraryInventory,
  LibraryItem,
  Media,
  MusicCatalogSource,
  Notification,
  OrganizationPlan,
  Release,
  ResourceQuery,
  ResourceSearchResult,
  RssFeed,
  ScrapePlan,
  ScrapeResult,
  Settings,
  Site,
  SiteSearchBudgetStatus,
  Subscription,
  SubscriptionAcquisition,
  SubscriptionProgress,
} from '@/shared/api/generated'
import { DEFAULT_NAMING, DEFAULT_POSTPROCESSING } from '@/shared/api/generated'
import {
  animateThemeChange,
  applyAppearance,
  normalizeAppearance,
  normalizeHue,
  readAppearance,
  rememberAppearance,
} from '@/shared/appearance'
import { fieldValue, forwardEvent, joinClasses, optionValue } from '@/shared/form-controls'
import { jobTitle, messageText, setLanguage, stateKeys, type TranslationKey } from '@/shared/i18n'
import { displayPath } from '@/shared/path'
import { ShellTheme } from './Shell'
import './App.css'
import {
  afterRender,
  component,
  derived,
  desktopStrings,
  elementRef,
  state as observableState,
} from '@/shared/controller'

const App = component<{
  initialSettings?: Settings
  server?: import('./Desktop').ServerSession
  switchServer?: () => void
}>((scope, props) => {
  const page = observableState<Page>('overview')
  const contentShell = elementRef<HTMLDivElement | null>(null)
  const pageHeading = elementRef<HTMLDivElement | null>(null)
  const pageContent = elementRef<HTMLElement | null>(null)
  const {
    available: nativeWindow,
    maximized: windowMaximized,
    busy: windowBusy,
    failed: windowFailed,
    minimize: minimizeWindow,
    close: closeWindow,
    toggleMaximize,
    drag: dragWindow,
    resize: resizeWindow,
  } = useWindowChrome(scope)
  const removalPanel = elementRef<
    import('@/features/downloads/DownloadRemovalPanel').DownloadRemovalPanelHandle | null
  >(null)
  const torrentSettingsPanel = elementRef<
    import('@/features/downloads/TorrentSettingsPanel').TorrentSettingsPanelHandle | null
  >(null)
  const torrentFilesDialog = elementRef<
    import('@/features/downloads/TorrentFilesDialog').TorrentFilesDialogHandle | null
  >(null)
  const initialSettings = props.initialSettings ?? {
    tmdb_url: 'https://api.themoviedb.org/3',
    metadata_provider: 'tmdb' as const,
    bangumi_url: 'https://api.bgm.tv',
    anilist_url: 'https://graphql.anilist.co',
    douban_url: 'https://frodo.douban.com/api/v2',
    douban_music_url: 'https://music.douban.com',
    tvdb_url: 'https://api4.thetvdb.com/v4',
    imdb_suggestion_url: 'https://v2.sg.media-imdb.com/suggestion/x',
    imdb_graphql_url: 'https://caching.graphql.imdb.com/',
    coverart_url: 'https://coverartarchive.org',
    listenbrainz_url: 'https://api.listenbrainz.org/1',
    lrclib_url: 'https://lrclib.net',
    amll_url: 'https://api.amll.dev',
    music_lyrics_to_simplified: false,
    music_lyrics_policy: 'upgrade',
    music_metadata_to_simplified: true,
    music_cue_enable: true,
    theaudiodb_url: 'https://www.theaudiodb.com/api/v1/json',
    music_catalog_sources: ['musicbrainz', 'theaudiodb', 'doubanmusic'] as MusicCatalogSource[],
    prowlarr_url: '',
    qbittorrent_url: '',
    qbittorrent_username: '',
    library_path: '',
    path_mappings: [],
    ...readAppearance(),
    media_server_url: '',
    media_server_kind: 'jellyfin',
    media_server_sync_enabled: false,
    naming: { ...DEFAULT_NAMING },
    postprocessing: { ...DEFAULT_POSTPROCESSING },
    plugin_python_path: '',
    memory_cache: true,
    library_watch_enabled: false,
    library_auto_import_nfo: false,
    library_auto_match_movies: false,
    library_auto_match_tv: false,
    subtitle_default_language: '',
    fanart_enable: true,
    fanart_lang: 'zh,en',
    fanart_url: 'https://webservice.fanart.tv/v3',
  }
  const settings = observableState<Settings>({
    musicbrainz_url: 'https://musicbrainz.org/ws/2',
    recognition_words: [],
    custom_release_groups: [],
    download_directory: null,
    subscription_search_interval_hours: 24,
    downloader_kind: 'qbittorrent',
    transmission_url: '',
    transmission_username: '',
    rtorrent_url: '',
    rtorrent_username: '',
    ...initialSettings,
    metadata_provider: initialSettings.metadata_provider ?? 'tmdb',
    bangumi_url: initialSettings.bangumi_url ?? 'https://api.bgm.tv',
    anilist_url: initialSettings.anilist_url ?? 'https://graphql.anilist.co',
    douban_url: initialSettings.douban_url ?? 'https://frodo.douban.com/api/v2',
    douban_music_url: initialSettings.douban_music_url ?? 'https://music.douban.com',
    tvdb_url: initialSettings.tvdb_url ?? 'https://api4.thetvdb.com/v4',
    imdb_suggestion_url: initialSettings.imdb_suggestion_url ?? 'https://v2.sg.media-imdb.com/suggestion/x',
    imdb_graphql_url: initialSettings.imdb_graphql_url ?? 'https://caching.graphql.imdb.com/',
    music_release_regions:
      'music_release_regions' in initialSettings ? (initialSettings.music_release_regions ?? 'CN,TW,HK') : 'CN,TW,HK',
    music_release_scripts:
      'music_release_scripts' in initialSettings
        ? (initialSettings.music_release_scripts ?? 'Hans,Hant,Latn')
        : 'Hans,Hant,Latn',
    coverart_url: initialSettings.coverart_url ?? 'https://coverartarchive.org',
    listenbrainz_url: initialSettings.listenbrainz_url ?? 'https://api.listenbrainz.org/1',
    lrclib_url: initialSettings.lrclib_url ?? 'https://lrclib.net',
    amll_url: initialSettings.amll_url ?? 'https://api.amll.dev',
    music_lyrics_to_simplified: initialSettings.music_lyrics_to_simplified ?? false,
    music_lyrics_policy: initialSettings.music_lyrics_policy ?? 'upgrade',
    music_metadata_to_simplified: initialSettings.music_metadata_to_simplified ?? true,
    music_cue_enable: initialSettings.music_cue_enable ?? true,
    theaudiodb_url: initialSettings.theaudiodb_url ?? 'https://www.theaudiodb.com/api/v1/json',
    music_catalog_sources: initialSettings.music_catalog_sources ?? ['musicbrainz', 'theaudiodb', 'doubanmusic'],
    naming: { ...DEFAULT_NAMING, ...initialSettings.naming },
    postprocessing: { ...DEFAULT_POSTPROCESSING, ...initialSettings.postprocessing },
    memory_cache: initialSettings.memory_cache ?? true,
    library_watch_enabled: initialSettings.library_watch_enabled ?? false,
    library_auto_import_nfo: initialSettings.library_auto_import_nfo ?? false,
    library_auto_match_movies: initialSettings.library_auto_match_movies ?? false,
    library_auto_match_tv: initialSettings.library_auto_match_tv ?? false,
    subtitle_default_language: initialSettings.subtitle_default_language ?? '',
    fanart_enable: initialSettings.fanart_enable ?? true,
    fanart_lang: initialSettings.fanart_lang ?? 'zh,en',
    fanart_url: initialSettings.fanart_url ?? 'https://webservice.fanart.tv/v3',
  })
  function clone<T>(value: T): T {
    return JSON.parse(JSON.stringify(value)) as T
  }
  const savedSettings = observableState<Settings>(clone(settings.value))
  const MUSIC_CATALOG_SOURCES = [
    'musicbrainz',
    'theaudiodb',
    'doubanmusic',
  ] as const satisfies readonly MusicCatalogSource[]
  type CatalogRow = { source: MusicCatalogSource; enabled: boolean }
  function catalogRowsFrom(saved: MusicCatalogSource[] | undefined): CatalogRow[] {
    if (!saved) return MUSIC_CATALOG_SOURCES.map((source) => ({ source, enabled: true }))
    if (saved.length === 0) return MUSIC_CATALOG_SOURCES.map((source) => ({ source, enabled: false }))
    const known = new Set<MusicCatalogSource>(MUSIC_CATALOG_SOURCES)
    const rows: CatalogRow[] = []
    const seen = new Set<MusicCatalogSource>()
    for (const source of saved) {
      if (!known.has(source) || seen.has(source)) continue
      seen.add(source)
      rows.push({ source, enabled: true })
    }
    for (const source of MUSIC_CATALOG_SOURCES) {
      if (!seen.has(source)) rows.push({ source, enabled: false })
    }
    return rows
  }
  const catalogRows = observableState(catalogRowsFrom(settings.value.music_catalog_sources))
  scope.watch(
    () => settings.value.music_catalog_sources,
    (saved) => {
      const enabled = catalogRows.value.filter((row) => row.enabled).map((row) => row.source)
      if (JSON.stringify(enabled) !== JSON.stringify(saved ?? [])) catalogRows.value = catalogRowsFrom(saved)
    },
  )
  function commitCatalogRows() {
    settings.value.music_catalog_sources = catalogRows.value.filter((row) => row.enabled).map((row) => row.source)
  }
  function setCatalogEnabled(index: number, enabled: boolean) {
    const row = catalogRows.value[index]
    if (!row) return
    row.enabled = enabled
    commitCatalogRows()
  }
  function moveCatalogRow(index: number, delta: number) {
    const next = index + delta
    const rows = catalogRows.value.slice()
    if (next < 0 || next >= rows.length) return
    const [row] = rows.splice(index, 1)
    if (!row) return
    rows.splice(next, 0, row)
    catalogRows.value = rows
    commitCatalogRows()
  }
  // Remote settings may briefly match an unsaved choice without accepting that draft.
  const memoryCacheEdited = observableState(false)
  const secrets = observableState<Record<string, string>>({
    tmdb_token: '',
    prowlarr_key: '',
    opensubtitles_key: '',
    fanart_api_key: '',
    theaudiodb_api_key: '',
    acoustid_api_key: '',
    qbittorrent_password: '',
    transmission_password: '',
    rtorrent_password: '',
    media_server_key: '',
    tvdb_token: '',
    http_proxy_password: '',
  })
  const secretStatus = observableState<Record<string, boolean | undefined>>({})
  const { t: translate, locale } = desktopStrings()
  const t = (key: TranslationKey, params: Record<string, string | number> = {}) => translate(key, params)
  function catalogSourceLabel(source: MusicCatalogSource) {
    if (source === 'theaudiodb') return t('musicSource_theaudiodb')
    if (source === 'doubanmusic') return t('musicSource_doubanmusic')
    return t('musicSource_musicbrainz')
  }
  const stateLabel = (state: string) => (stateKeys[state] ? t(stateKeys[state]) : state)
  const hue = observableState(
    normalizeHue((props.initialSettings as { hue?: number } | undefined)?.hue ?? readAppearance().hue),
  )
  const paletteOpen = observableState(false)
  const sidebarOpen = observableState(false)
  const sidebarCollapsed = observableState(readSidebarCollapsed())
  const appCenterOpen = observableState(false)
  const palettePanel = observableState<HTMLElement | null>(null)
  const toolbar = observableState<HTMLElement | null>(null)
  const chromeAppearance = derived(() => ({ ...normalizeAppearance(settings.value), hue: hue.value }))

  function toolbarControl(control: 'drawer' | 'sidebar' | 'apps' | 'hue') {
    return toolbar.value?.querySelector<HTMLButtonElement>(`[data-control="${control}"]`) ?? null
  }
  const appearanceField = elementRef<HTMLElement | null>(null)
  const appearanceFocus = observableState(false)
  const musicProcessingSettingsAnchor = elementRef<HTMLDivElement | null>(null)
  const appCenterPanel = observableState<HTMLElement | null>(null)
  const sidebar = observableState<HTMLElement | null>(null)
  const setToolbarRef = (element: HTMLElement | null) => {
    toolbar.value = element
  }
  const setAppsRef = (element: HTMLDivElement | null) => {
    appCenterPanel.value = element
  }
  const setPaletteRef = (element: HTMLElement | null) => {
    palettePanel.value = element
  }
  const setSidebarRef = (element: HTMLElement | null) => {
    sidebar.value = element
  }
  let compactNavigation: MediaQueryList | undefined
  let focusedNavigationControl: HTMLElement | null = null
  function closePopover(restoreFocus = false) {
    const trigger = paletteOpen.value ? toolbarControl('hue') : appCenterOpen.value ? toolbarControl('apps') : null
    paletteOpen.value = false
    appCenterOpen.value = false
    if (restoreFocus) trigger?.focus()
  }
  function togglePopover(kind: 'palette' | 'appCenter') {
    const open = kind === 'palette' ? !paletteOpen.value : !appCenterOpen.value
    closePopover()
    sidebarOpen.value = false
    if (kind === 'palette') paletteOpen.value = open
    else appCenterOpen.value = open
  }
  async function toggleNavigation() {
    closePopover()
    sidebarOpen.value = !sidebarOpen.value
    if (sidebarOpen.value) {
      await afterRender()
      sidebar.value?.querySelector<HTMLButtonElement>('.nav-item.active')?.focus()
    } else toolbarControl('drawer')?.focus()
  }
  function closeNavigation() {
    sidebarOpen.value = false
    toolbarControl('drawer')?.focus()
  }
  async function onNavigationLayoutChange(event: MediaQueryListEvent) {
    // A browser can blur a control as soon as the media query hides it, before
    // delivering this event. Retain its focus destination across that layout.
    const focused = document.activeElement === document.body ? focusedNavigationControl : document.activeElement
    const focusHidden = event.matches
      ? sidebar.value?.contains(focused) || focused === toolbarControl('sidebar')
      : focused === toolbarControl('drawer')
    // Desktop always exposes the sidebar. Returning to a narrow window starts
    // with a closed drawer, with keyboard focus on a control that remains visible.
    sidebarOpen.value = false
    if (!focusHidden) return
    await afterRender()
    if (event.matches) toolbarControl('drawer')?.focus()
    else sidebar.value?.querySelector<HTMLButtonElement>('.nav-item.active')?.focus()
  }
  function dismissPanelsOutside(event: Event) {
    if (!(event.target instanceof Node)) return
    if (event.type === 'focusin' && event.target instanceof HTMLElement && event.target !== document.body)
      focusedNavigationControl =
        sidebar.value?.contains(event.target) ||
        toolbarControl('drawer')?.contains(event.target) ||
        toolbarControl('sidebar')?.contains(event.target)
          ? event.target
          : null
    else if (
      event.type === 'pointerdown' &&
      !sidebar.value?.contains(event.target) &&
      !toolbarControl('drawer')?.contains(event.target)
    )
      focusedNavigationControl = null
    // Keyboard users can leave the navigation drawer naturally. Dismiss its
    // scrim before focus reaches the page or another topbar control.
    if (
      event.type === 'focusin' &&
      sidebarOpen.value &&
      !sidebar.value?.contains(event.target) &&
      !toolbarControl('drawer')?.contains(event.target)
    )
      sidebarOpen.value = false
    const panel = paletteOpen.value ? palettePanel.value : appCenterOpen.value ? appCenterPanel.value : null
    const trigger = paletteOpen.value ? toolbarControl('hue') : appCenterOpen.value ? toolbarControl('apps') : null
    if (panel && !panel.contains(event.target) && !trigger?.contains(event.target)) closePopover()
  }
  function toggleTheme() {
    const order = ['light', 'dark', 'system'] as const
    const next = order[(order.indexOf(settings.value.theme as (typeof order)[number]) + 1) % order.length]
    animateThemeChange(() => {
      settings.value.theme = next
    })
  }
  function setHue(value: number) {
    animateThemeChange(() => {
      hue.value = normalizeHue(value)
    })
  }
  async function openAppearanceSettings() {
    go('settingsAppearance')
    appearanceFocus.value = true
    await afterRender()
    const slider = appearanceField.value?.querySelector<HTMLInputElement>('input[type="range"]')
    slider?.focus({ preventScroll: true })
    appearanceField.value?.scrollIntoView({ block: 'center' })
  }
  async function openMusicProcessingSettings() {
    go('settingsAutomation')
    await afterRender()
    musicProcessingSettingsAnchor.value?.focus({ preventScroll: true })
    musicProcessingSettingsAnchor.value?.scrollIntoView({ block: 'start' })
  }
  const subtitles: Partial<Record<Page, TranslationKey>> = {
    assistant: 'assistantSubtitle',
    search: 'searchSubtitle',
    sites: 'sitesSubtitle',
    downloads: 'downloadsSubtitle',
    intake: 'intakeHint',
  }
  const dashboard = observableState<Dashboard>({ subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] })
  const overviewRevision = observableState(0)
  const playbackUser = observableState('')
  const playbackUserDraft = observableState('')
  const sites = observableState<Site[]>([]),
    siteSearchBudgets = observableState<SiteSearchBudgetStatus[]>([]),
    resourceReport = observableState<ResourceSearchResult | null>(null),
    resourceAttempt = observableState(''),
    resourceApplied = observableState('')
  const releases = observableState<Release[]>([]),
    downloads = observableState<Download[]>([]),
    selectedDownloads = observableState(new Set<string>()),
    downloadBatchResult = observableState<DownloadBatchControlResult | null>(null),
    removalBatch = observableState<DownloadRemovalBatchPreview | null>(null),
    removalBatchError = observableState<unknown>(null),
    subscriptions = observableState<Subscription[]>([]),
    library = observableState<LibraryItem[]>([]),
    jobs = observableState<Job[]>([]),
    notifications = observableState<Notification[]>([])
  const resourceQueryMode = observableState<QueryMode>('text')
  const resourceSeason = observableState<number | null>(null)
  const resourceAllSources = observableState(true)
  const resourceSiteIds = observableState<string[]>([])
  const resourceIncludeProwlarr = observableState(true)
  const resourceOnePage = observableState(false)
  let resourceSearchId: string | null = null
  const resourcePreviews = observableState<Release[]>([])
  const resourcePreviewTags = observableState<NonNullable<ResourceSearchResult['tags']>>({})
  const resourceTags = observableState<NonNullable<ResourceSearchResult['tags']>>({})
  const resourceFilterRevision = observableState(0)
  const resourceNext = observableState<{
    query: ResourceQuery
    siteIds: string[]
    page: number
    following?: string[]
  } | null>(null)
  const resourceEnabledSites = derived(() => sites.value.filter((site) => site.config.enabled))
  const resourceHasSource = derived(
    () =>
      resourceAllSources.value ||
      resourceSiteIds.value.length > 0 ||
      (resourceIncludeProwlarr.value && !!savedSettings.value.prowlarr_url),
  )
  const resourceQuery = observableState(''),
    searched = observableState(false),
    discoveryRevision = observableState(0),
    storageRevision = observableState(0)
  const selected = observableState<Media | null>(null),
    resourceMedia = observableState<Media | null>(null),
    pendingRelease = observableState<Release | null>(null)
  const downloadCategory = observableState<string | null>(null)
  const downloadDirectory = observableState<string | null>(null)
  const downloadTarget = observableState<string | null>(null),
    browseTarget = observableState<string | null>(null),
    displayedDownloader = observableState('legacy'),
    organizationTarget = observableState('legacy')
  const namedRouting = derived(() => connections.value.instances.length > 0)
  const displayedDownloaderKind = derived(
    () =>
      connections.value.instances.find((item) => item.config.id === displayedDownloader.value)?.config.kind ??
      savedSettings.value.downloader_kind,
  )
  const queuePrioritySupported = derived(() => ['qbittorrent', 'transmission'].includes(displayedDownloaderKind.value))
  const siteRoutes = derived(
    () => sites.value?.some((site) => site.config.enabled && site.config.downloader_id) ?? false,
  )
  const targetDirectory = (target: string | null) => connectionDirectory(target, savedSettings.value.download_directory)
  scope.watch(browseTarget, () => {
    downloads.value = []
    selectedDownloads.value = new Set()
    downloadBatchResult.value = null
    void task('download-target', refreshPage)
  })
  scope.watch(
    () => downloads.value.map((item) => item.hash),
    (hashes) => {
      const visible = new Set(hashes)
      const retained = [...selectedDownloads.value].filter((hash) => visible.has(hash))
      if (retained.length !== selectedDownloads.value.size) selectedDownloads.value = new Set(retained)
    },
  )
  scope.watch(pendingRelease, () => {
    downloadDirectory.value = null
    downloadCategory.value = null
    downloadTarget.value = null
  })
  const destination = observableState<DownloadDestination | null>(null),
    destinationFailure = observableState<unknown>(null),
    submissionFailure = observableState<unknown>(null),
    destinationLoading = observableState(false),
    destinationRevision = observableState(0)
  let destinationRequest = 0
  scope.watch(
    [pendingRelease, downloadTarget, downloadDirectory, connections, destinationRevision],
    async () => {
      const request = ++destinationRequest
      destination.value = null
      destinationFailure.value = null
      submissionFailure.value = null
      destinationLoading.value = false
      if (!desktop || !pendingRelease.value || !namedRouting.value) return
      destinationLoading.value = true
      try {
        const result = await api({
          type: 'download_destination',
          args: {
            release_id: pendingRelease.value.guid,
            downloader_id: downloadTarget.value,
            download_directory: downloadDirectory.value,
          },
        })
        if (request === destinationRequest) destination.value = result
      } catch (error) {
        if (request === destinationRequest) destinationFailure.value = error
      } finally {
        if (request === destinationRequest) destinationLoading.value = false
      }
    },
    { flush: 'post' },
  )
  const subscriptionDraft = observableState<Subscription | null>(null),
    subscriptionFailure = observableState(''),
    workflowRevision = observableState(0)
  let communityShareId: number | null = null
  const subscriptionScopeReady = observableState(true)
  const notificationRevision = observableState(0),
    pluginRevision = observableState(0)
  const agentRevision = observableState(0)
  const subscriptionProgress = observableState<SubscriptionProgress[]>([])
  const acquisitions = observableState<SubscriptionAcquisition[]>([]),
    rssFeeds = observableState<RssFeed[]>([])
  const libraryInventory = observableState<LibraryInventory>({ files: [], last_scan: null })
  const libraryView = observableState('local'),
    serverLibraryRevision = observableState(0)
  const organizationDay = observableState<string | null>(null)

  function openOrganizationHistory(day: string | null) {
    organizationDay.value = day
    libraryView.value = 'history'
    if (page.value !== 'library') go('library')
  }
  const notificationView = observableState<'notifications' | 'telegram'>('notifications')
  const messagingOpened = observableState(false)
  async function clearNotifications() {
    await task('clear-notifications', async () => {
      await api({ type: 'clear_notification_inbox' })
      await refreshPage()
    })
  }
  function showNotificationView(view: 'notifications' | 'telegram') {
    if (view === 'telegram') messagingOpened.value = true
    notificationView.value = view
  }
  async function profileImported() {
    await task('profile-import', async () => {
      invalidateConnectionTests()
      await refreshSettings()
      await Promise.all([loadConnections(), loadMediaServers()])
      await refreshPage()
    })
  }
  const scrapePlans = observableState<ScrapePlan[]>([]),
    scrapeHistory = observableState<ScrapeResult[]>([])
  const downloadHistory = observableState<DownloadHistory>({ tasks: [], monitor: null })
  const postprocessRevision = observableState(0)
  const intakeRevision = observableState(0)
  const organizationDownload = observableState<Download | null>(null),
    organizationMedia = observableState<Media | null>(null),
    organizationQuery = observableState(''),
    organizationMinimumSize = observableState(''),
    organizationKind = observableState('movie'),
    organizationMatches = observableState<Media[]>([]),
    organizationSearched = observableState(false),
    organizationError = observableState(''),
    organizationPlan = observableState<OrganizationPlan | null>(null)
  let organizationVersion = 0
  const busy = observableState(new Set<string>()),
    errorDetail = observableState<unknown>(null),
    toast = observableState<TranslationKey | null>(null),
    connectionResults = observableState<Record<string, string>>({})
  const error = derived({
    get: () => (errorDetail.value ? errorMessage(errorDetail.value) : ''),
    set: (value: string) => {
      errorDetail.value = value || null
    },
  })
  let timer: ReturnType<typeof setInterval> | undefined,
    toastTimer: ReturnType<typeof setTimeout> | undefined,
    unlisten: UnlistenFn | undefined
  let refreshPending = false
  let subscriptionRefreshRequest = 0
  let settingsRefreshRequest = 0
  let settingsRefreshQueued = false
  let connectionTestGeneration = 0
  const working = (key: string) => busy.value.has(key)
  const canOrganize = (item: Download) =>
    item.progress >= 1 &&
    ['uploading', 'forcedUP', 'stalledUP', 'pausedUP', 'stoppedUP', 'queuedUP'].includes(item.state)
  const modalOpen = derived(
    () => !!selected.value || !!pendingRelease.value || !!organizationDownload.value || !!subscriptionDraft.value,
  )
  const legacyDownloaderName = derived(
    () =>
      ({ qbittorrent: 'qBittorrent', transmission: 'Transmission', rtorrent: 'rTorrent' })[
        savedSettings.value.downloader_kind
      ],
  )
  const defaultInstance = derived(() =>
    connections.value.instances.find((item) => item.config.id === connections.value.default_id),
  )
  const downloaderName = derived(() => defaultInstance.value?.config.name ?? legacyDownloaderName.value)
  const downloaderLabel = (target: string | null) =>
    effectiveDownloader(target) === 'legacy'
      ? legacyDownloaderName.value
      : (connections.value.instances.find((item) => item.config.id === effectiveDownloader(target))?.config.name ??
        t('downloaderUnavailable'))
  const downloaderUrl = derived(
    () => defaultInstance.value?.config.url ?? savedSettings.value[`${savedSettings.value.downloader_kind}_url`],
  )
  const downloaderReady = derived(() => {
    if (defaultInstance.value) {
      const c = defaultInstance.value
      return (
        c.config.enabled &&
        ((c.config.kind !== 'qbittorrent' && !c.config.username) ||
          (c.config.kind === 'rtorrent' && !/^https?:/.test(c.config.url)) ||
          c.credential_saved)
      )
    }
    const kind = savedSettings.value.downloader_kind
    if (!downloaderUrl.value) return false
    if (kind === 'rtorrent' && !/^https?:\/\//i.test(downloaderUrl.value)) return true
    return (
      (kind !== 'qbittorrent' && !savedSettings.value[`${kind}_username`]) || !!secretStatus.value[`${kind}_password`]
    )
  })
  const downloaderChanged = derived(() => {
    const draft = settings.value,
      saved = savedSettings.value
    const kind = draft.downloader_kind
    return (
      kind !== saved.downloader_kind ||
      draft[`${kind}_url`] !== saved[`${kind}_url`] ||
      draft[`${kind}_username`] !== saved[`${kind}_username`] ||
      !!secrets.value[`${kind}_password`]
    )
  })
  const metadataNames = {
    tmdb: 'TMDB',
    imdb: 'IMDb',
    bangumi: 'Bangumi',
    ani_list: 'AniList',
    douban: 'Douban',
    tvdb: 'TVDB',
  }
  const metadataName = derived(() => metadataNames[savedSettings.value.metadata_provider ?? 'tmdb'])
  const metadataReady = derived(() =>
    savedSettings.value.metadata_provider === 'imdb'
      ? !!savedSettings.value.imdb_suggestion_url && !!savedSettings.value.imdb_graphql_url
      : savedSettings.value.metadata_provider === 'bangumi'
        ? !!savedSettings.value.bangumi_url
        : savedSettings.value.metadata_provider === 'ani_list'
          ? !!savedSettings.value.anilist_url
          : savedSettings.value.metadata_provider === 'douban'
            ? !!savedSettings.value.douban_url
            : savedSettings.value.metadata_provider === 'tvdb'
              ? !!savedSettings.value.tvdb_url && !!secretStatus.value.tvdb_token
              : !!savedSettings.value.tmdb_url && !!secretStatus.value.tmdb_token,
  )
  const configured = derived(
    () =>
      metadataReady.value &&
      (savedSettings.value.prowlarr_url || sites.value.some((site) => site.config.enabled)) &&
      downloaderReady.value,
  )
  const subtitle = derived(() => {
    const key = subtitles[page.value]
    return key
      ? t(key, {
          downloader: page.value === 'downloads' ? downloaderLabel(browseTarget.value) : downloaderName.value,
        })
      : ''
  })
  function success(message: TranslationKey) {
    toast.value = message
    clearTimeout(toastTimer)
    toastTimer = setTimeout(() => (toast.value = null), 4500)
  }
  async function task<T>(key: string, fn: () => Promise<T>): Promise<T | undefined> {
    if (working(key)) return
    busy.value.add(key)
    try {
      return await fn()
    } catch (e) {
      errorDetail.value = e
    } finally {
      busy.value.delete(key)
    }
  }
  function formatSize(bytes: number) {
    if (bytes <= 0) return '0 B'
    const i = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), 4)
    return `${(bytes / 1024 ** i).toFixed(i ? 1 : 0)} ${['B', 'KB', 'MB', 'GB', 'TB'][i]}`
  }
  function date(value: string) {
    return new Date(value).toLocaleString(locale.value, {
      month: 'short',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    })
  }
  function go(target: Page) {
    const leavingNavigation =
      (sidebarOpen.value && sidebar.value?.contains(document.activeElement)) ||
      (appCenterOpen.value && appCenterPanel.value?.contains(document.activeElement))
    page.value = target
    appearanceFocus.value = false
    error.value = ''
    closePopover()
    sidebarOpen.value = false
    if (leavingNavigation)
      void afterRender().then(() => document.querySelector<HTMLElement>('main')?.focus({ preventScroll: true }))
  }
  function closeModal() {
    selected.value = null
    pendingRelease.value = null
    subscriptionDraft.value = null
    communityShareId = null
    organizationVersion++
    organizationDownload.value = null
    organizationPlan.value = null
    organizationMatches.value = []
    organizationMedia.value = null
  }
  function onKey(event: KeyboardEvent) {
    if (modalOpen.value) return
    if (event.key === 'Escape' && !event.defaultPrevented) {
      if (paletteOpen.value || appCenterOpen.value) closePopover(true)
      else if (sidebarOpen.value) {
        sidebarOpen.value = false
        toolbarControl('drawer')?.focus()
      } else closeModal()
    }
  }

  async function refreshSubscriptions() {
    const request = ++subscriptionRefreshRequest
    const values = await Promise.all([
      api({ type: 'subscriptions' }),
      api({ type: 'acquisitions' }),
      api({ type: 'rss_feeds' }),
      api({ type: 'jobs' }),
      api({ type: 'subscription_progress' }),
    ])
    // An event read started before a mutation must never replace its committed state.
    if (request !== subscriptionRefreshRequest) return
    ;[subscriptions.value, acquisitions.value, rssFeeds.value, jobs.value, subscriptionProgress.value] = values
  }
  function mergeSettingsDraft<T>(draft: T, previous: T, incoming: T): T {
    if (JSON.stringify(draft) === JSON.stringify(previous)) return clone(incoming)
    // Merge objects by field, but preserve edited lists as a unit: their indices
    // are not stable identities for mappings or recognition rules.
    if (
      draft &&
      previous &&
      incoming &&
      typeof draft === 'object' &&
      typeof previous === 'object' &&
      typeof incoming === 'object' &&
      !Array.isArray(draft) &&
      !Array.isArray(previous) &&
      !Array.isArray(incoming)
    ) {
      const current = draft as Record<string, unknown>,
        baseline = previous as Record<string, unknown>,
        updated = incoming as Record<string, unknown>
      return Object.fromEntries(
        Object.keys({ ...current, ...updated }).map((key) => [
          key,
          key in updated ? mergeSettingsDraft(current[key], baseline[key], updated[key]) : clone(current[key]),
        ]),
      ) as T
    }
    return clone(draft)
  }
  async function refreshSettings() {
    const request = ++settingsRefreshRequest
    if (working('settings')) {
      settingsRefreshQueued = true
      return
    }
    try {
      const [remote, status] = await Promise.all([api({ type: 'get_settings' }), api({ type: 'secret_status' })])
      if (request !== settingsRefreshRequest) return
      const previous = savedSettings.value,
        incoming = { ...previous, ...remote }
      const changed = JSON.stringify(previous) !== JSON.stringify(incoming)
      if (changed || JSON.stringify(secretStatus.value) !== JSON.stringify(status)) invalidateConnectionTests()
      const memoryCacheDraft = settings.value.memory_cache
      settings.value = mergeSettingsDraft(settings.value, previous, incoming)
      if (memoryCacheEdited.value) settings.value.memory_cache = memoryCacheDraft
      if (hue.value === normalizeHue(previous.hue)) hue.value = normalizeHue(incoming.hue)
      savedSettings.value = clone(incoming)
      secretStatus.value = status
      // Persist only the daemon's saved appearance, never an in-progress preview.
      rememberAppearance(normalizeAppearance(incoming))
      if (changed) discoveryRevision.value++
    } catch (error) {
      if (request === settingsRefreshRequest) errorDetail.value = error
    }
  }
  async function refreshPage() {
    if (!desktop) return
    switch (page.value) {
      case 'overview':
        ;[dashboard.value, sites.value, siteSearchBudgets.value] = await Promise.all([
          api({ type: 'dashboard' }),
          api({ type: 'sites' }),
          api({ type: 'site_search_budgets' }),
        ])
        overviewRevision.value++
        break
      case 'sites':
        ;[sites.value, siteSearchBudgets.value] = await Promise.all([
          api({ type: 'sites' }),
          api({ type: 'site_search_budgets' }),
        ])
        break
      case 'search':
        sites.value = await api({ type: 'sites' })
        break
      case 'music':
        discoveryRevision.value++
        break
      case 'subscriptions':
        if (!working('subscription')) await refreshSubscriptions()
        break
      case 'downloads':
        postprocessRevision.value++
        ;[downloadHistory.value, jobs.value] = await Promise.all([
          api({ type: 'download_history' }),
          api({ type: 'jobs' }),
        ])
        {
          const target = effectiveDownloader(browseTarget.value)
          if (target !== displayedDownloader.value) downloads.value = []
          const configured =
            target === 'legacy' ? !!savedSettings.value[`${savedSettings.value.downloader_kind}_url`] : true
          if (configured) {
            const values = await (namedRouting.value
              ? api({ type: 'downloads_on', args: { downloader_id: target } })
              : api({ type: 'downloads' }))
            if (effectiveDownloader(browseTarget.value) === target) {
              downloads.value = values
              displayedDownloader.value = target
            }
          } else downloads.value = []
        }
        break
      case 'library': {
        const [items, inventory, activeJobs, plans, history, configuredSites] = await Promise.all([
          api({ type: 'library' }),
          api({ type: 'library_inventory' }),
          api({ type: 'jobs' }),
          api({ type: 'scrape_plans' }),
          api({ type: 'scrape_history' }),
          api({ type: 'sites' }),
        ])
        library.value = items
        if (Array.isArray(inventory?.files)) libraryInventory.value = inventory
        jobs.value = activeJobs
        scrapePlans.value = plans
        scrapeHistory.value = history
        sites.value = configuredSites
        serverLibraryRevision.value++
        break
      }
      case 'storage':
        storageRevision.value++
        break
      case 'intake':
        intakeRevision.value++
        break
      case 'notifications':
        notifications.value = await api({ type: 'notifications' })
        notificationRevision.value++
        break
      case 'workflows':
        workflowRevision.value++
        break
      case 'plugins':
        pluginRevision.value++
        break
      case 'assistant':
        agentRevision.value++
        break
    }
  }
  const searchQueryView = derived<SearchQueryView>(() => ({
    media: resourceMedia.value,
    season: resourceSeason.value,
    mode: resourceQueryMode.value,
    query: resourceQuery.value,
    busy: working('search'),
    hasSource: resourceHasSource.value,
    allSources: resourceAllSources.value,
    sites: resourceEnabledSites.value.map(({ config }) => ({ id: config.id, name: config.name })),
    selectedSites: [...resourceSiteIds.value],
    prowlarr: !!savedSettings.value.prowlarr_url,
    includeProwlarr: resourceIncludeProwlarr.value,
    onePage: resourceOnePage.value,
    more: !!resourceNext.value,
  }))

  async function loadReleases() {
    if (!resourceHasSource.value) return
    await task('search', async () => {
      errorDetail.value = null
      const query = resourceQuery.value.trim()
      const mode = resourceQueryMode.value
      const onePage = resourceOnePage.value
      const media = resourceMedia.value
      let intent: ResourceQuery = { type: 'text', query }
      if (mode === 'text' && media?.kind === 'movie') intent = { type: 'movie_title', query, media }
      if (resourceSeason.value !== null)
        intent = { type: 'tv_season', query, season: resourceSeason.value, media: media ?? null }
      if (mode === 'movie' || mode === 'tv') intent = { type: 'imdb', id: query, kind: mode }
      if (mode === 'movie-keywords' || mode === 'tv-keywords') {
        intent = { type: 'categorized', query, kind: mode === 'movie-keywords' ? 'movie' : 'tv' }
      }
      const requestId = crypto.randomUUID()
      resourceSearchId = requestId
      resourcePreviews.value = []
      resourcePreviewTags.value = {}
      resourceFilterRevision.value++
      const result = await api({
        type: 'search_resources_progressively',
        args: {
          query: intent,
          request_id: requestId,
          site_ids: resourceAllSources.value ? null : [...resourceSiteIds.value],
          include_prowlarr: resourceAllSources.value
            ? null
            : resourceIncludeProwlarr.value && !!savedSettings.value.prowlarr_url,
          page: onePage ? 0 : null,
        },
      }).finally(() => {
        resourceSearchId = null
        resourcePreviews.value = []
        resourcePreviewTags.value = {}
      })
      resourceReport.value = result
      const following = result.next_site_ids ?? []
      resourceNext.value = null
      if (onePage && result.deferred?.length) {
        resourceNext.value = { query: intent, siteIds: result.deferred.map((site) => site.site_id), page: 0, following }
      } else if (following.length) {
        resourceNext.value = { query: intent, siteIds: following, page: 1 }
      }
      resourceAttempt.value = query
      searched.value = true
      if (result.searched > 0 || onePage) {
        releases.value = result.releases
        resourceTags.value = result.tags ?? {}
        resourceApplied.value = query
      }
    })
  }
  async function loadMoreReleases() {
    const next = resourceNext.value
    if (!next) return
    await task('search', async () => {
      const result = await api({
        type: 'search_resources_with_query',
        args: { query: { ...next.query }, site_ids: [...next.siteIds], include_prowlarr: false, page: next.page },
      })
      const seen = new Set(releases.value.map((release) => release.info_hash?.toLowerCase() || release.guid))
      const added: Release[] = []
      const nextTags = { ...resourceTags.value }
      for (const release of result.releases) {
        const identity = release.info_hash?.toLowerCase() || release.guid
        if (seen.has(identity)) continue
        seen.add(identity)
        added.push(release)
        const tags = result.tags?.[release.guid]
        if (tags) nextTags[release.guid] = tags
      }
      releases.value = [...releases.value, ...added]
      resourceTags.value = nextTags
      resourceReport.value = result
      const following = [...new Set([...(next.following ?? []), ...(result.next_site_ids ?? [])])]
      if (result.deferred?.length) {
        resourceNext.value = { ...next, siteIds: result.deferred.map((site) => site.site_id), following }
      } else {
        resourceNext.value = following.length ? { query: next.query, siteIds: following, page: next.page + 1 } : null
      }
    })
  }
  function reviewRelease(release: Release) {
    manualDownload.value = false
    pendingRelease.value = release
  }

  function findReleases(item: Media, options: { imdb?: boolean; season?: number } = {}) {
    if (working('search')) return
    const imdb = options.imdb && (item.kind === 'movie' || item.kind === 'tv') ? item.imdb_id : null
    resourceQueryMode.value = imdb ? (item.kind === 'tv' ? 'tv' : 'movie') : 'text'
    resourceMedia.value = item
    resourceSeason.value = options.season ?? null
    resourceQuery.value =
      imdb ?? (item.kind === 'movie' || options.season !== undefined ? item.title : `${item.title} ${item.year}`.trim())
    releases.value = []
    resourceTags.value = {}
    resourceReport.value = null
    resourceNext.value = null
    resourceAttempt.value = ''
    resourceApplied.value = ''
    resourceFilterRevision.value++
    searched.value = false
    selected.value = null
    page.value = 'search'
    void loadReleases()
  }
  function subscribe(item: Media, season: number | null = 1, endEpisode: number | null = null) {
    if ((item.provider ?? 'tmdb') !== 'tmdb') {
      error.value = t('errorMetadataIdentity')
      return
    }
    selected.value = null
    communityShareId = null
    subscriptionFailure.value = ''
    subscriptionScopeReady.value = !item.episode_group
    subscriptionDraft.value = {
      downloader_id: null,
      search_imdb: false,
      category_id: null,
      id: '',
      revision: '',
      episode_policy: 'manual',
      completion_policy: 'keep_watching',
      media: item,
      query: `${item.title} ${item.year}`.trim(),
      min_seeders: 1,
      required: '',
      excluded: '',
      text_match_mode: 'terms',
      interval_minutes: null,
      download_directory: null,
      custom_words: [],
      enabled: true,
      last_run: null,
      source: 'search',
      source_policy: { site_ids: null, include_prowlarr: true, allow_partial: true, rss_feed_ids: null },
      season: item.kind === 'tv' ? season : null,
      start_episode: 1,
      end_episode: item.kind === 'tv' ? endEpisode : null,
      follow_new_seasons: false,
      quality: {
        rule_groups: [],
        min_resolution: 0,
        max_resolution: 0,
        sources: [],
        allow_upgrades: false,
        upgrade_until: 0,
        full_season_upgrades: false,
      },
    }
  }
  function editSubscription(sub: Subscription) {
    if (working('subscription')) return
    const current = subscriptions.value.find((item) => item.id === sub.id)
    if (current) {
      communityShareId = null
      subscriptionFailure.value = ''
      subscriptionScopeReady.value = !current.media.episode_group
      subscriptionDraft.value = clone(current)
    }
  }
  function reviewCommunitySubscription(sub: Subscription, shareId: number) {
    if (working('subscription')) return
    if (subscriptions.value.some((item) => item.id === sub.id)) {
      editSubscription(sub)
      return
    }
    subscriptionScopeReady.value = !sub.media.episode_group
    subscriptionFailure.value = ''
    communityShareId = shareId
    subscriptionDraft.value = { ...sub, id: '', revision: '' }
  }
  async function saveSubscription() {
    if (!subscriptionDraft.value || !subscriptionScopeReady.value || working('subscription')) return
    const submitted = clone(subscriptionDraft.value)
    const shareId = communityShareId
    await task('subscription', async () => {
      subscriptionRefreshRequest++
      subscriptionFailure.value = ''
      try {
        if (shareId == null) {
          await api({ type: 'save_subscription', args: { subscription: submitted } })
        } else {
          await api({ type: 'save_community_subscription', args: { share_id: shareId, subscription: submitted } })
        }
      } catch (error) {
        subscriptionFailure.value = errorMessage(error)
        return
      }
      subscriptions.value = subscriptions.value.map((item) => (item.id === submitted.id ? submitted : item))
      closeModal()
      page.value = 'subscriptions'
      await refreshSubscriptions()
    })
  }
  async function toggleSubscription(sub: Subscription) {
    if (working('subscription')) return
    const current = subscriptions.value.find((item) => item.id === sub.id)
    if (!current) return
    const submitted = { ...clone(current), enabled: !current.enabled }
    await task('subscription', async () => {
      subscriptionRefreshRequest++
      await api({ type: 'save_subscription', args: { subscription: submitted } })
      subscriptions.value = subscriptions.value.map((item) => (item.id === submitted.id ? submitted : item))
      await refreshSubscriptions()
    })
  }
  async function removeSubscription(sub: Subscription) {
    if (working('subscription') || !subscriptions.value.some((item) => item.id === sub.id)) return
    if (!window.confirm(t('confirmRemove'))) return
    await task('subscription', async () => {
      subscriptionRefreshRequest++
      await api({ type: 'delete_subscription', args: { id: sub.id } })
      subscriptions.value = subscriptions.value.filter((item) => item.id !== sub.id)
      await refreshSubscriptions()
    })
  }
  async function submitDownload() {
    if (
      !pendingRelease.value ||
      destinationLoading.value ||
      destinationFailure.value ||
      (namedRouting.value && !destination.value)
    )
      return
    const args = {
      release_id: pendingRelease.value.guid,
      media: manualDownload.value ? null : resourceMedia.value,
      download_directory: downloadDirectory.value,
      category_id: downloadCategory.value,
    }
    const reviewed = destination.value
    await task('submit', async () => {
      submissionFailure.value = null
      try {
        await (reviewed
          ? api({
              type: 'submit_reviewed',
              args: { ...args, downloader_id: downloadTarget.value, destination_fingerprint: reviewed.fingerprint },
            })
          : api({ type: 'submit', args }))
      } catch (error) {
        if (reviewed) {
          destinationFailure.value = error
          destination.value = null
        } else {
          submissionFailure.value = error
        }
        return
      }
      pendingRelease.value = null
      if (manualDownload.value) {
        manualDownload.value = false
        downloadLink.value = ''
        downloadLinkTitle.value = ''
      }
      success('downloadSent')
      page.value = 'downloads'
    })
  }
  const downloadLink = observableState('')
  const downloadLinkTitle = observableState('')
  const manualDownload = observableState(false)
  const reviewItem = derived(() => {
    const release = pendingRelease.value
    if (!release) return null
    return {
      id: release.guid,
      name: release.title,
      metadata: manualDownload.value
        ? []
        : [release.indexer, formatSize(release.size), `${release.seeders} ${t('seeders')}`],
      subtitles: release.attributes?.tracker_subtitles === true,
    }
  })
  async function reviewDownloadLink() {
    await task('download-link', async () => {
      const release = await api({
        type: 'prepare_download_link',
        args: { link: downloadLink.value.trim(), title: downloadLinkTitle.value.trim() },
      })
      if (page.value !== 'downloads') return
      manualDownload.value = true
      pendingRelease.value = release
    })
  }
  async function control(item: Download, action: 'pause' | 'resume' | 'recheck') {
    await task(item.hash, async () => {
      await (namedRouting.value
        ? api({
            type: 'control_download_on',
            args: { hash: item.hash, action, downloader_id: displayedDownloader.value },
          })
        : api({ type: 'control_download', args: { hash: item.hash, action } }))
      await refreshPage()
    })
  }
  const selectedDownloadCount = derived(() => selectedDownloads.value.size)
  function toggleDownloadSelection(hash: string, selected: boolean) {
    const next = new Set(selectedDownloads.value)
    if (selected) next.add(hash)
    else next.delete(hash)
    selectedDownloads.value = next
    downloadBatchResult.value = null
  }
  function toggleAllDownloads(selected: boolean) {
    selectedDownloads.value = selected ? new Set(downloads.value.map((item) => item.hash)) : new Set()
    downloadBatchResult.value = null
  }
  function downloadBatchName(hash: string) {
    return downloads.value.find((item) => item.hash === hash)?.name ?? hash
  }
  async function controlSelectedDownloads(action: 'pause' | 'resume' | 'recheck') {
    if (!selectedDownloadCount.value || selectedDownloadCount.value > 100) return
    const hashes = downloads.value.filter((item) => selectedDownloads.value.has(item.hash)).map((item) => item.hash)
    await task('download-batch-control', async () => {
      downloadBatchResult.value = await api({
        type: 'batch_control_downloads',
        args: {
          hashes,
          action,
          downloader_id: namedRouting.value ? displayedDownloader.value : null,
        },
      })
      selectedDownloads.value = new Set(downloadBatchResult.value.failures.map((failure) => failure.hash))
      await refreshPage()
    })
  }
  async function openRemovalBatch() {
    if (!selectedDownloadCount.value || selectedDownloadCount.value > 100 || working('download-batch-removal')) return
    const hashes = downloads.value.filter((item) => selectedDownloads.value.has(item.hash)).map((item) => item.hash)
    removalBatchError.value = null
    const preview = await task('download-batch-removal', () =>
      api({
        type: 'preview_download_removal_batch',
        args: { hashes, downloader_id: namedRouting.value ? displayedDownloader.value : null },
      }),
    )
    if (preview) removalBatch.value = preview
  }
  function closeRemovalBatch() {
    if (working('download-batch-removal')) return
    const id = removalBatch.value?.id
    removalBatch.value = null
    removalBatchError.value = null
    if (id) void api({ type: 'discard_download_removal', args: { preview_id: id } }).catch(() => undefined)
  }
  async function confirmRemovalBatch({
    deleteFiles,
    filesConfirmed,
  }: {
    deleteFiles: boolean
    filesConfirmed: boolean
  }) {
    const preview = removalBatch.value
    if (!preview?.downloads.length || working('download-batch-removal')) return
    if (deleteFiles && (!preview.delete_files_supported || !filesConfirmed)) return
    await task('download-batch-removal', async () => {
      try {
        const result = await api({
          type: 'confirm_download_removal_batch',
          args: {
            preview_id: preview.id,
            delete_files: deleteFiles,
            confirmed: true,
            confirmed_files: filesConfirmed,
          },
        })
        const failedRemovals = result.removals.filter((item) => item.state !== 'removed' || item.error_code)
        downloadBatchResult.value = {
          action: 'remove',
          requested: result.removals.length + result.failures.length,
          succeeded: result.removals
            .filter((item) => item.state === 'removed' && !item.error_code)
            .map((item) => item.download.hash),
          failures: [
            ...result.failures.map((failure) => ({
              hash: failure.hash,
              error_code: failure.error_code,
              message: failure.error_code,
            })),
            ...failedRemovals.map((item) => ({
              hash: item.download.hash,
              error_code: item.error_code ?? item.state,
              message: item.error_code ?? item.state,
            })),
          ],
        }
        selectedDownloads.value = new Set(downloadBatchResult.value.failures.map((failure) => failure.hash))
        removalBatch.value = null
        await refreshPage()
      } catch (error) {
        removalBatchError.value = error
      }
    })
  }
  const queueView = derived<QueueView>(() => ({
    rows: downloads.value.map((download) => ({
      download,
      selected: selectedDownloads.value.has(download.hash),
      status: stateLabel(download.state),
      size: formatSize(download.size),
      speed: formatSize(download.speed),
      canOrganize: canOrganize(download),
      busy: working(download.hash),
      queueBusy: working(`download-queue-${download.hash}`),
    })),
    selected: selectedDownloadCount.value,
    priority: queuePrioritySupported.value,
    batchControlBusy: working('download-batch-control'),
    batchRemovalBusy: working('download-batch-removal'),
    filesBusy: !!torrentFilesDialog.value?.busy,
    settingsBusy: !!torrentSettingsPanel.value?.busy,
    removeBusy: !!removalPanel.value?.busy,
    batchResult: downloadBatchResult.value && {
      succeeded: downloadBatchResult.value.succeeded.length,
      failures: downloadBatchResult.value.failures.map(({ hash, error_code, message }) => ({
        hash,
        name: downloadBatchName(hash),
        message: errorMessage({ code: error_code, message }),
      })),
    },
  }))
  async function queueDownload(item: Download, action: DownloadQueueAction) {
    await task(`download-queue-${item.hash}`, async () => {
      await api({
        type: 'control_download_queue',
        args: {
          hash: item.hash,
          action,
          downloader_id: namedRouting.value ? displayedDownloader.value : null,
        },
      })
      success('downloadQueueUpdated')
      await refreshPage()
    })
  }
  function startOrganization(
    item: Download,
    identified: Media | null = null,
    target: string = displayedDownloader.value,
  ) {
    organizationVersion++
    organizationTarget.value = target
    organizationDownload.value = item
    organizationQuery.value = identified?.title ?? item.name
    organizationMinimumSize.value = ''
    organizationKind.value = identified?.kind === 'tv' ? 'tv' : 'movie'
    organizationMedia.value = identified
    organizationPlan.value = null
    organizationMatches.value = []
    organizationSearched.value = false
    organizationError.value = ''
  }
  async function organizationTask(key: string, run: () => Promise<void>) {
    const version = organizationVersion
    await task(key, async () => {
      organizationError.value = ''
      try {
        await run()
      } catch (error) {
        if (organizationVersion === version) organizationError.value = errorMessage(error)
      }
    })
  }
  async function identify() {
    const query = organizationQuery.value.trim()
    if (!query) return
    const version = organizationVersion
    const kind = organizationKind.value
    await organizationTask('identify', async () => {
      const matches = await api({ type: 'discover', args: { query, kind, provider: 'tmdb' } })
      if (organizationVersion !== version) return
      organizationMatches.value = matches
      organizationSearched.value = true
    })
  }
  async function previewOrganization(minimumSize: number | null) {
    const download = organizationDownload.value
    const media = organizationMedia.value
    const version = organizationVersion
    if (!download || !media) return
    await organizationTask('preview', async () => {
      const plan = await (namedRouting.value
        ? api({
            type: 'preview_organization_on',
            args: {
              hash: download.hash,
              media,
              downloader_id: organizationTarget.value,
              minimum_size_mib: minimumSize,
            },
          })
        : api({
            type: 'preview_organization',
            args: { hash: download.hash, media, minimum_size_mib: minimumSize },
          }))
      if (organizationVersion === version) organizationPlan.value = plan
    })
  }
  function editOrganization() {
    organizationPlan.value = null
    organizationError.value = ''
  }
  async function executeOrganization() {
    const plan = organizationPlan.value
    if (!plan || plan.entries.some(({ collision }) => collision)) return
    await organizationTask('organize', async () => {
      await api({ type: 'execute_organization', args: { plan_id: plan.id } })
      closeModal()
      success('organizeSuccess')
      page.value = 'library'
      await task('library-refresh', refreshPage)
    })
  }
  async function saveSettings() {
    await task('settings', async () => {
      // Reads issued before this write cannot replace its committed baseline.
      settingsRefreshRequest++
      invalidateConnectionTests()
      // Save nonsecret configuration first; keep any unsaved credential drafts if a keychain write fails.
      const submitted = clone(settings.value),
        submittedSecrets = { ...secrets.value }
      // The theme color is part of the saved profile, not only the local cache.
      submitted.hue = hue.value
      await api({ type: 'save_settings', args: { settings: submitted } })
      savedSettings.value = submitted
      if (settings.value.memory_cache === submitted.memory_cache) memoryCacheEdited.value = false
      discoveryRevision.value++
      rememberAppearance(normalizeAppearance(submitted))
      for (const [key, value] of Object.entries(submittedSecrets))
        if (value) {
          await api({ type: 'set_secret', args: { key, value } })
          if (secrets.value[key] === value) secrets.value[key] = ''
        }
      secretStatus.value = await api({ type: 'secret_status' })
      discoveryRevision.value++
      connectionResults.value = {}
      success('settingsSaved')
    })
    if (settingsRefreshQueued) {
      settingsRefreshQueued = false
      await refreshSettings()
    }
  }
  async function test(provider: string) {
    await task(`test-${provider}`, async () => {
      const snapshot = JSON.stringify(savedSettings.value),
        generation = connectionTestGeneration
      try {
        const result = await api({ type: 'test_connection', args: { provider } })
        if (generation === connectionTestGeneration && snapshot === JSON.stringify(savedSettings.value))
          connectionResults.value[provider] = result
      } catch (error) {
        if (generation === connectionTestGeneration) throw error
      }
    })
  }
  function invalidateConnectionTests() {
    connectionTestGeneration++
    connectionResults.value = {}
  }
  async function runSubscriptions() {
    await task('subscriptions', async () => {
      await api({ type: 'run_subscriptions' })
      await refreshPage()
    })
  }

  scope.watch(page, () => void task(`page-${page.value}`, refreshPage))
  scope.watch(
    page,
    (current, previous, onCleanup) => {
      window.scrollTo({ top: 0, left: 0, behavior: 'instant' })
      contentShell.value?.scrollTo({ top: 0, left: 0, behavior: 'instant' })
      const direction = allPages.indexOf(current) > allPages.indexOf(previous) ? 1 : -1
      onCleanup(animatePage(pageHeading.value, pageContent.value, direction))
    },
    { flush: 'post' },
  )
  scope.watch(
    () => [settings.value.theme, settings.value.language, hue.value],
    () => {
      // Hue previews live like theme and language; only saving persists it.
      const appearance = { ...normalizeAppearance(settings.value), hue: hue.value }
      applyAppearance(appearance)
      setLanguage(appearance.language)
    },
    { immediate: true },
  )
  scope.watch(modalOpen, (open) => {
    document.body.style.overflow = open ? 'hidden' : ''
    if (nativeWindow && contentShell.value) contentShell.value.style.overflowY = open ? 'hidden' : ''
  })
  scope.mount(async () => {
    compactNavigation = window.matchMedia('(max-width: 800px)')
    compactNavigation.addEventListener('change', onNavigationLayoutChange)
    window.addEventListener('keydown', onKey)
    document.addEventListener('pointerdown', dismissPanelsOutside)
    document.addEventListener('focusin', dismissPanelsOutside)
    if (!desktop) return
    if (props.initialSettings)
      await task('boot', async () => {
        secretStatus.value = await api({ type: 'secret_status' })
        await loadConnections()
        await loadMediaServers()
        await refreshPage()
      })
    unlisten = await listen<EngineEvent & { generation: number }>('engine-event', (event) => {
      if (event.payload.generation !== currentServerGeneration()) return
      if (event.payload.topic.startsWith('resource_search:')) {
        if (resourceSearchId && event.payload.topic === `resource_search:${resourceSearchId}`) {
          const preview: Pick<ResourceSearchResult, 'releases' | 'tags'> | Release[] = JSON.parse(event.payload.message)
          const previews = Array.isArray(preview) ? preview : preview.releases
          const seen = new Set(resourcePreviews.value.map((release) => release.guid))
          const added: Release[] = []
          const nextTags = { ...resourcePreviewTags.value }
          for (const release of previews) {
            if (seen.has(release.guid)) continue
            seen.add(release.guid)
            added.push(release)
            const tags = Array.isArray(preview) ? undefined : preview.tags?.[release.guid]
            if (tags) nextTags[release.guid] = tags
          }
          if (added.length) {
            resourcePreviews.value = [...resourcePreviews.value, ...added]
            resourcePreviewTags.value = nextTags
          }
        }
        return
      }
      if (event.payload.topic === 'settings' || event.payload.topic === 'refresh') {
        // Credential rotation can leave every configured-status boolean unchanged.
        invalidateConnectionTests()
        void refreshSettings()
      }
      if (event.payload.topic === 'refresh')
        void task('daemon-connections', async () => {
          await Promise.all([loadConnections(), loadMediaServers()])
        })
      if (event.payload.topic === 'music_processing' && page.value === 'settingsAutomation') postprocessRevision.value++
      if (event.payload.topic === 'sites') destinationRevision.value++
      if (event.payload.topic === 'downloader_connections') void task('daemon-downloaders', loadConnections)
      if (event.payload.topic === 'media_server_connections') void task('daemon-media-servers', loadMediaServers)
      // External music metadata does not change when a local job or library item
      // changes. Refreshing it here can replace a user's pending page request.
      if (page.value === 'music') return
      if (refreshPending) return
      refreshPending = true
      setTimeout(() => {
        refreshPending = false
        if (page.value === 'music') return
        void task('event', refreshPage)
      }, 250)
    })
    // Settings can change between bootstrap and event registration.
    void refreshSettings()
    timer = setInterval(() => {
      if (page.value === 'downloads' && !document.hidden && !working('page')) void task('poll', refreshPage)
    }, 10000)
  })
  scope.dispose(() => {
    settingsRefreshRequest++
    compactNavigation?.removeEventListener('change', onNavigationLayoutChange)
    clearInterval(timer)
    clearTimeout(toastTimer)
    unlisten?.()
    window.removeEventListener('keydown', onKey)
    document.removeEventListener('pointerdown', dismissPanelsOutside)
    document.removeEventListener('focusin', dismissPanelsOutside)
  })
  return () => {
    const renderedPage = page.value
    const renderedChromeAppearance = chromeAppearance.value
    const renderedSidebarOpen = sidebarOpen.value
    const renderedSidebarCollapsed = sidebarCollapsed.value
    const renderedAppCenterOpen = appCenterOpen.value
    const renderedPaletteOpen = paletteOpen.value
    const renderedWindowMaximized = windowMaximized.value
    const renderedWindowBusy = windowBusy.value
    const renderedWindowFailed = windowFailed.value
    const renderedDashboard = dashboard.value
    const renderedSubtitle = subtitle.value
    const renderedError = error.value
    const renderedSearchQueryView = searchQueryView.value
    const renderedResourceReport = resourceReport.value
    const renderedResourceAttempt = resourceAttempt.value
    const renderedResourceApplied = resourceApplied.value
    const renderedReleases = releases.value
    const renderedResourceTags = resourceTags.value
    const renderedResourcePreviews = resourcePreviews.value
    const renderedResourcePreviewTags = resourcePreviewTags.value
    const renderedResourceFilterRevision = resourceFilterRevision.value
    const renderedSearched = searched.value
    const renderedConfigured = configured.value
    const renderedSavedSettings = savedSettings.value
    const renderedSecretStatus = secretStatus.value
    const renderedDiscoveryRevision = discoveryRevision.value
    const renderedOverviewRevision = overviewRevision.value
    const renderedMediaServers = mediaServers.value
    const renderedPlaybackUser = playbackUser.value
    const renderedPlaybackUserDraft = playbackUserDraft.value
    const renderedMetadataName = metadataName.value
    const renderedMetadataReady = metadataReady.value
    const renderedDownloaderName = downloaderName.value
    const renderedDownloaderReady = downloaderReady.value
    const renderedSubscriptions = subscriptions.value
    const renderedSubscriptionProgress = subscriptionProgress.value
    const renderedAcquisitions = acquisitions.value
    const renderedRssFeeds = rssFeeds.value
    const renderedJobs = jobs.value
    const renderedSites = sites.value
    const renderedSiteSearchBudgets = siteSearchBudgets.value
    const renderedBrowseTarget = browseTarget.value
    const renderedDownloadLink = downloadLink.value
    const renderedDownloadLinkTitle = downloadLinkTitle.value
    const renderedRemovalBatch = removalBatch.value
    const renderedRemovalBatchError = removalBatchError.value
    const renderedQueueView = queueView.value
    const renderedTorrentFilesDialog = torrentFilesDialog.value
    const renderedDisplayedDownloader = displayedDownloader.value
    const renderedTorrentSettingsPanel = torrentSettingsPanel.value
    const renderedRemovalPanel = removalPanel.value
    const renderedPostprocessRevision = postprocessRevision.value
    const renderedDownloadHistory = downloadHistory.value
    const renderedDownloads = downloads.value
    const renderedLibraryView = libraryView.value
    const renderedLibrary = library.value
    const renderedLibraryInventory = libraryInventory.value
    const renderedScrapePlans = scrapePlans.value
    const renderedScrapeHistory = scrapeHistory.value
    const renderedServerLibraryRevision = serverLibraryRevision.value
    const renderedOrganizationDay = organizationDay.value
    const renderedStorageRevision = storageRevision.value
    const renderedIntakeRevision = intakeRevision.value
    const renderedWorkflowRevision = workflowRevision.value
    const renderedAgentRevision = agentRevision.value
    const renderedPluginRevision = pluginRevision.value
    const renderedNotificationView = notificationView.value
    const renderedMessagingOpened = messagingOpened.value
    const renderedNotificationRevision = notificationRevision.value
    const renderedNotifications = notifications.value
    const renderedAppearanceFocus = appearanceFocus.value
    const renderedSettings = settings.value
    const renderedSecrets = secrets.value
    const renderedNamedRouting = namedRouting.value
    const renderedConnectionResults = connectionResults.value
    const renderedDownloaderChanged = downloaderChanged.value
    const renderedCatalogRows = catalogRows.value
    const renderedLocale = locale.value
    const renderedToast = toast.value
    const renderedReviewItem = reviewItem.value
    const renderedDestination = destination.value
    const renderedDownloadTarget = downloadTarget.value
    const renderedManualDownload = manualDownload.value
    const renderedResourceMedia = resourceMedia.value
    const renderedDestinationLoading = destinationLoading.value
    const renderedDestinationFailure = destinationFailure.value
    const renderedSubmissionFailure = submissionFailure.value
    const renderedDownloadDirectory = downloadDirectory.value
    const renderedDownloadCategory = downloadCategory.value
    const renderedOrganizationDownload = organizationDownload.value
    const renderedOrganizationTarget = organizationTarget.value
    const renderedOrganizationMatches = organizationMatches.value
    const renderedOrganizationSearched = organizationSearched.value
    const renderedOrganizationPlan = organizationPlan.value
    const renderedOrganizationError = organizationError.value
    const renderedOrganizationQuery = organizationQuery.value
    const renderedOrganizationKind = organizationKind.value
    const renderedOrganizationMedia = organizationMedia.value
    const renderedSubscriptionDraft = subscriptionDraft.value
    const renderedSiteRoutes = siteRoutes.value
    const renderedSubscriptionScopeReady = subscriptionScopeReady.value
    const renderedSubscriptionFailure = subscriptionFailure.value
    const renderedSelected = selected.value
    return (
      <ShellTheme appearance={chromeAppearance.value}>
        <div className={joinClasses('app-shell', { 'native-window': nativeWindow })} data-screen-app={''}>
          <div className="shell-component">
            {createElement(WorkspaceToolbar, {
              page: renderedPage,
              appearance: renderedChromeAppearance,
              drawer: renderedSidebarOpen,
              collapsed: renderedSidebarCollapsed,
              toggleSidebar: () => {
                closePopover()
                sidebarCollapsed.value = !sidebarCollapsed.value
                rememberSidebarCollapsed(sidebarCollapsed.value)
              },
              appsOpen: renderedAppCenterOpen,
              hueOpen: renderedPaletteOpen,
              native: nativeWindow
                ? {
                    maximized: renderedWindowMaximized,
                    busy: renderedWindowBusy,
                    failed: renderedWindowFailed,
                    minimize: minimizeWindow,
                    maximize: toggleMaximize,
                    close: closeWindow,
                    dismiss: () => {
                      windowFailed.value = false
                    },
                    drag: dragWindow,
                    resize: resizeWindow,
                  }
                : undefined,
              toolbar: setToolbarRef,
              appsPanel: setAppsRef,
              palettePanel: setPaletteRef,
              navigate: go,
              toggleNavigation,
              toggleApps: () => togglePopover('appCenter'),
              togglePalette: () => togglePopover('palette'),
              toggleTheme,
              setHue,
              openAppearance: openAppearanceSettings,
            })}
          </div>
          <div className={'app-body'} data-screen-app={''}>
            <div className="shell-component">
              {createElement(WorkspaceSidebar, {
                page: renderedPage,
                open: renderedSidebarOpen,
                collapsed: renderedSidebarCollapsed,
                subscriptions: renderedDashboard.subscriptions,
                sidebar: setSidebarRef,
                navigate: go,
                close: closeNavigation,
                server: props.server,
                switchServer: props.switchServer,
              })}
            </div>
            <div ref={contentShell.attach} className={'main-shell'} data-screen-app={''}>
              {!desktop ? (
                <div className={'preview-bar'} data-screen-app={''}>
                  <Monitor size={15} />
                  {t('previewNotice')}
                </div>
              ) : null}
              <main
                ref={pageContent.attach}
                tabIndex={-1}
                className={joinClasses({
                  'notifications-page': renderedPage === 'notifications',
                  'downloads-page': renderedPage === 'downloads',
                })}
                data-screen-app={''}
              >
                <div ref={pageHeading.attach} className={'page-header-shell'} data-screen-app={''}>
                  <div className="shell-component">
                    {createElement(PageHeader, {
                      title: t(renderedPage),
                      actions: renderedPage === 'settingsConnections' ? createElement(ConnectionMenu) : undefined,
                      subtitle: renderedSubtitle,
                      loading: working('boot') || working('page'),
                      refreshing: working('page'),
                      error: renderedError,
                      refresh:
                        !isSettingsPage(renderedPage) && !['overview', 'discover', 'search'].includes(renderedPage)
                          ? () => void task('page', refreshPage)
                          : undefined,
                      dismiss: () => {
                        error.value = ''
                      },
                    })}
                  </div>
                </div>
                <div className="shell-component">
                  {createElement(ResourceWorkspace, {
                    active: renderedPage === 'search',
                    query: renderedSearchQueryView,
                    report: renderedResourceReport,
                    attempt: renderedResourceAttempt,
                    applied: renderedResourceApplied,
                    releases: renderedReleases,
                    tags: renderedResourceTags,
                    previews: renderedResourcePreviews,
                    previewTags: renderedResourcePreviewTags,
                    filterRevision: renderedResourceFilterRevision,
                    searched: renderedSearched,
                    size: formatSize,
                    date,
                    openSites: () => go('sites'),
                    download: reviewRelease,
                    actions: {
                      clearMedia: () => {
                        resourceMedia.value = null
                        resourceSeason.value = null
                      },
                      mode: (value) => {
                        resourceMedia.value = null
                        resourceSeason.value = null
                        resourceQueryMode.value = value
                      },
                      query: (value) => {
                        if (
                          resourceMedia.value?.kind === 'movie' ||
                          resourceSeason.value !== null ||
                          resourceQueryMode.value === 'movie' ||
                          resourceQueryMode.value === 'tv'
                        ) {
                          resourceMedia.value = null
                          resourceSeason.value = null
                        }
                        resourceQuery.value = value
                      },
                      search: loadReleases,
                      allSources: (value) => {
                        resourceAllSources.value = value
                      },
                      selectedSites: (value) => {
                        resourceSiteIds.value = value
                      },
                      prowlarr: (value) => {
                        resourceIncludeProwlarr.value = value
                      },
                      onePage: (value) => {
                        resourceOnePage.value = value
                      },
                      more: loadMoreReleases,
                    },
                  })}
                </div>
                {renderedPage === 'overview' ? (
                  <div className="shell-component">
                    {createElement(OverviewWorkspace, {
                      dashboard: renderedDashboard,
                      configured: !!renderedConfigured,
                      recommendationReady: !!(renderedSavedSettings.tmdb_url && renderedSecretStatus.tmdb_token),
                      revision: renderedDiscoveryRevision,
                      scheduleRevision: renderedOverviewRevision,
                      servers: renderedMediaServers,
                      legacyUrl: renderedSavedSettings.media_server_url ?? '',
                      legacyKind: renderedSavedSettings.media_server_kind ?? 'jellyfin',
                      playbackUser: renderedPlaybackUser,
                      playbackDraft: renderedPlaybackUserDraft,
                      setPlaybackDraft: (value) => {
                        playbackUserDraft.value = value
                      },
                      applyPlaybackUser: (value) => {
                        playbackUser.value = value
                      },
                      services: [
                        { name: renderedMetadataName, ready: renderedMetadataReady },
                        {
                          name: 'Prowlarr',
                          ready: !!(renderedSavedSettings.prowlarr_url && renderedSecretStatus.prowlarr_key),
                        },
                        { name: renderedDownloaderName, ready: renderedDownloaderReady },
                      ],
                      size: formatSize,
                      date,
                      state: stateLabel,
                      navigate: go,
                      select: (media) => {
                        selected.value = media
                      },
                      history: openOrganizationHistory,
                    })}
                  </div>
                ) : renderedPage === 'subscriptions' ? (
                  <SubscriptionsPanel
                    subscriptions={renderedSubscriptions}
                    systemIntervalHours={renderedSavedSettings.subscription_search_interval_hours}
                    onDetails={($event) => {
                      selected.value = $event
                    }}
                    onSearch={findReleases}
                    progress={renderedSubscriptionProgress ?? []}
                    acquisitions={renderedAcquisitions}
                    feeds={renderedRssFeeds}
                    jobs={renderedJobs}
                    running={working('subscriptions')}
                    mutating={working('subscription')}
                    onEdit={editSubscription}
                    onReview={reviewCommunitySubscription}
                    onToggle={toggleSubscription}
                    onRemove={removeSubscription}
                    onRun={runSubscriptions}
                    onBrowse={() => {
                      go('discover')
                    }}
                    onRefresh={() => task('subscription-refresh', refreshPage)}
                  />
                ) : renderedPage === 'sites' ? (
                  <SitesPanel
                    sites={renderedSites}
                    budgets={renderedSiteSearchBudgets}
                    onRefresh={() => {
                      task('sites', refreshPage)
                    }}
                  />
                ) : renderedPage === 'downloads' ? (
                  <>
                    <DownloaderSelector
                      modelValue={renderedBrowseTarget}
                      onModelValueChange={(value) => {
                        browseTarget.value = value as typeof browseTarget.value
                      }}
                    />
                    <DownloadLinkPanel
                      busy={working('download-link')}
                      onReview={reviewDownloadLink}
                      link={renderedDownloadLink}
                      onLinkChange={(value) => {
                        downloadLink.value = value as typeof downloadLink.value
                      }}
                      title={renderedDownloadLinkTitle}
                      onTitleChange={(value) => {
                        downloadLinkTitle.value = value as typeof downloadLinkTitle.value
                      }}
                    />
                    <BatchRemovalDialog
                      preview={renderedRemovalBatch}
                      busy={working('download-batch-removal')}
                      error={renderedRemovalBatchError ? errorMessage(renderedRemovalBatchError) : ''}
                      onClose={closeRemovalBatch}
                      onSubmit={confirmRemovalBatch}
                    />
                    <QueuePanel
                      view={renderedQueueView}
                      onSearch={() => {
                        go('search')
                      }}
                      onSelectAll={toggleAllDownloads}
                      onSelect={(item, selected) => toggleDownloadSelection(item.hash, selected)}
                      onBatch={controlSelectedDownloads}
                      onBatchRemove={openRemovalBatch}
                      onControl={control}
                      onPriority={queueDownload}
                      onFiles={(item) => renderedTorrentFilesDialog?.open(item, renderedDisplayedDownloader)}
                      onSettings={(item) => renderedTorrentSettingsPanel?.open(item, renderedDisplayedDownloader)}
                      onRemove={(item) => renderedRemovalPanel?.preview(item, renderedDisplayedDownloader)}
                      onOrganize={startOrganization}
                    />
                    <TorrentFilesDialog
                      ref={torrentFilesDialog.attach}
                      onRefresh={() => {
                        task('torrent-files-refresh', refreshPage)
                      }}
                    />
                    <TorrentSettingsPanel
                      ref={torrentSettingsPanel.attach}
                      revision={renderedPostprocessRevision}
                      onRefresh={() => {
                        task('torrent-settings-refresh', refreshPage)
                      }}
                    />
                    <DownloadRemovalPanel
                      ref={removalPanel.attach}
                      revision={renderedPostprocessRevision}
                      onRefresh={() => {
                        task('removal-refresh', refreshPage)
                      }}
                    />
                    <DownloadHistoryPanel
                      history={renderedDownloadHistory}
                      downloads={renderedDownloads}
                      onRefresh={() => {
                        task('download-history', refreshPage)
                      }}
                      onLibrary={() => {
                        go('library')
                      }}
                      onOrganize={($event) => {
                        startOrganization($event.download, $event.media, $event.downloaderId)
                      }}
                    />
                    <PostProcessingPanel
                      revision={renderedPostprocessRevision}
                      enabled={renderedSavedSettings.postprocessing.enabled}
                      onSettings={() => {
                        go('settingsAutomation')
                      }}
                      onLibrary={() => {
                        go('library')
                      }}
                      onRefresh={() => {
                        task('postprocess-refresh', refreshPage)
                      }}
                    />
                    <MusicProcessingPanel
                      revision={renderedPostprocessRevision}
                      onSettings={openMusicProcessingSettings}
                      onRefresh={() => {
                        task('music-processing-refresh', refreshPage)
                      }}
                    />
                    {renderedJobs.length ? (
                      <section className={'panel history-panel'} data-screen-app={''}>
                        <div className={'section-heading'} data-screen-app={''}>
                          <h2 data-screen-app={''}>{t('submissionHistory')}</h2>
                        </div>
                        {renderedJobs.slice(0, 30).map((job) => (
                          <div key={job.id} className={'activity-row'} data-screen-app={''}>
                            <div className={'job-detail'} data-screen-app={''}>
                              <strong data-screen-app={''}>{jobTitle(job)}</strong>
                              <small data-screen-app={''}>
                                {messageText(job.detail, job.localized_detail)}
                                {' · '}
                                {date(job.created_at)}
                              </small>
                            </div>
                            <span className={joinClasses(['badge', job.state])} data-screen-app={''}>
                              {stateLabel(job.state)}
                            </span>
                            {job.state === 'running' && job.kind !== 'download' ? (
                              <button
                                type={'button'}
                                aria-label={t('cancelJob')}
                                onClick={() => {
                                  task(job.id, () => api({ type: 'cancel_job', args: { id: job.id } }))
                                }}
                                className={'icon-button'}
                                data-screen-app={''}
                              >
                                <X size={16} />
                              </button>
                            ) : null}
                          </div>
                        ))}
                      </section>
                    ) : null}
                  </>
                ) : renderedPage === 'library' ? (
                  <>
                    <fieldset aria-label={t('library')} className="library-views">
                      {(
                        [
                          ['local', 'localLibrary'],
                          ['server', 'serverLibrary'],
                          ['history', 'organizationHistory'],
                        ] as const
                      ).map(([view, label]) => (
                        <button
                          key={view}
                          type="button"
                          aria-pressed={renderedLibraryView === view}
                          onClick={() => {
                            if (view === 'history') openOrganizationHistory(null)
                            else libraryView.value = view
                          }}
                        >
                          {t(label)}
                        </button>
                      ))}
                    </fieldset>
                    {renderedLibraryView === 'local' ? (
                      <LibraryPanel
                        items={renderedLibrary}
                        inventory={renderedLibraryInventory}
                        jobs={renderedJobs}
                        plans={renderedScrapePlans}
                        history={renderedScrapeHistory}
                        libraryPath={renderedSavedSettings.library_path}
                        serverConfigured={
                          !!renderedSavedSettings.media_server_url ||
                          renderedMediaServers.some((item) => item.config.enabled)
                        }
                        subtitleLanguage={renderedSavedSettings.subtitle_default_language}
                        subtitlesConfigured={!!renderedSecretStatus.opensubtitles_key}
                        subtitleSites={renderedSites}
                        onRefresh={() => {
                          task('library', refreshPage)
                        }}
                        onSettings={() => {
                          go('settingsOrganization')
                        }}
                      />
                    ) : renderedLibraryView === 'server' ? (
                      <ServerLibraryPanel
                        configured={!!renderedSavedSettings.media_server_url}
                        revision={renderedServerLibraryRevision}
                        onSettings={() => {
                          go('settingsConnections')
                        }}
                      />
                    ) : (
                      <OrganizationHistoryPanel
                        revision={renderedServerLibraryRevision}
                        day={renderedOrganizationDay}
                        onClearDay={() => {
                          organizationDay.value = null
                        }}
                      />
                    )}
                  </>
                ) : renderedPage === 'storage' ? (
                  <StoragePanel revision={renderedStorageRevision} />
                ) : renderedPage === 'intake' ? (
                  <IntakePanel active={true} revision={renderedIntakeRevision} />
                ) : renderedPage === 'workflows' ? (
                  <WorkflowsPanel revision={renderedWorkflowRevision} />
                ) : renderedPage === 'assistant' ? (
                  <AssistantPanel
                    revision={renderedAgentRevision}
                    onSettings={() => {
                      go('settingsConnections')
                    }}
                  />
                ) : renderedPage === 'plugins' ? (
                  <PluginsPanel revision={renderedPluginRevision} />
                ) : renderedPage === 'notifications' ? (
                  <div className="shell-component">
                    {createElement(Notifications, {
                      view: renderedNotificationView,
                      messagingOpened: renderedMessagingOpened,
                      revision: renderedNotificationRevision,
                      items: renderedNotifications,
                      clearing: working('clear-notifications'),
                      status: stateLabel,
                      change: showNotificationView,
                      refresh: refreshPage,
                      clear: clearNotifications,
                    })}
                  </div>
                ) : isSettingsPage(renderedPage) ? (
                  <div
                    className={joinClasses('settings-content', {
                      'settings-appearance': renderedPage === 'settingsAppearance',
                    })}
                    data-screen-app={''}
                  >
                    {renderedPage === 'settingsDownloaders' ? <DownloaderConnectionsPanel /> : null}
                    <form
                      onSubmit={($event) => {
                        $event.preventDefault()
                        forwardEvent(saveSettings, $event)
                      }}
                      className={'settings-form'}
                      data-screen-app={''}
                    >
                      {renderedPage === 'settingsAppearance' ? (
                        <section ref={appearanceField.attach} data-screen-app={''}>
                          <div className="shell-component">
                            {createElement(AppearanceFields, {
                              appearance: renderedChromeAppearance,
                              focusHue: renderedAppearanceFocus,
                              setTheme: (theme) => {
                                renderedSettings.theme = theme
                              },
                              setLanguage: (language) => {
                                renderedSettings.language = language
                              },
                              setHue,
                            })}
                          </div>
                        </section>
                      ) : renderedPage === 'settingsDownloaders' ? (
                        <section className={'panel settings-section original-downloader'} data-screen-app={''}>
                          <h2 data-screen-app={''}>{t('downloaderLegacy')}</h2>
                          <DownloaderSettings
                            settings={renderedSettings}
                            secrets={renderedSecrets}
                            secretStatus={renderedSecretStatus}
                            testing={working(
                              `test-${renderedNamedRouting ? renderedSettings.downloader_kind : 'downloader'}`,
                            )}
                            tested={
                              !!renderedConnectionResults[
                                renderedNamedRouting ? renderedSettings.downloader_kind : 'downloader'
                              ]
                            }
                            changed={renderedDownloaderChanged}
                            onTest={() => {
                              test(renderedNamedRouting ? renderedSettings.downloader_kind : 'downloader')
                            }}
                          />
                          <DownloadDirectory
                            systemDefault={true}
                            modelValue={renderedSettings.download_directory}
                            onModelValueChange={(value) => {
                              renderedSettings.download_directory = value ?? null
                            }}
                          />
                        </section>
                      ) : renderedPage === 'settingsConnections' ? (
                        <section className={'panel settings-section'} data-screen-app={''}>
                          <p className={'helper credential-hint'} data-screen-app={''}>
                            {t('credentialsNote')}
                          </p>
                          <div className={'service-form'} data-screen-app={''}>
                            <div className={'service-form-heading'} data-screen-app={''}>
                              <h3 data-screen-app={''}>{t('openSubtitles')}</h3>
                              <span
                                className={joinClasses([
                                  'badge',
                                  renderedSecretStatus.opensubtitles_key ? 'completed' : '',
                                ])}
                                data-screen-app={''}
                              >
                                {renderedSecretStatus.opensubtitles_key ? t('credentialSaved') : t('credentialMissing')}
                              </span>
                            </div>
                            <label data-screen-app={''}>
                              {t('apiKey')}{' '}
                              <input
                                type={'password'}
                                autoComplete={'new-password'}
                                placeholder={renderedSecretStatus.opensubtitles_key ? '••••••••' : ''}
                                data-screen-app={''}
                                value={renderedSecrets.opensubtitles_key ?? ''}
                                onChange={($event) => {
                                  renderedSecrets.opensubtitles_key = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <label data-screen-app={''}>
                              {t('subtitleDefaultLanguage')}{' '}
                              <input
                                type={'text'}
                                maxLength={16}
                                placeholder={t('subtitleDefaultLanguagePlaceholder')}
                                autoComplete={'off'}
                                data-screen-app={''}
                                value={renderedSettings.subtitle_default_language ?? ''}
                                onChange={($event) => {
                                  renderedSettings.subtitle_default_language = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <div className={'service-footer'} data-screen-app={''}>
                              <small data-screen-app={''}>{t('openSubtitlesHint')}</small>
                            </div>
                          </div>
                          <div className={'service-form'} data-setting={t('metadataProvider')} data-screen-app={''}>
                            <label data-screen-app={''}>
                              {t('metadataProvider')}
                              <select
                                data-screen-app={''}
                                value={renderedSettings.metadata_provider ?? ''}
                                onChange={($event) => {
                                  renderedSettings.metadata_provider = fieldValue($event.currentTarget, 'text')
                                }}
                              >
                                <option value={'tmdb'} data-screen-app={''}>
                                  {'TMDB'}
                                </option>
                                <option value={'bangumi'} data-screen-app={''}>
                                  {'Bangumi'}
                                </option>
                                <option value={'ani_list'} data-screen-app={''}>
                                  {'AniList'}
                                </option>
                                <option value={'douban'} data-screen-app={''}>
                                  {'Douban'}
                                </option>
                                <option value={'tvdb'} data-screen-app={''}>
                                  {'TVDB'}
                                </option>
                                <option value={'imdb'} data-screen-app={''}>
                                  {'IMDb'}
                                </option>
                              </select>
                            </label>
                            <p className={'helper'} data-screen-app={''}>
                              {t('metadataProviderHint')}
                            </p>
                          </div>
                          <div className={'service-form'} data-screen-app={''}>
                            <div className={'service-form-heading'} data-screen-app={''}>
                              <h3 data-screen-app={''}>{'TMDB'}</h3>
                              <span
                                className={joinClasses(['badge', renderedSecretStatus.tmdb_token ? 'completed' : ''])}
                                data-screen-app={''}
                              >
                                {renderedSecretStatus.tmdb_token ? t('credentialSaved') : t('credentialMissing')}
                              </span>
                            </div>
                            <div className={'form-grid'} data-screen-app={''}>
                              <label data-screen-app={''}>
                                {t('serviceUrl')}
                                <input
                                  type={'url'}
                                  placeholder={'https://api.themoviedb.org/3'}
                                  data-screen-app={''}
                                  value={renderedSettings.tmdb_url ?? ''}
                                  onChange={($event) => {
                                    renderedSettings.tmdb_url = $event.currentTarget.value
                                  }}
                                />
                              </label>
                              <label data-screen-app={''}>
                                {t('token')}
                                <input
                                  type={'password'}
                                  autoComplete={'new-password'}
                                  placeholder={renderedSecretStatus.tmdb_token ? '••••••••' : ''}
                                  data-screen-app={''}
                                  value={renderedSecrets.tmdb_token ?? ''}
                                  onChange={($event) => {
                                    renderedSecrets.tmdb_token = $event.currentTarget.value
                                  }}
                                />
                              </label>
                            </div>
                            <label className={'checkbox-label'} data-screen-app={''}>
                              <input
                                type={'checkbox'}
                                checked={!!renderedSettings.tmdb_original_artwork}
                                onChange={($event) => {
                                  renderedSettings.tmdb_original_artwork = $event.currentTarget.checked
                                }}
                              />{' '}
                              {t('tmdbOriginalArtwork')}
                            </label>
                            <div className={'service-footer'} data-screen-app={''}>
                              <small data-screen-app={''}>{t('tmdbHint')}</small>
                              <button
                                type={'button'}
                                disabled={working('test-tmdb')}
                                onClick={() => {
                                  test('tmdb')
                                }}
                                className={'text-button'}
                                data-screen-app={''}
                              >
                                {renderedConnectionResults.tmdb ? (
                                  <Check size={14} />
                                ) : working('test-tmdb') ? (
                                  <LoaderCircle size={14} className={'spin'} />
                                ) : null}{' '}
                                {renderedConnectionResults.tmdb ? t('connectionSuccess') : t('test')}
                              </button>
                            </div>
                          </div>
                          <div className={'service-form'} data-screen-app={''}>
                            <div className={'service-form-heading'} data-screen-app={''}>
                              <h3 data-screen-app={''}>{'Douban'}</h3>
                              <span
                                className={joinClasses([
                                  'badge',
                                  renderedSettings.metadata_provider === 'douban' && renderedSavedSettings.douban_url
                                    ? 'completed'
                                    : '',
                                ])}
                                data-screen-app={''}
                              >
                                {renderedSettings.metadata_provider === 'douban'
                                  ? t('selectedProvider')
                                  : t('optionalProvider')}
                              </span>
                            </div>
                            <label data-screen-app={''}>
                              {t('serviceUrl')}
                              <input
                                type={'url'}
                                placeholder={'https://frodo.douban.com/api/v2'}
                                data-screen-app={''}
                                value={renderedSettings.douban_url ?? ''}
                                onChange={($event) => {
                                  renderedSettings.douban_url = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <div className={'service-footer'} data-screen-app={''}>
                              <small data-screen-app={''}>{t('doubanHint')}</small>
                              <button
                                type={'button'}
                                disabled={working('test-douban')}
                                onClick={() => {
                                  test('douban')
                                }}
                                className={'text-button'}
                                data-screen-app={''}
                              >
                                {renderedConnectionResults.douban ? (
                                  <Check size={14} />
                                ) : working('test-douban') ? (
                                  <LoaderCircle size={14} className={'spin'} />
                                ) : null}{' '}
                                {renderedConnectionResults.douban ? t('connectionSuccess') : t('test')}
                              </button>
                            </div>
                          </div>
                          <div className={'service-form'} data-screen-app={''}>
                            <div className={'service-form-heading'} data-screen-app={''}>
                              <h3 data-screen-app={''}>{'IMDb'}</h3>
                              <span
                                className={joinClasses([
                                  'badge',
                                  renderedSettings.metadata_provider === 'imdb' &&
                                  renderedSavedSettings.imdb_suggestion_url &&
                                  renderedSavedSettings.imdb_graphql_url
                                    ? 'completed'
                                    : '',
                                ])}
                                data-screen-app={''}
                              >
                                {renderedSettings.metadata_provider === 'imdb'
                                  ? t('selectedProvider')
                                  : t('optionalProvider')}
                              </span>
                            </div>
                            <div className={'form-grid'} data-screen-app={''}>
                              <label data-screen-app={''}>
                                {t('imdbSuggestionUrl')}
                                <input
                                  type={'url'}
                                  placeholder={'https://v2.sg.media-imdb.com/suggestion/x'}
                                  data-screen-app={''}
                                  value={renderedSettings.imdb_suggestion_url ?? ''}
                                  onChange={($event) => {
                                    renderedSettings.imdb_suggestion_url = $event.currentTarget.value
                                  }}
                                />
                              </label>
                              <label data-screen-app={''}>
                                {t('imdbGraphqlUrl')}
                                <input
                                  type={'url'}
                                  placeholder={'https://caching.graphql.imdb.com/'}
                                  data-screen-app={''}
                                  value={renderedSettings.imdb_graphql_url ?? ''}
                                  onChange={($event) => {
                                    renderedSettings.imdb_graphql_url = $event.currentTarget.value
                                  }}
                                />
                              </label>
                            </div>
                            <div className={'service-footer'} data-screen-app={''}>
                              <small data-screen-app={''}>{t('imdbHint')}</small>
                              <button
                                type={'button'}
                                disabled={working('test-imdb')}
                                onClick={() => {
                                  test('imdb')
                                }}
                                className={'text-button'}
                                data-screen-app={''}
                              >
                                {renderedConnectionResults.imdb ? (
                                  <Check size={14} />
                                ) : working('test-imdb') ? (
                                  <LoaderCircle size={14} className={'spin'} />
                                ) : null}{' '}
                                {renderedConnectionResults.imdb ? t('connectionSuccess') : t('test')}
                              </button>
                            </div>
                          </div>
                          <div className={'service-form'} data-screen-app={''}>
                            <div className={'service-form-heading'} data-screen-app={''}>
                              <h3 data-screen-app={''}>{'TVDB'}</h3>
                              <span
                                className={joinClasses([
                                  'badge',
                                  renderedSettings.metadata_provider === 'tvdb' &&
                                  renderedSavedSettings.tvdb_url &&
                                  renderedSecretStatus.tvdb_token
                                    ? 'completed'
                                    : '',
                                ])}
                                data-screen-app={''}
                              >
                                {renderedSettings.metadata_provider === 'tvdb'
                                  ? t('selectedProvider')
                                  : t('optionalProvider')}
                              </span>
                            </div>
                            <div className={'form-grid'} data-screen-app={''}>
                              <label data-screen-app={''}>
                                {t('serviceUrl')}
                                <input
                                  type={'url'}
                                  placeholder={'https://api4.thetvdb.com/v4'}
                                  data-screen-app={''}
                                  value={renderedSettings.tvdb_url ?? ''}
                                  onChange={($event) => {
                                    renderedSettings.tvdb_url = $event.currentTarget.value
                                  }}
                                />
                              </label>
                              <label data-screen-app={''}>
                                {t('token')}
                                <input
                                  type={'password'}
                                  autoComplete={'new-password'}
                                  placeholder={renderedSecretStatus.tvdb_token ? '••••••••' : ''}
                                  data-screen-app={''}
                                  value={renderedSecrets.tvdb_token ?? ''}
                                  onChange={($event) => {
                                    renderedSecrets.tvdb_token = $event.currentTarget.value
                                  }}
                                />
                              </label>
                            </div>
                            <div className={'service-footer'} data-screen-app={''}>
                              <small data-screen-app={''}>{t('tvdbHint')}</small>
                              <button
                                type={'button'}
                                disabled={working('test-tvdb')}
                                onClick={() => {
                                  test('tvdb')
                                }}
                                className={'text-button'}
                                data-screen-app={''}
                              >
                                {renderedConnectionResults.tvdb ? (
                                  <Check size={14} />
                                ) : working('test-tvdb') ? (
                                  <LoaderCircle size={14} className={'spin'} />
                                ) : null}{' '}
                                {renderedConnectionResults.tvdb ? t('connectionSuccess') : t('test')}
                              </button>
                            </div>
                          </div>
                          <div className={'service-form'} data-screen-app={''}>
                            <div className={'service-form-heading'} data-screen-app={''}>
                              <h3 data-screen-app={''}>{'Bangumi'}</h3>
                              <span
                                className={joinClasses([
                                  'badge',
                                  renderedSettings.metadata_provider === 'bangumi' && renderedSavedSettings.bangumi_url
                                    ? 'completed'
                                    : '',
                                ])}
                                data-screen-app={''}
                              >
                                {renderedSettings.metadata_provider === 'bangumi'
                                  ? t('selectedProvider')
                                  : t('optionalProvider')}
                              </span>
                            </div>
                            <label data-screen-app={''}>
                              {t('serviceUrl')}
                              <input
                                type={'url'}
                                placeholder={'https://api.bgm.tv'}
                                data-screen-app={''}
                                value={renderedSettings.bangumi_url ?? ''}
                                onChange={($event) => {
                                  renderedSettings.bangumi_url = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <div className={'service-footer'} data-screen-app={''}>
                              <small data-screen-app={''}>{t('bangumiHint')}</small>
                              <button
                                type={'button'}
                                disabled={working('test-bangumi')}
                                onClick={() => {
                                  test('bangumi')
                                }}
                                className={'text-button'}
                                data-screen-app={''}
                              >
                                {renderedConnectionResults.bangumi ? (
                                  <Check size={14} />
                                ) : working('test-bangumi') ? (
                                  <LoaderCircle size={14} className={'spin'} />
                                ) : null}{' '}
                                {renderedConnectionResults.bangumi ? t('connectionSuccess') : t('test')}
                              </button>
                            </div>
                          </div>
                          <div className={'service-form'} data-screen-app={''}>
                            <div className={'service-form-heading'} data-screen-app={''}>
                              <h3 data-screen-app={''}>{'AniList'}</h3>
                              <span
                                className={joinClasses([
                                  'badge',
                                  renderedSettings.metadata_provider === 'ani_list' && renderedSavedSettings.anilist_url
                                    ? 'completed'
                                    : '',
                                ])}
                                data-screen-app={''}
                              >
                                {renderedSettings.metadata_provider === 'ani_list'
                                  ? t('selectedProvider')
                                  : t('optionalProvider')}
                              </span>
                            </div>
                            <label data-screen-app={''}>
                              {t('serviceUrl')}
                              <input
                                type={'url'}
                                placeholder={'https://graphql.anilist.co'}
                                data-screen-app={''}
                                value={renderedSettings.anilist_url ?? ''}
                                onChange={($event) => {
                                  renderedSettings.anilist_url = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <div className={'service-footer'} data-screen-app={''}>
                              <small data-screen-app={''}>{t('anilistHint')}</small>
                              <button
                                type={'button'}
                                disabled={working('test-anilist')}
                                onClick={() => {
                                  test('anilist')
                                }}
                                className={'text-button'}
                                data-screen-app={''}
                              >
                                {renderedConnectionResults.anilist ? (
                                  <Check size={14} />
                                ) : working('test-anilist') ? (
                                  <LoaderCircle size={14} className={'spin'} />
                                ) : null}{' '}
                                {renderedConnectionResults.anilist ? t('connectionSuccess') : t('test')}
                              </button>
                            </div>
                          </div>
                          <div className={'service-form'} data-screen-app={''}>
                            <div className={'service-form-heading'} data-screen-app={''}>
                              <h3 data-screen-app={''}>{t('fanart')}</h3>
                              <span
                                className={joinClasses([
                                  'badge',
                                  renderedSecretStatus.fanart_api_key ? 'completed' : '',
                                ])}
                                data-screen-app={''}
                              >
                                {renderedSecretStatus.fanart_api_key ? t('credentialSaved') : t('credentialMissing')}
                              </span>
                            </div>
                            <label className={'checkbox-label'} data-screen-app={''}>
                              <input
                                type={'checkbox'}
                                data-screen-app={''}
                                checked={!!renderedSettings.fanart_enable}
                                onChange={($event) => {
                                  renderedSettings.fanart_enable = $event.currentTarget.checked
                                }}
                              />{' '}
                              {t('fanartEnable')}
                            </label>
                            <label data-screen-app={''}>
                              {t('fanartApiKey')}{' '}
                              <input
                                type={'password'}
                                autoComplete={'new-password'}
                                placeholder={renderedSecretStatus.fanart_api_key ? '••••••••' : ''}
                                data-screen-app={''}
                                value={renderedSecrets.fanart_api_key ?? ''}
                                onChange={($event) => {
                                  renderedSecrets.fanart_api_key = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <label data-screen-app={''}>
                              {t('fanartLanguages')}{' '}
                              <input
                                type={'text'}
                                maxLength={64}
                                placeholder={t('fanartLanguagesPlaceholder')}
                                autoComplete={'off'}
                                data-screen-app={''}
                                value={renderedSettings.fanart_lang ?? ''}
                                onChange={($event) => {
                                  renderedSettings.fanart_lang = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <div className={'service-footer'} data-screen-app={''}>
                              <small data-screen-app={''}>{t('fanartHint')}</small>
                              <span data-screen-app={''} />
                            </div>
                          </div>
                          <div className={'service-form'} data-screen-app={''}>
                            <div className={'service-form-heading'} data-screen-app={''}>
                              <h3 data-screen-app={''}>{'Prowlarr'}</h3>
                              <span
                                className={joinClasses(['badge', renderedSecretStatus.prowlarr_key ? 'completed' : ''])}
                                data-screen-app={''}
                              >
                                {renderedSecretStatus.prowlarr_key ? t('credentialSaved') : t('credentialMissing')}
                              </span>
                            </div>
                            <div className={'form-grid'} data-screen-app={''}>
                              <label data-screen-app={''}>
                                {t('serviceUrl')}
                                <input
                                  type={'url'}
                                  placeholder={'http://localhost:9696'}
                                  data-screen-app={''}
                                  value={renderedSettings.prowlarr_url ?? ''}
                                  onChange={($event) => {
                                    renderedSettings.prowlarr_url = $event.currentTarget.value
                                  }}
                                />
                              </label>
                              <label data-screen-app={''}>
                                {t('apiKey')}
                                <input
                                  type={'password'}
                                  autoComplete={'new-password'}
                                  placeholder={renderedSecretStatus.prowlarr_key ? '••••••••' : ''}
                                  data-screen-app={''}
                                  value={renderedSecrets.prowlarr_key ?? ''}
                                  onChange={($event) => {
                                    renderedSecrets.prowlarr_key = $event.currentTarget.value
                                  }}
                                />
                              </label>
                            </div>
                            <div className={'service-footer'} data-screen-app={''}>
                              <span data-screen-app={''} />
                              <button
                                type={'button'}
                                disabled={working('test-prowlarr')}
                                onClick={() => {
                                  test('prowlarr')
                                }}
                                className={'text-button'}
                                data-screen-app={''}
                              >
                                {renderedConnectionResults.prowlarr ? t('connectionSuccess') : t('test')}
                              </button>
                            </div>
                          </div>
                          <div className={'service-form'} data-screen-app={''}>
                            <div className={'service-form-heading'} data-screen-app={''}>
                              <h3 data-screen-app={''}>
                                <Music2 size={19} />
                                {'MusicBrainz'}
                              </h3>
                            </div>
                            <label data-screen-app={''}>
                              {t('musicProviderUrl')}
                              <input
                                type={'url'}
                                placeholder={'https://musicbrainz.org/ws/2'}
                                data-screen-app={''}
                                value={renderedSettings.musicbrainz_url ?? ''}
                                onChange={($event) => {
                                  renderedSettings.musicbrainz_url = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <p className={'helper'} data-screen-app={''}>
                              {t('musicProviderHint')}
                            </p>
                            <label className={'checkbox-label'} data-screen-app={''}>
                              <input
                                type={'checkbox'}
                                data-screen-app={''}
                                checked={!!renderedSettings.music_metadata_to_simplified}
                                onChange={($event) => {
                                  renderedSettings.music_metadata_to_simplified = $event.currentTarget.checked
                                }}
                              />{' '}
                              {t('musicMetadataToSimplified')}
                            </label>
                            <label className={'checkbox-label'} data-screen-app={''}>
                              <input
                                type={'checkbox'}
                                data-screen-app={''}
                                checked={!!renderedSettings.music_cue_enable}
                                onChange={($event) => {
                                  renderedSettings.music_cue_enable = $event.currentTarget.checked
                                }}
                              />{' '}
                              {t('musicCueEnable')}
                            </label>
                            <div className={'form-grid'} data-screen-app={''}>
                              <label data-screen-app={''}>
                                {t('musicReleaseRegions')}{' '}
                                <input
                                  maxLength={256}
                                  placeholder={'CN,TW,HK'}
                                  data-screen-app={''}
                                  value={renderedSettings.music_release_regions ?? ''}
                                  onChange={($event) => {
                                    renderedSettings.music_release_regions = $event.currentTarget.value
                                  }}
                                />
                              </label>
                              <label data-screen-app={''}>
                                {t('musicReleaseScripts')}{' '}
                                <input
                                  maxLength={256}
                                  placeholder={'Hans,Hant,Latn'}
                                  data-screen-app={''}
                                  value={renderedSettings.music_release_scripts ?? ''}
                                  onChange={($event) => {
                                    renderedSettings.music_release_scripts = $event.currentTarget.value
                                  }}
                                />
                              </label>
                            </div>
                            <label data-screen-app={''}>
                              {t('coverArtProviderUrl')}
                              <input
                                type={'url'}
                                placeholder={'https://coverartarchive.org'}
                                data-screen-app={''}
                                value={renderedSettings.coverart_url ?? ''}
                                onChange={($event) => {
                                  renderedSettings.coverart_url = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <p className={'helper'} data-screen-app={''}>
                              {t('coverArtProviderHint')}
                            </p>
                            <label data-screen-app={''}>
                              {t('listenbrainzProviderUrl')}
                              <input
                                type={'url'}
                                placeholder={'https://api.listenbrainz.org/1'}
                                data-screen-app={''}
                                value={renderedSettings.listenbrainz_url ?? ''}
                                onChange={($event) => {
                                  renderedSettings.listenbrainz_url = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <p className={'helper'} data-screen-app={''}>
                              {t('listenbrainzProviderHint')}
                            </p>
                            <label data-screen-app={''}>
                              {t('doubanMusicProviderUrl')}
                              <input
                                type={'url'}
                                placeholder={'https://music.douban.com'}
                                data-screen-app={''}
                                value={renderedSettings.douban_music_url ?? ''}
                                onChange={($event) => {
                                  renderedSettings.douban_music_url = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <p className={'helper'} data-screen-app={''}>
                              {t('doubanMusicProviderHint')}
                            </p>
                            <label data-screen-app={''}>
                              {t('lrclibProviderUrl')}
                              <input
                                type={'url'}
                                placeholder={'https://lrclib.net'}
                                data-screen-app={''}
                                value={renderedSettings.lrclib_url ?? ''}
                                onChange={($event) => {
                                  renderedSettings.lrclib_url = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <p className={'helper'} data-screen-app={''}>
                              {t('lrclibProviderHint')}
                            </p>
                            <label data-screen-app={''}>
                              {t('amllProviderUrl')}
                              <input
                                type={'url'}
                                placeholder={'https://api.amll.dev'}
                                data-screen-app={''}
                                value={renderedSettings.amll_url ?? ''}
                                onChange={($event) => {
                                  renderedSettings.amll_url = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <p className={'helper'} data-screen-app={''}>
                              {t('amllProviderHint')}
                            </p>
                            <label data-screen-app={''}>
                              {t('musicAutomaticLyrics')}{' '}
                              <select
                                data-screen-app={''}
                                value={renderedSettings.music_lyrics_policy ?? ''}
                                onChange={($event) => {
                                  renderedSettings.music_lyrics_policy = fieldValue($event.currentTarget, 'text')
                                }}
                              >
                                {(['skip', 'missing_only', 'upgrade', 'overwrite'] as const).map((policy) => (
                                  <option key={policy} data-screen-app={''} {...optionValue(policy)}>
                                    {t(`musicLyricsScrapePolicy_${policy}`)}
                                  </option>
                                ))}
                              </select>
                            </label>
                            <label className={'checkbox-label'} data-screen-app={''}>
                              <input
                                type={'checkbox'}
                                data-screen-app={''}
                                checked={!!renderedSettings.music_lyrics_to_simplified}
                                onChange={($event) => {
                                  renderedSettings.music_lyrics_to_simplified = $event.currentTarget.checked
                                }}
                              />{' '}
                              {t('musicLyricsToSimplified')}
                            </label>
                            <label data-screen-app={''}>
                              {t('theaudiodbProviderUrl')}
                              <input
                                type={'url'}
                                placeholder={'https://www.theaudiodb.com/api/v1/json'}
                                data-screen-app={''}
                                value={renderedSettings.theaudiodb_url ?? ''}
                                onChange={($event) => {
                                  renderedSettings.theaudiodb_url = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <label data-screen-app={''}>
                              {t('theaudiodbApiKey')}{' '}
                              <span
                                className={joinClasses([
                                  'badge',
                                  renderedSecretStatus.theaudiodb_api_key ? 'completed' : '',
                                ])}
                                data-screen-app={''}
                              >
                                {renderedSecretStatus.theaudiodb_api_key
                                  ? t('credentialSaved')
                                  : t('credentialMissing')}
                              </span>
                              <input
                                type={'password'}
                                autoComplete={'new-password'}
                                placeholder={renderedSecretStatus.theaudiodb_api_key ? '••••••••' : ''}
                                data-screen-app={''}
                                value={renderedSecrets.theaudiodb_api_key ?? ''}
                                onChange={($event) => {
                                  renderedSecrets.theaudiodb_api_key = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <p className={'helper'} data-screen-app={''}>
                              {t('theaudiodbProviderHint')}
                            </p>
                            <label data-screen-app={''}>
                              {t('acoustidApiKey')}{' '}
                              <span
                                className={joinClasses([
                                  'badge',
                                  renderedSecretStatus.acoustid_api_key ? 'completed' : '',
                                ])}
                                data-screen-app={''}
                              >
                                {renderedSecretStatus.acoustid_api_key ? t('credentialSaved') : t('credentialMissing')}
                              </span>
                              <input
                                type={'password'}
                                autoComplete={'new-password'}
                                placeholder={renderedSecretStatus.acoustid_api_key ? '••••••••' : ''}
                                data-screen-app={''}
                                value={renderedSecrets.acoustid_api_key ?? ''}
                                onChange={($event) => {
                                  renderedSecrets.acoustid_api_key = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <fieldset className={'workflow-source-options'} data-screen-app={''}>
                              <legend data-screen-app={''}>{t('musicCatalogSources')}</legend>
                              {renderedCatalogRows.map((row, index) => (
                                <label key={row.source} className={'checkbox-label'} data-screen-app={''}>
                                  <input
                                    type={'checkbox'}
                                    checked={row.enabled}
                                    onChange={($event) => {
                                      setCatalogEnabled(index, ($event.target as HTMLInputElement).checked)
                                    }}
                                    data-screen-app={''}
                                  />
                                  <span data-screen-app={''}>{catalogSourceLabel(row.source)}</span>
                                  <button
                                    type={'button'}
                                    disabled={index === 0}
                                    onClick={() => {
                                      moveCatalogRow(index, -1)
                                    }}
                                    className={'text-button'}
                                    data-screen-app={''}
                                  >
                                    {t('musicCatalogMoveEarlier', { name: catalogSourceLabel(row.source) })}
                                  </button>
                                  <button
                                    type={'button'}
                                    disabled={index === renderedCatalogRows.length - 1}
                                    onClick={() => {
                                      moveCatalogRow(index, 1)
                                    }}
                                    className={'text-button'}
                                    data-screen-app={''}
                                  >
                                    {t('musicCatalogMoveLater', { name: catalogSourceLabel(row.source) })}
                                  </button>
                                </label>
                              ))}
                            </fieldset>
                            <p className={'helper'} data-screen-app={''}>
                              {t('musicCatalogSourcesHint')}
                            </p>
                          </div>
                          <div className={'service-form'} data-screen-app={''}>
                            <div className={'service-form-heading'} data-screen-app={''}>
                              <h3 data-screen-app={''}>{t('mediaServer')}</h3>
                              <span className={'badge'} data-screen-app={''}>
                                {'Jellyfin / Emby / Plex / Kodi'}
                              </span>
                            </div>
                            <div className={'form-grid'} data-screen-app={''}>
                              <label data-screen-app={''}>
                                {t('mediaServer')}
                                <select
                                  data-screen-app={''}
                                  value={renderedSettings.media_server_kind ?? ''}
                                  onChange={($event) => {
                                    renderedSettings.media_server_kind = fieldValue($event.currentTarget, 'text')
                                  }}
                                >
                                  <option value={'jellyfin'} data-screen-app={''}>
                                    {'Jellyfin'}
                                  </option>
                                  <option value={'emby'} data-screen-app={''}>
                                    {'Emby'}
                                  </option>
                                  <option value={'plex'} data-screen-app={''}>
                                    {'Plex'}
                                  </option>
                                  <option value={'kodi'} data-screen-app={''}>
                                    {'Kodi'}
                                  </option>
                                </select>
                              </label>
                              <label data-screen-app={''}>
                                {t('serviceUrl')}
                                <input
                                  type={'url'}
                                  placeholder={'http://localhost:8096'}
                                  data-screen-app={''}
                                  value={renderedSettings.media_server_url ?? ''}
                                  onChange={($event) => {
                                    renderedSettings.media_server_url = $event.currentTarget.value
                                  }}
                                />
                              </label>
                              <label className={'full-width'} data-screen-app={''}>
                                {t('apiKey')}
                                <input
                                  type={'password'}
                                  autoComplete={'new-password'}
                                  placeholder={renderedSecretStatus.media_server_key ? '••••••••' : ''}
                                  data-screen-app={''}
                                  value={renderedSecrets.media_server_key ?? ''}
                                  onChange={($event) => {
                                    renderedSecrets.media_server_key = $event.currentTarget.value
                                  }}
                                />
                              </label>
                            </div>
                            {renderedSettings.media_server_kind === 'plex' ? (
                              <p className={'helper'} data-screen-app={''}>
                                {t('plexTokenHint')}
                              </p>
                            ) : renderedSettings.media_server_kind === 'kodi' ? (
                              <p className={'helper'} data-screen-app={''}>
                                {t('kodiTokenHint')}
                              </p>
                            ) : null}
                            <label className={'checkbox-label'} data-screen-app={''}>
                              <input
                                type={'checkbox'}
                                data-screen-app={''}
                                checked={!!renderedSettings.media_server_sync_enabled}
                                onChange={($event) => {
                                  renderedSettings.media_server_sync_enabled = $event.currentTarget.checked
                                }}
                              />{' '}
                              {t('serverSyncEnabled')}
                            </label>
                            <p className={'helper'} data-screen-app={''}>
                              {t('serverSyncHint')}
                            </p>
                            {['jellyfin', 'emby', 'plex'].includes(renderedSettings.media_server_kind) ? (
                              <ScanPaths
                                modelValue={renderedSettings.media_server_scan_paths}
                                onModelValueChange={(value) => {
                                  renderedSettings.media_server_scan_paths = value
                                }}
                              />
                            ) : null}
                            <div className={'service-footer'} data-screen-app={''}>
                              <span data-screen-app={''} />
                              <button
                                type={'button'}
                                disabled={working('test-media_server')}
                                onClick={() => {
                                  test('media_server')
                                }}
                                className={'text-button'}
                                data-screen-app={''}
                              >
                                {renderedConnectionResults.media_server ? t('connectionSuccess') : t('test')}
                              </button>
                            </div>
                          </div>
                        </section>
                      ) : renderedPage === 'settingsOrganization' ? (
                        <section className={'panel settings-section'} data-screen-app={''}>
                          <label data-screen-app={''}>
                            {t('libraryPath')}
                            <input
                              placeholder={t('libraryPathExample')}
                              data-screen-app={''}
                              value={displayPath(renderedSettings.library_path ?? '')}
                              onChange={($event) => {
                                renderedSettings.library_path = $event.currentTarget.value
                              }}
                            />
                            <small data-screen-app={''}>{t('dataLocation')}</small>
                          </label>
                          <label className={'checkbox-label'} data-screen-app={''}>
                            <input
                              type={'checkbox'}
                              aria-describedby={'library-watch-hint'}
                              data-screen-app={''}
                              checked={!!renderedSettings.library_watch_enabled}
                              onChange={($event) => {
                                renderedSettings.library_watch_enabled = $event.currentTarget.checked
                              }}
                            />{' '}
                            {t('libraryWatch')}
                          </label>
                          <p id={'library-watch-hint'} className={'helper'} data-screen-app={''}>
                            {t('libraryWatchHint')}
                          </p>
                          <label className={'checkbox-label'} data-screen-app={''}>
                            <input
                              type={'checkbox'}
                              data-screen-app={''}
                              checked={!!renderedSettings.library_auto_import_nfo}
                              onChange={($event) => {
                                renderedSettings.library_auto_import_nfo = $event.currentTarget.checked
                              }}
                            />{' '}
                            {t('libraryAutoImportNfo')}
                          </label>
                          <label className={'checkbox-label'} data-screen-app={''}>
                            <input
                              type={'checkbox'}
                              data-screen-app={''}
                              checked={!!renderedSettings.library_auto_match_movies}
                              onChange={($event) => {
                                renderedSettings.library_auto_match_movies = $event.currentTarget.checked
                              }}
                            />{' '}
                            {t('libraryAutoMatchMovies')}
                          </label>
                          <label className={'checkbox-label'} data-screen-app={''}>
                            <input
                              type={'checkbox'}
                              data-screen-app={''}
                              checked={!!renderedSettings.library_auto_match_tv}
                              onChange={($event) => {
                                renderedSettings.library_auto_match_tv = $event.currentTarget.checked
                              }}
                            />{' '}
                            {t('libraryAutoMatchTv')}
                          </label>
                          <div className={'section-heading mapping-heading'} data-screen-app={''}>
                            <h3 data-screen-app={''}>{t('pathMappings')}</h3>
                            <button
                              type={'button'}
                              onClick={() => {
                                renderedSettings.path_mappings.push({ remote: '', local: '' })
                              }}
                              className={'text-button'}
                              data-screen-app={''}
                            >
                              <Plus size={15} />
                              {t('addMapping')}
                            </button>
                          </div>
                          <p className={'helper'} data-screen-app={''}>
                            {t('mappingHint')}
                          </p>
                          {renderedSettings.path_mappings.map((mapping, index) => (
                            <div key={index} className={'mapping-row'} data-screen-app={''}>
                              <label data-screen-app={''}>
                                {t('remotePath')}
                                <input
                                  placeholder={'/downloads'}
                                  required={true}
                                  data-screen-app={''}
                                  value={displayPath(mapping.remote ?? '')}
                                  onChange={($event) => {
                                    mapping.remote = $event.currentTarget.value
                                  }}
                                />
                              </label>
                              <ArrowRight size={17} />
                              <label data-screen-app={''}>
                                {t('localPath')}
                                <input
                                  placeholder={'Z:/Downloads'}
                                  required={true}
                                  data-screen-app={''}
                                  value={displayPath(mapping.local ?? '')}
                                  onChange={($event) => {
                                    mapping.local = $event.currentTarget.value
                                  }}
                                />
                              </label>
                              <button
                                type={'button'}
                                aria-label={t('remove')}
                                onClick={() => {
                                  renderedSettings.path_mappings.splice(index, 1)
                                }}
                                className={'icon-button danger'}
                                data-screen-app={''}
                              >
                                <Trash2 size={17} />
                              </button>
                            </div>
                          ))}
                        </section>
                      ) : null}
                      {renderedPage === 'settingsConnections' ? (
                        <section className={'panel settings-section'} data-setting={t('rssProxy')} data-screen-app={''}>
                          <h2 data-screen-app={''}>{t('rssProxy')}</h2>
                          <div className={'form-grid'} data-screen-app={''}>
                            <label className={'full-width'} data-screen-app={''}>
                              {t('rssProxyUrl')}
                              <input
                                type={'url'}
                                data-screen-app={''}
                                value={renderedSettings.http_proxy_url ?? ''}
                                onChange={($event) => {
                                  renderedSettings.http_proxy_url = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <label data-screen-app={''}>
                              {t('rssProxyUsername')}
                              <input
                                autoComplete={'off'}
                                data-screen-app={''}
                                value={renderedSettings.http_proxy_username ?? ''}
                                onChange={($event) => {
                                  renderedSettings.http_proxy_username = $event.currentTarget.value
                                }}
                              />
                            </label>
                            <label data-screen-app={''}>
                              {t('rssProxyPassword')}
                              <input
                                type={'password'}
                                autoComplete={'new-password'}
                                data-screen-app={''}
                                value={renderedSecrets.http_proxy_password ?? ''}
                                onChange={($event) => {
                                  renderedSecrets.http_proxy_password = $event.currentTarget.value
                                }}
                              />
                            </label>
                          </div>
                        </section>
                      ) : null}
                      {renderedPage === 'settingsConnections' ? (
                        <section
                          aria-label={t('pluginCompatibility')}
                          data-setting={t('pluginCompatibility')}
                          className={'panel settings-section'}
                          data-screen-app={''}
                        >
                          <div className={'settings-section-heading'} data-screen-app={''}>
                            <div data-screen-app={''}>
                              <h2 data-screen-app={''}>{t('pluginCompatibility')}</h2>
                              <p data-screen-app={''}>{t('pythonInterpreterHint')}</p>
                            </div>
                          </div>
                          <label data-screen-app={''}>
                            {t('pythonInterpreter')}
                            <input
                              placeholder={
                                renderedLocale === 'zh-Hans' ? 'C:/Python314/python.exe' : '/usr/bin/python3'
                              }
                              data-screen-app={''}
                              value={displayPath(renderedSettings.plugin_python_path ?? '')}
                              onChange={($event) => {
                                renderedSettings.plugin_python_path = $event.currentTarget.value
                              }}
                            />
                          </label>
                        </section>
                      ) : null}
                      {renderedPage === 'settingsOrganization' ? (
                        <section className={'panel settings-section'} data-screen-app={''}>
                          <RecognitionWords
                            global={true}
                            modelValue={renderedSettings.recognition_words}
                            onModelValueChange={(value) => {
                              renderedSettings.recognition_words = value ?? []
                            }}
                            releaseGroups={renderedSettings.custom_release_groups}
                            onReleaseGroupsChange={(value) => {
                              renderedSettings.custom_release_groups = value
                            }}
                          />
                        </section>
                      ) : null}
                      {renderedPage === 'settingsOrganization' ? (
                        <NamingPanel
                          modelValue={renderedSettings.naming}
                          onModelValueChange={(value) => {
                            renderedSettings.naming = value
                          }}
                        />
                      ) : null}
                      {renderedPage === 'settingsAutomation' ? (
                        <div className="shell-component">
                          {createElement(AutomationFields, {
                            policy: { ...renderedSettings.postprocessing },
                            interval: renderedSettings.subscription_search_interval_hours,
                            setPolicy: (value) => {
                              renderedSettings.postprocessing = value
                            },
                            setInterval: (value) => {
                              renderedSettings.subscription_search_interval_hours = value
                            },
                          })}
                        </div>
                      ) : null}
                      {renderedPage === 'settingsSystem' ? (
                        <div className="shell-component">
                          {createElement(MemoryCache, {
                            value: renderedSettings.memory_cache,
                            change: (value) => {
                              renderedSettings.memory_cache = value
                              memoryCacheEdited.value = true
                            },
                          })}
                        </div>
                      ) : null}
                      <div
                        className={joinClasses('settings-save', {
                          'appearance-save': renderedPage === 'settingsAppearance',
                          'downloader-save': renderedPage === 'settingsDownloaders',
                          'system-save': renderedPage === 'settingsSystem',
                        })}
                        data-screen-app={''}
                      >
                        {renderedToast ? (
                          <p role={'status'} className={'settings-toast'} data-screen-app={''}>
                            <Check size={16} />
                            {t(renderedToast)}
                          </p>
                        ) : null}
                        <div className="shell-component">
                          {createElement(SaveSettings, { saving: working('settings') })}
                        </div>
                      </div>
                    </form>
                    {renderedPage === 'settingsAutomation' ? (
                      <div ref={musicProcessingSettingsAnchor.attach} tabIndex={-1} data-screen-app={''}>
                        <MusicProcessingSettings
                          revision={renderedPostprocessRevision}
                          onChanged={() => {
                            postprocessRevision.value++
                          }}
                        />
                      </div>
                    ) : null}
                    {renderedPage === 'settingsConnections' ? (
                      <>
                        <div data-setting={t('serverConnections')}>
                          <MediaServerConnectionsPanel />
                        </div>
                        <div data-setting={t('callbacksTitle')}>
                          <MediaServerCallbacksPanel />
                        </div>
                        <div data-setting={t('assistantModels')}>
                          <ModelSettings />
                        </div>
                        <div data-setting={t('mcpClientsTitle')}>
                          <McpClientsSettings />
                        </div>
                        <div data-setting={t('mcpTitle')}>
                          <McpSettings />
                        </div>
                        <div data-setting={desktop ? t('accountManagement') : undefined}>
                          <Accounts />
                        </div>
                      </>
                    ) : null}
                    {renderedPage === 'settingsOrganization' ? <ClassificationPanel /> : null}
                    {renderedPage === 'settingsAutomation' ? <ReleaseRulesPanel /> : null}
                    {renderedPage === 'settingsSystem' ? <DatabaseBackupPanel onImported={profileImported} /> : null}
                  </div>
                ) : null}
                <div style={{ display: renderedPage === 'discover' ? undefined : 'none' }} data-screen-app={''}>
                  <DiscoveryPanel
                    active={renderedPage === 'discover'}
                    configured={renderedMetadataReady}
                    provider={renderedSavedSettings.metadata_provider}
                    providerName={renderedMetadataName}
                    revision={renderedDiscoveryRevision}
                    onSelect={($event) => {
                      selected.value = $event
                    }}
                    onSettings={() => {
                      go('settingsConnections')
                    }}
                  />
                </div>
                {renderedPage === 'music' ? (
                  <MusicPanel active={renderedPage === 'music'} revision={renderedDiscoveryRevision} />
                ) : null}
              </main>
            </div>
          </div>
          <DownloadReviewPanel
            item={renderedReviewItem}
            downloaderName={
              renderedDestination
                ? renderedDestination.name || downloaderLabel(renderedDestination.downloader_id)
                : downloaderLabel(renderedDownloadTarget)
            }
            inheritedDirectory={
              renderedDestination ? renderedDestination.default_directory : targetDirectory(renderedDownloadTarget)
            }
            categoryKind={renderedManualDownload ? undefined : renderedResourceMedia?.kind}
            checking={renderedDestinationLoading}
            submitting={working('submit')}
            ready={
              !renderedDestinationLoading &&
              !renderedDestinationFailure &&
              (!renderedNamedRouting || !!renderedDestination)
            }
            destinationFailure={renderedDestinationFailure ? errorMessage(renderedDestinationFailure) : ''}
            submissionFailure={renderedSubmissionFailure ? errorMessage(renderedSubmissionFailure) : ''}
            onClose={closeModal}
            onSubmit={submitDownload}
            onReviewDestination={() => {
              destinationRevision.value++
            }}
            target={renderedDownloadTarget}
            onTargetChange={(value) => {
              downloadTarget.value = value as typeof downloadTarget.value
            }}
            directory={renderedDownloadDirectory}
            onDirectoryChange={(value) => {
              downloadDirectory.value = value as typeof downloadDirectory.value
            }}
            category={renderedDownloadCategory}
            onCategoryChange={(value) => {
              downloadCategory.value = value as typeof downloadCategory.value
            }}
          />
          <OrganizeDownloadPanel
            name={renderedOrganizationDownload?.name ?? null}
            downloader={downloaderLabel(renderedOrganizationTarget)}
            matches={renderedOrganizationMatches}
            searched={renderedOrganizationSearched}
            plan={renderedOrganizationPlan}
            searching={working('identify')}
            previewing={working('preview')}
            executing={working('organize')}
            failure={renderedOrganizationError}
            onSearch={identify}
            onPreview={previewOrganization}
            onEdit={editOrganization}
            onExecute={executeOrganization}
            onClose={closeModal}
            query={renderedOrganizationQuery}
            minimumSize={organizationMinimumSize.value}
            onMinimumSizeChange={(value) => {
              organizationMinimumSize.value = value
            }}
            onQueryChange={(value) => {
              organizationQuery.value = value as typeof organizationQuery.value
            }}
            kind={renderedOrganizationKind}
            onKindChange={(value) => {
              organizationKind.value = value as typeof organizationKind.value
            }}
            media={renderedOrganizationMedia}
            onMediaChange={(value) => {
              organizationMedia.value = value as typeof organizationMedia.value
            }}
          />
          <SubscriptionEditorPanel
            inherited={targetDirectory(renderedSubscriptionDraft?.downloader_id ?? null)}
            routedDefault={!renderedSubscriptionDraft?.downloader_id && renderedSiteRoutes}
            systemHours={renderedSavedSettings.subscription_search_interval_hours}
            saving={working('subscription')}
            ready={renderedSubscriptionScopeReady}
            failure={renderedSubscriptionFailure}
            onReady={($event) => {
              subscriptionScopeReady.value = $event
            }}
            onSubmit={saveSubscription}
            onClose={closeModal}
            modelValue={renderedSubscriptionDraft}
            onModelValueChange={(value) => {
              subscriptionDraft.value = value as typeof subscriptionDraft.value
            }}
          />
          {renderedSelected ? (
            <MediaDetailPanel
              media={renderedSelected}
              revision={renderedDiscoveryRevision}
              error={renderedError}
              searching={working('search')}
              onClose={closeModal}
              onSelect={($event) => {
                selected.value = $event
              }}
              onSearch={findReleases}
              onSubscribe={($event) => {
                subscribe($event.media, $event.season, $event.end_episode)
              }}
            />
          ) : null}
          {renderedToast && !isSettingsPage(renderedPage) ? (
            <div role={'status'} className={'toast'} data-screen-app={''}>
              <Check size={18} />
              {t(renderedToast)}
            </div>
          ) : null}
        </div>
      </ShellTheme>
    )
  }
})
export default App
