import { expect, test } from '@playwright/test'
import type { CommandPayload } from './fixtures'
import { navigate, resolvedToken } from './navigate'

test('navigation motion follows the system preference without replaying on the current page', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'no-preference' })
  await page.addInitScript(() => {
    const animate = HTMLElement.prototype.animate
    HTMLElement.prototype.animate = function (...args) {
      if (this.matches('.page-header-shell, .main-shell > main')) {
        const root = document.documentElement
        root.dataset.pageAnimations = String(Number(root.dataset.pageAnimations ?? 0) + 1)
      }
      return animate.apply(this, args)
    }
  })
  await page.goto('/')
  const root = page.locator('html')
  await navigate(page, 'Discover')
  await expect(root).toHaveAttribute('data-page-animations', '2')
  await navigate(page, 'Discover')
  await expect(root).toHaveAttribute('data-page-animations', '2')

  await page.emulateMedia({ reducedMotion: 'reduce' })
  await navigate(page, 'Overview')
  await expect(page.getByRole('heading', { name: 'Overview' })).toBeVisible()
  await expect(root).toHaveAttribute('data-page-animations', '2')
  await page.getByRole('button', { name: 'Theme color', exact: true }).click()
  await expect(page.locator('.palette-panel')).toHaveCSS('animation-name', 'none')
})

test('browser preview is honest, navigable, and supports localization', async ({ page }) => {
  await page.emulateMedia({ colorScheme: 'light' })
  const errors: string[] = []
  page.on('pageerror', (e) => errors.push(e.message))
  await page.goto('/')
  await expect(page.getByText('Browser preview · Local services unavailable')).toBeVisible({ timeout: 15000 })
  await expect(page.getByRole('heading', { name: 'Overview' })).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/overview.png', fullPage: true, animations: 'disabled' })
  await navigate(page, 'Appearance & language')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await expect(page.getByRole('heading', { name: '外观与语言', exact: true })).toBeVisible()
  await expect(page.locator('html')).toHaveAttribute('lang', 'zh-Hans')
  // The sidebar follows the active level-1 section, so this proves both the
  // section switch and that navigation labels localize.
  await expect(page.getByRole('navigation').getByRole('button', { name: '通知', exact: true })).toBeVisible()
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await page.screenshot({ path: 'test-results/ui/settings-zh-Hans-dark.png', fullPage: true, animations: 'disabled' })
  await page.getByRole('combobox', { name: '语言', exact: true }).selectOption('en')
  await page.getByRole('combobox', { name: 'Theme', exact: true }).selectOption('dark')
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark')
  // The palette is hue-driven now, so assert the scheme contract instead of
  // pinning generated colors: explicit light must ignore a dark OS preference,
  // and system light must land on the same color as explicit light.
  await page.getByRole('combobox', { name: 'Theme', exact: true }).selectOption('light')
  await page.emulateMedia({ colorScheme: 'dark' })
  const explicitLight = await page.evaluate(() => getComputedStyle(document.documentElement).backgroundColor)
  await page.getByRole('combobox', { name: 'Theme', exact: true }).selectOption('system')
  const systemDark = await page.evaluate(() => getComputedStyle(document.documentElement).backgroundColor)
  expect(systemDark).not.toBe(explicitLight)
  await page.emulateMedia({ colorScheme: 'light' })
  const systemLight = await page.evaluate(() => getComputedStyle(document.documentElement).backgroundColor)
  expect(systemLight).toBe(explicitLight)
  await page.screenshot({ path: 'test-results/ui/settings.png', fullPage: true, animations: 'disabled' })
  for (const name of [
    'Discover',
    'Resource search',
    'Subscriptions',
    'Downloads',
    'Library',
    'Workflows',
    'Plugins',
    'Notifications',
  ]) {
    await navigate(page, name)
    await expect(page.getByRole('heading', { name, exact: true })).toBeVisible()
  }
  await navigate(page, 'Overview')
  await page.emulateMedia({ colorScheme: 'dark' })
  await page.screenshot({ path: 'test-results/ui/overview-dark.png', fullPage: true, animations: 'disabled' })
  expect(errors).toEqual([])
})

