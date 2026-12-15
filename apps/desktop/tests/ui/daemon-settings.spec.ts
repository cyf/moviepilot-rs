import { expect, type Page, test } from '@playwright/test'
import { DEFAULT_NAMING, DEFAULT_POSTPROCESSING, type Settings } from '@/shared/api/generated'
import { en, zhHans } from '@/shared/i18n'
import { navigate } from './navigate'

type Gate = { resolve: () => void; reject: (error: unknown) => void }
type Fixture = {
  settings: Settings
  status: Record<string, boolean>
  saves: Settings[]
  holdReads: boolean
  holdSave: boolean
  reads: number
  finishedReads: number
  readGates: Gate[]
  saveGate: Gate | null
  holdTest: boolean
  testGates: Gate[]
  finishedTests: number
  connectionReads: number
  serverReads: number
  emit: (topic: string) => void
}
declare global {
  interface Window {
    daemonSettingsFixture: Fixture
  }
}
const pageErrors = new WeakMap<Page, string[]>()
test.beforeEach(({ page }) => {
  const errors: string[] = []
  pageErrors.set(page, errors)
  page.on('pageerror', (error) => errors.push(error.message))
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
    library_path: '/original',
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
    const fixture: Fixture = {
      settings,
      status: {},
      saves: [],
      holdReads: false,
      holdSave: false,
      reads: 0,
      finishedReads: 0,
      readGates: [],
      saveGate: null,
      holdTest: false,
      testGates: [],
      finishedTests: 0,
      connectionReads: 0,
      serverReads: 0,
      emit: (topic) => {
        for (const handler of handlers)
          callbacks.get(handler)?.({
            event: 'engine-event',
            id: 1,
            payload: { generation: 1, topic, message: 'External daemon change' },
          })
      },
    }
    window.daemonSettingsFixture = fixture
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
            case 'get_settings': {
              fixture.reads++
              const snapshot = copy(fixture.settings)
              try {
                if (fixture.holdReads)
                  await new Promise<void>((resolve, reject) => fixture.readGates.push({ resolve, reject }))
                return snapshot
              } finally {
                fixture.finishedReads++
              }
            }
            case 'secret_status':
              return copy(fixture.status)
            case 'save_settings': {
              const submitted = copy(request.args?.settings as Settings)
              fixture.saves.push(submitted)
              if (fixture.holdSave)
                await new Promise<void>((resolve, reject) => {
                  fixture.saveGate = { resolve, reject }
                })
              fixture.settings = submitted
              fixture.emit('settings')
              return null
            }
            case 'set_secret':
              fixture.status[String(request.args?.key)] = true
              fixture.emit('settings')
              return null
            case 'test_connection':
              try {
                if (fixture.holdTest)
                  await new Promise<void>((resolve, reject) => fixture.testGates.push({ resolve, reject }))
                return 'Connection successful'
              } finally {
                fixture.finishedTests++
              }
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'downloader_connections':
              fixture.connectionReads++
              return { instances: [], default_id: null }
            case 'media_server_connections':
              fixture.serverReads++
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
  await expect.poll(() => page.evaluate(() => window.daemonSettingsFixture.finishedReads)).toBe(2)
}

const rootHue = (page: Page) => page.locator('html').evaluate((root) => root.style.getPropertyValue('--hue'))
const tmdb = (page: Page) => page.locator('.service-form').filter({ has: page.getByRole('heading', { name: 'TMDB' }) })
const bangumi = (page: Page) =>
  page.locator('.service-form').filter({ has: page.getByRole('heading', { name: 'Bangumi' }) })
const aniList = (page: Page) =>
  page.locator('.service-form').filter({ has: page.getByRole('heading', { name: 'AniList' }) })
const imdb = (page: Page) => page.locator('.service-form').filter({ has: page.getByRole('heading', { name: 'IMDb' }) })

for (const language of ['en', 'zh-Hans'] as const) {
  const c = language === 'en' ? en : zhHans
  const otherLanguage = language === 'en' ? 'zh-Hans' : 'en'
  const other = language === 'en' ? zhHans : en
  const otherTheme = language === 'en' ? 'dark' : 'light'

  test(`daemon settings and reconnect refresh update preferences and credentials on every page (${language})`, async ({
    page,
  }) => {
    await boot(page, language)
    await page.evaluate(
      ({ language, theme }) => {
        const fixture = window.daemonSettingsFixture
        Object.assign(fixture.settings, { language, theme, hue: 120, library_path: '/external' })
        fixture.status.tmdb_token = true
        fixture.emit('settings')
      },
      { language: otherLanguage, theme: otherTheme },
    )
    await expect(page.locator('html')).toHaveAttribute('lang', otherLanguage)
    await expect(page.locator('html')).toHaveAttribute('data-theme', otherTheme)
    await expect.poll(() => rootHue(page)).toBe('120')
    await navigate(page, other.settingsOrganization)
    await expect(page.getByLabel(other.libraryPath)).toHaveValue('/external')
    await navigate(page, other.settingsConnections)
    await expect(tmdb(page).getByText(other.credentialSaved, { exact: true })).toBeVisible()
    await expect(tmdb(page).getByLabel(other.token, { exact: true })).toHaveValue('')

    await navigate(page, other.music)
    const registryReads = await page.evaluate(() => {
      const fixture = window.daemonSettingsFixture
      return { connections: fixture.connectionReads, servers: fixture.serverReads }
    })
    await page.evaluate((language) => {
      const fixture = window.daemonSettingsFixture
      Object.assign(fixture.settings, { language, theme: 'system', hue: 45, library_path: '/reconnected' })
      fixture.status.tmdb_token = false
      fixture.emit('refresh')
    }, language)
    await expect(page.locator('html')).toHaveAttribute('lang', language)
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'system')
    await expect.poll(() => rootHue(page)).toBe('45')
    await expect
      .poll(() => page.evaluate(() => window.daemonSettingsFixture.connectionReads))
      .toBeGreaterThan(registryReads.connections)
    await expect
      .poll(() => page.evaluate(() => window.daemonSettingsFixture.serverReads))
      .toBeGreaterThan(registryReads.servers)
    await navigate(page, c.settingsOrganization)
    await expect(page.getByLabel(c.libraryPath)).toHaveValue('/reconnected')
    await navigate(page, c.settingsConnections)
    await expect(tmdb(page).getByText(c.credentialMissing, { exact: true })).toBeVisible()
    expect(await page.evaluate(() => JSON.parse(localStorage.getItem('moviepilot.appearance.v1') ?? 'null'))).toEqual({
      language,
      theme: 'system',
      hue: 45,
    })
  })

  test(`Bangumi can be selected as the credential-free metadata source (${language})`, async ({ page }) => {
    await boot(page, language)
    await navigate(page, c.settingsConnections)
    const provider = page.getByRole('combobox', { name: c.metadataProvider, exact: true })
    await provider.selectOption('bangumi')
    await expect(bangumi(page).getByText(c.selectedProvider, { exact: true })).toBeVisible()
    await bangumi(page).getByRole('button', { name: c.test, exact: true }).click()
    await expect(bangumi(page).getByRole('button', { name: c.connectionSuccess, exact: true })).toBeVisible()
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect(page.getByRole('status').filter({ hasText: c.settingsSaved })).toBeVisible()
    expect(await page.evaluate(() => window.daemonSettingsFixture.settings.metadata_provider)).toBe('bangumi')
    await provider.selectOption('ani_list')
    await expect(aniList(page).getByText(c.selectedProvider, { exact: true })).toBeVisible()
    await aniList(page).getByRole('button', { name: c.test, exact: true }).click()
    await expect(aniList(page).getByRole('button', { name: c.connectionSuccess, exact: true })).toBeVisible()
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect(page.getByRole('status').filter({ hasText: c.settingsSaved })).toBeVisible()
    expect(await page.evaluate(() => window.daemonSettingsFixture.settings.metadata_provider)).toBe('ani_list')
  })

  test(`IMDb can be selected as a credential-free metadata source (${language})`, async ({ page }) => {
    await boot(page, language)
    await navigate(page, c.settingsConnections)
    const provider = page.getByRole('combobox', { name: c.metadataProvider, exact: true })
    await provider.selectOption('imdb')
    await expect(imdb(page).getByText(c.selectedProvider, { exact: true })).toBeVisible()
    await expect(imdb(page).getByLabel(c.imdbSuggestionUrl)).toHaveValue('https://v2.sg.media-imdb.com/suggestion/x')
    await expect(imdb(page).getByLabel(c.imdbGraphqlUrl)).toHaveValue('https://caching.graphql.imdb.com/')
    await imdb(page).getByRole('button', { name: c.test, exact: true }).click()
    await expect(imdb(page).getByRole('button', { name: c.connectionSuccess, exact: true })).toBeVisible()
    await imdb(page).screenshot({
      path: `test-results/ui/imdb-metadata-${language}.png`,
      animations: 'disabled',
    })
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect(page.getByRole('status').filter({ hasText: c.settingsSaved })).toBeVisible()
    expect(await page.evaluate(() => window.daemonSettingsFixture.settings.metadata_provider)).toBe('imdb')
    expect(await page.evaluate(() => window.daemonSettingsFixture.settings.imdb_graphql_url)).toBe(
      'https://caching.graphql.imdb.com/',
    )
  })

  test(`daemon changes merge untouched fields while preserving settings, secret and appearance drafts (${language})`, async ({
    page,
  }) => {
    await boot(page, language)
    await navigate(page, c.settingsOrganization)
    await page.getByLabel(c.libraryPath).fill('/draft')
    await page.getByLabel(c.movieNaming, { exact: true }).fill('Draft/{{title}}{{fileExt}}')
    await page.getByRole('button', { name: c.addMapping, exact: true }).click()
    await page.getByLabel(c.remotePath, { exact: true }).fill('/draft-downloads')
    await page.getByLabel(c.localPath, { exact: true }).fill('/draft-local')
    await navigate(page, c.settingsConnections)
    await tmdb(page).getByLabel(c.token, { exact: true }).fill('unsaved-token')
    await navigate(page, c.settingsAppearance)
    await page.locator('.theme-color-field').getByRole('slider').fill('137')
    await page.getByRole('combobox', { name: c.theme, exact: true }).selectOption('system')
    await page.getByRole('combobox', { name: c.language, exact: true }).selectOption(otherLanguage)

    await page.evaluate((theme) => {
      const fixture = window.daemonSettingsFixture
      Object.assign(fixture.settings, {
        tmdb_url: 'https://metadata.example.test/3',
        library_path: '/remote-conflict',
        theme,
        hue: 180,
        path_mappings: [{ remote: '/remote-downloads', local: '/remote-local' }],
      })
      fixture.settings.naming.movie = 'Remote/{{title}}{{fileExt}}'
      fixture.settings.naming.tv = 'Remote-TV/{{title}}{{fileExt}}'
      fixture.status.tmdb_token = true
      fixture.emit('settings')
    }, otherTheme)
    await navigate(page, other.settingsConnections)
    await expect(tmdb(page).getByText(other.credentialSaved, { exact: true })).toBeVisible()
    await expect(tmdb(page).getByLabel(other.serviceUrl, { exact: true })).toHaveValue(
      'https://metadata.example.test/3',
    )
    await expect(tmdb(page).getByLabel(other.token, { exact: true })).toHaveValue('unsaved-token')
    await navigate(page, other.settingsOrganization)
    await expect(page.getByLabel(other.libraryPath)).toHaveValue('/draft')
    await expect(page.getByLabel(other.movieNaming, { exact: true })).toHaveValue('Draft/{{title}}{{fileExt}}')
    await expect(page.getByLabel(other.tvNaming, { exact: true })).toHaveValue('Remote-TV/{{title}}{{fileExt}}')
    await expect(page.getByLabel(other.remotePath, { exact: true })).toHaveValue('/draft-downloads')
    await expect(page.getByLabel(other.localPath, { exact: true })).toHaveValue('/draft-local')
    await expect(page.locator('html')).toHaveAttribute('lang', otherLanguage)
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'system')
    await expect.poll(() => rootHue(page)).toBe('137')
    expect(await page.evaluate(() => JSON.parse(localStorage.getItem('moviepilot.appearance.v1') ?? 'null'))).toEqual({
      language,
      theme: otherTheme,
      hue: 180,
    })
  })

  test(`obsolete daemon settings successes and failures cannot replace the newest read (${language})`, async ({
    page,
  }) => {
    await boot(page, language)
    await navigate(page, c.settingsOrganization)
    await page.evaluate(() => {
      const fixture = window.daemonSettingsFixture
      fixture.holdReads = true
      fixture.settings.library_path = '/obsolete'
      fixture.emit('settings')
    })
    await expect.poll(() => page.evaluate(() => window.daemonSettingsFixture.readGates.length)).toBe(1)
    await page.evaluate(() => {
      const fixture = window.daemonSettingsFixture
      fixture.settings.library_path = '/latest'
      fixture.status.tmdb_token = true
      fixture.emit('refresh')
    })
    await expect.poll(() => page.evaluate(() => window.daemonSettingsFixture.readGates.length)).toBe(2)
    await page.evaluate(() => window.daemonSettingsFixture.readGates[1]?.resolve())
    await expect(page.getByLabel(c.libraryPath)).toHaveValue('/latest')
    await page.evaluate(() => window.daemonSettingsFixture.readGates[0]?.resolve())
    await expect.poll(() => page.evaluate(() => window.daemonSettingsFixture.finishedReads)).toBe(4)
    await expect(page.getByLabel(c.libraryPath)).toHaveValue('/latest')
    await navigate(page, c.settingsConnections)
    await expect(tmdb(page).getByText(c.credentialSaved, { exact: true })).toBeVisible()
    await navigate(page, c.settingsOrganization)

    await page.evaluate(() => window.daemonSettingsFixture.emit('settings'))
    await expect.poll(() => page.evaluate(() => window.daemonSettingsFixture.readGates.length)).toBe(3)
    await page.evaluate(() => {
      const fixture = window.daemonSettingsFixture
      fixture.holdReads = false
      fixture.settings.library_path = '/newest'
      fixture.emit('settings')
    })
    await expect(page.getByLabel(c.libraryPath)).toHaveValue('/newest')
    await page.evaluate(() =>
      window.daemonSettingsFixture.readGates[2]?.reject({
        code: 'obsolete_settings_error',
        message: 'Obsolete settings failure',
        retryable: true,
      }),
    )
    await expect.poll(() => page.evaluate(() => window.daemonSettingsFixture.finishedReads)).toBe(6)
    await expect(page.getByRole('alert').filter({ hasText: 'Obsolete settings failure' })).toHaveCount(0)
    await expect(page.getByLabel(c.libraryPath)).toHaveValue('/newest')
  })

  test(`local save fences older daemon reads and refreshes events queued during its write (${language})`, async ({
    page,
  }) => {
    await boot(page, language)
    await navigate(page, c.settingsOrganization)
    await page.evaluate(() => {
      const fixture = window.daemonSettingsFixture
      fixture.holdReads = true
      fixture.settings.library_path = '/stale-before-save'
      fixture.emit('settings')
    })
    await expect.poll(() => page.evaluate(() => window.daemonSettingsFixture.readGates.length)).toBe(1)
    await page.getByLabel(c.libraryPath).fill('/saved')
    await navigate(page, c.settingsAppearance)
    await page.locator('.theme-color-field').getByRole('slider').fill('310')
    await page.evaluate(() => {
      window.daemonSettingsFixture.holdSave = true
    })
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.daemonSettingsFixture.saves.length)).toBe(1)
    await navigate(page, c.settingsConnections)
    await tmdb(page).getByLabel(c.token, { exact: true }).fill('credential-entered-after-save')
    await page.evaluate(() => window.daemonSettingsFixture.emit('refresh'))
    expect(await page.evaluate(() => window.daemonSettingsFixture.readGates.length)).toBe(1)
    await page.evaluate(() => {
      const fixture = window.daemonSettingsFixture
      fixture.holdReads = false
      fixture.saveGate?.resolve()
    })
    await expect(page.getByRole('status').filter({ hasText: c.settingsSaved })).toBeVisible()
    await expect.poll(() => page.evaluate(() => window.daemonSettingsFixture.finishedReads)).toBe(3)
    await page.evaluate(() => window.daemonSettingsFixture.readGates[0]?.resolve())
    await expect.poll(() => page.evaluate(() => window.daemonSettingsFixture.finishedReads)).toBe(4)
    await expect(tmdb(page).getByLabel(c.token, { exact: true })).toHaveValue('credential-entered-after-save')
    await navigate(page, c.settingsOrganization)
    await expect(page.getByLabel(c.libraryPath)).toHaveValue('/saved')
    expect(await page.evaluate(() => window.daemonSettingsFixture.status.tmdb_token)).toBeUndefined()
    await expect.poll(() => rootHue(page)).toBe('310')
    expect(await page.evaluate(() => window.daemonSettingsFixture.settings.library_path)).toBe('/saved')
    expect(await page.evaluate(() => JSON.parse(localStorage.getItem('moviepilot.appearance.v1') ?? 'null').hue)).toBe(
      310,
    )
  })

  test(`credential rotation and reconnect invalidate saved and pending connection tests (${language})`, async ({
    page,
  }) => {
    await boot(page, language)
    await navigate(page, c.settingsConnections)
    await page.evaluate(() => {
      const fixture = window.daemonSettingsFixture
      fixture.status.tmdb_token = true
      fixture.emit('settings')
    })
    await expect(tmdb(page).getByText(c.credentialSaved, { exact: true })).toBeVisible()
    await tmdb(page).getByRole('button', { name: c.test, exact: true }).click()
    await expect(tmdb(page).getByRole('button', { name: c.connectionSuccess, exact: true })).toBeVisible()
    // A saved token can change while its configured-status boolean stays true.
    await page.evaluate(() => window.daemonSettingsFixture.emit('settings'))
    await expect(tmdb(page).getByRole('button', { name: c.test, exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.daemonSettingsFixture.holdTest = true
    })
    await tmdb(page).getByRole('button', { name: c.test, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.daemonSettingsFixture.testGates.length)).toBe(1)
    await page.evaluate(() => {
      const fixture = window.daemonSettingsFixture
      fixture.emit('settings')
      fixture.testGates[0]?.resolve()
    })
    await expect.poll(() => page.evaluate(() => window.daemonSettingsFixture.finishedTests)).toBe(2)
    await expect(tmdb(page).getByRole('button', { name: c.test, exact: true })).toBeEnabled()
    await tmdb(page).getByRole('button', { name: c.test, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.daemonSettingsFixture.testGates.length)).toBe(2)
    await page.evaluate(() => {
      const fixture = window.daemonSettingsFixture
      fixture.emit('refresh')
      fixture.testGates[1]?.reject({
        code: 'old_connection_test',
        message: 'Obsolete connection failure',
        retryable: true,
      })
    })
    await expect.poll(() => page.evaluate(() => window.daemonSettingsFixture.finishedTests)).toBe(3)
    await expect(tmdb(page).getByRole('button', { name: c.test, exact: true })).toBeEnabled()
    await expect(page.getByRole('alert').filter({ hasText: 'Obsolete connection failure' })).toHaveCount(0)
  })
}
