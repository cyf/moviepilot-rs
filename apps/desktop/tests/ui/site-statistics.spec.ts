import { expect, test } from '@playwright/test'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`account snapshots, retry, schedule and cancellation in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeSiteStatsFixture, { language })
    await page.goto('/')
    const openSites = () => navigate(page, c.sites)
    await openSites()
    const panel = page.getByRole('region', { name: c.siteStats, exact: true })
    const aggregate = panel.getByRole('region', { name: c.siteStatsAggregate, exact: true })
    await expect(aggregate).toBeVisible()
    const aggregateMetric = (label: string) =>
      aggregate.locator('.aggregate-grid > div').filter({ has: page.getByText(label, { exact: true }) })
    await expect(aggregateMetric(c.siteStatsAggregateSites).locator('dd')).toHaveText('3')
    await expect(aggregateMetric(c.siteStatsAggregateAccounts).locator('dd')).toHaveText('3')
    await expect(aggregateMetric(c.siteStatsAggregateUploaded).locator('dd')).toHaveText('24 GiB')
    await expect(aggregateMetric(c.siteStatsAggregateDownloaded).locator('dd')).toHaveText('6 GiB')
    await expect(aggregateMetric(c.siteStatsAggregateLowRatio).locator('dd')).toHaveText('0')
    await expect(aggregateMetric(c.siteStatsAggregateUnread).locator('dd')).toHaveText(c.siteStatsUnknown)
    await expect(
      aggregate.getByText(c.siteStatsAggregateStatus.replace('{stale}', '0').replace('{unknown}', '3'), {
        exact: true,
      }),
    ).toBeVisible()
    await panel.getByRole('button', { name: c.siteStatsSchedule, exact: true }).click()
    await expect(panel.getByRole('checkbox', { name: c.siteStatsScheduled, exact: true })).not.toBeChecked()
    await panel.getByRole('checkbox', { name: 'Nexus', exact: true }).check()
    await panel.getByRole('checkbox', { name: c.siteStatsScheduled, exact: true }).check()
    await panel.getByRole('spinbutton', { name: c.siteStatsInterval, exact: true }).fill('60')
    await panel.getByRole('button', { name: c.siteStatsSaveSchedule, exact: true }).click()
    await expect(panel.getByRole('status')).toHaveText(c.siteStatsScheduleSaved)
    expect(await page.evaluate(() => window.siteStatsFixture.policy.site_ids)).toEqual(['site-0'])
    const card = page.locator('.site-card').filter({ has: page.getByRole('heading', { name: 'Nexus', exact: true }) })
    await card.getByRole('button', { name: c.siteEdit.replace('{name}', 'Nexus'), exact: true }).click()
    const editor = page.getByRole('dialog', { name: c.siteEditTitle, exact: true })
    await expect(editor.getByRole('combobox', { name: c.siteAccountTemplate, exact: true })).toHaveValue('auto')
    await expect(editor.getByRole('checkbox', { name: c.siteCollectMessages, exact: true })).not.toBeChecked()
    await expect(editor.getByRole('checkbox', { name: c.siteRatioWarning, exact: true })).toBeChecked()
    await editor.getByRole('checkbox', { name: c.siteCollectMessages, exact: true }).check()
    await editor.getByRole('checkbox', { name: c.siteRatioWarning, exact: true }).uncheck()
    await editor.getByRole('combobox', { name: c.siteAccountTemplate, exact: true }).selectOption('pterclub')
    await expect(editor.getByText(c.siteAccountTemplateHint, { exact: true })).toBeVisible()
    await editor.getByRole('button', { name: c.save, exact: true }).click()
    await expect(editor).not.toBeVisible()
    const templateSave = await page.evaluate(() =>
      window.siteStatsFixture.calls.find((call) => call.type === 'save_site'),
    )
    expect(templateSave.args.config.account_template).toBe('pterclub')
    expect(templateSave.args.credential).toBeNull()
    expect(templateSave.args.config.collect_messages).toBe(true)
    expect(templateSave.args.config.warn_low_ratio).toBe(false)
    await card.getByRole('button', { name: c.siteStats, exact: true }).click()
    const dialog = page.getByRole('dialog', { name: c.siteStatsTitle.replace('{name}', 'Nexus'), exact: true })
    await expect(dialog).toBeVisible()
    await expect(aggregateMetric(c.siteStatsAggregateSites).locator('dd')).toHaveText('2')
    await expect(aggregateMetric(c.siteStatsAggregateAccounts).locator('dd')).toHaveText('2')
    await expect(
      aggregate.getByText(c.siteStatsAggregateStatus.replace('{stale}', '1').replace('{unknown}', '2'), {
        exact: true,
      }),
    ).toBeVisible()
    await expect(dialog.getByText('Alice 影迷', { exact: true })).toBeVisible()
    const metric = (label: string) =>
      dialog.locator('.statistics-grid > div').filter({ has: page.getByText(label, { exact: true }) })
    await expect(metric(c.siteStatsRatio).locator('dd')).toHaveText(c.siteStatsUnknown)
    await expect(
      dialog.getByText(c.siteUnreadCount.replace('{count}', c.siteStatsUnknown), { exact: true }),
    ).toBeVisible()
    await expect(metric(c.siteStatsBonus).locator('dd')).toHaveText('0')
    await expect(metric(c.siteStatsUploaded).locator('small')).toContainText('+1 GiB')
    await expect(dialog.getByRole('img', { name: c.siteStatsHistory, exact: true })).toBeVisible()
    await expect(dialog.getByRole('img', { name: c.siteStatsDistribution, exact: true })).toBeVisible()
    await dialog.locator('summary').click()
    await expect(dialog.getByRole('cell', { name: '20', exact: true })).toBeVisible()
    await page.evaluate(() => (window.siteStatsFixture.mode = 'failure'))
    await dialog.getByRole('button', { name: c.siteStatsRefresh, exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveText(c.errorAuthentication)
    await expect(dialog.getByText(c.siteStatsStale, { exact: true })).toBeVisible()
    await expect(dialog.getByText('Alice 影迷', { exact: true })).toBeVisible()
    await page.evaluate(() => (window.siteStatsFixture.mode = 'success'))
    await dialog.getByRole('button', { name: c.siteStatsRefresh, exact: true }).click()
    await expect(metric(c.siteStatsRatio).locator('dd')).toHaveText('0')
    await expect(metric(c.siteStatsSeedSize).locator('dd')).toHaveText(c.siteStatsUnknown)
    await expect(dialog.getByRole('alert')).toHaveText(c.errorSiteStatsIncomplete)
    const message = dialog.locator('.site-messages details').filter({ hasText: 'Welcome 欢迎' })
    await message.locator('summary').click()
    await expect(message.locator('p')).toHaveText('Hello 影迷 🎬\n<script>literal text</script>')
    await expect(message.locator('script,img,a')).toHaveCount(0)
    await expect(dialog.getByText(c.siteUnreadCount.replace('{count}', '2'), { exact: true })).toBeVisible()
    await dialog
      .locator('.site-messages')
      .screenshot({ path: `test-results/ui/site-messages-${language}.png`, animations: 'disabled' })
    await page.evaluate(() => (window.siteStatsFixture.mode = 'reported'))
    await dialog.getByRole('button', { name: c.siteStatsRefresh, exact: true }).click()
    await expect(metric(c.siteStatsSeedSize).locator('dd')).toHaveText('5 TiB')
    await expect(metric(c.siteStatsSeeding).locator('dd')).toHaveText('470')
    await expect(dialog.getByText(c.siteStatsReported, { exact: true })).toBeVisible()
    await expect(dialog.getByRole('alert').filter({ hasText: c.errorSiteMessagesResponse })).toBeVisible()
    await expect(dialog.getByRole('alert').filter({ hasText: c.errorSiteMessagesAck })).toBeVisible()
    await dialog.screenshot({ path: `test-results/ui/nexus-account-summary-${language}.png`, animations: 'disabled' })
    await page.evaluate(() => (window.siteStatsFixture.mode = 'zero'))
    await dialog.getByRole('button', { name: c.siteStatsRefresh, exact: true }).click()
    await expect(dialog.getByText(c.siteUnreadCount.replace('{count}', '0'), { exact: true })).toBeVisible()
    await expect(dialog.locator('.site-messages details')).toHaveCount(0)
    await page.evaluate(() => (window.siteStatsFixture.mode = 'hold'))
    await dialog.getByRole('button', { name: c.siteStatsRefresh, exact: true }).click()
    await expect(dialog.getByRole('status')).toHaveText(c.siteStatsRunning)
    await dialog.getByRole('button', { name: c.cancelJob, exact: true }).click()
    await expect(dialog.getByRole('alert').filter({ hasText: c.errorCancelled })).toBeVisible()
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    await page.reload()
    await openSites()
    await panel.getByRole('button', { name: c.siteStatsSchedule, exact: true }).click()
    await expect(panel.getByRole('checkbox', { name: c.siteStatsScheduled, exact: true })).toBeChecked()
    await expect(panel.getByRole('spinbutton', { name: c.siteStatsInterval, exact: true })).toHaveValue('60')
    await card.getByRole('button', { name: c.siteEdit.replace('{name}', 'Nexus'), exact: true }).click()
    await expect(editor.getByRole('combobox', { name: c.siteAccountTemplate, exact: true })).toHaveValue('pterclub')
    await expect(editor.getByRole('checkbox', { name: c.siteCollectMessages, exact: true })).toBeChecked()
    await expect(editor.getByRole('checkbox', { name: c.siteRatioWarning, exact: true })).not.toBeChecked()
    await editor.getByRole('combobox', { name: c.siteType, exact: true }).selectOption('torrent_leech')
    await expect(editor.getByRole('checkbox', { name: c.siteCollectMessages, exact: true })).toBeDisabled()
    await expect(editor.getByRole('checkbox', { name: c.siteCollectMessages, exact: true })).not.toBeChecked()
    await expect(editor.getByText(c.errorSiteMessagesUnsupported, { exact: true })).toBeVisible()
    await editor.getByRole('button', { name: c.close, exact: true }).click()
    const paused = page
      .locator('.site-card')
      .filter({ has: page.getByRole('heading', { name: 'Paused', exact: true }) })
    await paused.getByRole('button', { name: c.siteStats, exact: true }).click()
    await expect(page.getByRole('dialog').getByRole('button', { name: c.siteStatsRefresh, exact: true })).toBeDisabled()
    await page.getByRole('dialog').getByRole('button', { name: c.close, exact: true }).click()
    await page.evaluate(() => (window.siteStatsFixture.mode = 'conflict'))
    await panel.getByRole('button', { name: c.siteStatsSaveSchedule, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorSiteStatsChanged)
    await navigate(page, c.notifications)
    await expect(page.locator('.inbox-row').filter({ hasText: 'Hello 影迷 🎬' })).toContainText(
      '<script>literal text</script>',
    )
    await expect(page.locator('.inbox-row').filter({ hasText: 'Hello 影迷 🎬' }).locator('p')).toHaveCSS(
      'white-space',
      'pre-wrap',
    )
    await expect(
      page.locator('.inbox-row').filter({ hasText: language === 'en' ? 'Low share ratio' : '分享率较低' }),
    ).toBeVisible()
    await expect(
      page.locator('.inbox-row').filter({ hasText: language === 'en' ? '2 unread messages' : '2 条未读消息' }),
    ).toBeVisible()
    await navigate(page, c.workflows)
    await page.getByRole('button', { name: c.newWorkflow, exact: true }).click()
    await page.getByRole('dialog').getByRole('combobox', { name: c.workflowTrigger, exact: true }).selectOption('event')
    await expect(page.getByRole('dialog').locator('option[value="site_refreshed"]')).toHaveText(c.event_site_refreshed)
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    siteStatsFixture: ReturnType<typeof initializeSiteStatsFixture>
  }
}

function initializeSiteStatsFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const sites =
    JSON.parse(sessionStorage.getItem('site.stats.sites') ?? 'null') ??
    ['Nexus', 'Paused', 'M-Team'].map((name, index) => ({
      config: {
        id: `site-${index}`,
        name,
        url: 'https://tracker.example',
        kind: index === 2 ? 'mtorrent' : 'nexus_php',
        enabled: index !== 1,
        priority: index,
        user_agent: '',
        timeout_seconds: 15,
        max_pages: 1,
        imdb_search_area: null,
        downloader_id: null,
        account_template: 'auto',
      },
      revision: 'revision',
      credential_saved: true,
      last_checked: null,
      last_error: null,
      last_results: null,
      truncated: false,
    }))
  const account = {
    user_id: '42',
    username: 'Alice 影迷',
    level: 'Power User',
    joined_at: '2024-01-01',
    uploaded: 8 * 1024 ** 3,
    downloaded: 2 * 1024 ** 3,
    ratio: null,
    ratio_infinite: false,
    bonus: 0,
    seeding: 2,
    leeching: null,
    seeding_bytes: 3 * 1024 ** 3,
    distribution: [
      { seeders: 1, bytes: 1024 ** 3 },
      { seeders: 20, bytes: 2 * 1024 ** 3 },
    ],
    seeding_complete: true,
    seeding_error: null,
    unread_messages: null,
    messages: [],
    messages_error: null,
    messages_ack_error: null,
  }
  const snapshot = (site: string, day: string, up: number) => ({
    site_id: site,
    account_key: `account-${site}`,
    observed_at: `${day}T10:00:00Z`,
    day,
    account: { ...copy(account), uploaded: up },
  })
  const fixture = {
    calls: [] as FixtureCommand[],
    mode: 'success',
    polls: 0,
    targets: [] as string[],
    records: sites.map((site) => ({
      site_id: site.config.id,
      stale: false,
      latest: snapshot(site.config.id, '2026-10-24', 8 * 1024 ** 3),
      history: [
        snapshot(site.config.id, '2026-10-23', 7 * 1024 ** 3),
        snapshot(site.config.id, '2026-10-24', 8 * 1024 ** 3),
      ],
      last_attempt_at: null,
      last_error: null,
      running_job: null,
    })),
    policy: JSON.parse(sessionStorage.getItem('site.stats.policy') ?? 'null') ?? {
      revision: 'initial',
      enabled: false,
      interval_minutes: 360,
      site_ids: ['removed-site'],
    },
  }
  Object.assign(window, { siteStatsFixture: fixture })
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
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'sites':
            return copy(sites)
          case 'save_site': {
            const site = sites.find((site) => site.config.id === request.args.config.id)
            site.config = copy(request.args.config)
            site.revision = crypto.randomUUID()
            fixture.records.find((record) => record.site_id === site.config.id).stale = true
            sessionStorage.setItem('site.stats.sites', JSON.stringify(sites))
            return copy(site)
          }
          case 'site_statistics_policy':
            return copy(fixture.policy)
          case 'save_site_statistics_policy': {
            if (fixture.mode === 'conflict') throw { code: 'site_statistics_changed', message: 'PRIVATE RESPONSE' }
            fixture.policy = { ...copy(request.args.policy), revision: crypto.randomUUID() }
            sessionStorage.setItem('site.stats.policy', JSON.stringify(fixture.policy))
            return copy(fixture.policy)
          }
          case 'start_site_statistics': {
            const job = {
              id: crypto.randomUUID(),
              kind: 'site_statistics',
              title: 'Site statistics',
              state: 'running',
              detail: '',
              localized_detail: null,
              created_at: '2026-10-24T10:00:00Z',
              subscription_search: null,
            }
            fixture.polls = 0
            fixture.targets = request.args.site_ids
            for (const record of fixture.records.filter((record) => fixture.targets.includes(record.site_id))) {
              record.running_job = job.id
              record.last_attempt_at = job.created_at
              record.last_error = null
            }
            return job
          }
          case 'site_statistics': {
            if (++fixture.polls > 1 && fixture.mode !== 'hold') {
              for (const record of fixture.records.filter((record) => record.running_job)) {
                record.running_job = null
                if (fixture.mode === 'failure') {
                  record.last_error = 'authentication'
                  record.stale = true
                } else {
                  record.latest.account.ratio = 0
                  record.latest.account.seeding_bytes = fixture.mode === 'reported' ? 5 * 1024 ** 4 : null
                  record.latest.account.seeding = fixture.mode === 'reported' ? 470 : 2
                  record.latest.account.seeding_summary = fixture.mode === 'reported'
                  record.latest.account.seeding_complete = false
                  record.latest.account.seeding_error = 'site_statistics_incomplete'
                  record.stale = false
                  record.latest.account.unread_messages = fixture.mode === 'zero' ? 0 : 2
                  record.latest.account.messages =
                    fixture.mode === 'zero'
                      ? []
                      : [
                          {
                            source_id: 'nexus:1',
                            title: 'Welcome 欢迎',
                            date: '2026-10-24',
                            body: 'Hello 影迷 🎬\n<script>literal text</script>',
                          },
                        ]
                  record.latest.account.messages_error = fixture.mode === 'reported' ? 'site_messages_response' : null
                  record.latest.account.messages_ack_error =
                    fixture.mode === 'reported' ? 'site_messages_acknowledgement' : null
                }
              }
            }
            return copy(fixture.records)
          }
          case 'cancel_job':
            for (const record of fixture.records.filter((record) => record.running_job === request.args.id)) {
              record.running_job = null
              record.last_error = 'cancelled'
            }
            return null
          case 'notifications':
            return [
              {
                id: 'site-ratio',
                level: 'warning',
                message: 'fallback',
                localized_message: { kind: 'site_low_ratio', site: 'Nexus', ratio: 0.5 },
                created_at: '2026-10-24T10:00:00Z',
              },
              {
                id: 'site-unread',
                level: 'info',
                message: 'fallback',
                localized_message: { kind: 'site_unread', site: 'Nexus', count: 2 },
                created_at: '2026-10-24T10:00:00Z',
              },
              {
                id: 'site-message',
                level: 'info',
                message: 'fallback',
                localized_message: {
                  kind: 'site_message',
                  site: 'Nexus',
                  title: 'Welcome 欢迎',
                  date: '2026-10-24',
                  body: 'Hello 影迷 🎬\n<script>literal text</script>',
                },
                created_at: '2026-10-24T10:00:00Z',
              },
            ]
          case 'workflow_runs':
            return { items: [], page: 1, total: 0, pages: 0 }
          default:
            return []
        }
      },
    },
  })

  return fixture
}
