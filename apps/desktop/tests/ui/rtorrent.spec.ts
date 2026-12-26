import { expect, test } from '@playwright/test'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { fixturePassword } from './fixtures'
import { navigate, resolvedToken } from './navigate'

test('rTorrent keeps independent HTTP and SCGI settings, vault credentials, and bilingual download actions', async ({
  page,
}) => {
  const errors: string[] = []
  const passwordValue = fixturePassword()
  page.on('pageerror', (error) => errors.push(error.message))
  await page.addInitScript(initializeRtorrentFixture)
  await page.goto('/')
  await navigate(page, 'Downloaders')
  let group = page.getByRole('group', { name: 'Downloader', exact: true })
  await group.getByRole('combobox', { name: 'Downloader', exact: true }).selectOption('rtorrent')
  await group.getByRole('textbox', { name: 'rTorrent RPC endpoint', exact: true }).fill('https://host/proxy/RPC2')
  await group.getByRole('textbox', { name: 'Username', exact: true }).fill('rt-user')
  await group.getByLabel('Password', { exact: true }).fill(passwordValue)
  await expect(group.getByRole('button', { name: 'Test connection', exact: true })).toBeDisabled()
  await page.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Settings saved.' })).toBeVisible()
  expect(await page.evaluate(() => window.rtorrentFixture.settings)).toMatchObject({
    downloader_kind: 'rtorrent',
    rtorrent_url: 'https://host/proxy/RPC2',
    rtorrent_username: 'rt-user',
    qbittorrent_url: 'http://localhost:8080',
    transmission_username: 'tr-user',
  })
  expect(await page.evaluate(() => window.rtorrentFixture.settings)).not.toHaveProperty('rtorrent_password')
  expect(await page.evaluate(() => window.rtorrentFixture.calls.find((r) => r.type === 'set_secret'))).toEqual({
    type: 'set_secret',
    args: { key: 'rtorrent_password', value: passwordValue },
  })
  await expect(group.getByLabel('Password', { exact: true })).toHaveValue('')
  await group.getByRole('button', { name: 'Test connection', exact: true }).click()
  await expect(group.getByRole('button', { name: 'Connection successful', exact: true })).toBeVisible()
  await group.getByRole('textbox', { name: 'rTorrent RPC endpoint', exact: true }).fill('scgi://localhost:5000')
  await expect(group.getByRole('textbox', { name: 'Username', exact: true })).toHaveCount(0)
  await expect(group.getByText('SCGI connects directly to rTorrent', { exact: false })).toBeVisible()
  await page.getByRole('button', { name: 'Save changes', exact: true }).click()
  await group.getByRole('combobox', { name: 'Downloader', exact: true }).selectOption('transmission')
  await expect(group.getByRole('textbox', { name: 'Username', exact: true })).toHaveValue('tr-user')
  await page.reload()
  await navigate(page, 'Downloaders')
  group = page.getByRole('group', { name: 'Downloader', exact: true })
  await expect(group.getByRole('combobox', { name: 'Downloader', exact: true })).toHaveValue('rtorrent')
  await expect(group.getByRole('textbox', { name: 'rTorrent RPC endpoint', exact: true })).toHaveValue(
    'scgi://localhost:5000',
  )
  await group.getByRole('textbox', { name: 'rTorrent RPC endpoint', exact: true }).fill('https://host/proxy/RPC2')
  await expect(group.getByRole('textbox', { name: 'Username', exact: true })).toHaveValue('rt-user')
  await group
    .getByRole('textbox', { name: 'rTorrent RPC endpoint', exact: true })
    .fill('scgi+unix:///run/rtorrent.sock')
  await page.getByRole('button', { name: 'Save changes', exact: true }).click()
  await navigate(page, 'Appearance')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '下载器配置')
  group = page.getByRole('group', { name: '下载器', exact: true })
  await page.evaluate(() => (window.rtorrentFixture.fail = true))
  await group.getByRole('button', { name: '测试连接', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('rTorrent 网关缺少必需的 RPC 方法')
  await expect(group.getByRole('textbox', { name: 'rTorrent RPC 地址', exact: true }).locator('..')).toHaveCSS(
    'background-color',
    await resolvedToken(page, '--surface'),
  )
  await group.screenshot({ path: 'test-results/ui/rtorrent-zh-Hans-dark.png', animations: 'disabled' })
  await navigate(page, '发现')
  await page.getByRole('button', { name: /A Film/ }).click()
  await page.getByRole('button', { name: '查找资源', exact: true }).click()
  await page.getByRole('table').getByRole('button', { name: '下载', exact: true }).click()
  await expect(page.getByRole('heading', { name: '将此资源发送到 rTorrent？', exact: true })).toBeVisible()
  await page.getByRole('button', { name: '发送下载', exact: true }).click()
  await expect(page.getByText('实时查看 rTorrent 中的 MoviePilot 下载任务。', { exact: true })).toBeVisible()
  await expect(page.locator('main').getByRole('button', { name: '整理', exact: true })).toBeEnabled()
  await page.getByRole('button', { name: '继续', exact: true }).click()
  expect(await page.evaluate(() => window.rtorrentFixture.calls.find((r) => r.type === 'control_download'))).toEqual({
    type: 'control_download',
    args: { hash: '1111111111111111111111111111111111111111', action: 'resume' },
  })
  expect(errors).toEqual([])
})

declare global {
  interface Window {
    rtorrentFixture: ReturnType<typeof initializeRtorrentFixture>
  }
}

function initializeRtorrentFixture() {
  Object.defineProperty(window, 'isTauri', { value: true })
  const initial = {
    tmdb_url: 'https://api.themoviedb.org/3',
    prowlarr_url: 'http://localhost:9696',
    qbittorrent_url: 'http://localhost:8080',
    qbittorrent_username: 'qb-user',
    downloader_kind: 'qbittorrent',
    transmission_url: 'http://localhost:9091',
    transmission_username: 'tr-user',
    rtorrent_url: '',
    rtorrent_username: '',
    library_path: '',
    path_mappings: [],
    language: 'en',
    theme: 'light',
    media_server_url: '',
    media_server_kind: 'jellyfin',
  }
  const state = {
    settings: JSON.parse(localStorage.getItem('test.rtorrent.settings') ?? 'null') ?? initial,
    calls: [] as FixtureCommand[],
    sent: false,
    secretSaved: localStorage.getItem('test.rtorrent.secret') === 'yes',
    fail: false,
  }
  Object.assign(window, { rtorrentFixture: state })
  const media = {
    imdb_id: null,
    original_language: null,
    facts: {},
    id: 42,
    kind: 'movie',
    title: 'A Film',
    original_title: 'A Film',
    year: '2026',
    overview: 'A story',
    poster: null,
    backdrop: null,
    rating: 8,
  }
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
        const request = payload.command
        state.calls.push(JSON.parse(JSON.stringify(request)))
        switch (request.type) {
          case 'get_settings':
            return structuredClone(state.settings)
          case 'save_settings':
            state.settings = structuredClone(request.args.settings)
            localStorage.setItem('test.rtorrent.settings', JSON.stringify(state.settings))
            return null
          case 'set_secret':
            if (request.args.key === 'rtorrent_password') {
              state.secretSaved = true
              localStorage.setItem('test.rtorrent.secret', 'yes')
            }
            return null
          case 'secret_status':
            return {
              tmdb_token: true,
              prowlarr_key: true,
              qbittorrent_password: true,
              rtorrent_password: state.secretSaved,
            }
          case 'test_connection':
            if (state.fail) throw { code: 'rtorrent_capabilities', message: 'English provider error' }
            return 'Connection successful'
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'browse':
            return { items: [media], page: 1, total_pages: 1, total_results: 1 }
          case 'media_details':
            return {
              media,
              release_date: '2026-01-01',
              tagline: '',
              runtime_minutes: 100,
              genres: [],
              studios: [],
              countries: [],
              imdb_id: null,
              tvdb_id: null,
              directors: [],
              writers: [],
              cast: [],
              status: 'released',
              seasons: [],
              episode_count: null,
              next_episode: null,
            }
          case 'search_resources_progressively':
            return {
              releases: [
                {
                  guid: 'opaque-release',
                  title: 'A Film 2026 1080p WEB-DL',
                  indexer: 'Test',
                  download_url: '',
                  size: 1024,
                  seeders: 10,
                  protocol: 'torrent',
                  attributes: {},
                  description: '',
                  info_hash: null,
                  labels: [],
                },
              ],
              failures: [],
              truncated: [],
              deferred: [],
              searched: 1,
            }
          case 'submit':
            state.sent = true
            return {
              id: 'job',
              kind: 'download',
              title: 'A Film',
              state: 'completed',
              detail: 'Accepted',
              created_at: new Date().toISOString(),
            }
          case 'downloads':
            return state.sent
              ? [
                  {
                    hash: '1111111111111111111111111111111111111111',
                    name: 'A Film 2026',
                    progress: 1,
                    state: 'pausedUP',
                    size: 1024,
                    speed: 0,
                    content_path: '/remote/A Film.mkv',
                    category: 'moviepilot',
                    tags: ['moviepilot'],
                  },
                ]
              : []
          case 'download_history':
            return { tasks: [], monitor: null }
          default:
            return []
        }
      },
    },
  })

  return state
}
