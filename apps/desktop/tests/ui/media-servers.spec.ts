import { expect, test } from '@playwright/test'
import type { CommandPayload, FixtureSettings } from './fixtures'
import { navigate, resolvedToken } from './navigate'

test('recently added keeps titles from separate named servers', async ({ page }) => {
  await page.addInitScript(initializeServerFixture, true)
  await page.goto('/')
  const latest = page.getByRole('region', { name: 'Recently added', exact: true })
  await expect(latest.getByRole('heading', { name: 'Home', exact: true })).toBeVisible()
  await expect(latest.getByRole('heading', { name: 'NAS', exact: true })).toBeVisible()
  await expect(latest.getByRole('link', { name: 'New title', exact: true })).toHaveCount(2)
})

for (const locale of ['en', 'zh-Hans'] as const) {
  test(`ZSpace playback uses the selected account in ${locale}`, async ({ page }) => {
    const en = locale === 'en'
    await page.addInitScript(initializeServerFixture, locale)
    await page.goto('/')
    const watching = page.getByRole('region', { name: en ? 'Continue watching' : '继续观看', exact: true })
    await page.getByRole('textbox', { name: en ? 'Playback username' : '播放账户用户名' }).fill('viewer')
    await page.getByRole('button', { name: en ? 'Apply' : '应用', exact: true }).click()
    await expect(watching.getByRole('link', { name: 'Viewer film' })).toBeVisible()
    const latest = page.getByRole('region', { name: en ? 'Recently added' : '最近入库', exact: true })
    await expect(latest.getByRole('link', { name: 'Viewer release' })).toBeVisible()
    await page.locator('.playback-user').screenshot({ path: `test-results/ui/zspace-playback-account-${locale}.png` })
  })
}

