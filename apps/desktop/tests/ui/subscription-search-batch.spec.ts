import { expect, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type { CommandPayload } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`subscription search batch progress in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const warnings: string[] = []
    page.on('pageerror', (error) => warnings.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) warnings.push(message.text())
    })
    await page.addInitScript(initializeBatchFixture, { language })
    await page.goto('/')
    await navigate(page, c.subscriptions)
    const banner = page.locator('.search-batch')
    await expect(banner).toContainText(c.subscriptionSearchBatch_running)
    await expect(banner).toContainText(language === 'en' ? 'Processed 1 of 3' : '已处理 1 / 3')
    await expect(banner.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '33')
    await page.screenshot({
      path: `test-results/ui/subscription-search-batch-${language}.png`,
      animations: 'disabled',
    })
    await banner.getByRole('button', { name: c.subscriptionSearchBatchCancel, exact: true }).click()
    await expect(banner).toContainText(c.subscriptionSearchBatch_cancelled)
    await expect(banner.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '100')
    expect(await page.evaluate(() => window.batchFixture.cancelled)).toEqual(['batch-1'])
    expect(warnings).toEqual([])
  })
}

declare global {
  interface Window {
    batchFixture: { cancelled: string[] }
  }
}

function initializeBatchFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const state = {
    cancelled: [] as string[],
    settings: {
      tmdb_url: '',
      prowlarr_url: '',
      qbittorrent_url: '',
      qbittorrent_username: '',
      library_path: '',
      path_mappings: [],
      language,
      theme: language === 'en' ? 'light' : 'dark',
      media_server_url: '',
      media_server_kind: 'jellyfin',
      subscription_search_interval_hours: 24,
    },
    batch: {
      id: 'batch-1',
      source: 'batch',
      state: 'running',
      total_count: 3,
      finished_count: 1,
      failed_count: 0,
      cancelled_count: 0,
      skipped_count: 0,
      processed_count: 1,
      cancel_requested: false,
      can_cancel: true,
      created_at: '2026-10-31T01:00:00Z',
      updated_at: '2026-10-31T01:02:00Z',
      started_at: '2026-10-31T01:00:30Z',
      finished_at: null,
      last_error: null,
    },
    subscriptions: [
      {
        id: 'movie:42',
        revision: 'revision-1',
        media: {
          id: 42,
          kind: 'movie',
          title: 'Title 42',
          original_title: 'Title 42',
          year: '2026',
          overview: '',
          poster: null,
          backdrop: null,
          rating: 8,
        },
        query: 'Title 42',
        min_seeders: 0,
        required: '',
        excluded: '',
        text_match_mode: 'terms',
        interval_minutes: null,
        enabled: true,
        last_run: null,
        source: 'search',
        source_policy: { site_ids: null, include_prowlarr: true, allow_partial: true, rss_feed_ids: null },
        season: null,
        start_episode: 1,
        end_episode: null,
        episode_policy: 'manual',
        completion_policy: 'keep_watching',
        quality: {
          min_resolution: 0,
          max_resolution: 0,
          sources: [],
          allow_upgrades: false,
          upgrade_until: 0,
          rule_groups: [],
        },
      },
    ],
  }
  Object.assign(window, { batchFixture: state })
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
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 1, library_items: 0, active_jobs: 1, recent_jobs: [] }
          case 'subscriptions':
            return structuredClone(state.subscriptions)
          case 'jobs':
            return []
          case 'release_rule_library':
            return { catalog: { revision: '', rules: [], groups: [] }, builtins: [] }
          case 'subscription_search_batches':
            return [structuredClone(state.batch)]
          case 'cancel_subscription_search_batch':
            state.cancelled.push(args.id)
            state.batch = {
              ...state.batch,
              state: 'cancelled',
              processed_count: 3,
              cancelled_count: 3,
              cancel_requested: true,
              can_cancel: false,
              finished_at: '2026-10-31T01:03:00Z',
              updated_at: new Date().toISOString(),
            }
            return structuredClone(state.batch)
          default:
            return []
        }
      },
    },
  })
  return state
}
