import { expect, test } from '@playwright/test'
import type { CommandPayload } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`completion policies, confirmed archive, history restore and deletion in ${language}`, async ({ page }) => {
    const chinese = language === 'zh-Hans',
      errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeCompletionFixture, { language, chinese })
    await page.goto('/')
    await navigate(page, chinese ? '订阅' : 'Subscriptions')
    const active = page.getByRole('tabpanel')
    const archive = active.getByRole('button', { name: chinese ? '完成并归档' : 'Complete and archive', exact: true })
    await expect(archive).toBeDisabled()
    await active.getByRole('button', { name: chinese ? '设置' : 'Settings', exact: true }).click()
    const dialog = page.getByRole('dialog')
    await expect(
      dialog.getByRole('combobox', { name: chinese ? '范围完成后的操作' : 'When the scope is complete', exact: true }),
    ).toHaveValue('keep_watching')
    await dialog
      .getByRole('combobox', { name: chinese ? '范围完成后的操作' : 'When the scope is complete', exact: true })
      .selectOption('archive_acquired')
    await dialog.getByRole('button', { name: chinese ? '创建订阅' : 'Create subscription', exact: true }).click()
    await expect(archive).toBeEnabled()
    page.once('dialog', (dialog) => dialog.dismiss())
    await archive.click()
    expect(await page.evaluate(() => window.completionFixture.archiveCalls.length)).toBe(0)
    page.once('dialog', (dialog) => dialog.accept())
    await archive.click()
    const history = page.getByRole('region', { name: chinese ? '已完成订阅' : 'Completed subscriptions', exact: true })
    await expect(history.getByRole('button', { name: 'Completed title', exact: true })).toBeVisible()
    expect(await page.evaluate(() => window.completionFixture.archiveCalls[0])).toEqual({
      id: 'movie:42',
      revision: 'revision-2',
      basis: 'acquired',
    })
    await expect(
      history.getByText(
        chinese ? '预计 1 集 / 部 · 已获取 1 · 媒体库已有 0' : '1 expected · 1 acquired · 0 in library',
        { exact: true },
      ),
    ).toBeVisible()
    await history.getByRole('button', { name: chinese ? '活动' : 'Activity', exact: true }).click()
    await expect(dialog.getByText(chinese ? '已获取完整范围' : 'Acquired scope', { exact: true })).toBeVisible()
    await page.screenshot({
      path: `test-results/ui/subscription-archive-activity-${language}.png`,
      animations: 'disabled',
    })
    await dialog.getByRole('button', { name: chinese ? '关闭' : 'Close', exact: true }).click()
    await expect(dialog).toHaveCount(0)
    await page.screenshot({ path: `test-results/ui/subscription-history-${language}.png`, animations: 'disabled' })
    await page.evaluate(() => (window.completionFixture.fail = true))
    await history
      .getByRole('button', { name: chinese ? '重新加载完成历史' : 'Reload completion history', exact: true })
      .click()
    await expect(history.getByRole('alert')).toContainText(chinese ? '超时' : 'timed out')
    await expect(history.getByRole('button', { name: 'Completed title', exact: true })).toBeVisible()
    await page.evaluate(() => (window.completionFixture.fail = false))
    page.once('dialog', (dialog) => dialog.accept())
    await history.getByRole('button', { name: chinese ? '恢复为暂停' : 'Restore paused', exact: true }).click()
    await expect(
      history.getByRole('button', { name: chinese ? '恢复为暂停' : 'Restore paused', exact: true }),
    ).toBeDisabled()
    expect(await page.evaluate(() => window.completionFixture.subscriptions[0].enabled)).toBe(false)
    page.once('dialog', (dialog) => dialog.accept())
    await history
      .getByRole('button', { name: chinese ? '删除完成记录' : 'Delete completion record', exact: true })
      .click()
    await expect(
      history.getByRole('heading', { name: chinese ? '暂无已完成订阅' : 'No completed subscriptions', exact: true }),
    ).toBeVisible()
    expect(await page.evaluate(() => window.completionFixture.subscriptions[0].enabled)).toBe(false)
    expect(errors).toEqual([])
  })
}

