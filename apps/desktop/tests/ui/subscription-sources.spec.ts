import { expect, test } from '@playwright/test'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`subscription search and feed selections persist in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.addInitScript(initializeSourceFixture, { language })
    await page.goto('/')
    await navigate(page, c.discover)
    await page.getByRole('button', { name: /A Film/ }).click()
    await page.getByRole('dialog').getByRole('button', { name: c.subscribe, exact: true }).click()
    const dialog = page.getByRole('dialog')
    await dialog.screenshot({
      path: `test-results/ui/subscription-editor-${language}.png`,
      animations: 'disabled',
    })
    await dialog.getByRole('combobox', { name: c.subscriptionSource, exact: true }).selectOption('both')
    await dialog.getByRole('checkbox', { name: c.searchPreferImdb, exact: true }).check()
    await dialog.getByRole('checkbox', { name: c.subscriptionAllSites, exact: true }).uncheck()
    await dialog.getByRole('checkbox', { name: c.subscriptionProwlarr, exact: true }).uncheck()
    await expect(dialog.getByRole('alert')).toContainText(c.errorSubscriptionSources)
    await dialog.getByRole('checkbox', { name: 'Tracker A', exact: true }).check()
    await dialog.getByRole('checkbox', { name: c.subscriptionPartial, exact: true }).uncheck()
    await dialog.getByRole('checkbox', { name: c.subscriptionAllFeeds, exact: true }).uncheck()
    await dialog.getByRole('checkbox', { name: 'Feed A', exact: true }).check()
    await expect(dialog.getByRole('alert')).toHaveCount(0)
    await page.screenshot({ path: `test-results/ui/subscription-sources-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    const policy = { site_ids: ['site-a'], include_prowlarr: false, allow_partial: false, rss_feed_ids: ['feed-a'] }
    expect(await page.evaluate(() => window.subscriptionSourceFixture.saved.search_imdb)).toBe(true)
    expect(await page.evaluate(() => window.subscriptionSourceFixture.saved.source_policy)).toEqual(policy)
    await page.getByRole('tabpanel').getByRole('button', { name: c.settings, exact: true }).click()
    await expect(dialog.getByRole('checkbox', { name: c.searchPreferImdb, exact: true })).toBeChecked()
    await expect(dialog.getByRole('checkbox', { name: 'Tracker A', exact: true })).toBeChecked()
    await expect(dialog.getByRole('checkbox', { name: 'Feed A', exact: true })).toBeChecked()
    await expect(dialog.getByRole('checkbox', { name: c.subscriptionAllSites, exact: true })).not.toBeChecked()
    await expect(dialog.getByRole('checkbox', { name: c.subscriptionPartial, exact: true })).not.toBeChecked()
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    await page.evaluate(() => {
      window.subscriptionSourceFixture.missing = true
      window.subscriptionSourceFixture.fail = true
    })
    await page.getByRole('tabpanel').getByRole('button', { name: c.settings, exact: true }).click()
    await expect(dialog.getByRole('alert')).toBeVisible()
    await expect(
      dialog.getByRole('checkbox', { name: c.subscriptionSourceUnavailable.replace('{id}', 'site-a'), exact: false }),
    ).toBeChecked()
    await page.evaluate(() => {
      window.subscriptionSourceFixture.fail = false
    })
    await dialog.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveCount(0)
    await expect(
      dialog.getByRole('checkbox', { name: c.subscriptionSourceUnavailable.replace('{id}', 'site-a'), exact: false }),
    ).toBeChecked()
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    expect(await page.evaluate(() => window.subscriptionSourceFixture.saved.search_imdb)).toBe(true)
    expect(await page.evaluate(() => window.subscriptionSourceFixture.saved.source_policy)).toEqual(policy)
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    subscriptionSourceFixture: ReturnType<typeof initializeSourceFixture>
  }
}

function initializeSourceFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const media = {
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
  const state = { subscriptions: [], saved: null, missing: false, fail: false }
  Object.assign(window, { subscriptionSourceFixture: state })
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
              language,
              theme: language === 'en' ? 'light' : 'dark',
              media_server_url: '',
              media_server_kind: 'jellyfin',
            }
          case 'secret_status':
            return { tmdb_token: true }
          case 'dashboard':
            return {
              subscriptions: state.subscriptions.length,
              library_items: 0,
              active_jobs: 0,
              recent_jobs: [],
            }
          case 'browse':
            return { items: [media], page: 1, total_pages: 1, total_results: 1 }
          case 'media_details':
            return {
              media,
              release_date: '2026-01-01',
              genres: [],
              studios: [],
              countries: [],
              directors: [],
              writers: [],
              cast: [],
              seasons: [],
            }
          case 'subscriptions':
            return copy(state.subscriptions)
          case 'save_subscription':
            state.saved = copy(args.subscription)
            state.subscriptions = [{ ...state.saved, id: 'movie:42', revision: 'fixture-revision' }]
            return
          case 'sites':
            await new Promise((resolve) => setTimeout(resolve, 100))
            if (state.fail) throw { code: 'connection', message: 'Connection failed' }
            return state.missing
              ? []
              : [
                  { config: { id: 'site-a', name: 'Tracker A', enabled: true } },
                  { config: { id: 'site-b', name: 'Tracker B', enabled: false } },
                ]
          case 'rss_feeds':
            return [
              {
                id: 'feed-a',
                name: 'Feed A',
                enabled: true,
                revision: '1',
                interval_minutes: 15,
                last_run: null,
                last_error: null,
              },
              {
                id: 'feed-b',
                name: 'Feed B',
                enabled: true,
                revision: '1',
                interval_minutes: 15,
                last_run: null,
                last_error: null,
              },
            ]
          default:
            return []
        }
      },
    },
  })

  return state
}
