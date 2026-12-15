import { expect, test } from '@playwright/test'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`advanced discovery and workflow filters retain applied requests in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeCatalogFilters, { language })
    await page.goto('/')
    await navigate(page, c.discover)
    await page.getByRole('combobox', { name: c.browseCategory, exact: true }).selectOption('filtered')
    await page.getByRole('listbox', { name: c.browseGenres, exact: true }).selectOption(['18', '28'])
    await page.getByRole('combobox', { name: c.browseSort, exact: true }).selectOption('rating_ascending')
    const advanced = page.locator('.catalog-advanced')
    await advanced.locator('summary').click()
    await expect(
      advanced.getByRole('combobox', { name: c.catalogLanguage, exact: true }).locator('option[value=zh]'),
    ).toHaveCount(1)
    await expect(advanced.getByRole('listbox', { name: c.catalogWatchProviders, exact: true })).toBeDisabled()
    await advanced.getByRole('combobox', { name: c.catalogLanguage, exact: true }).selectOption('zh')
    await advanced.getByRole('combobox', { name: c.catalogCountry, exact: true }).selectOption('CN')
    await advanced.getByRole('spinbutton', { name: c.catalogMinRating, exact: true }).fill('7.5')
    await advanced.getByRole('spinbutton', { name: c.catalogMinVotes, exact: true }).fill('0')
    await advanced.getByLabel(c.catalogReleaseFrom, { exact: true }).fill('2024-02-29')
    await advanced.getByLabel(c.catalogReleaseTo, { exact: true }).fill('2026-12-31')
    await advanced.getByRole('combobox', { name: c.catalogGenreMatch, exact: true }).selectOption('any')
    await advanced.getByRole('textbox', { name: c.catalogKeywordQuery, exact: true }).fill('time')
    await advanced.getByRole('button', { name: c.catalogFindKeywords, exact: true }).click()
    await advanced.getByRole('checkbox', { name: 'time travel', exact: true }).check()
    await advanced.getByRole('textbox', { name: c.catalogKeywordQuery, exact: true }).fill('unapplied keyword query')
    await advanced.getByRole('button', { name: c.nextPage, exact: true }).click()
    await advanced.getByRole('checkbox', { name: 'space', exact: true }).check()
    expect(
      await page.evaluate(
        () => window.catalogFilters.calls.filter((value) => value.type === 'catalog_keywords').at(-1).args,
      ),
    ).toEqual({ query: 'time', page: 2 })
    await advanced.getByRole('combobox', { name: c.catalogKeywordMatch, exact: true }).selectOption('any')
    const region = advanced.getByRole('combobox', { name: c.catalogWatchRegion, exact: true })
    const providers = advanced.getByRole('listbox', { name: c.catalogWatchProviders, exact: true })
    await region.selectOption('CN')
    await expect(providers).toBeEnabled()
    await providers.selectOption('100')
    await page.evaluate(() => (window.catalogFilters.holdRegion = 'US'))
    await region.selectOption('US')
    await expect.poll(() => page.evaluate(() => typeof window.catalogFilters.releaseOptions)).toBe('function')
    await region.selectOption('JP')
    await expect(providers.locator('option[value="300"]')).toHaveCount(1)
    await page.evaluate(() => window.catalogFilters.releaseOptions?.())
    await expect(providers.locator('option[value="8"]')).toHaveCount(0)
    await expect(providers).toHaveValues([])
    await page.evaluate(() => (window.catalogFilters.failOptions = true))
    await region.selectOption('CN')
    await expect(advanced.getByRole('alert')).toContainText(c.errorAuthentication)
    await expect(providers).toBeDisabled()
    await advanced.getByRole('button', { name: c.catalogChoicesRetry, exact: true }).click()
    await expect(providers).toBeEnabled()
    await providers.selectOption(['100', '101'])
    await page.getByRole('button', { name: c.applyBrowse, exact: true }).click()
    await expect(
      page.getByText(c.browsePage.replace('{page}', '1').replace('{pages}', '2'), { exact: true }),
    ).toBeVisible()
    const last = () =>
      page.evaluate(() => window.catalogFilters.calls.filter((value) => value.type === 'browse').at(-1).args.request)
    expect(await last()).toMatchObject({
      source: 'filtered',
      genre_ids: [18, 28],
      sort: 'rating_ascending',
      filters: {
        original_language: 'zh',
        origin_country: 'CN',
        min_rating: 7.5,
        min_votes: 0,
        release_from: '2024-02-29',
        release_to: '2026-12-31',
        genre_match: 'any',
        keyword_ids: [12, 34],
        keyword_match: 'any',
        watch_provider_ids: [100, 101],
        watch_region: 'CN',
      },
    })
    await advanced.getByRole('spinbutton', { name: c.catalogMinRating, exact: true }).fill('8')
    await page.locator('.library-pagination').last().getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect.poll(async () => (await last()).page).toBe(2)
    expect((await last()).filters.min_rating).toBe(7.5)
    await page.evaluate(() => (window.catalogFilters.failBrowse = true))
    await page.getByRole('button', { name: c.applyBrowse, exact: true }).click()
    await expect(page.locator('.error-banner')).toContainText(c.errorBrowseFilters)
    await expect(page.getByRole('button', { name: /Film 2/ })).toBeVisible()
    await page.locator('.error-banner').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect.poll(async () => (await last()).filters.min_rating).toBe(8)
    await advanced.screenshot({ path: `test-results/ui/catalog-filters-${language}.png`, animations: 'disabled' })
    await page.screenshot({
      path: `test-results/ui/catalog-discovery-${language}.png`,
      fullPage: true,
      animations: 'disabled',
    })
    await advanced.getByRole('button', { name: c.catalogReset, exact: true }).click()
    await expect(advanced.getByRole('spinbutton', { name: c.catalogMinRating, exact: true })).toHaveValue('')
    await expect(providers).toBeDisabled()
    await page.getByRole('button', { name: c.tv, exact: true }).click()
    await expect.poll(async () => (await last()).source).toBe('trending')
    expect((await last()).filters).toBeNull()
    await navigate(page, c.workflows)
    await page.getByRole('button', { name: c.newWorkflow, exact: true }).click()
    const editor = page.getByRole('dialog', { name: c.newWorkflow, exact: true })
    await editor.getByRole('textbox', { name: c.workflowName, exact: true }).fill('Filtered catalog')
    await editor.getByRole('button', { name: c.workflowAddAction, exact: true }).click()
    await editor.getByRole('combobox', { name: c.workflowAction, exact: true }).selectOption('fetch_media')
    await editor.getByRole('combobox', { name: c.browseCategory, exact: true }).selectOption('filtered')
    const workflowFilters = editor.locator('.catalog-advanced')
    await workflowFilters.locator('summary').click()
    await workflowFilters.getByRole('spinbutton', { name: c.catalogMinRating, exact: true }).fill('6.5')
    await workflowFilters.getByRole('combobox', { name: c.catalogLanguage, exact: true }).selectOption('zh')
    await editor.getByRole('combobox', { name: c.browseSort, exact: true }).selectOption('popularity_ascending')
    await editor.getByRole('button', { name: c.workflowSave, exact: true }).click()
    await expect(editor).not.toBeVisible()
    expect(await page.evaluate(() => window.catalogFilters.workflows[0].nodes[0].action.request)).toMatchObject({
      source: 'filtered',
      sort: 'popularity_ascending',
      filters: { min_rating: 6.5, original_language: 'zh' },
    })
    await page.reload()
    await navigate(page, c.workflows)
    await page.getByRole('button', { name: c.workflowEdit, exact: true }).click()
    const restored = page.getByRole('dialog', { name: c.workflowEdit, exact: true })
    await restored.locator('.catalog-advanced summary').click()
    await expect(restored.getByRole('spinbutton', { name: c.catalogMinRating, exact: true })).toHaveValue('6.5')
    await expect(restored.getByRole('combobox', { name: c.catalogLanguage, exact: true })).toHaveValue('zh')
    await restored.getByRole('combobox', { name: c.browseCategory, exact: true }).selectOption('search')
    await restored.getByRole('textbox', { name: c.query, exact: true }).fill('Film')
    await restored.getByRole('button', { name: c.workflowSave, exact: true }).click()
    expect(await page.evaluate(() => window.catalogFilters.workflows[0].nodes[0].action.request.filters)).toBeNull()
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    catalogFilters: ReturnType<typeof initializeCatalogFilters>
  }
}

function initializeCatalogFilters({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const fixture = {
    calls: [] as FixtureCommand[],
    failOptions: false,
    failBrowse: false,
    holdRegion: '',
    releaseOptions: null as (() => void) | null,
    workflows: JSON.parse(sessionStorage.getItem('catalog.workflows') ?? '[]'),
  }
  Object.assign(window, { catalogFilters: fixture })
  const settings: FixtureSettings = {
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
            return { tmdb_token: true }
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'genres':
            return [
              { id: 18, name: 'Drama' },
              { id: 28, name: 'Action' },
            ]
          case 'catalog_options': {
            if (fixture.failOptions) {
              fixture.failOptions = false
              throw { code: 'authentication', message: 'Private failure' }
            }
            if (request.args.region && fixture.holdRegion === request.args.region)
              await new Promise<void>((resolve) => {
                fixture.releaseOptions = resolve
              })
            return {
              languages: [
                { code: 'en', name: 'English', native_name: 'English' },
                { code: 'zh', name: 'Chinese', native_name: '中文' },
              ],
              countries: [
                { code: 'CN', name: 'China', native_name: '中国' },
                { code: 'US', name: 'United States', native_name: 'United States' },
                { code: 'JP', name: 'Japan', native_name: '日本' },
              ],
              watch_providers:
                request.args.region === 'JP'
                  ? [{ id: 300, name: 'Japan provider' }]
                  : request.args.region === 'US'
                    ? [
                        { id: 8, name: 'Netflix' },
                        { id: 9, name: 'Prime' },
                      ]
                    : [
                        { id: 100, name: 'Local provider' },
                        { id: 101, name: 'Second provider' },
                      ],
            }
          }
          case 'catalog_keywords':
            return {
              items: [
                {
                  id: request.args.page === 1 ? 12 : 34,
                  name: request.args.page === 1 ? 'time travel' : 'space',
                },
              ],
              page: request.args.page,
              total_pages: 2,
              total_results: 2,
            }
          case 'browse': {
            if (fixture.failBrowse) {
              fixture.failBrowse = false
              throw { code: 'browse_filters', message: 'Private provider details' }
            }
            return {
              items: [
                {
                  imdb_id: null,
                  original_language: null,
                  facts: {},
                  id: request.args.request.page,
                  kind: request.args.request.kind,
                  title: `Film ${request.args.request.page}`,
                  original_title: 'Film',
                  year: '2026',
                  overview: 'Sample',
                  poster: null,
                  backdrop: null,
                  rating: 8,
                },
              ],
              page: request.args.request.page,
              total_pages: 2,
              total_results: 21,
            }
          }
          case 'workflows':
            return copy(fixture.workflows)
          case 'workflow_runtime':
            return []
          case 'workflow_runs':
            return { items: [], page: 1, total: 0 }
          case 'save_workflow': {
            const workflow = {
              ...copy(request.args.workflow),
              id: request.args.workflow.id || crypto.randomUUID(),
              revision: 1,
            }
            fixture.workflows = [workflow]
            sessionStorage.setItem('catalog.workflows', JSON.stringify(fixture.workflows))
            return copy(workflow)
          }
          default:
            return []
        }
      },
    },
  })

  return fixture
}