test('completion history applies filter snapshots, ignores late pages and preserves results on delete failure', async ({
  page,
}) => {
  await page.addInitScript(initializeHistoryFixture1)
  await page.goto('/')
  await navigate(page, 'Subscriptions')
  await page.getByRole('tab', { name: 'Completed subscriptions', exact: true }).click()
  const history = page.getByRole('region', { name: 'Completed subscriptions', exact: true })
  await expect(history.getByRole('button', { name: 'Snapshot title', exact: true })).toBeVisible()
  await history.getByRole('textbox', { name: 'Search completed titles', exact: true }).fill('Draft only')
  await history.getByRole('button', { name: 'Next page', exact: true }).click()
  await expect(history.getByText('Page 2 of 2', { exact: true })).toBeVisible()
  expect(await page.evaluate(() => window.historyFixture.requests.at(-1))).toEqual({
    page: 2,
    query: '',
    media_kind: null,
  })
  await page.evaluate(() => (window.historyFixture.hold = true))
  await history.getByRole('textbox', { name: 'Search completed titles', exact: true }).fill('Older')
  await history.getByRole('button', { name: 'Reload completion history', exact: true }).click()
  await expect.poll(() => page.evaluate(() => window.historyFixture.pending.length)).toBe(1)
  await history.getByRole('textbox', { name: 'Search completed titles', exact: true }).fill('Newest')
  await history.getByRole('button', { name: 'Reload completion history', exact: true }).click()
  await expect.poll(() => page.evaluate(() => window.historyFixture.pending.length)).toBe(2)
  await page.evaluate(() => window.historyFixture.pending[1].resolve())
  await expect(history.getByRole('button', { name: 'Newest', exact: true })).toBeVisible()
  await page.evaluate(() => window.historyFixture.pending[0].resolve())
  await expect(history.getByRole('button', { name: 'Older', exact: true })).toHaveCount(0)
  page.once('dialog', (dialog) => dialog.accept())
  await history.getByRole('button', { name: 'Delete completion record', exact: true }).click()
  await expect(history.getByRole('alert')).toBeVisible()
  await expect(history.getByRole('button', { name: 'Newest', exact: true })).toBeVisible()
})

declare global {
  interface Window {
    completionFixture: ReturnType<typeof initializeCompletionFixture>
    historyFixture: ReturnType<typeof initializeHistoryFixture1>
  }
}

