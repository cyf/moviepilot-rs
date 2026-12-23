import { expect, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import { displayPath } from '@/shared/path'
import type { DownloadTask } from '../../src/shared/api/generated'
import type { CommandArgs, CommandPayload, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

test('ordinary Windows drive paths use forward slashes without rewriting other path types', () => {
  expect(displayPath('D:\\电影/TV\\Season 01')).toBe('D:/电影/TV/Season 01')
  expect(displayPath('\\\\?\\D:\\Media')).toBe('D:/Media')
  for (const path of [
    '\\\\server\\share',
    '\\\\?\\UNC\\server\\share',
    '\\\\.\\pipe\\mpd',
    '/data/a\\b',
    'C:folder\\file',
  ]) {
    expect(displayPath(path)).toBe(path)
  }
})

for (const language of ['en', 'zh-Hans'] as const) {
  test(`download defaults, subscription overrides and submission destinations in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeDirectoryFixture, { language })
    await page.goto('/')
    await navigate(page, c.settingsDownloaders)
    const system = page.getByRole('textbox', { name: c.downloadDefaultDirectory, exact: true })
    await expect(system).toHaveValue('')
    await expect(page.getByText(c.downloadDirectoryProviderDefault, { exact: true })).toBeVisible()
    await system.fill('/system/电影')
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect
      .poll(() => page.evaluate(() => window.directoryFixture.settings.download_directory))
      .toBe('/system/电影')
    await system.fill('relative')
    await page.evaluate(() => {
      window.directoryFixture.failSettings = true
    })
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect(page.getByRole('alert')).toContainText(c.errorDownloadDirectory)
    await expect(system).toHaveValue('relative')
    expect(await page.evaluate(() => window.directoryFixture.settings.download_directory)).toBe('/system/电影')
    await page.evaluate(() => {
      window.directoryFixture.failSettings = false
    })

    await navigate(page, c.subscriptions)
    const card = page.locator('.subscription-card')
    await card.getByRole('button', { name: c.settings, exact: true }).click()
    const dialog = page.getByRole('dialog')
    const override = dialog.getByRole('textbox', { name: c.downloadDirectory, exact: true })
    await expect(override).toHaveValue('')
    await expect(
      dialog.getByText(c.downloadDirectoryInherited.replace('{directory}', '/system/电影'), { exact: true }),
    ).toBeVisible()
    await override.fill('D:\\订阅')
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    await expect(card).toContainText('D:/订阅')
    await card.getByRole('button', { name: c.settings, exact: true }).click()
    await expect(override).toHaveValue('D:/订阅')
    await expect(page.getByRole('status').filter({ hasText: c.settingsSaved })).toHaveCount(0)
    await dialog
      .locator('.download-directory')
      .screenshot({ path: `test-results/ui/download-directory-${language}.png`, animations: 'disabled' })
    await override.fill('')
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    expect(await page.evaluate(() => window.directoryFixture.subscriptions[0].download_directory)).toBeNull()

    await navigate(page, c.search)
    // Search is not tied to metadata; destinations still apply to unassociated releases.
    await page.getByRole('textbox', { name: c.searchResources, exact: true }).fill('A Film')
    await page.locator('.resource-search').getByRole('button', { name: c.searchAction, exact: true }).click()
    await page.getByRole('table').getByRole('button', { name: c.download, exact: true }).click()
    await expect(override).toHaveValue('')
    await expect(
      dialog.getByText(c.downloadDirectoryInherited.replace('{directory}', '/system/电影'), { exact: true }),
    ).toBeVisible()
    await override.fill('/explicit/下载')
    await page.evaluate(() => {
      window.directoryFixture.failSubmit = true
    })
    await dialog.getByRole('button', { name: c.sendDownload, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.errorDownloaderDirectory)
    await expect(override).toHaveValue('/explicit/下载')
    await page.evaluate(() => {
      window.directoryFixture.failSubmit = false
    })
    await dialog.getByRole('button', { name: c.sendDownload, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    const historyRow = page.locator('.download-history-row')
    await expect(historyRow).toContainText(c.downloadRequestedDirectory)
    await expect(historyRow.getByText('/explicit/下载', { exact: true })).toBeVisible()
    const submissions = await page.evaluate(() => window.directoryFixture.submissions)
    expect(submissions).toEqual(
      Array(2).fill({ category_id: null, release_id: 'release', media: null, download_directory: '/explicit/下载' }),
    )
    await navigate(page, c.search)
    await page.getByRole('table').getByRole('button', { name: c.download, exact: true }).click()
    await expect(override).toHaveValue('')
    await dialog.getByRole('button', { name: c.sendDownload, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    await expect(page.locator('.download-history-row').filter({ hasText: '/system/电影' })).toBeVisible()
    await navigate(page, c.settingsDownloaders)
    await expect(system).toHaveValue('relative')
    await system.fill('')
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.directoryFixture.settings.download_directory)).toBeNull()
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    directoryFixture: ReturnType<typeof initializeDirectoryFixture>
  }
}

function initializeDirectoryFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const media = {
    imdb_id: null,
    original_language: null,
    facts: {},
    id: 42,
    kind: 'movie',
    title: 'A Film',
    original_title: 'A Film',
    year: '2026',
    overview: '',
    poster: null,
    backdrop: null,
    rating: 8,
  }
  const state = {
    settings: {
      tmdb_url: '',
      prowlarr_url: '',
      qbittorrent_url: 'http://localhost:8080',
      qbittorrent_username: '',
      library_path: '',
      path_mappings: [],
      language,
      theme: language === 'en' ? 'light' : 'dark',
      media_server_url: '',
      media_server_kind: 'jellyfin',
      download_directory: null,
    } as FixtureSettings,
    subscriptions: [
      {
        downloader_id: null,
        search_imdb: false,
        category_id: null,
        custom_words: [],
        id: 'movie:42',
        revision: 'one',
        media,
        query: 'A Film 2026',
        min_seeders: 0,
        required: '',
        excluded: '',
        text_match_mode: 'terms',
        interval_minutes: null,
        download_directory: null,
        enabled: false,
        last_run: null,
        source: 'search',
        season: null,
        start_episode: 1,
        end_episode: null,
        episode_policy: 'manual',
        completion_policy: 'keep_watching',
        source_policy: { site_ids: null, include_prowlarr: true, allow_partial: true, rss_feed_ids: null },
        quality: {
          rule_groups: [],
          min_resolution: 0,
          max_resolution: 0,
          sources: [],
          allow_upgrades: false,
          upgrade_until: 0,
          full_season_upgrades: false,
        },
      },
    ],
    tasks: [] as DownloadTask[],
    submissions: [] as CommandArgs<'submit'>[],
    failSettings: false,
    failSubmit: false,
  }
  Object.assign(window, { directoryFixture: state })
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
            return copy(state.settings)
          case 'save_settings':
            if (state.failSettings) throw { code: 'download_directory', message: 'Invalid path' }
            state.settings = copy(args.settings)
            return
          case 'secret_status':
            return { qbittorrent_password: true }
          case 'dashboard':
            return { subscriptions: 1, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'subscriptions':
            return copy(state.subscriptions)
          case 'save_subscription':
            state.subscriptions = [copy(args.subscription)]
            return
          case 'release_rule_library':
            return { catalog: { revision: '', rules: [], groups: [] }, builtins: [] }
          case 'search_resources_progressively':
            return {
              releases: [
                {
                  guid: 'release',
                  title: 'A Film 2026 1080p',
                  indexer: 'Fixture',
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
          case 'submit': {
            state.submissions.push(copy(args))
            if (state.failSubmit) throw { code: 'downloader_directory', message: 'Directory unsupported' }
            state.tasks.push({
              id: String(state.tasks.length),
              release_id: args.release_id,
              release_title: 'A Film 2026 1080p',
              media: null,
              state: 'awaiting',
              progress: 0,
              created_at: '2026-10-22T01:00:00Z',
              library_item_ids: [],
              requested_directory: args.download_directory ?? state.settings.download_directory,
            })
            return {
              id: 'job',
              kind: 'download',
              title: 'A Film',
              state: 'completed',
              detail: '',
              created_at: '2026-10-22T01:00:00Z',
            }
          }
          case 'download_history':
            return { tasks: copy(state.tasks), monitor: null }
          default:
            return []
        }
      },
    },
  })

  return state
}