test('overview links remain reachable in a small window', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 780 })
  await page.goto('/')
  const summary = page.locator('.overview-summary')
  await expect(summary.getByRole('button')).toHaveCount(4)
  await expect(page.locator('.sidebar-bottom')).toHaveCount(0)
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(360)
  await page.screenshot({ path: 'test-results/ui/overview-compact.png', fullPage: true, animations: 'disabled' })
  await summary.getByRole('button', { name: 'Open settings' }).click()
  await expect(page.getByRole('heading', { name: 'Services & connections', exact: true })).toBeVisible()
  await page.locator('.brand').click()
  await summary.getByRole('button', { name: /Library files/ }).click()
  await expect(page.getByRole('heading', { name: 'Library', exact: true })).toBeVisible()
})

test('narrow windows keep level-one tabs visible and expose level-two pages in a drawer', async ({ page }) => {
  await page.setViewportSize({ width: 720, height: 900 })
  await page.goto('/')
  await expect(page.locator('.topbar')).toBeVisible()
  await expect(page.locator('.mobile-menu-button')).toHaveAttribute('aria-label', 'Open navigation')
  await expect(page.locator('.mobile-menu-button')).toHaveAttribute('aria-controls', 'page-navigation')
  await expect(page.locator('.sidebar')).not.toHaveClass(/open/)
  await expect(page.locator('.sidebar')).toBeHidden()
  await expect(page.getByRole('navigation', { name: 'Workspace', exact: true })).toHaveCount(0)
  expect(
    await page.locator('.sidebar').evaluate((element) => new DOMMatrix(getComputedStyle(element).transform).m41),
  ).toBeLessThan(0)
  await expect(page.locator('.section-tab')).toHaveCount(4)

  await page.locator('.mobile-menu-button').click()
  await expect(page.locator('.sidebar')).toHaveClass(/open/)
  await expect
    .poll(() => page.locator('.sidebar').evaluate((element) => new DOMMatrix(getComputedStyle(element).transform).m41))
    .toBe(0)
  await expect(page.locator('.sidebar .nav-item').first()).toBeVisible()
  await expect(page.locator('.sidebar .nav-item[data-page="overview"]')).toBeFocused()
  await expect(page.locator('.sidebar-scrim')).toBeVisible()
  // Tabbing out dismisses the drawer so page controls are never obscured while
  // focused. The pointer-only scrim is excluded from keyboard navigation.
  await expect(page.locator('.sidebar').getByRole('button', { name: 'Appearance & language' })).toHaveCount(0)
  await page.locator('.sidebar .nav-item:visible').last().focus()
  await page.keyboard.press('Tab')
  await expect(page.locator('.sidebar')).not.toHaveClass(/open/)
  await expect(page.locator('.sidebar-scrim')).toHaveCount(0)
  expect(await page.locator('main').evaluate((element) => element.contains(document.activeElement))).toBe(true)
  await page.locator('.mobile-menu-button').click()
  await expect(page.locator('.sidebar .nav-item[data-page="overview"]')).toBeFocused()
  await page.keyboard.press('Shift+Tab')
  await expect(page.locator('.sidebar')).not.toHaveClass(/open/)
  await expect(page.locator('.topbar-right').getByRole('button', { name: 'Notifications', exact: true })).toBeFocused()
  await page.locator('.mobile-menu-button').click()
  await page.locator('.sidebar .nav-item[data-page="discover"]').click()
  await expect(page.locator('.sidebar')).not.toHaveClass(/open/)
  await expect(page.getByRole('heading', { name: 'Discover', exact: true })).toBeVisible()
  await expect(page.locator('main')).toBeFocused()

  await page.locator('.section-tab[data-section="manage"]').click()
  await page.locator('.mobile-menu-button').click()
  await expect(page.locator('.sidebar .nav-item[data-page="notifications"]')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.locator('.sidebar')).not.toHaveClass(/open/)
  await expect(page.locator('.mobile-menu-button')).toBeFocused()
  await expect(page.locator('.sidebar')).toBeHidden()

  // Small windows keep all level-one labels reachable on a second topbar row.
  await page.setViewportSize({ width: 360, height: 780 })
  for (const label of ['Media', 'Automation', 'Organize', 'Manage']) {
    const localizedLabel = new RegExp(`^${label}$`, 'i')
    await expect(page.locator('.section-nav').getByRole('button', { name: localizedLabel })).toBeInViewport()
    await expect(page.locator('.section-nav').getByText(localizedLabel)).toBeVisible()
  }
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(360)
  await page.getByRole('button', { name: 'Theme color', exact: true }).click()
  await expect(page.locator('.palette-panel')).toBeInViewport()
  const bounds = await page.locator('.palette-panel').boundingBox()
  if (!bounds) throw new Error('Theme palette did not expose layout bounds')
  expect(bounds.x).toBeGreaterThanOrEqual(0)
  expect(bounds.x + bounds.width).toBeLessThanOrEqual(360)
  await page.screenshot({ path: 'test-results/ui/shell-narrow.png', animations: 'disabled' })
})

