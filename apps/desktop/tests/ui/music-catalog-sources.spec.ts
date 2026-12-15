import { expect, type Page, test } from '@playwright/test'
import { DEFAULT_NAMING, DEFAULT_POSTPROCESSING, type Settings } from '@/shared/api/generated'
import { en, zhHans } from '@/shared/i18n'
import { navigate } from './navigate'

type Fixture = {
  settings: Settings
  saves: Settings[]
  finishedReads: number
}
declare global {
  interface Window {
    musicCatalogFixture: Fixture
  }
}

const pageErrors = new WeakMap<Page, string[]>()
test.beforeEach(({ page }) => {
  const errors: string[] = []
  pageErrors.set(page, errors)
  page.on('pageerror', (error) => errors.push(error.message))
  page.on('console', (message) => {
    if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
  })
})
test.afterEach(({ page }) => expect(pageErrors.get(page)).toEqual([]))

async function boot(page: Page, language: 'en' | 'zh-Hans') {
  const seed: Settings = {
    memory_cache: true,
    recognition_words: [],
    download_directory: null,
    tmdb_url: 'https://api.themoviedb.org/3',
    metadata_provider: 'tmdb',
    bangumi_url: 'https://api.bgm.tv',
    anilist_url: 'https://graphql.anilist.co',
    douban_url: 'https://frodo.douban.com/api/v2',
    douban_music_url: 'https://music.douban.com',
    tvdb_url: 'https://api4.thetvdb.com/v4',
    imdb_suggestion_url: 'https://v2.sg.media-imdb.com/suggestion/x',
    imdb_graphql_url: 'https://caching.graphql.imdb.com/',
    musicbrainz_url: 'https://musicbrainz.org/ws/2',
    coverart_url: 'https://coverartarchive.org',
    listenbrainz_url: 'https://api.listenbrainz.org/1',
    lrclib_url: 'https://lrclib.net',
    amll_url: 'https://api.amll.dev',
    theaudiodb_url: 'https://www.theaudiodb.com/api/v1/json',
    music_catalog_sources: ['musicbrainz', 'theaudiodb', 'doubanmusic'],
    prowlarr_url: '',
    qbittorrent_url: '',
    qbittorrent_username: '',
    downloader_kind: 'qbittorrent',
    transmission_url: '',
    transmission_username: '',
    rtorrent_url: '',
    rtorrent_username: '',
    library_path: '',
    library_watch_enabled: false,
    path_mappings: [],
    language,
    theme: language === 'en' ? 'light' : 'dark',
    hue: 250,
    subscription_search_interval_hours: 24,
    media_server_url: '',
    media_server_kind: 'jellyfin',
    media_server_sync_enabled: false,
    naming: DEFAULT_NAMING,
    postprocessing: DEFAULT_POSTPROCESSING,
    plugin_python_path: '',
    subtitle_default_language: '',
    fanart_enable: true,
    fanart_lang: 'zh,en',
    fanart_url: 'https://webservice.fanart.tv/v3',
  }
  await page.addInitScript((settings) => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const callbacks = new Map<number, (event: unknown) => void>()
    const handlers = new Set<number>()
    let callbackId = 0
    const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
    const fixture: Fixture = { settings, saves: [], finishedReads: 0 }
    window.musicCatalogFixture = fixture
    Object.defineProperty(window, '__TAURI_EVENT_PLUGIN_INTERNALS__', {
      value: { unregisterListener: (_event: string, id: number) => handlers.delete(id) },
    })
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {
        transformCallback: (callback: (event: unknown) => void) => {
          callbacks.set(++callbackId, callback)
          return callbackId
        },
        invoke: async (
          command: string,
          payload: { event?: string; handler: number; command: { type: string; args?: Record<string, unknown> } },
        ) => {
          if (command === 'server_selection') {
            const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
            const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
            return {
              target: 'local',
              endpoint: null,
              session: { target: 'local', endpoint: null, generation: 1, settings },
            }
          }
          if (command === 'plugin:event|listen') {
            if (payload.event === 'engine-event') handlers.add(payload.handler)
            return payload.handler
          }
          if (command === 'plugin:event|unlisten') return
          const request = payload.command
          switch (request.type) {
            case 'get_settings':
              fixture.finishedReads++
              return copy(fixture.settings)
            case 'secret_status':
              return {}
            case 'save_settings': {
              const submitted = copy(request.args?.settings as Settings)
              fixture.saves.push(submitted)
              fixture.settings = submitted
              return null
            }
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'downloader_connections':
              return { instances: [], default_id: null }
            case 'media_server_connections':
              return []
            case 'music_explore':
              return { artists: [], albums: [], page: 1, pages: 1 }
            default:
              return []
          }
        },
      },
    })
  }, seed)
  await page.goto('/')
  await expect(page.locator('.app-shell')).toBeVisible()
  await expect.poll(() => page.evaluate(() => window.musicCatalogFixture.finishedReads)).toBeGreaterThan(0)
}

for (const language of ['en', 'zh-Hans'] as const) {
  const c = language === 'en' ? en : zhHans
  test(`music settings save recognition and lyrics source order in ${language}`, async ({ page }) => {
    await boot(page, language)
    await navigate(page, c.settingsConnections)
    const coverArt = page.getByRole('textbox', { name: c.coverArtProviderUrl, exact: true })
    await expect(coverArt).toHaveValue('https://coverartarchive.org')
    await coverArt.fill('https://covers.example.test')
    const sources = page.locator('.workflow-source-options').filter({ hasText: c.musicCatalogSources })
    await sources.scrollIntoViewIfNeeded()
    const douban = c.musicSource_doubanmusic
    const earlier = c.musicCatalogMoveEarlier.replace('{name}', douban)
    await sources.getByRole('button', { name: earlier, exact: true }).click()
    await sources.getByRole('button', { name: earlier, exact: true }).click()
    await sources.getByRole('checkbox', { name: c.musicSource_theaudiodb }).uncheck()
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect(page.getByRole('status').filter({ hasText: c.settingsSaved })).toBeVisible()
    expect(await page.evaluate(() => window.musicCatalogFixture.settings.music_catalog_sources)).toEqual([
      'doubanmusic',
      'musicbrainz',
    ])
    expect(await page.evaluate(() => window.musicCatalogFixture.settings.coverart_url)).toBe(
      'https://covers.example.test',
    )
    await page
      .locator('.service-form')
      .filter({ hasText: c.coverArtProviderUrl })
      .screenshot({
        path: `test-results/ui/music-coverart-provider-${language}.png`,
        animations: 'disabled',
      })
    await sources.screenshot({
      path: `test-results/ui/music-catalog-sources-${language}.png`,
      animations: 'disabled',
    })
  })
}
