import { expect, test } from '@playwright/test'
import type { CommandPayload } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`episode tracking keeps acquisition and library progress separate in ${language}`, async ({ page }) => {
    const chinese = language === 'zh-Hans',
      errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeSubscriptionFixture, { language, chinese })
    await page.goto('/')
    await navigate(page, chinese ? '发现' : 'Discover')
    await page.getByRole('button', { name: /A Show/ }).click()
    await page
      .getByRole('dialog')
      .getByRole('button', { name: chinese ? '订阅' : 'Subscribe', exact: true })
      .click()
    const dialog = page.getByRole('dialog')
    await dialog
      .getByRole('combobox', { name: chinese ? '集数跟踪' : 'Episode tracking', exact: true })
      .selectOption('metadata')
    await expect(
      dialog.getByRole('spinbutton', {
        name: chinese ? '结束集 / 本季总集数' : 'Last episode / season total',
        exact: true,
      }),
    ).toBeDisabled()
    await dialog
      .getByRole('checkbox', {
        name: chinese ? '发现更好版本时下载' : 'Download a better version when available',
        exact: true,
      })
      .check()
    const completeSeason = dialog.getByRole('checkbox', {
      name: chinese ? '仅使用完整季资源升级' : 'Upgrade only with a complete season',
      exact: true,
    })
    await completeSeason.check()
    await page.screenshot({ path: `test-results/ui/subscription-quality-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: chinese ? '创建订阅' : 'Create subscription', exact: true }).click()
    expect(await page.evaluate(() => window.subscriptionFixture.request.episode_policy)).toBe('metadata')
    expect(await page.evaluate(() => window.subscriptionFixture.request.end_episode)).toBeNull()
    expect(await page.evaluate(() => window.subscriptionFixture.request.quality.full_season_upgrades)).toBe(true)
    const refresh = page.getByRole('button', {
      name: chinese ? '刷新剧集目录' : 'Refresh episode catalog',
      exact: true,
    })
    await refresh.click()
    await expect.poll(() => page.evaluate(() => typeof window.subscriptionFixture.release)).toBe('function')
    await expect(refresh).toBeDisabled()
    await page.evaluate(() => window.subscriptionFixture.release())
    const progress = page.getByRole('region', { name: chinese ? '订阅进度' : 'Subscription progress', exact: true })
    await expect(progress.getByText(chinese ? '等待剧集' : 'Waiting for episodes', { exact: true })).toBeVisible()
    await expect(
      progress.getByText(
        chinese ? '预计 2 集 / 部 · 已获取 1 · 媒体库已有 0' : '2 expected · 1 acquired · 0 in library',
        { exact: true },
      ),
    ).toBeVisible()
    await progress.getByText(chinese ? '订阅进度' : 'Subscription progress', { exact: true }).click()
    await expect(progress.getByText(chinese ? '尚未获取：E02' : 'Not acquired: E02', { exact: true })).toBeVisible()
    await expect(progress.getByText(chinese ? '待播出：E02' : 'Upcoming: E02', { exact: true })).toBeVisible()
    await page.screenshot({ path: `test-results/ui/subscription-progress-${language}.png`, animations: 'disabled' })
    await page.setViewportSize({ width: 360, height: 900 })
    const tabs = page.locator('.subscription-toolbar').getByRole('tab')
    await expect(tabs).toHaveCount(5)
    expect(await tabs.evaluateAll((items) => new Set(items.map((tab) => tab.offsetTop)).size)).toBeLessThanOrEqual(2)
    for (const controls of ['.subscription-toolbar', '.subscription-filters']) {
      expect(await page.locator(controls).evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true)
    }
    await page.screenshot({ path: `test-results/ui/subscription-toolbar-360-${language}.png`, animations: 'disabled' })
    await progress.scrollIntoViewIfNeeded()
    await expect(
      page.getByRole('tabpanel').getByRole('button', { name: chinese ? '设置' : 'Settings', exact: true }),
    ).toBeVisible()
    await page.screenshot({ path: `test-results/ui/subscription-progress-360-${language}.png`, animations: 'disabled' })
    await page.setViewportSize({ width: 1440, height: 1000 })
    await page.evaluate(() => {
      window.subscriptionFixture.fail = true
      window.subscriptionFixture.release = null
    })
    await refresh.click()
    await expect.poll(() => page.evaluate(() => typeof window.subscriptionFixture.release)).toBe('function')
    await page.evaluate(() => window.subscriptionFixture.release())
    await expect(progress.getByRole('alert')).toContainText(
      chinese ? 'TMDB 返回的集数减少' : 'TMDB returned fewer episodes',
    )
    await expect(progress.getByText(chinese ? '需要检查' : 'Needs review', { exact: true })).toBeVisible()
    await expect(
      progress.getByText(
        chinese ? '预计 2 集 / 部 · 已获取 1 · 媒体库已有 0' : '2 expected · 1 acquired · 0 in library',
        { exact: true },
      ),
    ).toBeVisible()
    await page
      .getByRole('tabpanel')
      .getByRole('button', { name: chinese ? '设置' : 'Settings', exact: true })
      .click()
    await expect(
      dialog.getByRole('combobox', { name: chinese ? '集数跟踪' : 'Episode tracking', exact: true }),
    ).toHaveValue('metadata')
    await expect(completeSeason).toBeChecked()
    await dialog
      .getByRole('checkbox', {
        name: chinese ? '发现更好版本时下载' : 'Download a better version when available',
        exact: true,
      })
      .uncheck()
    await expect(completeSeason).toHaveCount(0)
    await dialog
      .getByRole('checkbox', {
        name: chinese ? '发现更好版本时下载' : 'Download a better version when available',
        exact: true,
      })
      .check()
    await expect(completeSeason).not.toBeChecked()
    await dialog
      .getByRole('combobox', { name: chinese ? '集数跟踪' : 'Episode tracking', exact: true })
      .selectOption('manual')
    await dialog
      .getByRole('spinbutton', { name: chinese ? '结束集 / 本季总集数' : 'Last episode / season total', exact: true })
      .fill('2')
    await completeSeason.check()
    await dialog.getByRole('button', { name: chinese ? '创建订阅' : 'Create subscription', exact: true }).click()
    expect(await page.evaluate(() => window.subscriptionFixture.request.episode_policy)).toBe('manual')
    expect(await page.evaluate(() => window.subscriptionFixture.request.quality.full_season_upgrades)).toBe(true)
    await expect(refresh).toHaveCount(0)
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    subscriptionFixture: ReturnType<typeof initializeSubscriptionFixture>
  }
}

function initializeSubscriptionFixture({ language, chinese }: { language: 'en' | 'zh-Hans'; chinese: boolean }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const media = {
    id: 42,
    kind: 'tv',
    title: 'A Show',
    original_title: 'A Show',
    year: '2026',
    overview: '',
    poster: null,
    backdrop: null,
    rating: 8,
  }
  const fixture = {
    subscriptions: [],
    progress: [],
    release: null as (() => void) | null,
    request: null,
    fail: false,
  }
  Object.assign(window, { subscriptionFixture: fixture })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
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
        switch (request.type) {
          case 'get_settings':
            return {
              tmdb_url: 'https://api.themoviedb.org/3',
              prowlarr_url: '',
              qbittorrent_url: '',
              qbittorrent_username: '',
              library_path: '',
              path_mappings: [],
              language,
              theme: chinese ? 'dark' : 'light',
              media_server_url: '',
              media_server_kind: 'jellyfin',
            }
          case 'secret_status':
            return { tmdb_token: true }
          case 'dashboard':
            return {
              subscriptions: fixture.subscriptions.length,
              library_items: 0,
              active_jobs: 0,
              recent_jobs: [],
            }
          case 'browse':
            return { items: [media], page: 1, total_pages: 1, total_results: 1 }
          case 'media_details':
            return {
              media,
              release_date: '',
              tagline: '',
              runtime_minutes: null,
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
          case 'subscriptions':
            return copy(fixture.subscriptions)
          case 'save_subscription':
            fixture.request = copy(request.args.subscription)
            fixture.subscriptions = [{ ...fixture.request, id: 'tv:42:1', revision: 'revision-1' }]
            return
          case 'subscription_progress':
            return copy(fixture.progress)
          case 'refresh_subscription_metadata': {
            await new Promise<void>((resolve) => (fixture.release = resolve))
            const metadata = {
              subscription_id: 'tv:42:1',
              episodes: [
                { episode: 1, air_date: '2026-01-01' },
                { episode: 2, air_date: '2099-01-01' },
              ],
              refreshed_at: '2026-10-21T00:00:00Z',
              attempted_at: '2026-10-21T00:00:00Z',
              error_code: null,
            }
            fixture.progress = [
              {
                subscription_id: 'tv:42:1',
                state: fixture.fail ? 'review' : 'waiting',
                total: 2,
                acquired: 1,
                available: 0,
                missing_episodes: [2],
                upcoming_episodes: [2],
                upgrade_episodes: [],
                checked_at: '2026-10-21T00:00:00Z',
                metadata,
                error_code: fixture.fail ? 'subscription_metadata_decrease' : null,
              },
            ]
            if (fixture.fail) throw { code: 'subscription_metadata_decrease', message: 'English fixture error' }
            return metadata
          }
          default:
            return []
        }
      },
    },
  })

  return fixture
}