function initializeCompletionFixture({ language, chinese }: { language: 'en' | 'zh-Hans'; chinese: boolean }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const media = {
    id: 42,
    kind: 'movie',
    title: 'Completed title',
    original_title: 'Completed title',
    year: '2026',
    overview: '',
    poster: null,
    backdrop: null,
    rating: 8,
  }
  const sub = {
    id: 'movie:42',
    revision: 'revision-1',
    media,
    query: 'Completed title',
    min_seeders: 0,
    required: '',
    excluded: '',
    interval_minutes: 60,
    enabled: false,
    last_run: null,
    source: 'search',
    season: null,
    start_episode: 1,
    end_episode: null,
    episode_policy: 'manual',
    completion_policy: 'keep_watching',
    quality: { min_resolution: 0, max_resolution: 0, sources: [], allow_upgrades: false, upgrade_until: 0 },
  }
  const progress = {
    subscription_id: sub.id,
    state: 'downloading',
    total: 1,
    acquired: 1,
    available: 0,
    missing_episodes: [],
    upcoming_episodes: [],
    upgrade_episodes: [],
    checked_at: '2026-10-21T00:00:00Z',
    metadata: null,
    error_code: null,
  }
  const fixture = {
    subscriptions: [sub],
    progress: [progress],
    history: [],
    archiveCalls: [],
    fail: false,
    saved: null,
  }
  Object.assign(window, { completionFixture: fixture })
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
              tmdb_url: '',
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
            return {}
          case 'dashboard':
            return {
              subscriptions: fixture.subscriptions.length,
              library_items: 0,
              active_jobs: 0,
              recent_jobs: [],
            }
          case 'server_media_counts':
            return {
              totals: { movies: null, shows: null, episodes: null, music: null },
              monthly: { movies: 0, shows: 0, episodes: 0, music: 0 },
              week: [],
            }
          case 'system_activity':
            return { cpu_percent: 0, received_per_second: 0, sent_per_second: 0 }
          case 'subscriptions':
            return copy(fixture.subscriptions)
          case 'subscription_progress':
            return copy(fixture.progress)
          case 'save_subscription':
            fixture.saved = copy(request.args.subscription)
            fixture.subscriptions = [{ ...fixture.saved, revision: 'revision-2' }]
            return
          case 'complete_subscription': {
            fixture.archiveCalls.push(copy(request.args))
            const record = {
              id: 'completion-1',
              subscription: copy(fixture.subscriptions[0]),
              progress: copy(progress),
              basis: request.args.basis,
              completed_at: '2026-10-21T12:00:00Z',
              restored_at: null,
            }
            fixture.history = [record]
            fixture.subscriptions = []
            fixture.progress = []
            return copy(record)
          }
          case 'subscription_history':
            if (fixture.fail) throw { code: 'timeout', message: 'English timeout' }
            return {
              items: copy(
                fixture.history.filter(
                  (record) =>
                    !request.args.request.query || record.subscription.media.title.includes(request.args.request.query),
                ),
              ),
              page: 1,
              total: fixture.history.length,
              pages: 1,
            }
          case 'subscription_activity': {
            const record = fixture.history.find((record) => record.id === request.args.id)
            if (!request.args.history || !record) throw new Error('Expected an archived subscription')
            return {
              searches: [],
              completion: { basis: record.basis, completed_at: record.completed_at },
              next_cursor: null,
            }
          }
          case 'restore_subscription_history':
            fixture.history[0].restored_at = '2026-10-21T13:00:00Z'
            fixture.subscriptions = [{ ...copy(fixture.history[0].subscription), enabled: false, revision: 'restored' }]
            return copy(fixture.subscriptions[0])
          case 'delete_subscription_history':
            fixture.history = []
            return
          default:
            return []
        }
      },
    },
  })

  return fixture
}

function initializeHistoryFixture1() {
  Object.defineProperty(window, 'isTauri', { value: true })
  const fixture = { pending: [], hold: false, requests: [] }
  Object.assign(window, { historyFixture: fixture })
  const media = {
    id: 42,
    kind: 'tv',
    title: 'Snapshot title',
    original_title: 'Snapshot title',
    year: '2026',
    overview: '',
    poster: null,
    backdrop: null,
    rating: 8,
  }
  const record = {
    id: 'record-1',
    subscription: {
      id: 'tv:42:1',
      revision: 'one',
      media,
      season: 1,
      start_episode: 1,
      end_episode: 2,
      episode_policy: 'manual',
      completion_policy: 'archive_available',
    },
    progress: { total: 2, acquired: 2, available: 2 },
    basis: 'available',
    completed_at: '2026-10-21T12:00:00Z',
    restored_at: null,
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
        switch (request.type) {
          case 'get_settings':
            return {
              tmdb_url: '',
              prowlarr_url: '',
              qbittorrent_url: '',
              qbittorrent_username: '',
              library_path: '',
              path_mappings: [],
              language: 'en',
              theme: 'light',
              media_server_url: '',
              media_server_kind: 'jellyfin',
            }
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'server_media_counts':
            return {
              totals: { movies: null, shows: null, episodes: null, music: null },
              monthly: { movies: 0, shows: 0, episodes: 0, music: 0 },
              week: [],
            }
          case 'system_activity':
            return { cpu_percent: 0, received_per_second: 0, sent_per_second: 0 }
          case 'secret_status':
            return {}
          case 'subscription_history': {
            const snapshot = JSON.parse(JSON.stringify(request.args.request))
            fixture.requests.push(snapshot)
            if (fixture.hold) await new Promise((resolve) => fixture.pending.push({ resolve, snapshot }))
            return {
              items: [
                {
                  ...record,
                  subscription: { ...record.subscription, media: { ...media, title: snapshot.query || media.title } },
                },
              ],
              page: snapshot.page,
              pages: 2,
              total: 31,
            }
          }
          case 'delete_subscription_history':
            throw { code: 'database', message: 'Fixture failure' }
          default:
            return []
        }
      },
    },
  })

  return fixture
}