test('configure Plex, synchronize and browse episodes, then preserve inventory after a localized failure', async ({
  page,
}) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.addInitScript(initializeServerFixture)
  await page.goto('/')
  await navigate(page, 'Services & connections')
  await page.getByRole('combobox', { name: 'Media server', exact: true }).selectOption('plex')
  await expect(
    page.getByText('For Plex, enter a server access token. Tokens remain in the operating system credential store.', {
      exact: true,
    }),
  ).toBeVisible()
  const serverSettings = page
    .locator('.service-form')
    .filter({ has: page.getByRole('combobox', { name: 'Media server', exact: true }) })
  await serverSettings.getByRole('textbox', { name: 'Service URL', exact: true }).fill('http://127.0.0.1:32400')
  await serverSettings.getByRole('button', { name: 'Add scan path mapping', exact: true }).click()
  await serverSettings.getByRole('textbox', { name: 'Local library directory', exact: true }).fill('D:/Films')
  await serverSettings.getByRole('textbox', { name: 'Path on media server', exact: true }).fill('/media/films')
  await page
    .getByRole('checkbox', { name: 'Keep the server library in sync and use it for subscriptions', exact: true })
    .check()
  await page.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Settings saved.' })).toBeVisible()
  expect(await page.evaluate(() => window.serverFixture.settings.media_server_sync_enabled)).toBe(true)
  expect(await page.evaluate(() => window.serverFixture.settings.media_server_scan_paths)).toEqual([
    { local: 'D:/Films', remote: '/media/films' },
  ])
  await navigate(page, 'Overview')
  const watching = page.getByRole('region', { name: 'Continue watching', exact: true })
  await expect(watching.getByRole('link', { name: 'A Show', exact: true })).toHaveAttribute(
    'href',
    'http://127.0.0.1:32400/web/index.html#!/details?id=ep',
  )
  await expect(watching.getByText('25%', { exact: true })).toBeVisible()
  await expect(
    page.getByRole('region', { name: 'Recently added', exact: true }).getByRole('link', { name: 'New title' }),
  ).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/continue-watching-en.png', animations: 'disabled' })
  await navigate(page, 'Library')
  await page.getByRole('button', { name: 'Media server library', exact: true }).click()
  await expect(
    page.getByText('Synchronize to load your server’s movies, shows and episodes.', { exact: true }),
  ).toBeVisible()
  await page.getByRole('button', { name: 'Synchronize server library', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'A Show 2026', exact: true })).toBeVisible()
  const scanLibrary = page.getByRole('button', { name: 'Scan selected library', exact: true })
  await expect(scanLibrary).toBeDisabled()
  await page.getByRole('combobox', { name: 'Server libraries', exact: true }).selectOption('tv')
  await expect(scanLibrary).toBeEnabled()
  await page.screenshot({ path: 'test-results/ui/server-library-scan-en-light.png', animations: 'disabled' })
  await scanLibrary.click()
  await page.getByRole('button', { name: 'Refresh media server', exact: true }).click()
  expect(await page.evaluate(() => window.serverFixture.refreshes)).toEqual([
    { server_id: 'legacy', library_id: 'tv' },
    { server_id: 'legacy' },
  ])
  await page.getByRole('button', { name: 'Browse episodes', exact: true }).click()
  await expect(page.getByText('A Show · Season 1 · Episodes 1, 2', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Server item details', exact: true }).click()
  await expect(
    page.getByRole('dialog').getByText('/Remote/TV/A.Show.S01E01-E02.1080p.WEB-DL.mkv', { exact: true }),
  ).toBeVisible()
  await expect(
    page.getByRole('dialog').getByRole('link', { name: 'Open in media server', exact: true }),
  ).toHaveAttribute('href', 'http://127.0.0.1:32400/web/index.html#!/details?id=ep')
  const artwork = page.getByRole('dialog').locator('img')
  await expect.poll(() => artwork.evaluate((element: HTMLImageElement) => element.naturalWidth)).toBe(160)
  await page.screenshot({ path: 'test-results/ui/server-artwork-en-light.png', animations: 'disabled' })
  await page.getByRole('dialog').getByRole('button', { name: 'Close', exact: true }).click()
  await navigate(page, 'Appearance & language')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '总览')
  await expect(
    page.getByRole('region', { name: '继续观看', exact: true }).getByText('25%', { exact: true }),
  ).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/continue-watching-zh-Hans.png', animations: 'disabled' })
  await expect(
    page.getByRole('region', { name: '最近入库', exact: true }).getByRole('link', { name: 'New title' }),
  ).toBeVisible()
  await navigate(page, '媒体库')
  await page.getByRole('combobox', { name: '服务器媒体库', exact: true }).selectOption('tv')
  await expect(page.getByRole('button', { name: '扫描所选媒体库', exact: true })).toBeEnabled()
  await page.screenshot({ path: 'test-results/ui/server-library-scan-zh-Hans-dark.png', animations: 'disabled' })
  await page.getByRole('button', { name: '同步服务器媒体库', exact: true }).click()
  await expect(page.getByText('最近一次同步失败，已保留上次完整的媒体库。', { exact: true })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'A Show 2026', exact: true })).toBeVisible()
  await page.getByRole('button', { name: '查看单集', exact: true }).click()
  await page.getByRole('button', { name: '服务器项目详情', exact: true }).click()
  await expect.poll(() => artwork.evaluate((element: HTMLImageElement) => element.naturalWidth)).toBe(160)
  await expect(page.getByRole('dialog')).toHaveCSS('background-color', await resolvedToken(page, '--surface'))
  await page.screenshot({ path: 'test-results/ui/server-library-zh-Hans-dark.png', animations: 'disabled' })
  await page.getByRole('dialog').getByRole('button', { name: '关闭', exact: true }).click()
  expect(errors).toEqual([])
})

test('server library paging keeps applied searches and discards late responses', async ({ page }) => {
  await page.addInitScript(initializeServerPaging1)
  await page.goto('/')
  await navigate(page, 'Library')
  await page.getByRole('button', { name: 'Media server library', exact: true }).click()
  await expect(page.getByText(/^These saved results belong to an earlier/)).toBeVisible()
  const search = page.getByRole('textbox', { name: 'Search the synchronized server library…', exact: true })
  await search.fill('Match')
  await search.press('Enter')
  await expect(page.getByRole('heading', { name: 'Match page 1 2026', exact: true })).toBeVisible()
  await search.fill('Unsaved text')
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Match page 2 2026', exact: true })).toBeVisible()
  await search.fill('late')
  await search.press('Enter')
  await expect.poll(() => page.evaluate(() => typeof window.serverPaging.late)).toBe('function')
  await search.fill('Newest')
  await search.press('Enter')
  await expect(page.getByRole('heading', { name: 'Newest page 1 2026', exact: true })).toBeVisible()
  await page.evaluate(() => window.serverPaging.late?.())
  await expect(page.getByRole('heading', { name: 'Newest page 1 2026', exact: true })).toBeVisible()
  expect(await page.evaluate(() => window.serverPaging.requests.find((request) => request.page === 2).query)).toBe(
    'Match',
  )
})

