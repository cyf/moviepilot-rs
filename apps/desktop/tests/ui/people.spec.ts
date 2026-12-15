import { expect, test } from '@playwright/test'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand, FixtureSubscription } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`people search, filmography and title actions in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializePeopleFixture, language)
    await page.goto('/')
    await navigate(page, c.discover)
    await page.getByRole('button', { name: c.people, exact: true }).click()
    const searchRegion = page.getByRole('region', { name: c.personSearch, exact: true })
    const query = searchRegion.getByRole('textbox', { name: c.personQuery, exact: true })
    const search = searchRegion.getByRole('button', { name: c.searchPeople, exact: true })
    const popular = searchRegion.getByRole('button', { name: c.browsePopularPeople, exact: true })
    await expect(search).toBeDisabled()
    await popular.click()
    await expect(searchRegion.getByRole('heading', { name: c.popularPeople, exact: true })).toBeVisible()
    expect(
      await page.evaluate(() => window.peopleFixture.calls.filter((v) => v.type === 'search_people').at(-1).args),
    ).toEqual({ query: '', page: 1 })
    await query.fill('演员 & Person')
    await search.click()
    await expect(searchRegion.getByRole('heading', { name: 'Person 7', exact: true })).toBeVisible()
    await expect(
      searchRegion.getByText(c.personKnownFor.replace('{titles}', 'Film 42 · Show 101'), { exact: true }),
    ).toBeVisible()
    await query.fill('unapplied')
    await searchRegion.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(searchRegion.getByRole('heading', { name: 'Person 8', exact: true })).toBeVisible()
    expect(
      await page.evaluate(() => window.peopleFixture.calls.filter((v) => v.type === 'search_people').at(-1).args),
    ).toEqual({ query: '演员 & Person', page: 2 })
    await page.screenshot({ path: `test-results/ui/people-search-${language}.png`, animations: 'disabled' })
    await page.evaluate(() => {
      window.peopleFixture.failDetails = true
    })
    await searchRegion.getByRole('button', { name: /Person 8/ }).click()
    const details = page.getByRole('region', { name: c.personDetails, exact: true })
    expect(
      await page.evaluate(() => window.peopleFixture.calls.filter((v) => v.type === 'person_details').at(-1).args),
    ).toEqual({ id: 8, provider: 'tmdb' })
    await expect(details.getByRole('alert')).toContainText(c.errorMetadataResponse)
    await page.evaluate(() => {
      window.peopleFixture.failDetails = false
    })
    await details.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(details.getByText('A person who makes films.', { exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.peopleFixture.failCredits = true
    })
    await details.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(details.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(details.getByRole('button', { name: /Film 42/ })).toBeVisible()
    await page.evaluate(() => {
      window.peopleFixture.failCredits = false
    })
    await details.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(details.getByRole('button', { name: /Film 43/ })).toBeVisible()
    expect(
      await page.evaluate(() => window.peopleFixture.calls.filter((v) => v.type === 'browse').at(-1).args.request.page),
    ).toBe(2)
    await page.evaluate(() => {
      window.peopleFixture.failCredits = true
    })
    await details.getByRole('combobox', { name: c.filmography, exact: true }).selectOption('tv')
    await expect(details.getByRole('alert')).toBeVisible()
    await page.evaluate(() => {
      window.peopleFixture.failCredits = false
    })
    await details.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(details.getByRole('button', { name: /Show 101/ })).toBeVisible()
    expect(
      await page.evaluate(() => window.peopleFixture.calls.filter((v) => v.type === 'browse').at(-1).args.request),
    ).toMatchObject({ source: 'person_credits', reference_id: 8, provider: 'tmdb', kind: 'tv' })
    await page.screenshot({ path: `test-results/ui/people-details-${language}.png`, animations: 'disabled' })
    await details.getByRole('combobox', { name: c.filmography, exact: true }).selectOption('movie')
    await details.getByRole('button', { name: /Film 42/ }).click()
    const dialog = page.getByRole('dialog')
    await dialog.getByRole('button', { name: c.subscribe, exact: true }).click()
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    expect(await page.evaluate(() => window.peopleFixture.subscriptions.at(-1).media.id)).toBe(42)
    await navigate(page, c.discover)
    await details.getByRole('button', { name: /Film 42/ }).click()
    await dialog.getByRole('button', { name: c.findReleases, exact: true }).click()
    await expect(page.locator('.resource-selected')).toContainText('Film 42')
    await navigate(page, c.discover)
    await details.getByRole('button', { name: c.backToPeople, exact: true }).click()
    await expect(searchRegion.getByRole('heading', { name: 'Person 8', exact: true })).toBeVisible()
    await expect(query).toHaveValue('unapplied')
    await query.fill('douban')
    await search.click()
    await searchRegion.getByRole('button', { name: /Person 7/ }).click()
    await expect(details.getByText('A person who makes films.', { exact: true })).toBeVisible()
    expect(
      await page.evaluate(() => window.peopleFixture.calls.filter((v) => v.type === 'person_details').at(-1).args),
    ).toEqual({ id: 7, provider: 'douban' })
    expect(
      await page.evaluate(() => window.peopleFixture.calls.filter((v) => v.type === 'browse').at(-1).args.request),
    ).toMatchObject({ source: 'person_credits', reference_id: 7, provider: 'douban', kind: 'movie' })
    await details.getByRole('button', { name: c.backToPeople, exact: true }).click()
    await query.fill('slow')
    await search.click()
    await expect.poll(() => page.evaluate(() => typeof window.peopleFixture.releaseSlow)).toBe('function')
    await query.fill('newer')
    await search.click()
    await expect(searchRegion.getByRole('heading', { name: 'Person 7', exact: true })).toBeVisible()
    await page.evaluate(() => window.peopleFixture.releaseSlow?.())
    await expect(searchRegion.getByRole('heading', { name: 'Person 99', exact: true })).toHaveCount(0)
    await page.evaluate(() => {
      window.peopleFixture.failSearch = true
    })
    await query.fill('failure')
    await search.click()
    await expect(searchRegion.getByRole('alert')).toContainText(c.errorAuthentication)
    await expect(searchRegion.getByRole('heading', { name: 'Person 7', exact: true })).toBeVisible()
    await query.fill('new draft')
    await page.evaluate(() => {
      window.peopleFixture.failSearch = false
    })
    await searchRegion.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(searchRegion.getByRole('alert')).toHaveCount(0)
    expect(
      await page.evaluate(() => window.peopleFixture.calls.filter((v) => v.type === 'search_people').at(-1).args.query),
    ).toBe('failure')
    await query.fill('empty')
    await search.click()
    await expect(searchRegion.getByText(c.noResults, { exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.peopleFixture.releaseSlow = null
    })
    await query.fill('slow')
    await search.click()
    await expect.poll(() => page.evaluate(() => typeof window.peopleFixture.releaseSlow)).toBe('function')
    await page.getByRole('button', { name: c.collections, exact: true }).click()
    await page.evaluate(() => window.peopleFixture.releaseSlow?.())
    await page.getByRole('button', { name: c.people, exact: true }).click()
    await expect(page.getByRole('heading', { name: 'Person 99', exact: true })).toHaveCount(0)
    await expect(query).toHaveValue('')
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    peopleFixture: ReturnType<typeof initializePeopleFixture>
  }
}

function initializePeopleFixture(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const fixture = {
    calls: [] as FixtureCommand[],
    failSearch: false,
    failDetails: false,
    failCredits: false,
    releaseSlow: null as (() => void) | null,
    subscriptions: [] as FixtureSubscription[],
  }
  Object.assign(window, { peopleFixture: fixture })
  const media = (id: number, kind = 'movie') => ({
    imdb_id: null,
    original_language: null,
    facts: {},
    id,
    kind,
    title: `${kind === 'movie' ? 'Film' : 'Show'} ${id}`,
    original_title: 'Original title',
    year: '2026',
    overview: 'A work by this person.',
    poster: null,
    backdrop: null,
    rating: 8,
  })
  const person = (id: number, provider = 'tmdb') => ({
    id,
    provider,
    name: `Person ${id}`,
    original_name: 'Original name',
    department: 'Acting',
    profile: null,
    known_for: [media(42), media(101, 'tv')],
  })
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
        const request = JSON.parse(JSON.stringify(payload.command))
        fixture.calls.push(request)
        const { type, args } = request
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
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'search_people':
            if (args.query === 'slow')
              await new Promise<void>((resolve) => {
                fixture.releaseSlow = resolve
              })
            if (fixture.failSearch) throw { code: 'authentication', message: 'Private error' }
            return {
              items:
                args.query === 'empty'
                  ? []
                  : [
                      person(
                        args.query === 'slow' ? 99 : args.page === 2 ? 8 : 7,
                        args.query === 'douban' ? 'douban' : 'tmdb',
                      ),
                    ],
              page: args.page,
              total_pages: args.query === 'empty' ? 0 : 2,
              total_results: args.query === 'empty' ? 0 : 21,
            }
          case 'person_details':
            if (fixture.failDetails) throw { code: 'metadata_response', message: 'Private details' }
            return {
              ...person(args.id, args.provider),
              biography: 'A person who makes films.',
              birthday: '1980-01-01',
              deathday: '',
              birthplace: 'China',
            }
          case 'browse':
            if (args.request.source === 'person_credits' && fixture.failCredits)
              throw { code: 'timeout', message: 'Private endpoint' }
            return {
              items: [media(args.request.kind === 'tv' ? 101 : args.request.page === 2 ? 43 : 42, args.request.kind)],
              page: args.request.page,
              total_pages: args.request.source === 'person_credits' ? 2 : 1,
              total_results: 21,
            }
          case 'media_details':
            return {
              media: media(args.id, args.kind),
              release_date: '2026-01-01',
              tagline: '',
              runtime_minutes: 90,
              genres: [],
              studios: [],
              countries: [],
              imdb_id: null,
              tvdb_id: null,
              directors: [],
              writers: [],
              cast: [],
              status: 'released',
              seasons: [],
              episode_count: null,
              next_episode: null,
            }
          case 'save_subscription':
            fixture.subscriptions.push(JSON.parse(JSON.stringify(args.subscription)))
            return null
          case 'search_resources_progressively':
            return { releases: [], failures: [], truncated: [], deferred: [], searched: 0 }
          default:
            return []
        }
      },
    },
  })

  return fixture
}
