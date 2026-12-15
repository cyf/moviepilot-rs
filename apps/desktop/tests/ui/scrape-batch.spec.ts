import { expect, test } from '@playwright/test'
import type { ScrapeBatch, ScrapeResult } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`review and resume metadata batches without repeating completed files in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeBatchFixture, { language })
    await page.goto('/')
    await navigate(page, c.library)
    const panel = page.getByRole('region', { name: c.batchScrapeTitle, exact: true })
    await panel.locator('summary').first().click()
    await panel.getByRole('button', { name: c.batchScrapeSelectPage, exact: true }).click()
    await panel.getByRole('checkbox', { name: c.scrapeArtwork, exact: true }).uncheck()
    await panel.locator('summary').filter({ hasText: c.scrapeSeries }).click()
    await panel.getByRole('textbox', { name: /^.*批量节目.*C:\/Media\/tv/ }).fill('C:/Media/tv')
    await panel.getByRole('button', { name: c.batchScrapePreview.replace('{count}', '3'), exact: true }).click()
    const dialog = page.getByRole('dialog', { name: c.batchScrapeReview, exact: true })
    await expect(dialog).toBeVisible()
    await expect(dialog.getByRole('checkbox')).toHaveCount(3)
    await expect(dialog.getByRole('checkbox').last()).toBeDisabled()
    const request = await page.evaluate(() =>
      window.batchFixture.calls.find((call) => call.type === 'preview_scrape_batch'),
    )
    expect(request.args.artwork).toBe(false)
    expect(request.args.requests.find((entry) => entry.item_id === 'tv').series_root).toBe('C:/Media/tv')
    await dialog.getByText(c.previewNfo, { exact: true }).first().click()
    await expect(dialog.locator('pre').first()).toContainText('<movie><title>Text &amp; XML</title></movie>')
    await expect(dialog.locator('movie')).toHaveCount(0)
    await expect(dialog.getByText(c.sidecar_preserve, { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: c.batchScrapeConfirm.replace('{count}', '2'), exact: true }).click()
    await expect(dialog.getByRole('status')).toHaveText(c.batchScrapeNeedsReview)
    await expect(dialog.getByText(c.batchScrapeDestinationChanged, { exact: true })).toBeVisible()
    await expect(dialog.getByRole('checkbox').first()).toBeDisabled()
    await expect(dialog.getByRole('button', { name: c.batchScrapeResume, exact: true })).toBeInViewport()
    await dialog.screenshot({ path: `test-results/ui/scrape-batch-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    await panel.getByRole('button', { name: c.batchScrapeReview, exact: true }).click()
    await expect(dialog.getByText(c.batchScrapeLocked, { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: c.batchScrapeResume, exact: true }).click()
    await expect(dialog.getByRole('status')).toHaveText(c.batchScrapeDone)
    const calls = await page.evaluate(() =>
      window.batchFixture.calls.filter((call) => call.type === 'execute_scrape_batch'),
    )
    expect(calls).toHaveLength(2)
    expect(calls[0].args).toEqual(calls[1].args)
    expect(calls[0].args.item_ids.sort()).toEqual(['movie', 'tv'])
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    await expect(panel.getByText(c.batchScrapeHistory, { exact: true })).toBeVisible()
    await panel.getByRole('button', { name: c.batchScrapePreview.replace('{count}', '3'), exact: true }).click()
    await dialog.getByRole('checkbox').first().uncheck()
    await expect(
      dialog.getByRole('button', { name: c.batchScrapeConfirm.replace('{count}', '1'), exact: true }),
    ).toBeEnabled()
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    page.once('dialog', (dialog) => void dialog.accept())
    await panel.getByRole('button', { name: c.batchScrapeDiscard, exact: true }).click()
    await expect(panel.getByText(c.batchScrapeSaved, { exact: true })).toHaveCount(0)
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    batchFixture: ReturnType<typeof initializeBatchFixture>
  }
}

function initializeBatchFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const media = (id: number, kind = 'movie') => ({
    imdb_id: null,
    original_language: null,
    facts: {},
    id,
    kind,
    title: kind === 'movie' ? 'Batch Movie' : '批量节目',
    original_title: '',
    year: '2026',
    overview: '',
    poster: null,
    backdrop: null,
    rating: 8,
  })
  const items = ['movie', 'tv', 'invalid'].map((id, index) => ({
    location: null,
    classification: null,
    id,
    media: media(42 + index, id === 'tv' ? 'tv' : 'movie'),
    path: `C:/Media/${id}/${'Long directory name '.repeat(5)}video.mkv`,
    added_at: '2026-10-24',
    availability: 'present',
    recognition: null,
    checked_at: null,
  }))
  const fixture = {
    items,
    batches: [] as ScrapeBatch[],
    history: [] as ScrapeResult[],
    calls: [] as FixtureCommand[],
    attempts: 0,
  }
  Object.assign(window, { batchFixture: fixture })
  const settings: FixtureSettings = {
    tmdb_url: 'https://api.themoviedb.org/3',
    prowlarr_url: '',
    qbittorrent_url: '',
    qbittorrent_username: '',
    library_path: 'C:/Media',
    path_mappings: [],
    language,
    theme: language === 'en' ? 'light' : 'dark',
    media_server_url: '',
    media_server_kind: 'jellyfin',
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
        const request = copy(payload.command)
        fixture.calls.push(request)
        switch (request.type) {
          case 'get_settings':
            return copy(settings)
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 3, active_jobs: 0, recent_jobs: [] }
          case 'library':
            return copy(items)
          case 'library_inventory':
            return { files: [], last_scan: null }
          case 'scrape_batches':
            return copy(fixture.batches)
          case 'scrape_batch_history':
            return copy(fixture.history)
          case 'preview_scrape_batch': {
            const batch = {
              id: crypto.randomUUID(),
              root: 'C:/Media',
              language,
              created_at: '2026-10-24T00:00:00Z',
              selected_item_ids: null,
              completed_at: null,
              entries: request.args.requests.map((entry) => {
                const item = items.find((item) => item.id === entry.item_id)
                if (!item) throw new Error(`Missing scrape item ${entry.item_id}`)
                return {
                  item_id: item.id,
                  title: item.media.title,
                  source: item.path,
                  result: null,
                  error:
                    item.id === 'invalid'
                      ? { code: 'not_found', message: 'Missing library file', retryable: false }
                      : null,
                  plan:
                    item.id === 'invalid'
                      ? null
                      : {
                          id: `plan-${item.id}`,
                          item_id: item.id,
                          media: item.media,
                          source: item.path,
                          language,
                          created_at: '2026-10-24T00:00:00Z',
                          entries: [
                            {
                              id: 'nfo',
                              path: item.path.replace('.mkv', '.nfo'),
                              kind: item.id === 'tv' ? 'episode_nfo' : 'movie_nfo',
                              disposition: item.id === 'movie' ? 'preserve' : 'create',
                              nfo_text: '<movie><title>Text &amp; XML</title></movie>',
                              image_url: null,
                            },
                          ],
                        },
                }
              }),
            }
            fixture.batches.unshift(batch)
            return copy(batch)
          }
          case 'execute_scrape_batch': {
            fixture.attempts++
            const batch = fixture.batches.find((batch) => batch.id === request.args.batch_id)
            batch.selected_item_ids = [...request.args.item_ids].sort()
            for (const entry of batch.entries.filter((entry) => batch.selected_item_ids.includes(entry.item_id))) {
              if (entry.item_id === 'tv' && fixture.attempts === 1) {
                entry.error = { code: 'collision', message: 'A destination appeared', retryable: false }
                continue
              }
              if (!entry.result)
                entry.result = {
                  id: entry.plan.id,
                  job_id: 'job',
                  item_id: entry.item_id,
                  created: entry.item_id === 'tv' ? [entry.plan.entries[0].path] : [],
                  preserved: entry.item_id === 'movie' ? [entry.plan.entries[0].path] : [],
                  completed_at: '2026-10-24T00:01:00Z',
                }
              entry.error = null
            }
            if (fixture.attempts > 1) {
              batch.completed_at = '2026-10-24T00:02:00Z'
              fixture.history.unshift(batch)
              fixture.batches = fixture.batches.filter((value) => value.id !== batch.id)
            }
            return copy(batch)
          }
          case 'discard_scrape_batch':
            fixture.batches = fixture.batches.filter((batch) => batch.id !== request.args.batch_id)
            return null
          default:
            return []
        }
      },
    },
  })

  return fixture
}
