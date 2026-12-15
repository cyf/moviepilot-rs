import { expect, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import { en as subscriptionCalendarEn, zhHans as subscriptionCalendarZhHans } from '../../src/shared/i18n'
import type { CommandPayload } from './fixtures'
import { navigate } from './navigate'

test.use({ timezoneId: 'America/Los_Angeles' })

for (const language of ['en', 'zh-Hans'] as const) {
  test(`calendar dates, filters, actions and refresh recovery in ${language}`, async ({ page }) => {
    const zh = language === 'zh-Hans',
      c = zh ? subscriptionCalendarZhHans : subscriptionCalendarEn,
      u = zh ? zhHans : en,
      warnings: string[] = []
    page.on('pageerror', (error) => warnings.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) warnings.push(message.text())
    })
    await page.addInitScript(initializeCalendarFixture, { language, zh })
    await page.goto('/')
    await navigate(page, zh ? '订阅' : 'Subscriptions')
    await page.getByRole('tab', { name: c.subscriptionCalendar, exact: true }).click()
    const calendar = page.getByRole('region', { name: c.subscriptionCalendar, exact: true })
    await expect(calendar.locator('.calendar-event')).toHaveCount(2)
    await expect(calendar.getByText('E02 · Episode two', { exact: true })).toBeVisible()
    await expect(calendar.getByText('E04 · Episode four', { exact: true })).toBeVisible()
    await expect(calendar.getByText(c.calendarLibrary_partial, { exact: true })).toBeVisible()
    await expect(calendar.getByText(c.calendarLibrary_missing, { exact: true })).toBeVisible()
    await expect(calendar.locator('.calendar-weekday').first()).toHaveText(zh ? '周一' : 'Mon')
    const initial = await page.evaluate(() => window.calendarFixture.requests.at(-1))
    expect(initial.include_paused).toBe(true)
    const firstDay = calendar.locator('.calendar-day').filter({ hasText: 'A Show' })
    await firstDay.click()
    await expect
      .poll(() => page.evaluate(() => window.calendarFixture.requests.at(-1).start))
      .toBe(`${initial.start.slice(0, 7)}-01`)
    await expect(calendar.locator('.calendar-event').first().locator('p').first()).toContainText(zh ? '1日' : '1,')
    await calendar.getByRole('button', { name: c.calendarAllDates, exact: true }).click()
    await calendar.getByRole('button', { name: c.calendarNext, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.calendarFixture.requests.at(-1).start)).not.toBe(initial.start)
    await calendar.getByRole('button', { name: c.calendarPrevious, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.calendarFixture.requests.at(-1).start)).toBe(initial.start)
    await calendar.getByRole('checkbox', { name: c.calendarPaused, exact: true }).uncheck()
    await expect(calendar.locator('.calendar-event')).toHaveCount(1)
    await calendar.getByRole('checkbox', { name: c.calendarPaused, exact: true }).check()
    await calendar.getByRole('combobox', { name: c.calendarTitle, exact: true }).selectOption('tv:42:1')
    await calendar.getByRole('button', { name: c.calendarRefresh, exact: true }).click()
    await expect(calendar.getByRole('button', { name: c.calendarRefreshing, exact: true })).toBeDisabled()
    expect(await page.evaluate(() => window.calendarFixture.refreshes)).toEqual(['tv:42:1'])
    await calendar.getByRole('button', { name: c.calendarCancel, exact: true }).click()
    await expect(calendar.getByRole('button', { name: c.calendarRefresh, exact: true })).toBeEnabled()
    await expect(
      page.getByRole('region', { name: c.jobHistory }).getByRole('heading', { name: c.subscriptionCalendar }),
    ).toBeVisible()
    await page.evaluate(() => (window.calendarFixture.fail = true))
    await calendar.getByRole('button', { name: c.calendarReload, exact: true }).click()
    await expect(calendar.getByRole('alert')).toContainText(zh ? '服务拒绝了凭据' : 'The service rejected')
    await expect(calendar.locator('.calendar-event')).toHaveCount(1)
    await page.evaluate(() => (window.calendarFixture.fail = false))
    await calendar.getByRole('button', { name: c.calendarReload, exact: true }).click()
    await expect(calendar.getByRole('alert')).toHaveCount(0)
    await page.evaluate(() => (window.calendarFixture.unknown = true))
    await calendar.getByRole('button', { name: c.calendarReload, exact: true }).click()
    await expect(calendar.getByText(c.calendarLibrary_unknown, { exact: true })).toBeVisible()
    await expect(calendar.getByText(c.calendarAvailable.replace('{count}', '1'), { exact: true })).toHaveCount(0)
    await page.evaluate(() => (window.calendarFixture.unknown = false))
    await calendar.getByRole('button', { name: c.calendarReload, exact: true }).click()
    await calendar.getByRole('button', { name: c.calendarAgenda, exact: true }).click()
    await expect(calendar.locator('.calendar-grid')).toHaveCount(0)
    await calendar.getByRole('button', { name: c.calendarMonth, exact: true }).click()
    await calendar.screenshot({ path: `test-results/ui/subscription-calendar-${language}.png`, animations: 'disabled' })
    const desktopSize = page.viewportSize()
    await page.setViewportSize({ width: 360, height: 900 })
    await expect(calendar.locator('.calendar-grid')).toBeVisible()
    expect(await calendar.evaluate((element) => element.scrollWidth)).toBeLessThanOrEqual(360)
    await page.screenshot({ path: `test-results/ui/subscription-calendar-360-${language}.png`, animations: 'disabled' })
    if (desktopSize) await page.setViewportSize(desktopSize)
    await calendar.getByRole('button', { name: c.calendarEdit, exact: true }).click()
    await expect(page.getByRole('dialog').getByRole('textbox', { name: u.query, exact: true })).toHaveValue('A Show')
    await page
      .getByRole('dialog')
      .getByRole('button', { name: zh ? '取消' : 'Cancel', exact: true })
      .click()
    await calendar.getByRole('button', { name: c.calendarDetails, exact: true }).click()
    await expect(page.getByRole('dialog').getByRole('heading', { name: 'A Show', exact: true })).toBeVisible()
    await page
      .getByRole('dialog')
      .getByRole('button', { name: zh ? '关闭' : 'Close', exact: true })
      .click()
    await calendar.getByRole('button', { name: c.calendarSearch, exact: true }).click()
    await expect(page.getByRole('heading', { name: u.search, exact: true })).toBeVisible()
    expect(warnings).toEqual([])
  })
}

