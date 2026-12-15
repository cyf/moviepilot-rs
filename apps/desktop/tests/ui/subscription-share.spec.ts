import { expect, test } from '@playwright/test'
import { DEFAULT_WORKFLOW_SUBSCRIPTION, type Subscription } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`review portable watch lists, preserve duplicates and import paused in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    const subscription: Subscription = {
      ...structuredClone(DEFAULT_WORKFLOW_SUBSCRIPTION),
      id: 'tv:42:1',
      revision: 'original-revision',
      query: 'A Show 2026',
      season: 1,
      last_run: null,
      media: {
        id: 42,
        kind: 'tv',
        title: 'A Show 影视',
        original_title: 'A Show',
        year: '2026',
        overview: '',
        poster: null,
        backdrop: null,
        rating: 8,
        imdb_id: null,
        original_language: null,
        facts: {
          countries: null,
          genre_keys: null,
          genre_names: null,
          adult: null,
          runtime: null,
          content_rating: null,
          companies: null,
          networks: null,
        },
      },
    }
    const share = JSON.stringify({ version: 1, subscriptions: [{ title: 'Second season 第二季', season: 2 }] })
    await page.addInitScript(
      ({ language, subscription, share }) => {
        Object.defineProperty(window, 'isTauri', { value: true })
        const state = {
          subscriptions: JSON.parse(sessionStorage.getItem('share.subscriptions') ?? 'null') ?? [subscription],
          fail: false,
          imports: [] as string[],
          previews: [] as string[],
        }
        Object.defineProperty(window, 'subscriptionShareFixture', { value: state })
        Object.defineProperty(window, '__TAURI_INTERNALS__', {
          value: {
            transformCallback: () => 1,
            invoke: async (command: string, payload: { command: { type: string; args?: { payload: string } } }) => {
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
                  }
                case 'secret_status':
                  return {}
                case 'dashboard':
                  return {
                    subscriptions: state.subscriptions.length,
                    library_items: 0,
                    active_jobs: 0,
                    recent_jobs: [],
                  }
                case 'subscriptions':
                  return structuredClone(state.subscriptions)
                case 'export_subscriptions':
                  return share
                case 'preview_subscription_import': {
                  const payload = args?.payload
                  if (payload === undefined) throw new Error('Missing subscription import payload')
                  state.previews.push(payload)
                  if (payload === 'invalid') throw { code: 'subscription_share', message: 'PRIVATE IMPORT CONTENT' }
                  return {
                    new_count: 1,
                    duplicate_count: 1,
                    entries: [
                      { subscription: { ...subscription, enabled: false }, duplicate: true },
                      {
                        subscription: {
                          ...subscription,
                          id: 'tv:42:2',
                          season: 2,
                          enabled: false,
                          query: 'Second season 第二季',
                        },
                        duplicate: false,
                      },
                    ],
                  }
                }
                case 'import_subscriptions': {
                  const payload = args?.payload
                  if (payload === undefined) throw new Error('Missing subscription import payload')
                  state.imports.push(payload)
                  if (state.fail) throw { code: 'database', message: 'PRIVATE DB CONTENT' }
                  state.subscriptions.push({
                    ...subscription,
                    id: 'tv:42:2',
                    revision: 'new-revision',
                    season: 2,
                    enabled: false,
                    query: 'Second season 第二季',
                  })
                  sessionStorage.setItem('share.subscriptions', JSON.stringify(state.subscriptions))
                  return { imported: 1, skipped: 1, total: 2 }
                }
                default:
                  return []
              }
            },
          },
        })
      },
      { language, subscription, share },
    )
    await page.goto('/')
    await navigate(page, c.subscriptions)
    const transfer = page.locator('.subscription-transfer')
    await transfer.locator('summary').first().click()
    await transfer.getByRole('button', { name: c.subscriptionExport, exact: true }).click()
    await expect(transfer.getByRole('textbox', { name: c.subscriptionExportData, exact: true })).toHaveValue(share)
    const download = page.waitForEvent('download')
    await transfer.getByRole('button', { name: c.subscriptionDownloadShare, exact: true }).click()
    expect((await download).suggestedFilename()).toBe('moviepilot-subscriptions.json')
    const input = transfer.getByRole('textbox', { name: c.subscriptionImportData, exact: true })
    await input.fill('invalid')
    await transfer.getByRole('button', { name: c.subscriptionReviewImport, exact: true }).click()
    await expect(transfer.getByRole('alert')).toHaveText(c.errorSubscriptionShare)
    await expect(transfer).not.toContainText('PRIVATE IMPORT CONTENT')
    await transfer
      .getByLabel(c.subscriptionChooseShare, { exact: true })
      .setInputFiles({ name: 'watchlist.json', mimeType: 'application/json', buffer: Buffer.from(share) })
    await expect(input).toHaveValue(share)
    await transfer.getByRole('button', { name: c.subscriptionReviewImport, exact: true }).click()
    const review = transfer.getByRole('region', { name: c.subscriptionImportReview, exact: true })
    await expect(review).toContainText(c.subscriptionImportCounts.replace('{count}', '1').replace('{duplicates}', '1'))
    await expect(review.getByText(c.subscriptionShareDuplicate, { exact: true })).toBeVisible()
    await expect(review.getByText(c.subscriptionShareNew, { exact: true })).toBeVisible()
    await expect(review.getByText(c.subscriptionImportPaused, { exact: true })).toBeVisible()
    await input.fill(`${share} `)
    await expect(review).toHaveCount(0)
    await expect(transfer.getByRole('button', { name: c.subscriptionConfirmImport, exact: true })).toHaveCount(0)
    await transfer.getByRole('button', { name: c.subscriptionReviewImport, exact: true }).click()
    await page.evaluate(() => {
      ;(window as unknown as { subscriptionShareFixture: { fail: boolean } }).subscriptionShareFixture.fail = true
    })
    await transfer.getByRole('button', { name: c.subscriptionConfirmImport, exact: true }).click()
    await expect(transfer.getByRole('alert')).toHaveText(c.errorDatabase)
    await expect(review).toBeVisible()
    await page.evaluate(() => {
      ;(window as unknown as { subscriptionShareFixture: { fail: boolean } }).subscriptionShareFixture.fail = false
    })
    await transfer.getByRole('button', { name: c.subscriptionConfirmImport, exact: true }).click()
    await expect(transfer.getByRole('status')).toHaveText(
      c.subscriptionImportDone.replace('{count}', '1').replace('{duplicates}', '1'),
    )
    await expect(page.locator('.subscription-card')).toHaveCount(2)
    await expect(page.locator('.subscription-card').last()).toContainText(c.disabled)
    expect(
      await page.evaluate(
        () =>
          (window as unknown as { subscriptionShareFixture: { imports: string[] } }).subscriptionShareFixture.imports,
      ),
    ).toEqual([`${share} `, `${share} `])
    await transfer.screenshot({ path: `test-results/ui/subscription-share-${language}.png`, animations: 'disabled' })
    await page.reload()
    await navigate(page, c.subscriptions)
    await expect(page.locator('.subscription-card')).toHaveCount(2)
    expect(errors).toEqual([])
  })
}
