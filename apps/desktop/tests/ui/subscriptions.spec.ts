import { expect, test } from '@playwright/test'
import { zhHans } from '@/shared/i18n'
import type { CommandPayload } from './fixtures'
import { navigate } from './navigate'

test('configure episode upgrades and RSS, then reconcile a submission in both languages', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', (e) => errors.push(e.message))
  await page.emulateMedia({ colorScheme: 'dark' })
  await page.addInitScript(() => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const media = {
      id: 42,
      kind: 'tv',
      title: 'A Show',
      original_title: 'A Show',
      year: '2026',
      overview: 'Test show.',
      poster: null,
      backdrop: null,
      rating: 8,
    }
    const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
    type SubscriptionFixture = { [key: string]: unknown; id: string }
    type FeedFixture = { [key: string]: unknown; id: string; last_run?: string | null }
    type AcquisitionFixture = { [key: string]: unknown; id: string; state: string; scope: unknown }
    let subscriptions: SubscriptionFixture[] = [],
      feeds: FeedFixture[] = []
    let following = false
    let published: { id: number; title: string; author: string; comment: string; owned: true } | null = null
    const records: AcquisitionFixture[] = [
      {
        id: 'a1',
        subscription_id: 'tv:42:1',
        media_id: 42,
        media_kind: 'tv',
        release_id: 'r1',
        release_title: 'A.Show.S01E01.1080p.WEB-DL',
        scope: { kind: 'episodes', season: 1, episodes: [1] },
        recognition: {
          title: 'A Show',
          year: null,
          season: 1,
          episodes: [1],
          resolution: 1080,
          source: 'webdl',
          proper: false,
        },
        state: 'uncertain',
        error_code: 'timeout',
        created_at: '2026-10-20T00:00:00Z',
      },
    ]
    records.push({
      ...copy(records[0]),
      id: 'legacy',
      release_title: 'Earlier A Show download',
      scope: { kind: 'legacy' },
      error_code: 'legacy_acquisition',
    })
    Object.defineProperty(window, '__TAURI_EVENT_PLUGIN_INTERNALS__', {
      value: { unregisterListener: () => {} },
    })
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {
        transformCallback: () => 1,
        invoke: async (cmd: string, payload: CommandPayload) => {
          if (cmd === 'server_selection') {
            const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
            const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
            return {
              target: 'local',
              endpoint: null,
              session: { target: 'local', endpoint: null, generation: 1, settings },
            }
          }
          if (cmd === 'plugin:event|listen') return 1
          if (cmd === 'plugin:event|unlisten') return
          const request = payload.command
          switch (request.type) {
            case 'get_settings':
              return {
                tmdb_url: 'https://api.themoviedb.org/3',
                prowlarr_url: 'http://localhost:9696',
                qbittorrent_url: 'http://localhost:8080',
                qbittorrent_username: 'admin',
                library_path: '',
                path_mappings: [],
                language: 'en',
                theme: 'system',
                media_server_url: '',
                media_server_kind: 'jellyfin',
              }
            case 'secret_status':
              return { tmdb_token: true, prowlarr_key: true, qbittorrent_password: true }
            case 'dashboard':
              return { subscriptions: subscriptions.length, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'server_media_counts':
              return {
                totals: { movies: null, shows: null, episodes: null, music: null },
                monthly: { movies: 0, shows: 0, episodes: 0, music: 0 },
                week: [],
              }
            case 'discover':
              return [media]
            case 'browse':
              return { items: [media], page: 1, total_pages: 1, total_results: 1 }
            case 'media_details':
              return {
                media,
                release_date: '2026-01-01',
                tagline: '',
                runtime_minutes: 45,
                genres: [],
                studios: [],
                countries: [],
                imdb_id: null,
                tvdb_id: null,
                directors: [],
                writers: [],
                cast: [],
                status: 'returning',
                seasons: [],
                episode_count: null,
                next_episode: null,
              }
            case 'subscriptions':
              return copy(subscriptions)
            case 'subscription_files':
              if (request.args.id !== 'tv:42:1') throw new Error('Unexpected subscription')
              return {
                episodes: [
                  {
                    season: 1,
                    episode: 1,
                    files: {
                      title: 'Pilot',
                      download: [{ file_path: 'A.Show.S01E01.mkv', downloader: 'qBittorrent', hash: 'episode-1' }],
                      library: [{ file_path: '/library/A Show/Season 01/A Show - S01E01.mkv', storage: 'local' }],
                    },
                  },
                  { season: 1, episode: 2, files: { title: null, download: [], library: [] } },
                ],
              }
            case 'refresh_followed_community_subscriptions':
              return { scanned: 1, added: 1 }
            case 'community_subscriptions':
              if (request.args.query !== 'A Show') return published ? [copy(published)] : []
              if (request.args.filters?.genre_id !== 18 || request.args.filters?.min_rating !== 5) {
                throw new Error('Unexpected community filters')
              }
              return [
                {
                  id: 51,
                  title: 'A Show community',
                  name: 'A Show',
                  author: 'Community fixture',
                  author_id: 'author-1',
                  following,
                  uses: 7,
                  owned: false,
                  template: { title: 'A Show' },
                },
                ...(published ? [copy(published)] : []),
              ]
            case 'follow_community_author':
              if (request.args.author_id !== 'author-1') throw new Error('Unexpected author')
              following = request.args.following
              return
            case 'community_subscription_draft':
              return copy({ ...subscriptions[0], id: 'tv:42:2', query: 'Community draft' })
            case 'publish_community_subscription':
              if (request.args.id !== 'tv:42:1') throw new Error('Unexpected subscription to publish')
              published = {
                id: 52,
                title: request.args.title,
                author: request.args.author,
                comment: request.args.comment,
                owned: true,
              }
              return
            case 'withdraw_community_subscription':
              if (request.args.id !== published?.id) throw new Error('Unexpected share to withdraw')
              published = null
              return
            case 'save_subscription':
              subscriptions = [copy({ ...request.args.subscription, id: 'tv:42:1' })]
              return
            case 'acquisitions':
              return copy(records)
            case 'resolve_acquisition': {
              const record = records.find((a) => a.id === request.args.id)
              record.state = request.args.accepted ? 'submitted' : 'ignored'
              if (request.args.scope) record.scope = request.args.scope
              return
            }
            case 'reconcile_subscription_completions':
              return 1
            case 'rss_feeds':
              return copy(feeds)
            case 'save_rss_feed': {
              const auth = request.args.auth as
                | { cookie?: string | null; authorization?: string | null }
                | null
                | undefined
              const authSaved = Boolean(
                auth &&
                  ((auth.cookie != null && auth.cookie !== '') ||
                    (auth.authorization != null && auth.authorization !== '')),
              )
              feeds = [copy({ ...request.args.feed, id: 'f1', auth_saved: authSaved })]
              return
            }
            case 'delete_rss_feed':
              feeds = []
              return
            case 'run_rss':
              feeds[0].last_run = '2026-10-21T00:00:00Z'
              return
            case 'jobs':
              return []
            default:
              return []
          }
        },
      },
    })
  })
  await page.goto('/')
  await navigate(page, 'Discover')
  await page.getByRole('button', { name: /A Show/ }).click()
  await page.getByRole('button', { name: 'Subscribe', exact: true }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByRole('combobox', { name: 'Subscription source', exact: true }).selectOption('both')
  await dialog.getByRole('spinbutton', { name: 'Last episode / season total', exact: true }).fill('2')
  await dialog.getByRole('combobox', { name: 'Minimum resolution', exact: true }).selectOption('1080')
  await dialog.getByRole('checkbox', { name: 'WEB-DL', exact: true }).check()
  await dialog.getByRole('checkbox', { name: 'Download a better version when available', exact: true }).check()
  await dialog.getByRole('combobox', { name: 'Stop upgrades at resolution', exact: true }).selectOption('2160')
  await dialog.getByRole('button', { name: 'Create subscription', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Subscriptions', exact: true })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'A Show', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Files', exact: true }).click()
  await expect(dialog.getByRole('heading', { name: 'Episode 1 · Pilot' })).toBeVisible()
  await expect(dialog.getByRole('heading', { name: 'Downloads', exact: true })).toBeVisible()
  await expect(dialog.getByText('Local library', { exact: true })).toBeVisible()
  await expect(dialog.getByText('No files found', { exact: true })).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/subscription-files-en-dark.png', animations: 'disabled' })
  await page.keyboard.press('Escape')
  await expect(dialog).toHaveCount(0)
  page.once('dialog', (dialog) => dialog.accept())
  await page.getByRole('button', { name: 'Check completions', exact: true }).click()
  await expect(page.getByText('Subscriptions archived: 1.', { exact: true })).toBeVisible()
  await page.screenshot({
    path: 'test-results/ui/subscription-completion-reconcile-en.png',
    animations: 'disabled',
  })
  await page.getByRole('tabpanel').getByRole('button', { name: 'Settings', exact: true }).click()
  await expect(dialog.getByRole('combobox', { name: 'Subscription source', exact: true })).toHaveValue('both')
  await expect(dialog.getByRole('spinbutton', { name: 'Last episode / season total', exact: true })).toHaveValue('2')
  await expect(dialog.getByRole('combobox', { name: 'Minimum resolution', exact: true })).toHaveValue('1080')
  await expect(dialog.getByRole('checkbox', { name: 'WEB-DL', exact: true })).toBeChecked()
  await expect(dialog.getByRole('combobox', { name: 'Stop upgrades at resolution', exact: true })).toHaveValue('2160')
  await page.getByRole('button', { name: 'Close', exact: true }).click()
  await page.emulateMedia({ colorScheme: 'light' })
  await page.getByRole('tab', { name: 'RSS feeds', exact: true }).click()
  await page.getByRole('button', { name: 'Add RSS feed', exact: true }).click()
  await page.getByRole('textbox', { name: 'Feed name', exact: true }).fill('My private feed')
  await page
    .getByLabel('RSS / Torznab URL', { exact: true })
    .fill('https://tracker.example/rss?passkey=private-test-key')
  await page.getByLabel('Cookie header', { exact: true }).fill('uid=1; pass=cookie-secret')
  await page.getByLabel('Authorization header', { exact: true }).fill('Bearer feed-token')
  await page.screenshot({ path: 'test-results/ui/rss-form-en.png', animations: 'disabled' })
  await page.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'My private feed', exact: true })).toBeVisible()
  await expect(page.getByText('Cookie or Authorization headers saved', { exact: true })).toBeVisible()
  await expect(page.getByText('https://tracker.example/rss?passkey=private-test-key', { exact: true })).toHaveCount(0)
  await expect(page.getByText('cookie-secret', { exact: true })).toHaveCount(0)
  await expect(page.getByText('feed-token', { exact: true })).toHaveCount(0)
  await page.getByRole('tabpanel').getByRole('button', { name: 'Settings', exact: true }).click()
  await expect(page.getByLabel('RSS / Torznab URL', { exact: true })).toHaveValue('')
  await expect(page.getByLabel('RSS / Torznab URL', { exact: true })).toHaveAttribute(
    'placeholder',
    'Leave empty to keep the saved URL',
  )
  await expect(page.getByLabel('Cookie header', { exact: true })).toHaveValue('')
  await expect(page.getByLabel('Authorization header', { exact: true })).toHaveValue('')
  await page.getByRole('button', { name: 'Cancel', exact: true }).click()
  await page.getByRole('button', { name: 'Process feeds', exact: true }).click()
  await expect(page.getByText('Never', { exact: false })).toHaveCount(0)
  await page.getByRole('tab', { name: /Acquisition history/ }).click()
  await expect(page.getByText('Needs review', { exact: true })).toHaveCount(2)
  await page.screenshot({ path: 'test-results/ui/acquisitions-en.png', animations: 'disabled' })
  page.once('dialog', (dialog) => dialog.accept())
  await page.getByRole('button', { name: 'Allow retry', exact: true }).first().click()
  await expect(page.getByText('Retry allowed', { exact: true })).toBeVisible()
  const legacy = page.getByRole('article').filter({ hasText: 'Earlier title-level submission' })
  await legacy.getByRole('spinbutton', { name: 'Season', exact: true }).fill('1')
  await legacy.getByRole('spinbutton', { name: 'First episode', exact: true }).fill('2')
  await legacy.getByRole('spinbutton', { name: 'Last episode / season total', exact: true }).fill('2')
  page.once('dialog', (dialog) => dialog.accept())
  await legacy.getByRole('button', { name: 'Already in downloader', exact: true }).click()
  await expect(page.getByText('S01 E02', { exact: false })).toBeVisible()
  await expect(page.getByText('Submitted', { exact: true })).toBeVisible()
  await navigate(page, 'Appearance & language')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await expect(page.locator('.nav-item[aria-label="订阅"]')).toHaveCount(1)
  await navigate(page, '订阅')
  await expect(page.getByText('每 24 小时（跟随系统） · 搜索与 RSS', { exact: true })).toBeVisible()
  await page.getByText('社区订阅', { exact: true }).click()
  await page.getByRole('button', { name: '刷新关注', exact: true }).click()
  await expect(page.getByText('已添加 1 个订阅', { exact: true })).toBeVisible()
  const community = page.locator('.community')
  await community.getByRole('searchbox', { name: zhHans.subscriptionCommunityQuery, exact: true }).fill('A Show')
  await community.getByRole('combobox', { name: zhHans.subscriptionCommunityGenre, exact: true }).selectOption('18')
  await community.getByRole('spinbutton', { name: zhHans.subscriptionCommunityMinRating, exact: true }).fill('5')
  await community.getByRole('button', { name: zhHans.searchAction, exact: true }).click()
  const shared = community.getByRole('article').filter({
    has: page.getByRole('heading', { name: 'A Show community', exact: true }),
  })
  await shared.getByRole('button', { name: zhHans.subscriptionFollowAuthor, exact: true }).click()
  await expect(shared.getByRole('button', { name: zhHans.subscriptionUnfollowAuthor, exact: true })).toBeVisible()
  await shared.getByRole('button', { name: zhHans.subscriptionCommunityReview, exact: true }).click()
  await expect(dialog.getByRole('textbox', { name: zhHans.query, exact: true })).toHaveValue('Community draft')
  await dialog.getByRole('button', { name: zhHans.cancel, exact: true }).click()
  const publish = community.locator('.community-publish')
  await publish.locator('summary').click()
  await publish.getByRole('combobox', { name: zhHans.subscriptionCommunityQuery, exact: true }).selectOption('tv:42:1')
  await publish.getByRole('textbox', { name: zhHans.subscriptionPublishTitle, exact: true }).fill('Fixture watch list')
  await publish.getByRole('textbox', { name: zhHans.subscriptionPublishAuthor, exact: true }).fill('Fixture author')
  await publish.getByRole('button', { name: zhHans.subscriptionPublish, exact: true }).click()
  const owned = community.getByRole('article').filter({
    has: page.getByRole('heading', { name: 'Fixture watch list', exact: true }),
  })
  await expect(owned).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/subscription-community-followed-zh-Hans.png', animations: 'disabled' })
  page.once('dialog', (dialog) => dialog.accept())
  await owned.getByRole('button', { name: zhHans.subscriptionWithdraw, exact: true }).click()
  await expect(owned).toHaveCount(0)
  await page.emulateMedia({ colorScheme: 'light' })
  await page.getByRole('button', { name: '文件', exact: true }).click()
  await expect(dialog.getByRole('heading', { name: '第 1 集 · Pilot' })).toBeVisible()
  await expect(dialog.getByText('/library/A Show/Season 01/A Show - S01E01.mkv', { exact: true })).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/subscription-files-zh-Hans-light.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: '关闭', exact: true }).click()
  await expect(dialog).toHaveCount(0)
  await page.emulateMedia({ colorScheme: 'dark' })
  page.once('dialog', (dialog) => dialog.accept())
  await page.getByRole('button', { name: '检查完成情况', exact: true }).click()
  await expect(page.getByText('已归档 1 个订阅。', { exact: true })).toBeVisible()
  await page.screenshot({
    path: 'test-results/ui/subscription-completion-reconcile-zh-Hans.png',
    animations: 'disabled',
  })
  await page.getByRole('tab', { name: 'RSS 订阅源', exact: true }).click()
  await expect(page.getByRole('button', { name: '处理订阅源', exact: true })).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/rss-zh-Hans-dark.png', animations: 'disabled' })
  await page.getByRole('tab', { name: '资源获取记录', exact: true }).click()
  await expect(page.getByText('允许重试', { exact: true })).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/acquisitions-zh-Hans-dark.png', animations: 'disabled' })
  expect(errors).toEqual([])
})
