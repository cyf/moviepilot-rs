import { expect, type Page, test } from '@playwright/test'
import type { BrowseRequest } from '../../src/shared/api/generated'
import type { CommandArgs, CommandPayload, FixtureSubscription } from './fixtures'
import { navigate } from './navigate'

async function fixture(page: Page, language: 'en' | 'zh-Hans') {
  await page.addInitScript(initializeCollectionFixture, language)
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`collection search, paging, membership and title actions in ${language}`, async ({ page }) => {
    const zh = language === 'zh-Hans'
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await fixture(page, language)
    await page.goto('/')
    await navigate(page, zh ? '发现' : 'Discover')
    await page.getByRole('button', { name: zh ? '电影合集' : 'Collections', exact: true }).click()
    const query = page.getByRole('textbox', { name: zh ? '合集名称' : 'Collection name', exact: true })
    const search = page.getByRole('button', { name: zh ? '搜索合集' : 'Search collections', exact: true })
    await expect(search).toBeDisabled()
    await query.fill('Series & 映画')
    await search.click()
    await expect(page.getByRole('heading', { name: 'Series 7', exact: true })).toBeVisible()
    await query.fill('unapplied')
    await page.getByRole('button', { name: zh ? '下一页' : 'Next', exact: true }).click()
    await expect(page.getByRole('heading', { name: 'Series 8', exact: true })).toBeVisible()
    expect(await page.evaluate(() => window.collectionFixture.requests.at(-1))).toEqual({
      query: 'Series & 映画',
      page: 2,
    })
    await page.evaluate(() => {
      window.collectionFixture.failDetails = true
    })
    await page.getByRole('button', { name: /Series 8/ }).click()
    const details = page.getByRole('region', { name: zh ? '合集详情' : 'Collection details', exact: true })
    await expect(details.getByRole('alert')).toContainText(
      zh ? '元数据来源返回了不完整或不一致的数据' : 'The metadata provider returned inconsistent or incomplete data',
    )
    await page.evaluate(() => {
      window.collectionFixture.failDetails = false
    })
    await details.getByRole('button', { name: zh ? '重试' : 'Try again', exact: true }).click()
    await expect(details.getByText(zh ? '21 部电影' : '21 movies', { exact: true })).toBeVisible()
    await details.getByRole('button', { name: zh ? '下一页' : 'Next', exact: true }).click()
    await expect(details.getByRole('button', { name: /Film 121/ })).toBeVisible()
    await page.screenshot({ path: `test-results/ui/collections-${language}.png`, animations: 'disabled' })
    await details.getByRole('button', { name: zh ? '批量创建暂停的订阅' : 'Create paused subscriptions' }).click()
    await expect(details.getByRole('status')).toHaveText(zh ? '已创建 20 个 · 已跳过 1 个' : '20 created · 1 skipped')
    expect(await page.evaluate(() => window.collectionFixture.collectionSubscriptions)).toEqual([
      { id: 8, movie_ids: Array.from({ length: 21 }, (_, index) => 101 + index) },
    ])
    await page.screenshot({ path: `test-results/ui/collection-subscriptions-${language}.png`, animations: 'disabled' })
    await details.getByRole('button', { name: /Film 121/ }).click()
    const dialog = page.getByRole('dialog')
    await dialog
      .getByRole('button', { name: zh ? '打开合集：Series 7' : 'Open collection: Series 7', exact: true })
      .click()
    await expect(dialog.getByRole('heading', { name: 'Series 7', exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: zh ? '返回影视详情' : 'Back to title', exact: true }).click()
    await expect(dialog.getByRole('heading', { name: 'Film 121', exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: zh ? '订阅' : 'Subscribe', exact: true }).click()
    await dialog.getByRole('button', { name: zh ? '创建订阅' : 'Create subscription', exact: true }).click()
    expect(await page.evaluate(() => window.collectionFixture.subscriptions.at(-1).media.id)).toBe(121)
    await navigate(page, zh ? '发现' : 'Discover')
    await details.getByRole('button', { name: /Film 121/ }).click()
    await dialog.getByRole('button', { name: zh ? '查找资源' : 'Find releases', exact: true }).click()
    await expect(page.locator('.resource-selected')).toContainText('Film 121')
    await navigate(page, zh ? '发现' : 'Discover')
    await details.getByRole('button', { name: zh ? '返回合集列表' : 'Back to collections', exact: true }).click()
    await expect(page.getByRole('heading', { name: 'Series 8', exact: true })).toBeVisible()
    await query.fill('slow')
    await search.click()
    await expect.poll(() => page.evaluate(() => typeof window.collectionFixture.releaseSlow)).toBe('function')
    await query.fill('Series')
    await search.click()
    await expect(page.getByRole('heading', { name: 'Series 7', exact: true })).toBeVisible()
    await page.evaluate(() => window.collectionFixture.releaseSlow?.())
    await expect(page.getByRole('heading', { name: 'Series 99', exact: true })).toHaveCount(0)
    await page.evaluate(() => {
      window.collectionFixture.failSearch = true
    })
    await query.fill('failure')
    await search.click()
    await expect(page.getByRole('alert')).toContainText(zh ? '服务拒绝了凭据' : 'The service rejected your credentials')
    await expect(page.getByRole('heading', { name: 'Series 7', exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.collectionFixture.failSearch = false
    })
    await page.getByRole('button', { name: zh ? '重试' : 'Try again', exact: true }).click()
    await expect(page.getByRole('alert')).toHaveCount(0)
    await query.fill('empty')
    await search.click()
    await expect(page.getByText(zh ? '没有找到结果' : 'No results found', { exact: true })).toBeVisible()
    await page.getByRole('button', { name: zh ? '电视剧' : 'TV shows', exact: true }).click()
    await expect(page.getByRole('heading', { name: zh ? '本周热门' : 'Trending this week', exact: true })).toBeVisible()
    const mediaBrowseKinds = await page.evaluate(() =>
      window.collectionFixture.browses.filter((request) => request.kind !== 'all').map((request) => request.kind),
    )
    expect(mediaBrowseKinds).toEqual(['movie', 'tv'])
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    collectionFixture: ReturnType<typeof initializeCollectionFixture>
  }
}

function initializeCollectionFixture(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const state = {
    language,
    requests: [] as CommandArgs<'collection_details'>[],
    browses: [] as BrowseRequest[],
    subscriptions: [] as FixtureSubscription[],
    collectionSubscriptions: [] as { id: number; movie_ids: number[] }[],
    failSearch: false,
    failDetails: false,
    releaseSlow: null as (() => void) | null,
  }
  Object.assign(window, { collectionFixture: state })
  const collection = (id: number) => ({
    id,
    name: `Series ${id}`,
    overview: 'A series of films.',
    poster: null,
    backdrop: null,
  })
  const media = (id: number) => ({
    imdb_id: null,
    facts: {},
    id,
    kind: 'movie',
    title: `Film ${id}`,
    original_title: `Film ${id}`,
    original_language: 'en',
    year: '2026',
    overview: 'A film.',
    poster: null,
    backdrop: null,
    rating: 8,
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
              tmdb_url: 'https://api.themoviedb.org/3',
              prowlarr_url: '',
              qbittorrent_url: '',
              qbittorrent_username: '',
              library_path: '',
              path_mappings: [],
              language: state.language,
              theme: language === 'en' ? 'light' : 'dark',
              media_server_url: '',
              media_server_kind: 'jellyfin',
            }
          case 'secret_status':
            return { tmdb_token: true }
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'browse':
            state.browses.push(args.request)
            return { items: [{ ...media(1), kind: args.request.kind }], page: 1, total_pages: 1, total_results: 1 }
          case 'search_collections':
            state.requests.push(JSON.parse(JSON.stringify(args)))
            if (args.query === 'slow')
              await new Promise<void>((resolve) => {
                state.releaseSlow = resolve
              })
            if (state.failSearch) throw { code: 'authentication', message: 'Rejected', retryable: false }
            return {
              items: args.query === 'empty' ? [] : [collection(args.query === 'slow' ? 99 : args.page === 2 ? 8 : 7)],
              page: args.page,
              total_pages: args.query === 'empty' ? 0 : 2,
              total_results: args.query === 'empty' ? 0 : 2,
            }
          case 'collection_details':
            if (state.failDetails)
              throw { code: 'metadata_response', message: 'Invalid provider response', retryable: false }
            return {
              collection: collection(args.id),
              movies: Array.from({ length: 21 }, (_, index) => media(101 + index)),
            }
          case 'subscribe_collection':
            state.collectionSubscriptions.push(structuredClone(args))
            return { created: 20, existing: 1, completed: 0, duplicates: 0, subscription_ids: [], history_ids: [] }
          case 'media_details':
            return {
              media: media(args.id),
              collection: collection(7),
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
            state.subscriptions.push(JSON.parse(JSON.stringify(args.subscription)))
            return null
          case 'search_resources_progressively':
            return { releases: [], failures: [], truncated: [], deferred: [], searched: 0 }
          default:
            return []
        }
      },
    },
  })

  return state
}
