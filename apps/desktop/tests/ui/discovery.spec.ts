import { expect, type Page, test } from '@playwright/test'
import type { BrowseRequest, Media, MetadataProviderKind, ResourceQuery } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureSubscription } from './fixtures'
import { navigate, resolvedToken } from './navigate'

async function catalogFixture(page: Page) {
  await page.addInitScript(initializeCatalogFixture)
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`find releases for the selected movie in ${language}`, async ({ page }) => {
    const messages = language === 'en' ? en : zhHans
    await catalogFixture(page)
    await page.addInitScript((language) => {
      Object.assign(window.catalogFixture, { language, theme: 'system' })
    }, language)
    await page.goto('/')
    await navigate(page, messages.discover)
    await page.getByRole('button', { name: /Film 1/ }).click()
    await page.getByRole('dialog').getByRole('button', { name: messages.findReleases, exact: true }).click()
    await expect(page.getByText('Film 1 (2026)', { exact: true })).toBeVisible()
    await expect
      .poll(() => page.evaluate(() => window.catalogFixture.resourceQueries.at(-1)))
      .toMatchObject({
        type: 'movie_title',
        query: 'Film 1',
        media: { id: 1, kind: 'movie', year: '2026', aliases: ['Original Alias'] },
      })
    const results = page.getByRole('table')
    await expect(results.getByText('Film 1 2026 1080p', { exact: true })).toBeVisible()
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      await page.screenshot({
        path: `test-results/ui/discovery-movie-search-${language}-${colorScheme}.png`,
        animations: 'disabled',
      })
    }
    const query = page.getByRole('textbox', { name: messages.searchResources, exact: true })
    await query.fill('Film 1 1992')
    await expect(page.getByText('Film 1 (2026)', { exact: true })).toHaveCount(0)
    await query.press('Enter')
    await expect
      .poll(() => page.evaluate(() => window.catalogFixture.resourceQueries.at(-1)))
      .toEqual({
        type: 'text',
        query: 'Film 1 1992',
      })
  })

  test(`find releases from the selected TV season in ${language}`, async ({ page }) => {
    const messages = language === 'en' ? en : zhHans
    await catalogFixture(page)
    await page.addInitScript((language) => {
      Object.assign(window.catalogFixture, { language, theme: 'system' })
    }, language)
    await page.goto('/')
    await navigate(page, messages.discover)
    await page.getByRole('button', { name: messages.tv, exact: true }).click()
    await page.getByRole('button', { name: /A Show/ }).click()
    const dialog = page.getByRole('dialog')
    await dialog.getByRole('combobox', { name: messages.seasonChoice }).selectOption('0')
    const search = dialog.getByRole('button', { name: messages.findSeasonReleases, exact: true })
    await expect(search).toBeVisible()
    await search.scrollIntoViewIfNeeded()
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      await dialog.screenshot({
        path: `test-results/ui/discovery-season-search-${language}-${colorScheme}.png`,
        animations: 'disabled',
      })
    }
    await search.click()
    await expect(page.getByText('A Show (2026) · S00', { exact: true })).toBeVisible()
    await expect
      .poll(() => page.evaluate(() => window.catalogFixture.resourceQueries))
      .toMatchObject([{ type: 'tv_season', query: 'A Show', season: 0, media: { kind: 'tv', title: 'A Show' } }])
    const query = page.getByRole('textbox', { name: messages.searchResources, exact: true })
    await query.fill('A Show S02')
    await expect(page.getByText('A Show (2026) · S00', { exact: true })).toHaveCount(0)
    await query.press('Enter')
    await expect
      .poll(() => page.evaluate(() => window.catalogFixture.resourceQueries.at(-1)))
      .toEqual({
        type: 'text',
        query: 'A Show S02',
      })
  })

  test(`search a discovered movie by IMDb ID and submit the selected title in ${language}`, async ({ page }) => {
    const messages = language === 'en' ? en : zhHans
    await catalogFixture(page)
    await page.addInitScript((language) => {
      Object.assign(window.catalogFixture, { language, theme: 'system', movieImdb: 'tt0000042' })
    }, language)
    await page.goto('/')
    await navigate(page, messages.discover)
    await page.getByRole('button', { name: /Film 1/ }).click()
    const dialog = page.getByRole('dialog')
    const search = dialog.getByRole('button', { name: messages.findReleasesByImdb, exact: true })
    await expect(search).toBeVisible()
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      await dialog.screenshot({
        path: `test-results/ui/discovery-imdb-${language}-${colorScheme}.png`,
        animations: 'disabled',
      })
    }
    await search.click()
    await expect(page.getByRole('combobox', { name: messages.resourceQueryType })).toHaveValue('movie')
    const query = page.getByRole('textbox', { name: messages.searchResources, exact: true })
    await expect(query).toHaveValue('tt0000042')
    await expect
      .poll(() => page.evaluate(() => window.catalogFixture.resourceQueries))
      .toEqual([{ type: 'imdb', id: 'tt0000042', kind: 'movie' }])
    const download = page.getByRole('table').getByRole('button', { name: messages.download, exact: true })
    await download.click()
    await dialog.getByRole('button', { name: messages.sendDownload, exact: true }).click()
    await expect
      .poll(() => page.evaluate(() => window.catalogFixture.downloadMedia))
      .toMatchObject([{ id: 1, imdb_id: 'tt0000042', kind: 'movie' }])
    await navigate(page, messages.search)
    await query.fill('tt0000043')
    await expect(page.getByText(messages.selectedMedia, { exact: false })).toHaveCount(0)
  })

  test(`Douban discussion switches between movie comments and reviews in ${language}`, async ({ page }) => {
    const messages = language === 'en' ? en : zhHans
    await catalogFixture(page)
    await page.addInitScript((language) => {
      Object.assign(window.catalogFixture, {
        provider: 'douban',
        language,
        theme: language === 'en' ? 'light' : 'dark',
      })
    }, language)
    await page.goto('/')
    await navigate(page, messages.discover)
    await page.getByRole('button', { name: /Film 1/ }).click()
    const dialog = page.getByRole('dialog')
    await dialog.getByRole('button', { name: messages.showRelated, exact: true }).click()
    const related = dialog.getByRole('region', { name: messages.showRelated, exact: true })
    await expect(related.getByRole('button', { name: /Film 3/ })).toBeVisible()
    expect(await page.evaluate(() => window.catalogFixture.requests.at(-1))).toMatchObject({
      source: 'recommendations',
      provider: 'douban',
      reference_id: 1,
      kind: 'movie',
    })
    await related.screenshot({ path: `test-results/ui/related-movies-${language}.png`, animations: 'disabled' })
    const toggle = dialog.getByRole('button', { name: messages.doubanComments, exact: true })
    await toggle.click()
    const discussion = dialog.getByRole('region', { name: messages.doubanComments, exact: true })
    await expect(discussion.getByText('First impression')).toBeVisible()
    await discussion.getByRole('button', { name: messages.nextPage, exact: true }).click()
    await expect(discussion.getByText('Another comment')).toBeVisible()
    await discussion.getByRole('button', { name: messages.doubanReviews, exact: true }).click()
    await expect(discussion.getByText('A review')).toBeVisible()
    await expect(discussion.getByText('Review excerpt')).toBeVisible()
    await discussion.screenshot({ path: `test-results/ui/douban-discussion-${language}.png`, animations: 'disabled' })
  })
}