test('calendar ignores late filter responses and month summaries include later pages', async ({ page }) => {
  // Hold one response while a different filter finishes first.
  await page.addInitScript(initializeCalendarFixture1)
  await page.goto('/')
  await navigate(page, 'Subscriptions')
  await page.getByRole('tab', { name: 'Calendar', exact: true }).click()
  const calendar = page.getByRole('region', { name: 'Calendar', exact: true })
  await expect(calendar.locator('.calendar-preview').getByText('Final Film', { exact: true })).toBeVisible()
  await calendar.getByRole('button', { name: 'Next releases', exact: true }).click()
  await expect(calendar.locator('.calendar-event h3')).toHaveText('Final Film')
  await calendar.getByRole('combobox', { name: 'Media type', exact: true }).selectOption('tv')
  await expect.poll(() => page.evaluate(() => typeof window.calendarFixture.release)).toBe('function')
  await calendar.getByRole('combobox', { name: 'Media type', exact: true }).selectOption('movie')
  await expect(calendar.locator('.calendar-event h3')).toHaveText('Film selection')
  await page.evaluate(() => window.calendarFixture.release())
  await expect(calendar.locator('.calendar-event h3')).toHaveText('Film selection')
})

declare global {
  interface Window {
    calendarFixture: ReturnType<typeof initializeCalendarFixture> & ReturnType<typeof initializeCalendarFixture1>
  }
}