declare global {
  interface Window {
    serverFixture: ReturnType<typeof initializeServerFixture>
    serverPaging: ReturnType<typeof initializeServerPaging1>
  }
}

function initializeServerFixture(mode: boolean | 'en' | 'zh-Hans' = false) {
  const zspace = typeof mode === 'string'
  Object.defineProperty(window, 'isTauri', { value: true })
  const recognition = {
    rule_priority: null,
    rule_facts: null,
    title: 'A Show',
    year: 2026,
    season: 1,
    episodes: [1, 2],
    resolution: 1080,
    source: 'webdl',
    proper: false,
  }
  const show = {
    id: 'show',
    library_id: 'tv',
    kind: 'tv',
    title: 'A Show',
    year: '2026',
    overview: 'A server show.',
    tmdb_id: 42,
    series_id: null,
    series_title: '',
    season: null,
    episodes: [],
    paths: ['/Remote/TV/A.Show'],
    recognition,
  }
  const episode = {
    ...show,
    id: 'ep',
    kind: 'episode',
    title: 'A double episode',
    series_id: 'show',
    series_title: 'A Show',
    season: 1,
    episodes: [1, 2],
    paths: ['/Remote/TV/A.Show.S01E01-E02.1080p.WEB-DL.mkv'],
  }
  const state = {
    settings: {
      tmdb_url: 'https://api.themoviedb.org/3',
      prowlarr_url: '',
      qbittorrent_url: '',
      qbittorrent_username: '',
      library_path: '',
      path_mappings: [],
      language: zspace ? mode : 'en',
      theme: mode === 'zh-Hans' ? 'dark' : 'light',
      media_server_url: zspace ? 'http://localhost:8096' : '',
      media_server_kind: zspace ? 'zspace' : 'jellyfin',
      media_server_sync_enabled: false,
    } as FixtureSettings,
    synced: false,
    failed: false,
    syncCalls: 0,
    requests: [],
    refreshes: [],
  }
  Object.assign(window, { serverFixture: state })
  Object.defineProperty(window, '__TAURI_INTERNALS__', {
    value: {
      transformCallback: () => 1,
      invoke: async (command: string, payload: CommandPayload) => {
        if (command === 'server_selection') {
          const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
          const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
          return {
            target: 'local',
            endpoint: null,
            session: { target: 'local', endpoint: null, generation: 1, settings },
          }
        }
        if (command === 'plugin:event|listen') return 1
        if (command === 'plugin:event|unlisten') return
        const { type, args } = payload.command
        switch (type) {
          case 'get_settings':
            return structuredClone(state.settings)
          case 'save_settings':
            state.settings = structuredClone(args.settings)
            return null
          case 'secret_status':
            return { media_server_key: true }
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'library_inventory':
            return { files: [], last_scan: null }
          case 'media_server_connections':
            return mode === true
              ? ['Home', 'NAS'].map((name) => ({
                  config: { id: name, name, revision: 'r1', kind: 'jellyfin', enabled: true },
                  credential_saved: false,
                }))
              : []
          case 'refresh_server_library_on':
            state.refreshes.push(JSON.parse(JSON.stringify(args)))
            return null
          case 'server_library_status':
            return {
              server_kind: 'plex',
              libraries: state.synced ? [{ id: 'tv', name: 'Television', kind: 'tv', locations: ['/Remote/TV'] }] : [],
              synced_at: state.synced ? '2026-10-21T01:00:00Z' : null,
              attempted_at: null,
              error_code: state.failed ? 'authentication' : null,
              job_id: null,
              syncing: false,
              current: state.synced,
              enabled: state.settings.media_server_sync_enabled,
              movies: 0,
              shows: state.synced ? 1 : 0,
              episodes: state.synced ? 1 : 0,
              matched: state.synced ? 1 : 0,
            }
          case 'server_library_items': {
            state.requests.push(JSON.parse(JSON.stringify(args.request)))
            const items = state.synced ? (args.request.series_id ? [episode] : [show]) : []
            return {
              items: items.filter((item) => item.title.toLowerCase().includes(args.request.query.toLowerCase())),
              page: args.request.page,
              total: items.length,
              pages: items.length ? 1 : 0,
            }
          }
          case 'server_media_playback_link':
            return {
              server_id: null,
              server_name: 'Plex',
              server_kind: 'plex',
              item_id: args.request.item_id,
              url: `http://127.0.0.1:32400/web/index.html#!/details?id=${args.request.item_id}`,
            }
          case 'server_continue_watching':
            return [
              {
                id: 'ep',
                title: 'A double episode',
                series_title: 'A Show',
                season: 1,
                episode: 2,
                percent: 25,
                url: 'http://127.0.0.1:32400/web/index.html#!/details?id=ep',
              },
            ]
          case 'server_media_artwork': {
            if (args.request.item_id !== 'ep' || args.request.library_id !== 'tv') return null
            const canvas = document.createElement('canvas')
            canvas.width = 160
            canvas.height = 240
            const context = canvas.getContext('2d')
            if (!context) return null
            context.fillStyle = '#182b3c'
            context.fillRect(0, 0, 160, 240)
            context.fillStyle = '#f5c27e'
            context.beginPath()
            context.arc(105, 75, 31, 0, 2 * Math.PI)
            context.fill()
            context.fillStyle = '#406154'
            context.beginPath()
            context.moveTo(0, 210)
            context.lineTo(85, 80)
            context.lineTo(160, 205)
            context.lineTo(160, 240)
            context.lineTo(0, 240)
            context.fill()
            return { mime: 'image/jpeg', data: canvas.toDataURL('image/jpeg').split(',')[1], width: 160, height: 240 }
          }
          case 'server_recently_added':
            return [{ id: 'new', title: 'New title', url: 'http://127.0.0.1:32400/web/index.html#!/details?id=new' }]
          case 'server_playback_for_user':
            return args.username === 'viewer'
              ? [{ id: 'viewer', title: args.latest ? 'Viewer release' : 'Viewer film', url: 'http://localhost:8096/' }]
              : []
          case 'sync_server_library':
            state.syncCalls++
            if (state.syncCalls > 1) {
              state.failed = true
              return { id: 'sync', state: 'failed' }
            }
            state.synced = true
            return { id: 'sync', state: 'completed' }
          default:
            return []
        }
      },
    },
  })

  return state
}