test('typed desktop UI discovers a title and confirms download submission', async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const m = {
      imdb_id: null,
      original_language: null,
      facts: {},
      id: 42,
      kind: 'movie',
      title: 'A Film',
      original_title: 'A Film',
      year: '2026',
      overview: 'A story for testing.',
      poster: null,
      backdrop: null,
      rating: 8.4,
    }
    let sent = false
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {
        transformCallback: () => 1,
        invoke: async (cmd: string, payload: CommandPayload) => {
          if (cmd === 'server_selection') {
            const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
            const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
            return {
              target: 'local',
              endpoint: null,
              session: { target: 'local', endpoint: null, generation: 1, settings },
            }
          }
          if (cmd === 'plugin:event|listen') return 1
          if (cmd === 'plugin:event|unlisten') return
          const command = payload.command
          switch (command.type) {
            case 'get_settings':
              return {
                tmdb_url: 'https://api.themoviedb.org/3',
                prowlarr_url: 'http://localhost:9696',
                qbittorrent_url: 'http://localhost:8080',
                qbittorrent_username: 'admin',
                library_path: 'C:\\Media',
                path_mappings: [],
                language: 'en',
                theme: 'light',
                media_server_url: '',
                media_server_kind: 'jellyfin',
              }
            case 'secret_status':
              return { tmdb_token: true, prowlarr_key: true, qbittorrent_password: true }
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'library_inventory':
              return { files: [], last_scan: null }
            case 'browse':
              return { items: [m], page: 1, total_pages: 1, total_results: 1 }
            case 'media_details':
              return {
                media: m,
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
            case 'discover':
              return [m]
            case 'search_resources_progressively':
              return {
                releases: [
                  {
                    guid: 'Test:r1',
                    title: 'A Film 2026 1080p WEB-DL',
                    indexer: 'Test',
                    download_url: '',
                    size: 2147483648,
                    seeders: 12,
                    protocol: 'torrent',
                    description: '',
                    labels: [],
                    info_hash: null,
                    attributes: {},
                  },
                ],
                failures: [],
                truncated: [],
                deferred: [],
                searched: 1,
              }
            case 'submit':
              sent = true
              return {
                id: 'j1',
                title: 'A Film',
                kind: 'download',
                state: 'completed',
                detail: 'Accepted',
                created_at: new Date().toISOString(),
              }
            case 'downloads':
              return sent
                ? [
                    {
                      hash: '123',
                      name: 'A Film 2026',
                      progress: 0.5,
                      state: 'downloading',
                      size: 2147483648,
                      speed: 1048576,
                      content_path: '',
                      category: 'moviepilot',
                    },
                  ]
                : []
            case 'download_history':
              return { tasks: [], monitor: null }
            case 'jobs':
              return []
            default:
              return []
          }
        },
      },
    })
  })
  await page.goto('/')
  await navigate(page, 'Discover')
  await page.getByRole('button', { name: /A Film/ }).click()
  await expect(page.getByRole('dialog')).toBeVisible()
  await page.getByRole('button', { name: 'Find releases' }).click()
  await expect(page.getByText('A Film 2026 1080p WEB-DL', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Download', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Send this release to qBittorrent?' })).toBeVisible()
  await page.getByRole('button', { name: 'Send to downloader' }).click()
  await expect(page.getByText('A Film 2026', { exact: true })).toBeVisible()
  await expect(page.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '50')
})

