import { expect, test } from '@playwright/test'
import type { ResourceQuery, Site } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`IMDb manual search and NexusPHP configuration persist in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeImdbFixture, { language })
    await page.goto('/')
    await navigate(page, c.search)
    const mode = page.getByRole('combobox', { name: c.resourceQueryType, exact: true })
    const query = page.getByRole('textbox', { name: c.searchResources, exact: true })
    await mode.selectOption('movie')
    await query.fill('tt0000042')
    await page.getByRole('button', { name: c.searchAction, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.imdbFixture.queries.length)).toBe(1)
    await mode.selectOption('tv')
    await page.getByRole('button', { name: c.searchAction, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.imdbFixture.queries.length)).toBe(2)
    expect(await page.evaluate(() => window.imdbFixture.queries)).toMatchObject([
      { type: 'search_resources_progressively', query: { type: 'imdb', id: 'tt0000042', kind: 'movie' } },
      { type: 'search_resources_progressively', query: { type: 'imdb', id: 'tt0000042', kind: 'tv' } },
    ])
    await query.fill('tt42')
    await page.getByRole('button', { name: c.searchAction, exact: true }).click()
    expect(await query.evaluate((element: HTMLInputElement) => element.validity.patternMismatch)).toBe(true)
    expect(await page.evaluate(() => window.imdbFixture.queries.length)).toBe(2)
    await query.fill('tt0000042')
    await page.evaluate(() => {
      window.imdbFixture.fail = true
    })
    await page.getByRole('button', { name: c.searchAction, exact: true }).click()
    await expect(page.getByRole('alert')).toContainText(c.errorResourceQuery)
    await page.evaluate(() => {
      window.imdbFixture.fail = false
    })
    await mode.selectOption('text')
    await query.fill('原片名 & Title')
    await page.getByRole('button', { name: c.searchAction, exact: true }).click()
    await expect
      .poll(() => page.evaluate(() => window.imdbFixture.queries.at(-1)))
      .toMatchObject({ type: 'search_resources_progressively', query: { type: 'text', query: '原片名 & Title' } })
    for (const [option, kind] of [
      [c.resourceQueryMovieKeywords, 'movie'],
      [c.resourceQueryTvKeywords, 'tv'],
    ] as const) {
      await mode.selectOption({ label: option })
      await page.getByRole('button', { name: c.searchAction, exact: true }).click()
      await expect
        .poll(() => page.evaluate(() => window.imdbFixture.queries.at(-1)))
        .toMatchObject({
          type: 'search_resources_progressively',
          query: { type: 'categorized', query: '原片名 & Title', kind },
        })
    }
    await expect(page.getByRole('alert')).toContainText(c.errorSiteSearchCategory)
    await page.screenshot({ path: `test-results/ui/category-search-${language}.png`, animations: 'disabled' })
    await navigate(page, c.sites)
    await page.getByRole('button', { name: c.siteAdd, exact: true }).click()
    const dialog = page.getByRole('dialog')
    await dialog.getByRole('textbox', { name: c.siteName, exact: true }).fill('IMDb tracker')
    await dialog.getByRole('textbox', { name: c.serviceUrl, exact: true }).fill('https://tracker.example')
    const area = dialog.getByRole('spinbutton', { name: c.siteImdbSearchArea, exact: false })
    await area.fill('4')
    await dialog.getByRole('button', { name: c.save, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    expect(await page.evaluate(() => window.imdbFixture.site?.config.imdb_search_area)).toBe(4)
    await page.getByRole('button', { name: c.siteEdit.replace('{name}', 'IMDb tracker'), exact: true }).click()
    await expect(area).toHaveValue('4')
    await dialog.screenshot({ path: `test-results/ui/imdb-search-${language}.png`, animations: 'disabled' })
    await area.fill('')
    await dialog.getByRole('button', { name: c.save, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    expect(await page.evaluate(() => window.imdbFixture.site.config.imdb_search_area)).toBeNull()
    await navigate(page, c.search)
    await page.getByText(c.resourceSources, { exact: true }).click()
    await page.getByRole('checkbox', { name: c.resourceAllSources, exact: true }).uncheck()
    const prowlarr = page.getByRole('checkbox', { name: 'Prowlarr', exact: true })
    await prowlarr.uncheck()
    await expect(page.getByRole('button', { name: c.searchAction, exact: true })).toBeDisabled()
    await page.getByRole('checkbox', { name: 'IMDb tracker', exact: true }).check()
    await mode.selectOption({ label: c.resourceQueryMovieKeywords })
    await page.getByRole('button', { name: c.searchAction, exact: true }).click()
    await expect
      .poll(() => page.evaluate(() => window.imdbFixture.queries.at(-1)))
      .toMatchObject({
        type: 'search_resources_progressively',
        query: { type: 'categorized', query: '原片名 & Title', kind: 'movie' },
        site_ids: ['site'],
        include_prowlarr: false,
      })
    await page.screenshot({ path: `test-results/ui/search-sources-${language}.png`, animations: 'disabled' })
    await page.getByRole('checkbox', { name: 'IMDb tracker', exact: true }).uncheck()
    await prowlarr.check()
    await page.getByRole('button', { name: c.searchAction, exact: true }).click()
    await expect
      .poll(() => page.evaluate(() => window.imdbFixture.queries.at(-1)))
      .toMatchObject({
        site_ids: [],
        include_prowlarr: true,
      })
    await page.getByRole('checkbox', { name: 'IMDb tracker', exact: true }).check()
    await page.getByRole('checkbox', { name: c.resourceOnePage, exact: true }).check()
    await page.getByRole('button', { name: c.searchAction, exact: true }).click()
    const more = page.getByRole('button', { name: c.resourceLoadMore, exact: true })
    await expect(more).toBeVisible()
    await page.screenshot({ path: `test-results/ui/search-paging-${language}.png`, animations: 'disabled' })
    await query.fill('Unsubmitted edit')
    await more.click()
    await expect
      .poll(() => page.evaluate(() => window.imdbFixture.queries.at(-1)))
      .toMatchObject({
        query: { type: 'categorized', query: '原片名 & Title', kind: 'movie' },
        page: 1,
        site_ids: ['site'],
        include_prowlarr: false,
      })
    await expect(more).not.toBeVisible()
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    imdbFixture: ReturnType<typeof initializeImdbFixture>
  }
}

function initializeImdbFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const state = {
    queries: [] as Array<{ type: string; query: string | ResourceQuery }>,
    site: null as Site | null,
    fail: false,
  }
  Object.assign(window, { imdbFixture: state })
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
              prowlarr_url: 'https://prowlarr.example',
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
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'search_resources_progressively':
          case 'search_resources_with_query':
            state.queries.push(structuredClone({ type, ...args }))
            if (state.fail) throw { code: 'resource_query', message: 'Raw provider message' }
            if (typeof args.page === 'number') {
              return {
                releases: [],
                failures: [],
                searched: 1,
                truncated: [],
                next_site_ids: args.page === 0 ? ['site'] : [],
              }
            }
            if (args.query?.type === 'categorized')
              return {
                releases: [],
                failures: [{ site_id: 'site', name: 'IMDb tracker', code: 'site_search_category', retryable: false }],
                searched: 1,
                truncated: [],
              }
            return { releases: [], failures: [], searched: 1, truncated: [] }
          case 'sites':
            return state.site ? [state.site] : []
          case 'save_site':
            state.site = {
              config: { ...args.config, id: 'site', enabled: true },
              revision: 'one',
              credential_saved: false,
              last_checked: null,
              last_results: null,
              last_error: null,
              truncated: false,
            }
            return state.site
          default:
            return []
        }
      },
    },
  })

  return state
}