function initializeServerPaging1() {
  Object.defineProperty(window, 'isTauri', { value: true })
  const state = { requests: [], late: null as (() => void) | null }
  Object.assign(window, { serverPaging: state })
  Object.defineProperty(window, '__TAURI_INTERNALS__', {
    value: {
      transformCallback: () => 1,
      invoke: async (command: string, payload: CommandPayload) => {
        if (command === 'server_selection') {
          const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
          const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
          return {
            target: 'local',
            endpoint: null,
            session: { target: 'local', endpoint: null, generation: 1, settings },
          }
        }
        if (command === 'plugin:event|listen') return 1
        if (command === 'plugin:event|unlisten') return
        const { type, args } = payload.command
        switch (type) {
          case 'get_settings':
            return {
              tmdb_url: 'https://api.themoviedb.org/3',
              prowlarr_url: '',
              qbittorrent_url: '',
              qbittorrent_username: '',
              library_path: '',
              path_mappings: [],
              language: 'en',
              theme: 'light',
              media_server_url: 'http://localhost:8096',
              media_server_kind: 'jellyfin',
              media_server_sync_enabled: false,
            }
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'library_inventory':
            return { files: [], last_scan: null }
          case 'server_library_status':
            return {
              server_kind: 'jellyfin',
              libraries: [],
              synced_at: '2026-10-21T00:00:00Z',
              attempted_at: null,
              error_code: null,
              job_id: null,
              syncing: false,
              current: false,
              enabled: false,
              movies: 100,
              shows: 0,
              episodes: 0,
              matched: 100,
            }
          case 'server_library_items': {
            state.requests.push(JSON.parse(JSON.stringify(args.request)))
            if (args.request.query === 'late')
              await new Promise<void>((resolve) => {
                state.late = resolve
              })
            return {
              items: [
                {
                  id: 'film',
                  library_id: 'movies',
                  kind: 'movie',
                  title: `${args.request.query || 'Film'} page ${args.request.page}`,
                  year: '2026',
                  overview: '',
                  tmdb_id: 42,
                  series_id: null,
                  series_title: '',
                  season: null,
                  episodes: [],
                  paths: ['/Movie.mkv'],
                  recognition: {
                    rule_priority: null,
                    rule_facts: null,
                    title: '',
                    year: null,
                    season: null,
                    episodes: [],
                    resolution: 1080,
                    source: 'unknown',
                    proper: false,
                  },
                },
              ],
              page: args.request.page,
              total: 100,
              pages: 2,
            }
          }
          default:
            return []
        }
      },
    },
  })

  return state
}
