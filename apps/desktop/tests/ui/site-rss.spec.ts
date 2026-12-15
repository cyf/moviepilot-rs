import { expect, test } from '@playwright/test'
import type { SiteRssPreview } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand, FixtureJob, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`generate and manage a private tracker feed in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeSiteRssFixture, { language })
    await page.goto('/')
    const sites = () => navigate(page, c.sites)
    await sites()
    const card = page.locator('.site-card').filter({ has: page.getByRole('heading', { name: 'Nexus', exact: true }) })
    const generate = card.getByRole('button', { name: c.siteRssGenerate, exact: true })
    await expect(page.getByRole('button', { name: c.siteRssGenerate, exact: true })).toHaveCount(3)
    await expect(
      page
        .locator('.site-card')
        .filter({ has: page.getByRole('heading', { name: 'Paused Nexus', exact: true }) })
        .getByRole('button', { name: c.siteRssGenerate, exact: true }),
    ).toBeDisabled()
    await generate.click()
    const dialog = page.getByRole('dialog', { name: c.siteRssReview.replace('{name}', 'Nexus'), exact: true })
    await expect(dialog).toBeVisible()
    await expect
      .poll(() => page.evaluate(() => window.siteRssFixture.calls.map((call) => call.type)))
      .toContain('site_rss_review')
    const enabled = dialog.getByRole('checkbox', { name: c.siteRssEnabled, exact: true })
    await expect(enabled).not.toBeChecked()
    await expect(dialog.getByText('电影示例.2026.2160p.WEB-DL', { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.siteRssPrivate, { exact: true })).toBeVisible()
    const name = dialog.getByRole('textbox', { name: c.siteRssName, exact: true })
    await name.fill('')
    await expect(dialog.getByRole('button', { name: c.siteRssSave, exact: true })).toBeDisabled()
    await name.fill('Reviewed feed')
    await enabled.check()
    await dialog.getByRole('spinbutton', { name: c.siteRssInterval, exact: true }).fill('30')
    await page.evaluate(() => (window.siteRssFixture.failSave = true))
    await dialog.getByRole('button', { name: c.siteRssSave, exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveText(c.errorSiteRssChanged)
    await dialog.screenshot({ path: `test-results/ui/site-rss-review-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: c.siteRssDiscard, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    await expect
      .poll(() => page.evaluate(() => window.siteRssFixture.calls.filter((r) => r.type === 'discard_site_rss').length))
      .toBe(1)
    await generate.click()
    await expect(name).toHaveValue('Nexus RSS')
    await name.fill('Reviewed feed')
    await enabled.check()
    await dialog.getByRole('spinbutton', { name: c.siteRssInterval, exact: true }).fill('30')
    await dialog.getByRole('button', { name: c.siteRssSave, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    await expect(card.getByRole('status')).toHaveText(c.siteRssSaved.replace('{name}', 'Reviewed feed'))
    const request = await page.evaluate(() =>
      window.siteRssFixture.calls.filter((r) => r.type === 'save_site_rss').at(-1),
    )
    expect(request.args.options).toEqual({ name: 'Reviewed feed', enabled: true, interval_minutes: 30 })
    expect(Object.keys(request.args).sort()).toEqual(['options', 'preview_id'])
    await generate.click()
    await expect(name).toHaveValue('Reviewed feed')
    await expect(enabled).toBeChecked()
    await expect(dialog.getByText(c.siteRssReplacing.replace('{name}', 'Reviewed feed'), { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: c.siteRssDiscard, exact: true }).click()
    await page.evaluate(() => (window.siteRssFixture.mode = 'empty'))
    await generate.click()
    await expect(dialog.getByText(c.siteRssEmpty, { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: c.siteRssDiscard, exact: true }).click()
    await page.evaluate(() => (window.siteRssFixture.mode = 'running'))
    await generate.click()
    await expect(dialog.getByRole('status')).toHaveText(c.siteRssRunning)
    await dialog.getByRole('button', { name: c.cancelJob, exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveText(c.siteRssCancelled)
    await dialog.getByRole('button', { name: c.siteRssDiscard, exact: true }).click()
    await page.reload()
    await navigate(page, c.subscriptions)
    await page.getByRole('tab', { name: c.rssFeeds, exact: true }).click()
    const feed = page
      .getByRole('article')
      .filter({ has: page.getByRole('heading', { name: 'Reviewed feed', exact: true }) })
    await feed.getByRole('button', { name: c.settings, exact: true }).click()
    await expect(page.getByLabel(c.feedUrl, { exact: true })).toHaveValue('')
    await page.getByRole('textbox', { name: c.feedName, exact: true }).fill('Manual name')
    await page.evaluate(() => (window.siteRssFixture.failManual = true))
    await page.getByRole('tabpanel').getByRole('button', { name: c.save, exact: true }).click()
    await expect(page.getByRole('alert')).toHaveText(c.errorRssChanged)
    await page.getByRole('tabpanel').getByRole('button', { name: c.save, exact: true }).click()
    await expect(page.getByRole('heading', { name: 'Manual name', exact: true })).toBeVisible()
    const edit = await page.evaluate(() => window.siteRssFixture.calls.filter((r) => r.type === 'save_rss_feed').at(-1))
    expect(edit.args.url).toBeNull()
    expect(edit.args.feed.id).toBe('generated-feed')
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    siteRssFixture: ReturnType<typeof initializeSiteRssFixture>
  }
}

function initializeSiteRssFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(v: T): T => JSON.parse(JSON.stringify(v))
  const fixture = {
    calls: [] as FixtureCommand[],
    feeds: JSON.parse(sessionStorage.getItem('rss.feeds') ?? '[]'),
    job: null as FixtureJob | null,
    preview: null as SiteRssPreview | null,
    mode: 'ready',
    failSave: false,
    failManual: false,
  }
  Object.assign(window, { siteRssFixture: fixture })
  const persist = () => sessionStorage.setItem('rss.feeds', JSON.stringify(fixture.feeds))
  const sites = ['Nexus', 'Paused Nexus', 'M-Team'].map((name, index) => ({
    config: {
      id: `site-${index}`,
      name,
      url: `https://tracker${index}.example.com`,
      kind: index === 2 ? 'mtorrent' : 'nexus_php',
      enabled: index !== 1,
      priority: 0,
      user_agent: '',
      timeout_seconds: 15,
      max_pages: 1,
      imdb_search_area: null,
    },
    revision: `revision-${index}`,
    credential_saved: true,
    last_checked: null,
    last_error: null,
    last_results: null,
    truncated: false,
  }))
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
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'sites':
            return copy(sites)
          case 'rss_feeds':
            return copy(fixture.feeds)
          case 'start_site_rss': {
            fixture.job = {
              id: crypto.randomUUID(),
              kind: 'site_rss',
              title: 'Nexus',
              state: 'running',
              detail: '',
              localized_detail: null,
              created_at: '2026-10-24T00:00:00Z',
              subscription_search: null,
            }
            fixture.preview = {
              id: fixture.job.id,
              site_id: 'site-0',
              site_revision: 'revision-0',
              site_name: 'Nexus',
              host: 'tracker0.example.com',
              created_at: '2026-10-24T00:00:00Z',
              expires_at: '2026-10-24T00:05:00Z',
              item_count: fixture.mode === 'empty' ? 0 : 2,
              samples: fixture.mode === 'empty' ? [] : ['A.Film.2026.1080p.WEB-DL', '电影示例.2026.2160p.WEB-DL'],
              existing_feed: copy(fixture.feeds[0] ?? null),
            }
            return copy(fixture.job)
          }
          case 'site_rss_review': {
            if (fixture.mode !== 'running' && fixture.job.state === 'running') fixture.job.state = 'completed'
            return {
              job: copy(fixture.job),
              preview: fixture.job.state === 'completed' ? copy(fixture.preview) : null,
            }
          }
          case 'save_site_rss': {
            if (fixture.failSave) {
              fixture.failSave = false
              throw { code: 'site_rss_changed', message: 'Private provider details' }
            }
            const feed = {
              id: fixture.preview.existing_feed?.id ?? 'generated-feed',
              revision: crypto.randomUUID(),
              ...copy(request.args.options),
              last_run: null,
              last_error: null,
            }
            fixture.feeds = [feed]
            persist()
            return {
              preview_id: request.args.preview_id,
              site_id: 'site-0',
              feed: copy(feed),
              completed_at: '2026-10-24T00:01:00Z',
            }
          }
          case 'discard_site_rss':
            fixture.preview = null
            return null
          case 'cancel_job':
            fixture.job.state = 'cancelled'
            fixture.job.localized_detail = { kind: 'error', code: 'cancelled', message: '' }
            return null
          case 'save_rss_feed': {
            if (fixture.failManual) {
              fixture.failManual = false
              throw { code: 'rss_changed', message: 'Old version' }
            }
            fixture.feeds = [{ ...copy(request.args.feed), revision: crypto.randomUUID() }]
            persist()
            return null
          }
          default:
            return []
        }
      },
    },
  })

  return fixture
}