function initializeCalendarFixture({ language, zh }: { language: 'en' | 'zh-Hans'; zh: boolean }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const media = (id: number, kind: string, title: string) => ({
    id,
    kind,
    title,
    original_title: title,
    year: '2026',
    overview: '',
    poster: null,
    backdrop: null,
    rating: 8,
  })
  const tv = media(42, 'tv', 'A Show'),
    film = media(7, 'movie', 'A Film')
  const subscriptions = [tv, film].map((item) => ({
    id: item.kind === 'tv' ? 'tv:42:1' : 'movie:7',
    revision: '1',
    media: item,
    query: item.title,
    min_seeders: 0,
    required: '',
    excluded: '',
    interval_minutes: 60,
    enabled: item.kind === 'tv',
    last_run: null,
    season: item.kind === 'tv' ? 1 : null,
    start_episode: 1,
    end_episode: null,
    episode_policy: 'manual',
    source: 'search',
    quality: { min_resolution: 0, max_resolution: 0, sources: [], allow_upgrades: false, upgrade_until: 0 },
  }))
  const fixture = {
    requests: [],
    fail: false,
    hold: false,
    unknown: false,
    release: null as (() => void) | null,
    jobs: [],
    paged: false,
    refreshes: [],
  }
  Object.assign(window, { calendarFixture: fixture })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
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
              language,
              theme: zh ? 'dark' : 'light',
              media_server_url: '',
              media_server_kind: 'jellyfin',
            }
          case 'secret_status':
            return { tmdb_token: true }
          case 'dashboard':
            return { subscriptions: 2, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'subscriptions':
            return copy(subscriptions)
          case 'jobs':
            return copy(fixture.jobs)
          case 'subscription_progress':
            return []
          case 'subscription_calendar': {
            const r = copy(args.request)
            fixture.requests.push(r)
            if (fixture.hold && r.media_kind === 'tv') await new Promise<void>((resolve) => (fixture.release = resolve))
            if (fixture.fail) throw { code: 'authentication', message: 'English provider error' }
            const prefix = r.start.slice(0, 7),
              event = (item) => ({
                id: item.id,
                subscription_id: item.id,
                media: item.media,
                enabled: item.enabled,
                date: `${prefix}-01`,
                season: item.season,
                episodes:
                  item.media.kind === 'tv'
                    ? [
                        {
                          season: 1,
                          episode: 2,
                          title: 'Episode two',
                          air_date: `${prefix}-01`,
                          runtime_minutes: 45,
                        },
                        {
                          season: 1,
                          episode: 4,
                          title: 'Episode four',
                          air_date: `${prefix}-01`,
                          runtime_minutes: 45,
                        },
                      ]
                    : [],
                runtime_minutes: 90,
                acquired: 1,
                available: item.media.kind === 'tv' ? 1 : 0,
                upgrades: 1,
                availability: fixture.unknown ? 'unknown' : item.media.kind === 'tv' ? 'partial' : 'missing',
                needs_review: false,
                stale: false,
                snapshot_at: '2026-10-21T01:00:00Z',
              })
            let items = subscriptions
              .filter(
                (item) =>
                  (!r.subscription_id || item.id === r.subscription_id) &&
                  (!r.media_kind || item.media.kind === r.media_kind) &&
                  (r.include_paused || item.enabled),
              )
              .map(event)
              .filter((item) => item.date >= r.start && item.date <= r.end)
            const releases = items.reduce((count, item) => count + (item.episodes.length || 1), 0)
            const days = items.length
              ? [
                  {
                    date: `${prefix}-01`,
                    events: items.length,
                    releases,
                    titles: items.map((item) => item.media.title),
                  },
                ]
              : []
            if (fixture.paged) {
              days.push({ date: `${prefix}-25`, events: 1, releases: 1, titles: ['Final Film'] })
              if (r.page === 2) if (!subscriptions[1]) throw new Error('Missing second subscription fixture')
              items = [
                {
                  ...event(subscriptions[1]),
                  id: 'last',
                  media: media(99, 'movie', 'Final Film'),
                  date: `${prefix}-25`,
                },
              ]
            }
            return {
              items,
              days,
              issues: [],
              undated: 1,
              total: fixture.paged ? 51 : items.length,
              page: r.page,
              pages: fixture.paged ? 2 : items.length ? 1 : 0,
              today: new Date().toISOString().slice(0, 10),
              refresh_needed: true,
            }
          }
          case 'refresh_subscription_calendar':
            fixture.refreshes.push(args.id)
            fixture.jobs = [
              {
                id: 'calendar-job',
                kind: 'subscription_calendar',
                title: 'Subscription calendar',
                state: 'running',
                detail: '',
                localized_detail: null,
                created_at: '2026-10-21T00:00:00Z',
                finished_at: null,
              },
            ]
            return copy(fixture.jobs[0])
          case 'cancel_job':
            fixture.jobs[0].state = 'cancelled'
            return
          case 'media_details':
            return {
              media: args.id === 42 ? tv : film,
              release_date: '',
              tagline: '',
              runtime_minutes: null,
              genres: [],
              studios: [],
              countries: [],
              imdb_id: null,
              tvdb_id: null,
              directors: [],
              writers: [],
              cast: [],
              status: 'unknown',
              seasons: [],
              episode_count: null,
              next_episode: null,
            }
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

function initializeCalendarFixture1() {
  Object.defineProperty(window, 'isTauri', { value: true })
  const f = { release: null as (() => void) | null, requests: [] }
  Object.assign(window, { calendarFixture: f })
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
        const { type, args } = payload.command
        if (type === 'get_settings')
          return {
            language: 'en',
            theme: 'light',
            tmdb_url: 'https://api.themoviedb.org/3',
            prowlarr_url: '',
            qbittorrent_url: '',
            qbittorrent_username: '',
            library_path: '',
            path_mappings: [],
            media_server_url: '',
            media_server_kind: 'jellyfin',
          }
        if (type === 'secret_status') return {}
        if (type === 'dashboard') return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
        if (type === 'subscription_calendar') {
          const r = args.request
          f.requests.push(r)
          if (r.media_kind === 'tv') await new Promise<void>((resolve) => (f.release = resolve))
          const prefix = r.start.slice(0, 7),
            title =
              r.media_kind === 'movie'
                ? 'Film selection'
                : r.media_kind === 'tv'
                  ? 'Late TV selection'
                  : 'First selection'
          return {
            items: [
              {
                id: '1',
                subscription_id: '1',
                media: {
                  id: 1,
                  kind: 'movie',
                  title: r.page === 2 ? 'Final Film' : title,
                  year: '2026',
                  poster: null,
                },
                enabled: true,
                date: `${prefix}-25`,
                season: null,
                episodes: [],
                runtime_minutes: null,
                acquired: 0,
                available: 0,
                upgrades: 0,
                availability: 'missing',
                needs_review: false,
                stale: false,
                snapshot_at: null,
              },
            ],
            days: [{ date: `${prefix}-25`, events: 1, releases: 1, titles: ['Final Film'] }],
            issues: [],
            undated: 0,
            total: 51,
            page: r.page,
            pages: 2,
            today: r.start,
            refresh_needed: false,
          }
        }
        return []
      },
    },
  })

  return f
}