test('title source travels through details and seasons and limits TMDB-specific actions', async ({ page }) => {
  await catalogFixture(page)
  await page.goto('/')
  await navigate(page, 'Discover')
  await page.evaluate(() => {
    window.catalogFixture.provider = 'tvdb'
  })
  await page.getByRole('button', { name: 'TV shows', exact: true }).click()
  await page.getByRole('button', { name: /A Show/ }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByText('2 episodes listed', { exact: true })).toBeVisible()
  expect(await page.evaluate(() => window.catalogFixture.metadataRequests)).toEqual([
    { type: 'media_details', provider: 'tvdb' },
    { type: 'media_season', provider: 'tvdb' },
  ])
  await expect(dialog.getByRole('button', { name: 'Find TMDB match' })).toBeVisible()
  await expect(dialog.getByRole('button', { name: 'Subscribe to this season' })).toHaveCount(0)
  await expect(dialog.getByRole('button', { name: 'Show related titles', exact: true })).toHaveCount(0)
  await expect(dialog.getByText('An Actor', { exact: true })).toBeVisible()
  await expect(dialog.getByRole('button', { name: /An Actor/ })).toHaveCount(0)
  await expect(dialog.getByRole('button', { name: 'Find releases', exact: true })).toBeEnabled()
  await dialog.getByRole('combobox', { name: 'Select season' }).selectOption('0')
  await dialog.getByRole('button', { name: 'Find TMDB match' }).click()
  await dialog.getByRole('button', { name: /A Show/ }).click()
  await expect(dialog.getByRole('button', { name: 'Subscribe to this season' })).toBeVisible()
  await expect(dialog.getByRole('combobox', { name: 'Select season' })).toHaveValue('0')
  await expect(dialog.getByRole('button', { name: /An Actor/ })).toBeEnabled()
  expect((await page.evaluate(() => window.catalogFixture.metadataRequests)).slice(-2)).toEqual([
    { type: 'media_details', provider: 'tmdb' },
    { type: 'media_season', provider: 'tmdb' },
  ])
  await dialog.screenshot({ path: 'test-results/ui/discovery-match-en-light.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: 'Subscribe to this season' }).click()
  await dialog.getByRole('button', { name: 'Create subscription' }).click()
  expect(await page.evaluate(() => window.catalogFixture.subscriptions.at(-1)?.media)).toMatchObject({
    provider: 'tmdb',
    imdb_id: 'tt1234567',
  })
  expect(await page.evaluate(() => window.catalogFixture.subscriptions.at(-1)?.season)).toBe(0)
})

test('a Douban season title selects the corresponding season on its TMDB match', async ({ page }) => {
  await catalogFixture(page)
  await page.addInitScript(() => {
    Object.assign(window.catalogFixture, { provider: 'douban', language: 'zh-Hans', theme: 'dark' })
  })
  await page.goto('/')
  await navigate(page, zhHans.discover)
  await page.getByRole('button', { name: zhHans.tv, exact: true }).click()
  await expect.poll(() => page.evaluate(() => typeof window.catalogFixture.releasePopular)).toBe('function')
  await page.evaluate(() => window.catalogFixture.releasePopular?.())
  await page.getByRole('button', { name: /A Show 第二季/ }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByRole('button', { name: zhHans.findTmdbMatch, exact: true }).click()
  await dialog.getByRole('button', { name: /A Show/ }).click()
  await expect(dialog.getByRole('combobox', { name: zhHans.seasonChoice })).toHaveValue('2')
  await dialog.screenshot({ path: 'test-results/ui/discovery-match-zh-Hans-dark.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: zhHans.subscribeSeason, exact: true }).click()
  await dialog.getByRole('button', { name: zhHans.addSubscription, exact: true }).click()
  expect(await page.evaluate(() => window.catalogFixture.subscriptions.at(-1))).toMatchObject({
    season: 2,
    media: { provider: 'tmdb', id: 84 },
  })
})

test('selected alternate source uses title discovery without TMDB catalog controls or credentials', async ({
  page,
}) => {
  await catalogFixture(page)
  await page.addInitScript(() => {
    window.catalogFixture.provider = 'tvdb'
  })
  await page.goto('/')
  await navigate(page, 'Discover')
  await expect(page.getByRole('combobox', { name: 'Browse category' }).locator('option[value="filtered"]')).toHaveCount(
    0,
  )
  await expect(page.getByRole('button', { name: 'People', exact: true })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Collections', exact: true })).toHaveCount(0)
  await page.getByRole('button', { name: 'TV shows', exact: true }).click()
  await page.getByRole('textbox', { name: 'Search movies or TV shows…' }).fill('A series')
  await page.getByRole('button', { name: 'Search', exact: true }).click()
  await expect(page.getByRole('button', { name: /A Show/ })).toBeVisible()
  expect(await page.evaluate(() => window.catalogFixture.requests.at(-1))).toMatchObject({
    source: 'search',
    query: 'A series',
    kind: 'tv',
    provider: 'tvdb',
  })
  await page.getByRole('button', { name: /A Show/ }).click()
  await expect(page.getByRole('dialog').getByText('2 episodes listed', { exact: true })).toBeVisible()
  expect(await page.evaluate(() => window.catalogFixture.metadataRequests)).toEqual([
    { type: 'media_details', provider: 'tvdb' },
    { type: 'media_season', provider: 'tvdb' },
  ])
})

test('paged discovery keeps applied filters and rejects late category responses', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await catalogFixture(page)
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Overview' })).toBeVisible()
  await navigate(page, 'Discover')
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('button', { name: /Film 2/ })).toBeVisible()
  await page.getByRole('combobox', { name: 'Browse category' }).selectOption('filtered')
  await page.getByRole('listbox', { name: 'Genre', exact: true }).selectOption('18')
  await page.getByRole('spinbutton', { name: 'Release year' }).fill('2026')
  await page.getByRole('combobox', { name: 'Sort by' }).selectOption('rating')
  await page.getByRole('button', { name: 'Apply filters' }).click()
  await expect(page.getByText('Page 1 of 2', { exact: true })).toBeVisible()
  await page.getByRole('spinbutton', { name: 'Release year' }).fill('2020')
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByText('Page 2 of 2', { exact: true })).toBeVisible()
  expect(await page.evaluate(() => window.catalogFixture.requests.at(-1))).toMatchObject({
    source: 'filtered',
    page: 2,
    year: 2026,
    genre_ids: [18],
    sort: 'rating',
  })
  await page.getByRole('combobox', { name: 'Browse category' }).selectOption('popular')
  await expect.poll(() => page.evaluate(() => typeof window.catalogFixture.releasePopular)).toBe('function')
  await page.getByRole('combobox', { name: 'Browse category' }).selectOption('top_rated')
  await expect(page.getByRole('heading', { name: 'Top rated', exact: true })).toBeVisible()
  await page.evaluate(() => window.catalogFixture.releasePopular?.())
  await expect(page.getByRole('button', { name: /Film 99/ })).toHaveCount(0)
  await page.getByRole('textbox', { name: 'Search movies or TV shows…' }).fill('A query')
  await page.getByRole('button', { name: 'Search', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Search results', exact: true })).toBeVisible()
  expect(await page.evaluate(() => window.catalogFixture.requests.at(-1))).toMatchObject({
    source: 'search',
    query: 'A query',
    genre_ids: [],
    year: null,
    page: 1,
    sort: 'popularity',
  })
  await navigate(page, 'Appearance & language')
  await expect(page.getByRole('heading', { name: 'Search results', exact: true })).toBeHidden()
  expect(errors).toEqual([])
})

test('late season responses cannot change subscription bounds and unavailable details remain actionable', async ({
  page,
}) => {
  await catalogFixture(page)
  await page.goto('/')
  await navigate(page, 'Discover')
  await page.getByRole('button', { name: 'TV shows', exact: true }).click()
  await page.evaluate(() => (window.catalogFixture.holdSeason = true))
  await page.getByRole('button', { name: /A Show/ }).click()
  const dialog = page.getByRole('dialog')
  await expect.poll(() => page.evaluate(() => typeof window.catalogFixture.releaseSeason)).toBe('function')
  await expect(dialog.getByRole('checkbox', { name: 'Limit this subscription to the listed episodes' })).toHaveCount(0)
  await dialog.getByRole('combobox', { name: 'Select season' }).selectOption('0')
  await expect(dialog.getByText('1 episodes listed', { exact: true })).toBeVisible()
  await page.evaluate(() => window.catalogFixture.releaseSeason?.())
  await expect(dialog.getByRole('combobox', { name: 'Select season' })).toHaveValue('0')
  await expect(dialog.getByText('2 episodes listed', { exact: true })).toHaveCount(0)
  await dialog.getByRole('checkbox', { name: 'Limit this subscription to the listed episodes' }).check()
  await dialog.getByRole('button', { name: 'Subscribe to this season' }).click()
  await expect(dialog.getByRole('spinbutton', { name: 'Last episode / season total' })).toHaveValue('1')
  await dialog.getByRole('button', { name: 'Close', exact: true }).click()
  await page.evaluate(() => (window.catalogFixture.failDetails = true))
  await page.getByRole('button', { name: /A Show/ }).click()
  await expect(dialog.getByRole('alert')).toContainText('The service rejected your credentials. Check Settings.')
  await expect(dialog.getByRole('button', { name: 'Find releases' })).toBeEnabled()
  await dialog.getByRole('button', { name: 'Close', exact: true }).click()
  await navigate(page, 'Appearance & language')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('light')
  await navigate(page, '发现')
  await page.getByRole('button', { name: /A Show/ }).click()
  await expect(dialog.getByRole('alert')).toContainText('服务拒绝了凭据，请检查设置。')
  await expect(dialog).toHaveCSS('background-color', await resolvedToken(page, '--surface'))
  await page.evaluate(() => (window.catalogFixture.failDetails = false))
  await dialog.getByRole('button', { name: '加载完整详情' }).click()
  await expect(dialog.getByText('连载中', { exact: true })).toBeVisible()
})

test('late availability results stay with their season and Escape restores focus', async ({ page }) => {
  await catalogFixture(page)
  await page.goto('/')
  await navigate(page, 'Discover')
  await page.getByRole('button', { name: en.tv, exact: true }).click()
  const trigger = page.getByRole('button', { name: /A Show/ })
  await trigger.click()
  const dialog = page.getByRole('dialog', { name: 'A Show' })
  await expect(dialog.getByRole('button', { name: en.close, exact: true })).toBeFocused()
  await expect(dialog.getByRole('combobox', { name: en.seasonChoice })).toHaveValue('2')
  await page.evaluate(() => (window.catalogFixture.holdAvailability = true))
  await dialog.getByRole('button', { name: en.checkServerAvailability }).click()
  await expect.poll(() => page.evaluate(() => typeof window.catalogFixture.releaseAvailability)).toBe('function')
  await dialog.getByRole('combobox', { name: en.seasonChoice }).selectOption('0')
  await dialog.getByRole('button', { name: en.checkServerAvailability }).click()
  const coverage = dialog.getByText(en.serverAvailabilityEpisodes.replace('{episodes}', 'S0: 1, 2'))
  await expect(coverage).toBeVisible()
  await page.evaluate(() => window.catalogFixture.releaseAvailability?.())
  await expect(coverage).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(dialog).toHaveCount(0)
  await expect(trigger).toBeFocused()
})

test('title, person and season views preserve explicit subscription limits in both languages and themes', async ({
  page,
}) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await catalogFixture(page)
  await page.goto('/')
  await navigate(page, 'Discover')
  await page.getByRole('button', { name: 'TV shows', exact: true }).click()
  await page.getByRole('button', { name: /A Show/ }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByText('Returning series', { exact: true })).toBeVisible()
  await dialog.screenshot({ path: 'test-results/ui/discovery-details-en-light.png', animations: 'disabled' })
  await expect(dialog.getByRole('combobox', { name: 'Select season' })).toHaveValue('2')
  await expect(dialog.getByText('Episode title 2', { exact: false })).toBeVisible()
  await dialog.getByRole('button', { name: 'Check media servers', exact: true }).click()
  await expect(dialog.getByText('Available', { exact: true })).toBeVisible()
  expect(await page.evaluate(() => window.catalogFixture.availabilityRequests.at(-1))).toMatchObject({
    media: { id: 1, kind: 'tv' },
    season: 2,
  })
  await expect(
    dialog.getByRole('checkbox', { name: 'Limit this subscription to the listed episodes' }),
  ).not.toBeChecked()
  await dialog.getByRole('button', { name: /An Actor/ }).click()
  await expect(dialog.getByText('An actor biography.')).toBeVisible()
  await dialog.getByRole('combobox', { name: 'Filmography', exact: true }).selectOption('tv')
  await dialog.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(dialog.getByText('Page 2 of 2', { exact: true })).toBeVisible()
  expect(await page.evaluate(() => window.catalogFixture.requests.at(-1))).toMatchObject({
    source: 'person_credits',
    kind: 'tv',
    reference_id: 7,
    page: 2,
  })
  await dialog.getByRole('button', { name: 'Back to title' }).click()
  await dialog.getByRole('button', { name: 'Show related titles', exact: true }).click()
  await expect(dialog.getByRole('button', { name: /A Show/ })).toBeVisible()
  await dialog.getByRole('combobox', { name: 'Show related titles' }).selectOption('similar')
  await expect.poll(() => page.evaluate(() => window.catalogFixture.requests.at(-1).source)).toBe('similar')
  await dialog.getByRole('button', { name: 'Subscribe to this season' }).click()
  await expect(dialog.getByRole('combobox', { name: /^Season/ })).toHaveValue('2')
  await expect(dialog.getByRole('spinbutton', { name: 'Last episode / season total' })).toHaveValue('')
  await dialog.getByRole('button', { name: 'Create subscription' }).click()
  expect(await page.evaluate(() => window.catalogFixture.subscriptions.at(-1))).toMatchObject({
    season: 2,
    end_episode: null,
  })
  await navigate(page, 'Appearance & language')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await page.getByRole('button', { name: '保存设置', exact: true }).click()
  await expect(page.getByRole('status').filter({ hasText: '设置已保存。' })).toBeVisible()
  await navigate(page, '发现')
  await expect(page.getByRole('heading', { name: '本周热门', exact: true })).toBeVisible()
  await expect(page.getByRole('combobox', { name: '浏览分类', exact: true })).toHaveCSS(
    'background-color',
    await resolvedToken(page, '--surface'),
  )
  await page.getByRole('button', { name: /A Show/ }).click()
  await expect(dialog.getByText('连载中', { exact: true })).toBeVisible()
  await dialog.getByRole('combobox', { name: '选择季' }).selectOption('0')
  await expect(dialog.getByText('已列出 1 集', { exact: true })).toBeVisible()
  await dialog.getByRole('checkbox', { name: '将本次订阅限制在已列出的集数' }).check()
  await dialog.getByRole('heading', { name: zhHans.seasonsEpisodes, exact: true }).scrollIntoViewIfNeeded()
  await dialog.screenshot({ path: 'test-results/ui/discovery-details-zh-Hans-dark.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: '订阅本季' }).click()
  await expect(dialog.getByRole('combobox', { name: /^季/ })).toHaveValue('0')
  await expect(dialog.getByRole('spinbutton', { name: '结束集 / 本季总集数' })).toHaveValue('1')
  await dialog.getByRole('button', { name: '创建订阅' }).click()
  expect(await page.evaluate(() => window.catalogFixture.subscriptions.at(-1))).toMatchObject({
    season: 0,
    end_episode: 1,
  })
  expect(errors).toEqual([])
})

declare global {
  interface Window {
    catalogFixture: ReturnType<typeof initializeCatalogFixture>
  }
}

function initializeCatalogFixture() {
  Object.defineProperty(window, 'isTauri', { value: true })
  const fixture = {
    requests: [] as BrowseRequest[],
    provider: 'tmdb' as MetadataProviderKind,
    metadataRequests: [] as { type: string; provider: MetadataProviderKind | null | undefined }[],
    providerSearches: [] as { query: string; kind: string; provider?: MetadataProviderKind | null }[],
    releasePopular: null as (() => void) | null,
    subscriptions: [] as FixtureSubscription[],
    movieImdb: null as string | null,
    resourceQueries: [] as ResourceQuery[],
    downloadMedia: [] as (Media | null)[],
    language: 'en',
    theme: 'light',
    failDetails: false,
    holdSeason: false,
    releaseSeason: null as (() => void) | null,
    availabilityRequests: [] as { media: { id: number; kind: string }; season: number | null }[],
    holdAvailability: false,
    releaseAvailability: null as (() => void) | null,
  }
  Object.assign(window, { catalogFixture: fixture })
  Object.defineProperty(window, '__TAURI_EVENT_PLUGIN_INTERNALS__', {
    value: { unregisterListener: () => {} },
  })
  const media = (id: number, kind = 'movie') => ({
    provider: fixture.provider,
    imdb_id: null,
    original_language: null,
    facts: {},
    id,
    kind,
    title: kind === 'tv' ? (fixture.provider === 'douban' && id !== 84 ? 'A Show 第二季' : 'A Show') : `Film ${id}`,
    original_title: 'Original',
    year: '2026',
    overview: 'A sample story.',
    poster: null,
    backdrop: null,
    rating: 8.4,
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
        const { type, args } = payload.command
        switch (type) {
          case 'get_settings':
            return {
              metadata_provider: fixture.provider,
              tvdb_url: 'https://api4.thetvdb.com/v4',
              tmdb_url: 'https://api.themoviedb.org/3',
              prowlarr_url: '',
              qbittorrent_url: '',
              qbittorrent_username: '',
              library_path: '',
              path_mappings: [],
              language: fixture.language,
              theme: fixture.theme,
              media_server_url: '',
              media_server_kind: 'jellyfin',
            }
          case 'save_settings':
            fixture.language = args.settings.language
            fixture.theme = args.settings.theme
            return null
          case 'search_resources_progressively':
            fixture.resourceQueries.push(args.query)
            return {
              releases: [
                {
                  guid: 'movie-release',
                  title: args.query.type === 'tv_season' ? 'A Show S00 1080p' : 'Film 1 2026 1080p',
                  indexer: 'Fixture',
                  download_url: '',
                  protocol: 'torrent',
                  size: 1024,
                  seeders: 10,
                  attributes: {},
                  labels: [],
                },
              ],
              failures: [],
              truncated: [],
              deferred: [],
              searched: 1,
            }
          case 'submit':
            fixture.downloadMedia.push(args.media)
            return null
          case 'download_history':
            return { tasks: [], monitor: null }
          case 'secret_status':
            return { tmdb_token: fixture.provider === 'tmdb', tvdb_token: true }
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'server_media_counts': {
            const counts = { movies: 0, shows: 0, episodes: null, music: 0 }
            return { totals: counts, monthly: counts, week: [] }
          }
          case 'system_activity':
            return { cpu_percent: 0, received_per_second: 0, sent_per_second: 0 }
          case 'find_tmdb_identity':
            return [{ ...media(84, 'tv'), provider: 'tmdb', imdb_id: 'tt1234567' }]
          case 'preview_recognition':
            return { recognition: { season: args.request.title.endsWith('第二季') ? 2 : null } }
          case 'genres':
            return [{ id: 18, name: fixture.language === 'en' ? 'Drama' : '剧情' }]
          case 'browse': {
            const request = JSON.parse(JSON.stringify(args.request))
            fixture.requests.push(request)
            if (request.source === 'popular')
              await new Promise<void>((resolve) => {
                fixture.releasePopular = resolve
              })
            if (request.source === 'recommendations' && request.reference_id) {
              return { items: [media(3, request.kind)], page: 1, total_pages: 1, total_results: 1 }
            }
            const id = request.source === 'popular' ? 99 : request.page === 2 ? 2 : 1
            return { items: [media(id, request.kind)], page: request.page, total_pages: 2, total_results: 21 }
          }
          case 'discover':
            fixture.providerSearches.push(args)
            return [media(1, args.kind)]
          case 'douban_comments':
            return args.reviews
              ? { items: [{ author: 'Viewer', title: 'A review', text: 'Review excerpt' }], has_more: false }
              : {
                  items: [
                    { author: 'Viewer', title: null, text: args.page === 1 ? 'First impression' : 'Another comment' },
                  ],
                  has_more: args.page === 1,
                }
          case 'media_details':
            fixture.metadataRequests.push({ type, provider: args.provider })
            if (fixture.failDetails)
              throw { code: 'authentication', message: 'Provider rejected the token', retryable: false }
            return {
              media: {
                ...media(args.id, args.kind),
                provider: args.provider ?? 'tmdb',
                imdb_id: args.kind === 'movie' && args.id === 1 ? fixture.movieImdb : null,
                aliases: ['Original Alias'],
              },
              release_date: '2026-01-01',
              tagline: 'A tagline',
              runtime_minutes: 45,
              genres: ['Drama'],
              studios: ['Studio'],
              countries: ['Country'],
              imdb_id: null,
              tvdb_id: null,
              directors: ['Director'],
              writers: ['Writer'],
              cast: [{ id: 7, name: 'An Actor', role: 'A Character', order: 0, thumbnail: null }],
              status: args.kind === 'tv' ? 'returning' : 'released',
              seasons:
                args.kind === 'tv' && args.provider !== 'douban'
                  ? [
                      {
                        id: 101,
                        season: 1,
                        title: 'First season',
                        episode_count: 1,
                        overview: '',
                        air_date: '',
                        poster: null,
                      },
                      {
                        id: 100,
                        season: 0,
                        title: 'Specials',
                        episode_count: 1,
                        overview: '',
                        air_date: '',
                        poster: null,
                      },
                      {
                        id: 102,
                        season: 2,
                        title: 'Second season',
                        episode_count: 2,
                        overview: '',
                        air_date: '',
                        poster: null,
                      },
                    ].filter(({ season }) => season !== 1 || fixture.provider === 'douban')
                  : [],
              episode_count: 3,
              next_episode:
                args.kind === 'tv' ? { season: 2, episode: 3, title: 'Future episode', air_date: '2026-11-01' } : null,
            }
          case 'media_season':
            fixture.metadataRequests.push({ type, provider: args.provider })
            if (fixture.holdSeason && args.season === 2)
              await new Promise<void>((resolve) => {
                fixture.releaseSeason = resolve
              })
            return {
              id: 100 + args.season,
              season: args.season,
              title: 'Season',
              overview: 'Season overview',
              air_date: '2026-01-01',
              poster: null,
              episodes: Array.from({ length: args.season === 0 ? 1 : 2 }, (_, index) => ({
                id: 200 + index,
                season: args.season,
                episode: index + 1,
                title: `Episode title ${index + 1}`,
                overview: 'Episode plot',
                air_date: '2026-01-01',
                runtime_minutes: 45,
                rating: 8,
                still: null,
                directors: [],
                writers: [],
                cast: [],
              })),
            }
          case 'server_media_availability':
            fixture.availabilityRequests.push(args.request)
            if (fixture.holdAvailability) {
              fixture.holdAvailability = false
              await new Promise<void>((resolve) => {
                fixture.releaseAvailability = resolve
              })
            }
            return [
              {
                server_id: 'server-a',
                server_name: 'Living room',
                server_kind: 'jellyfin',
                current: true,
                synced_at: '2026-01-01T00:00:00Z',
                exists: true,
                episodes: [{ season: args.request.season ?? 2, episodes: [1, 2] }],
              },
            ]
          case 'person_details':
            return {
              id: args.id,
              name: 'An Actor',
              biography: 'An actor biography.',
              birthday: '1990-01-01',
              deathday: '',
              birthplace: 'Somewhere',
              department: 'Acting',
              profile: null,
            }
          case 'save_subscription':
            fixture.subscriptions.push(JSON.parse(JSON.stringify(args.subscription)))
            return null
          default:
            return []
        }
      },
    },
  })

  return fixture
}
