import { expect, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type { CommandPayload, FixtureJob } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`subscription intervals, per-title search status and cancellation in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const warnings: string[] = []
    page.on('pageerror', (error) => warnings.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) warnings.push(message.text())
    })
    await page.addInitScript(initializeSearchFixture, { language })
    await page.goto('/')
    await navigate(page, c.settingsAutomation)
    const system = page.getByRole('spinbutton', { name: c.subscriptionSystemInterval, exact: true })
    await expect(system).toHaveValue('24')
    await system.fill('0')
    expect(await system.evaluate((element: HTMLInputElement) => element.validity.valid)).toBe(false)
    await system.fill('8760')
    expect(await system.evaluate((element: HTMLInputElement) => element.validity.valid)).toBe(true)
    await system.fill('13')
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect
      .poll(() => page.evaluate(() => window.searchFixture.settings.subscription_search_interval_hours))
      .toBe(13)
    await navigate(page, c.subscriptions)
    const card = (id: number) =>
      page
        .locator('.subscription-card')
        .filter({ has: page.getByRole('heading', { name: `Title ${id}`, exact: true }) })
    await expect(card(42)).toContainText(language === 'en' ? 'Every 13 hours (system)' : '每 13 小时（跟随系统）')
    await expect(card(44).getByRole('button', { name: c.subscriptionSearchNow, exact: true })).toBeDisabled()
    await card(43).getByRole('button', { name: c.settings, exact: true }).click()
    const dialog = page.getByRole('dialog')
    await expect(dialog.getByRole('combobox', { name: c.subscriptionSchedule, exact: true })).toHaveValue('custom')
    await expect(dialog.getByRole('combobox', { name: c.subscriptionScheduleUnit, exact: true })).toHaveValue('minutes')
    await expect(dialog.getByRole('spinbutton', { name: c.subscriptionScheduleValue, exact: true })).toHaveValue('65')
    await dialog.getByRole('combobox', { name: c.subscriptionScheduleUnit, exact: true }).selectOption('hours')
    await expect(dialog.getByRole('spinbutton', { name: c.subscriptionScheduleValue, exact: true })).toHaveValue('2')
    await dialog.getByRole('spinbutton', { name: c.subscriptionScheduleValue, exact: true }).fill('8760')
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.searchFixture.subscriptions[1].interval_minutes)).toBe(525600)
    await card(43).getByRole('button', { name: c.settings, exact: true }).click()
    await dialog.getByRole('combobox', { name: c.subscriptionSchedule, exact: true }).selectOption('system')
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.searchFixture.subscriptions[1].interval_minutes)).toBeNull()
    await card(42).getByRole('button', { name: c.subscriptionSearchNow, exact: true }).click()
    await expect(card(42).getByRole('status')).toContainText(c.statusQueued)
    await expect(card(42).getByRole('button', { name: c.subscriptionSearchNow, exact: true })).toHaveCount(0)
    await card(42).getByRole('button', { name: c.cancelJob, exact: true }).click()
    await expect(card(42).getByRole('status')).toContainText(c.statusCancelled)
    expect(await page.evaluate(() => window.searchFixture.cancelled)).toEqual(['job-1'])
    await page.evaluate(() => {
      window.searchFixture.fail = true
    })
    await card(42).getByRole('button', { name: c.subscriptionSearchNow, exact: true }).click()
    await expect(page.getByRole('alert')).toContainText(c.errorSubscriptionSearchLimit)
    await expect(card(42).getByRole('status')).toContainText(c.statusCancelled)
    await page.evaluate(() => {
      window.searchFixture.fail = false
    })
    await card(42).getByRole('button', { name: c.subscriptionSearchNow, exact: true }).click()
    await expect(card(42).getByRole('status')).toContainText(c.statusQueued)
    expect(await page.evaluate(() => window.searchFixture.starts)).toEqual(['movie:42', 'movie:42'])
    await card(42).getByRole('button', { name: c.subscriptionActivity, exact: true }).click()
    await expect(dialog.getByText(c.statusQueued, { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: c.subscriptionActivityMore, exact: true }).click()
    await expect(dialog.getByText(c.statusCancelled, { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.subscriptionChange_created, { exact: true })).toBeVisible()
    const sources = dialog.locator('details').filter({ hasText: c.subscriptionSearchSources }).first()
    await sources.getByText(c.subscriptionSearchSources, { exact: true }).click()
    await expect(sources.getByText('Prowlarr', { exact: true })).toBeVisible()
    await expect(sources.getByText(c.subscriptionSearchSource_deferred, { exact: true })).toBeVisible()
    await expect(sources.getByText(c.subscriptionSearchSource_failed, { exact: true })).toBeVisible()
    const download = page.waitForEvent('download')
    await dialog.getByRole('button', { name: c.subscriptionDownloadLog, exact: true }).click()
    expect((await download).suggestedFilename()).toBe('moviepilot-subscription.log')
    await page.screenshot({ path: `test-results/ui/subscription-activity-${language}.png`, animations: 'disabled' })
    await sources.getByText(c.subscriptionSearchSources, { exact: true }).click()
    await dialog.getByText(c.subscriptionSearchLog, { exact: true }).click()
    const log = dialog.getByRole('region', { name: c.subscriptionSearchLog, exact: true })
    await expect(log).toContainText('[queued]')
    await page.evaluate(() => {
      const fixture = window.searchFixture
      fixture.jobs[0].state = 'completed'
      fixture.jobs[0].detail = 'Search finished'
      fixture.emitJobs()
    })
    await expect(log).toContainText('[completed] Search finished')
    await expect(dialog.locator('.activity-list > li .activity-heading > .badge').first()).toHaveText(c.statusCompleted)
    await page.screenshot({ path: `test-results/ui/subscription-log-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    await expect(dialog).toHaveCount(0)
    await page.screenshot({ path: `test-results/ui/subscription-search-${language}.png`, animations: 'disabled' })
    expect(warnings).toEqual([])
  })
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`deferred subscription sites expose an automatic retry in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await page.addInitScript(initializeSearchFixture, { language })
    await page.goto('/')
    await navigate(page, c.subscriptions)
    await page.evaluate(() => {
      window.searchFixture.deferred = true
    })
    const card = page
      .locator('.subscription-card')
      .filter({ has: page.getByRole('heading', { name: 'Title 42', exact: true }) })
    await card.getByRole('button', { name: c.subscriptionSearchNow, exact: true }).click()
    const retryAt = await page.evaluate(
      ({ language, value }) =>
        new Date(value).toLocaleString(language, {
          month: 'short',
          day: 'numeric',
          hour: '2-digit',
          minute: '2-digit',
        }),
      { language, value: '2026-10-22T01:15:00Z' },
    )
    const message = c.subscriptionSearchDeferred.replace('{sites}', '2').replace('{retryAt}', retryAt)
    await expect(card.getByRole('status')).toContainText(message)
    await expect(page.getByRole('region', { name: c.jobHistory })).toContainText(message)
    await page.screenshot({
      path: `test-results/ui/subscription-search-deferred-${language}.png`,
      animations: 'disabled',
    })
  })
}

declare global {
  interface Window {
    searchFixture: ReturnType<typeof initializeSearchFixture>
  }
}

function initializeSearchFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const callbacks = new Map<number, (event: unknown) => void>()
  let listener = 0
  let nextCallback = 0
  const media = (id: number) => ({
    id,
    kind: 'movie',
    title: `Title ${id}`,
    original_title: `Title ${id}`,
    year: '2026',
    overview: '',
    poster: null,
    backdrop: null,
    rating: 8,
  })
  const state = {
    settings: {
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
      subscription_search_interval_hours: 24,
    },
    subscriptions: [42, 43, 44].map((id) => ({
      id: `movie:${id}`,
      revision: 'revision-1',
      media: media(id),
      query: `Title ${id}`,
      min_seeders: 0,
      required: '',
      excluded: '',
      text_match_mode: 'terms',
      interval_minutes: id === 43 ? 65 : null,
      enabled: true,
      last_run: null,
      source: id === 44 ? 'rss' : 'search',
      source_policy: { site_ids: null, include_prowlarr: true, allow_partial: true, rss_feed_ids: null },
      season: null,
      start_episode: 1,
      end_episode: null,
      episode_policy: 'manual',
      completion_policy: 'keep_watching',
      quality: {
        min_resolution: 0,
        max_resolution: 0,
        sources: [],
        allow_upgrades: false,
        upgrade_until: 0,
        rule_groups: [],
      },
    })),
    jobs: [] as FixtureJob[],
    starts: [] as string[],
    cancelled: [] as string[],
    fail: false,
    deferred: false,
    emitJobs: () =>
      callbacks.get(listener)?.({ event: 'engine-event', id: 1, payload: { generation: 1, topic: 'jobs' } }),
  }
  Object.assign(window, { searchFixture: state })
  Object.defineProperty(window, '__TAURI_INTERNALS__', {
    value: {
      transformCallback: (callback: (event: unknown) => void) => {
        callbacks.set(++nextCallback, callback)
        return nextCallback
      },
      invoke: async (command: string, payload: CommandPayload & { handler: number; event: string }) => {
        if (command === 'server_selection') {
          const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
          const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
          return {
            target: 'local',
            endpoint: null,
            session: { target: 'local', endpoint: null, generation: 1, settings },
          }
        }
        if (command === 'plugin:event|listen') {
          if (payload.event === 'engine-event') listener = payload.handler
          return 1
        }
        if (command === 'plugin:event|unlisten') return
        const { type, args } = payload.command
        switch (type) {
          case 'get_settings':
            return structuredClone(state.settings)
          case 'save_settings':
            state.settings = structuredClone(args.settings)
            return
          case 'secret_status':
            return {}
          case 'dashboard':
            return {
              subscriptions: state.subscriptions.length,
              library_items: 0,
              active_jobs: state.jobs.filter((j) => ['queued', 'running'].includes(j.state)).length,
              recent_jobs: state.jobs,
            }
          case 'server_media_counts':
            return {
              totals: { movies: null, shows: null, episodes: null, music: null },
              monthly: { movies: 0, shows: 0, episodes: 0, music: 0 },
              week: [],
            }
          case 'system_activity':
            return { cpu_percent: 0, received_per_second: 0, sent_per_second: 0 }
          case 'subscriptions':
            return structuredClone(state.subscriptions)
          case 'save_subscription':
            state.subscriptions = state.subscriptions.map((s) =>
              s.id === args.subscription.id ? JSON.parse(JSON.stringify(args.subscription)) : s,
            )
            return
          case 'jobs':
            return structuredClone(state.jobs)
          case 'subscription_activity': {
            const jobs = state.jobs.filter((job) => job.subscription_search?.subscription_id === args.id)
            return {
              searches: structuredClone(args.before ? jobs.slice(1) : jobs.slice(0, 1)),
              changes: args.before ? [{ id: 'created-42', at: '2026-10-20T00:00:00Z', kind: 'created' }] : [],
              completion: null,
              next_cursor: !args.before && jobs.length > 1 ? jobs[0].id : null,
            }
          }
          case 'subscription_search_log':
            return state.jobs
              .filter((job) => job.subscription_search?.subscription_id === args.id)
              .map((job) => `${job.created_at} [${job.state}] ${job.detail}`)
              .join('\n')
          case 'release_rule_library':
            return { catalog: { revision: '', rules: [], groups: [] }, builtins: [] }
          case 'start_subscription_search': {
            if (state.fail) throw { code: 'subscription_search_limit', message: 'Queue full' }
            state.starts.push(args.id)
            const job: FixtureJob = {
              id: `job-${state.starts.length}`,
              kind: 'subscription',
              title: 'Title 42',
              state: 'queued',
              detail: state.deferred ? 'Waiting for deferred site search budgets.' : '',
              localized_detail: state.deferred
                ? {
                    kind: 'subscription_search_deferred' as const,
                    retry_at: '2026-10-22T01:15:00Z',
                    sites: 2,
                  }
                : null,
              created_at: '2026-10-22T01:00:00Z',
              subscription_search: {
                subscription_id: args.id,
                revision: 'revision-1',
                trigger: 'manual',
                started_at: null,
                finished_at: null,
                error_code: state.deferred ? 'site_search_deferred' : null,
                position: 0,
                pending_site_ids: state.deferred ? ['site-a', 'site-b'] : null,
                deferred_until: state.deferred ? '2026-10-22T01:15:00Z' : null,
                sources:
                  state.starts.length === 2
                    ? [
                        {
                          site_id: null,
                          name: 'Prowlarr',
                          state: 'completed',
                          candidates: 3,
                          error_code: null,
                          retry_at: null,
                        },
                        {
                          site_id: 'site-a',
                          name: 'Cinema',
                          state: 'deferred',
                          candidates: null,
                          error_code: null,
                          retry_at: '2026-10-22T01:15:00Z',
                        },
                        {
                          site_id: 'site-b',
                          name: 'Archive',
                          state: 'failed',
                          candidates: null,
                          error_code: 'authentication',
                          retry_at: null,
                        },
                      ]
                    : [],
              },
            }
            state.jobs.unshift(job)
            return structuredClone(job)
          }
          case 'cancel_job': {
            state.cancelled.push(args.id)
            const job = state.jobs.find((j) => j.id === args.id)
            job.state = 'cancelled'
            job.subscription_search.finished_at = '2026-10-22T01:01:00Z'
            job.subscription_search.error_code = 'cancelled'
            return
          }
          default:
            return []
        }
      },
    },
  })

  return state
}