test('saved appearance localizes populated screens, errors, and organization warnings', async ({ page }) => {
  await page.emulateMedia({ colorScheme: 'light' })
  const errors: string[] = []
  page.on('pageerror', (e) => errors.push(e.message))
  await page.addInitScript(() => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const media = {
      imdb_id: null,
      original_language: null,
      facts: {},
      id: 42,
      kind: 'tv',
      title: 'Sample Show',
      original_title: 'Sample Show',
      year: '2026',
      overview: '',
      poster: null,
      backdrop: null,
      rating: 8,
    }
    const created_at = '2026-10-20T10:00:00Z'
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {
        transformCallback: () => 1,
        invoke: async (cmd: string, payload: CommandPayload) => {
          if (cmd === 'server_selection') {
            const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
            const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
            return {
              target: 'local',
              endpoint: null,
              session: { target: 'local', endpoint: null, generation: 1, settings },
            }
          }
          if (cmd === 'plugin:event|listen') return 1
          if (cmd === 'plugin:event|unlisten') return
          switch (payload.command.type) {
            case 'get_settings':
              return {
                tmdb_url: 'https://api.themoviedb.org/3',
                prowlarr_url: '',
                qbittorrent_url: 'http://localhost:8080',
                qbittorrent_username: 'admin',
                library_path: 'C:\\Media',
                path_mappings: [],
                language: 'zh-Hans',
                theme: 'dark',
                media_server_url: '',
                media_server_kind: 'jellyfin',
              }
            case 'secret_status':
              return { tmdb_token: true, qbittorrent_password: true }
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'server_media_counts': {
              const counts = { movies: 0, shows: 0, episodes: null, music: 0 }
              return { totals: counts, monthly: counts, week: [] }
            }
            case 'library_inventory':
              return { files: [], last_scan: null }
            case 'browse':
              return { items: [media], page: 1, total_pages: 1, total_results: 1 }
            case 'media_details':
              return {
                media,
                release_date: '2026-01-01',
                tagline: '',
                runtime_minutes: 45,
                genres: [],
                studios: [],
                countries: [],
                imdb_id: null,
                tvdb_id: null,
                directors: [],
                writers: [],
                cast: [],
                status: 'returning',
                seasons: [],
                episode_count: null,
                next_episode: null,
              }
            case 'discover':
              return [media]
            case 'downloads':
              return [
                {
                  hash: '123',
                  name: 'Sample.Show.mkv',
                  progress: 1,
                  state: 'uploading',
                  size: 2147483648,
                  speed: 0,
                  content_path: '',
                  category: 'moviepilot',
                },
              ]
            case 'download_history':
              return { tasks: [], monitor: null }
            case 'jobs':
              return [
                {
                  id: 'j1',
                  title: 'Sample Show',
                  kind: 'download',
                  state: 'completed',
                  detail: 'Completed successfully',
                  localized_detail: { kind: 'completed' },
                  created_at,
                },
                {
                  id: 'j2',
                  title: 'Legacy job',
                  kind: 'download',
                  state: 'completed',
                  detail: 'Legacy provider detail',
                  created_at,
                },
                {
                  id: 'j3',
                  title: 'Uncertain job',
                  kind: 'download',
                  state: 'failed',
                  detail: 'Uncertain submission',
                  localized_detail: {
                    kind: 'submission_uncertain',
                    code: 'timeout',
                    message: 'English provider error',
                  },
                  created_at,
                },
              ]
            case 'notifications':
              return [
                {
                  id: 'n1',
                  level: 'success',
                  message: 'Subscription matched: Sample Show',
                  localized_message: { kind: 'subscription_matched', title: 'Sample Show' },
                  created_at,
                },
                {
                  id: 'n2',
                  level: 'warning',
                  message: 'Refresh failed',
                  localized_message: {
                    kind: 'refresh_failed',
                    code: 'authentication',
                    message: 'English provider error',
                  },
                  created_at,
                },
                { id: 'n3', level: 'info', message: 'Legacy provider notice', created_at },
              ]
            case 'preview_organization':
              return {
                id: 'p1',
                entries: [
                  {
                    source: 'C:\\Downloads\\Sample.Show.mkv',
                    destination: 'C:\\Media\\Sample.Show.mkv',
                    size: 2147483648,
                    collision: false,
                  },
                ],
                warnings: ['Episode could not be recognized: Sample.Show. Review the destination before organizing.'],
                localized_warnings: [{ kind: 'episode_unrecognized', filename: 'Sample.Show' }],
              }
            case 'test_connection':
              throw { code: 'authentication', message: 'English provider error', retryable: false }
            default:
              return []
          }
        },
      },
    })
  })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: '总览' })).toBeVisible({ timeout: 15000 })
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark')
  await expect.poll(() => page.locator('html').evaluate((el) => getComputedStyle(el).colorScheme)).toBe('dark')
  await page.screenshot({ path: 'test-results/ui/overview-zh-Hans-dark.png', animations: 'disabled' })
  await navigate(page, '发现')
  await expect(page.locator('.segmented')).toHaveCSS('background-color', await resolvedToken(page, '--segmented-bg'))
  await page.getByRole('button', { name: /Sample Show/ }).click()
  await expect(page.getByRole('dialog')).toHaveCSS('background-color', await resolvedToken(page, '--surface'))
  await expect(page.getByRole('dialog').getByText('暂无简介。')).toBeVisible()
  await page.getByRole('button', { name: '关闭', exact: true }).click()
  await navigate(page, '下载')
  await expect(page.getByText('做种中', { exact: true })).toBeVisible()
  await expect(page.getByText(/已成功完成/)).toBeVisible()
  await expect(page.getByText(/提交状态不确定，重试前请检查下载器。服务响应超时/)).toBeVisible()
  await expect(page.getByText(/Legacy provider detail/)).toBeVisible()
  await page.locator('main').getByRole('button', { name: '整理', exact: true }).click()
  await page.getByRole('dialog').getByRole('button', { name: '搜索', exact: true }).click()
  await page.getByRole('radio', { name: 'Sample Show 2026', exact: true }).check()
  await page.getByRole('button', { name: '预览文件', exact: true }).click()
  await expect(page.getByText('无法识别剧集：Sample.Show。请在整理前检查目标路径。', { exact: true })).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/organization-zh-Hans-dark.png', animations: 'disabled' })
  await page.getByRole('button', { name: '关闭', exact: true }).click()
  await navigate(page, '通知')
  await expect(page.getByText('订阅已匹配：Sample Show', { exact: true })).toBeVisible()
  await expect(
    page.getByText('文件已整理，但媒体服务器刷新失败：服务拒绝了凭据，请检查设置。', { exact: true }),
  ).toBeVisible()
  await expect(page.getByText('Legacy provider notice', { exact: true })).toBeVisible()
  await navigate(page, '存储与整理')
  await expect(page.getByPlaceholder('C:/Media 或 /Volumes/Media')).toHaveValue('C:/Media')
  await navigate(page, '服务与连接')
  await page.getByRole('button', { name: '测试连接', exact: true }).first().click()
  await expect(page.getByRole('alert')).toContainText('服务拒绝了凭据，请检查设置。')
  await navigate(page, '外观与语言')
  await page.getByRole('combobox', { name: '语言', exact: true }).selectOption('en')
  await expect(page.getByRole('button', { name: 'Services & connections', exact: true })).toBeVisible()
  await navigate(page, 'Services & connections')
  await page.getByRole('button', { name: 'Test connection', exact: true }).first().click()
  await expect(page.getByRole('alert')).toContainText('The service rejected your credentials. Check Settings.')
  await navigate(page, 'Notifications')
  await expect(page.getByText('Subscription matched: Sample Show', { exact: true })).toBeVisible()
  await expect(
    page.getByText(
      'Files organized, but media server refresh failed: The service rejected your credentials. Check Settings.',
      { exact: true },
    ),
  ).toBeVisible()
  expect(errors).toEqual([])
})
