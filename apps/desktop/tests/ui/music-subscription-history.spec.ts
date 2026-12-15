import { expect, type Page, test } from '@playwright/test'
import type {
  MusicAcquisitionTarget,
  MusicSubscription,
  MusicSubscriptionHistory,
  MusicSubscriptionHistoryRequest,
  MusicSubscriptionProgress,
  MusicSubscriptionRun,
} from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate, resolvedToken } from './navigate'

type Call = { type: string; args?: Record<string, unknown> }
type Copy = Record<keyof typeof en, string>
declare global {
  interface Window {
    musicCompletionFixture: {
      calls: Call[]
      history: MusicSubscriptionHistory[]
      subscriptions: MusicSubscription[]
      runs: MusicSubscriptionRun[]
      fail: Record<string, string>
      hold: Record<string, boolean>
      pending: Record<string, (() => void)[]>
      restores: number
    }
  }
}

async function install(page: Page, language: 'en' | 'zh-Hans') {
  await page.addInitScript((language) => {
    const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
    const timestamp = '2026-10-26T04:00:00Z'
    const target: MusicAcquisitionTarget = {
      id: 'frozen-target',
      album: {
        id: 'frozen-album',
        title: 'Frozen Album 夜曲',
        artist_id: null,
        artist_name: 'Frozen Artist',
        release_date: '2001',
        release_type: 'Album',
        track_count: 1,
        cover: null,
      },
      release: {
        id: 'frozen-edition',
        title: 'Frozen Album 夜曲',
        date: '2001',
        country: 'CN',
        status: 'Official',
        packaging: null,
        formats: ['CD'],
        track_count: 1,
        disc_count: 1,
        artist_name: 'Frozen Artist',
        cover: null,
      },
      tracks: [
        {
          id: 'frozen-track',
          recording_id: null,
          title: 'Frozen Track',
          number: '1',
          disc_number: 1,
          position: 1,
          artist_name: 'Frozen Artist',
          length_seconds: 180,
        },
      ],
      tracks_complete: true,
      created_at: timestamp,
    }
    const subscription: MusicSubscription = {
      id: 'original-subscription',
      revision: 'frozen-subscription-revision',
      target,
      config: {
        enabled: true,
        query: 'Frozen query',
        source: 'both',
        source_policy: {
          site_ids: ['frozen-site'],
          include_prowlarr: true,
          allow_partial: false,
          rss_feed_ids: ['frozen-feed'],
        },
        interval_minutes: 45,
        audio_policy: {
          qualities: ['lossless'],
          format_pattern: 'FLAC',
          min_bitrate_bps: null,
          min_bit_depth: 16,
          min_sample_rate_hz: 44100,
        },
        allow_upgrades: true,
        upgrade_until_score: null,
        min_seeders: 3,
        required: 'FLAC',
        excluded: 'demo',
        text_match_mode: 'terms',
        downloader_id: 'frozen-downloader',
        download_directory: '/Music/冻结',
        server_policy: 'album',
      },
      created_at: timestamp,
      last_run: timestamp,
      last_error: null,
    }
    const progress: MusicSubscriptionProgress = {
      subscription_id: subscription.id,
      revision: subscription.revision,
      state: 'complete',
      coverage: {
        target_id: target.id,
        album_id: target.album.id,
        release_id: target.release.id,
        checked_at: timestamp,
        expected_tracks: 1,
        present_tracks: 1,
        missing_tracks: 0,
        catalog_complete: true,
        complete: true,
        tracks: [
          {
            track_id: 'frozen-track',
            disc_number: 1,
            position: 1,
            title: 'Frozen Track',
            present: true,
            destinations: [{ destination_id: 'frozen-destination', path: '/Music/冻结/track.flac' }],
          },
        ],
        warnings: [],
      },
      quality: { measured_tracks: 1, unknown_tracks: 0, lowest_score: 100, highest_score: 100, policy_satisfied: true },
      active_task_ids: [],
      active_job_id: null,
      error_code: null,
      server_presence: null,
    }
    const history: MusicSubscriptionHistory[] = Array.from({ length: 31 }, (_, index) => {
      const sub = copy(subscription)
      if (index) {
        sub.id = `original-${index + 1}`
        sub.target.id = `target-${index + 1}`
        sub.target.release.id = `edition-${index + 1}`
        sub.target.release.title = `Archived Album ${String(index + 1).padStart(2, '0')}`
      }
      const evidence = { ...copy(progress), subscription_id: sub.id }
      if (index === 1) {
        evidence.state = 'available'
        evidence.coverage = null
        evidence.quality = null
        evidence.server_presence = {
          target_id: sub.target.id,
          checked_at: timestamp,
          current: true,
          reported_present: true,
          exact_edition_present: false,
          sources: [
            {
              server_id: 'frozen-server',
              name: 'Saved music server',
              kind: 'jellyfin',
              current: true,
              synced_at: timestamp,
              error_code: null,
              revision: 'saved-sync',
              albums: [
                {
                  library_id: 'music-library',
                  item_id: 'saved-server-album',
                  title: sub.target.release.title,
                  artists: ['Frozen Artist'],
                  reported_tracks: 1,
                  expected_tracks: 1,
                  reported_present: true,
                  edition: 'unknown',
                },
              ],
            },
          ],
        }
      }
      return {
        id: `completion-${index + 1}`,
        revision: `history-revision-${index + 1}`,
        subscription: sub,
        progress: evidence,
        basis: index === 1 ? 'media_server' : 'verified_local',
        completed_at: timestamp,
        restored_at: null,
      }
    })
    const active = copy(subscription)
    active.id = 'active-subscription'
    active.revision = 'active-revision'
    active.target.id = 'waiting-target'
    active.target.release.id = 'waiting-edition'
    active.target.release.title = 'Waiting Album'
    const fixture: Window['musicCompletionFixture'] = {
      calls: [],
      history,
      subscriptions: [active],
      restores: 0,
      runs: [
        {
          id: 'original-run',
          subscription_id: subscription.id,
          revision: subscription.revision,
          trigger: 'scheduled',
          state: 'completed',
          subscription: copy(subscription),
          created_at: timestamp,
          started_at: timestamp,
          finished_at: timestamp,
          search_id: 'original-search',
          considered: 1,
          baseline_fingerprint: null,
          baseline_highest_score: 100,
          upgrade: false,
          submitted_task_ids: ['original-task'],
          error_code: null,
        },
      ],
      fail: {},
      hold: {},
      pending: {},
    }
    window.musicCompletionFixture = fixture
    const record = (args: Record<string, unknown>) => {
      const item = fixture.history.find((item) => item.id === args.id)
      if (!item) throw { code: 'music_subscription_history_not_found', message: 'PRIVATE ERROR' }
      if (args.expected_revision !== item.revision)
        throw { code: 'music_subscription_history_changed', message: 'PRIVATE ERROR' }
      if (args.confirmed !== true) throw { code: 'music_subscription_history_confirmation', message: 'PRIVATE ERROR' }
      return item
    }
    const result = (command: Call): unknown => {
      const args = command.args ?? {}
      switch (command.type) {
        case 'get_settings':
          return {
            tmdb_url: '',
            musicbrainz_url: '',
            lrclib_url: '',
            amll_url: '',
            theaudiodb_url: '',
            prowlarr_url: '',
            qbittorrent_url: '',
            qbittorrent_username: '',
            library_path: '',
            path_mappings: [],
            language,
            theme: language === 'en' ? 'light' : 'dark',
            hue: language === 'en' ? 45 : 270,
            media_server_url: '',
            media_server_kind: 'jellyfin',
          }
        case 'secret_status':
          return {}
        case 'dashboard':
          return { subscriptions: 1, library_items: 0, active_jobs: 0, recent_jobs: [] }
        case 'downloader_connections':
          return { instances: [], default_id: null }
        case 'music_explore':
          return { albums: [], artists: [], page: 1, pages: 1 }
        case 'music_subscriptions':
          return copy(fixture.subscriptions)
        case 'music_subscription_progress':
          return fixture.subscriptions.map((sub) => ({
            ...copy(progress),
            subscription_id: sub.id,
            revision: sub.revision,
            state: sub.config.enabled ? 'review' : 'paused',
          }))
        case 'music_subscription_runs': {
          const items = fixture.runs.filter(
            (run) => !args.subscription_id || run.subscription_id === args.subscription_id,
          )
          return { items: copy(items), total: items.length, page: args.page ?? 1, pages: 1 }
        }
        case 'music_subscription_history': {
          const request = args.request as MusicSubscriptionHistoryRequest
          if (Array.from(request.query).length > 160)
            throw { code: 'music_subscription_history_query', message: 'PRIVATE ERROR' }
          const items = fixture.history.filter((item) =>
            `${item.subscription.target.release.title} ${item.subscription.target.release.artist_name}`
              .toLowerCase()
              .includes(request.query.toLowerCase()),
          )
          const start = (request.page - 1) * 30
          return {
            items: copy(items.slice(start, start + 30)),
            total: items.length,
            page: request.page,
            pages: Math.max(1, Math.ceil(items.length / 30)),
          }
        }
        case 'restore_music_subscription_history': {
          const item = record(args)
          if (fixture.subscriptions.some((sub) => sub.target.release.id === item.subscription.target.release.id))
            throw { code: 'music_subscription_restore_conflict', message: 'PRIVATE ERROR' }
          const restored = copy(item.subscription)
          restored.id = `restored-${++fixture.restores}`
          restored.revision = `restored-revision-${fixture.restores}`
          restored.config.enabled = false
          fixture.subscriptions.push(restored)
          item.restored_at = '2026-10-26T06:00:00Z'
          item.revision += ':restored'
          return copy(restored)
        }
        case 'delete_music_subscription_history': {
          const item = record(args)
          fixture.history = fixture.history.filter((existing) => existing.id !== item.id)
          return null
        }
        case 'delete_music_subscription': {
          fixture.subscriptions = fixture.subscriptions.filter((sub) => sub.id !== args.id)
          return null
        }
        case 'reconcile_music_subscription_completions': {
          const item = fixture.subscriptions.find((sub) => sub.id === 'active-subscription')
          if (!item) return 0
          fixture.subscriptions = fixture.subscriptions.filter((sub) => sub.id !== item.id)
          fixture.history.unshift({
            id: 'checked-completion',
            revision: 'checked-revision',
            subscription: copy(item),
            progress: { ...copy(progress), subscription_id: item.id, revision: item.revision },
            basis: 'verified_local',
            completed_at: timestamp,
            restored_at: null,
          })
          return 1
        }
        default:
          return []
      }
    }
    Object.defineProperty(window, 'isTauri', { value: true })
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      configurable: true,
      value: {
        transformCallback: () => 1,
        invoke: async (name: string, payload: { command?: Call }) => {
          if (name === 'server_selection') {
            const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
            const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
            return {
              target: 'local',
              endpoint: null,
              session: { target: 'local', endpoint: null, generation: 1, settings },
            }
          }
          if (name !== 'execute' || !payload.command) return null
          const command = payload.command
          fixture.calls.push(copy(command))
          if (fixture.fail[command.type]) throw { code: fixture.fail[command.type], message: 'PRIVATE ERROR' }
          const response = result(command)
          if (fixture.hold[command.type])
            await new Promise<void>((resolve) => {
              fixture.pending[command.type] ??= []
              fixture.pending[command.type].push(resolve)
            })
          return response
        },
      },
    })
  }, language)
}

async function open(page: Page, c: Copy) {
  await navigate(page, c.music)
  await page.getByRole('tab', { name: c.musicSubscriptions, exact: true }).click()
  const panel = page.getByRole('region', { name: c.musicSubscriptionCompletionHistory, exact: true })
  await expect(panel.locator('[data-completion-id]')).toHaveCount(30)
  return panel
}
async function calls(page: Page, type: string) {
  return page.evaluate((type) => window.musicCompletionFixture.calls.filter((call) => call.type === type), type)
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`completion snapshots, original runs and applied query paging in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await install(page, language)
    await page.goto('/')
    const panel = await open(page, c)
    await expect(panel).toHaveCSS('color', await resolvedToken(page, '--text'))
    const first = panel.locator('[data-completion-id="completion-1"]')
    await expect(first).toContainText(c.musicSubscriptionCompletionBasis_verified_local)
    await expect(first).toContainText(c.musicSubscriptionVerified.replace('{present}', '1').replace('{missing}', '0'))
    await first.locator('summary').click()
    for (const saved of [
      'Frozen query',
      'frozen-subscription-revision',
      'frozen-site',
      'frozen-feed',
      '44.1 kHz',
      '/Music/冻结',
      '100',
    ])
      await expect(first).toContainText(saved)
    const server = panel.locator('[data-completion-id="completion-2"]')
    await expect(server).toContainText(c.musicSubscriptionCompletionBasis_media_server)
    await server.locator('summary').click()
    await expect(server).toContainText('Saved music server')
    await expect(server).toContainText(c.musicServerEdition_unknown)
    await expect(server).not.toContainText(
      c.musicSubscriptionVerified.replace('{present}', '1').replace('{missing}', '0'),
    )
    await first.getByRole('button', { name: c.musicSubscriptionViewHistory, exact: true }).click()
    const runs = page.getByRole('region', { name: c.musicSubscriptionHistory, exact: true })
    await expect(runs.locator('[data-history-subscription-title]')).toHaveText('Frozen Album 夜曲')
    await expect(runs.locator('[data-run-id="original-run"]')).toBeVisible()
    expect((await calls(page, 'music_subscription_runs')).at(-1)?.args).toEqual({
      subscription_id: 'original-subscription',
      page: 1,
    })
    await panel.getByRole('searchbox', { name: c.musicSubscriptionCompletionSearch, exact: true }).fill('31')
    await panel.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(panel.locator('[data-completion-id]')).toHaveCount(1)
    expect((await calls(page, 'music_subscription_history')).at(-1)?.args).toEqual({ request: { page: 2, query: '' } })
    await panel.getByRole('button', { name: c.musicSubscriptionCompletionReload, exact: true }).click()
    await expect(panel).toContainText('Archived Album 31')
    expect((await calls(page, 'music_subscription_history')).at(-1)?.args).toEqual({
      request: { page: 1, query: '31' },
    })
    await page.setViewportSize({ width: 360, height: 900 })
    expect(await panel.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
    await panel.screenshot({ path: `test-results/ui/music-completion-${language}-360.png`, animations: 'disabled' })
    expect(errors).toEqual([])
  })

  test(`confirmed repeated paused restoration and deletion preserve runs in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    const panel = await open(page, c)
    const first = panel.locator('[data-completion-id="completion-1"]')
    page.once('dialog', (dialog) => void dialog.dismiss())
    await first.getByRole('button', { name: c.musicSubscriptionCompletionRestore, exact: true }).click()
    expect(await calls(page, 'restore_music_subscription_history')).toHaveLength(0)
    page.once('dialog', (dialog) => void dialog.accept())
    await first.getByRole('button', { name: c.musicSubscriptionCompletionRestore, exact: true }).click()
    const active = page.locator('[data-subscription-id="restored-1"]')
    await expect(active).toContainText(c.musicSubscriptionPaused)
    await expect(first).toHaveAttribute('data-revision', 'history-revision-1:restored')
    expect((await calls(page, 'restore_music_subscription_history'))[0].args).toEqual({
      id: 'completion-1',
      expected_revision: 'history-revision-1',
      confirmed: true,
    })
    await expect(first.getByRole('button', { name: c.musicSubscriptionCompletionRestore, exact: true })).toBeEnabled()
    page.once('dialog', (dialog) => void dialog.accept())
    await first.getByRole('button', { name: c.musicSubscriptionCompletionRestore, exact: true }).click()
    await expect(panel.getByRole('alert')).toContainText(c.musicSubscriptionCompletionConflict)
    await expect(first).toBeVisible()
    page.once('dialog', (dialog) => void dialog.accept())
    await active.getByRole('button', { name: c.musicSubscriptionRemove, exact: true }).click()
    await expect(active).toHaveCount(0)
    page.once('dialog', (dialog) => void dialog.accept())
    await first.getByRole('button', { name: c.musicSubscriptionCompletionRestore, exact: true }).click()
    await expect(page.locator('[data-subscription-id="restored-2"]')).toContainText(c.musicSubscriptionPaused)
    await expect(first).toHaveAttribute('data-revision', 'history-revision-1:restored:restored')
    await first.getByRole('button', { name: c.musicSubscriptionViewHistory, exact: true }).click()
    page.once('dialog', (dialog) => void dialog.dismiss())
    await first.getByRole('button', { name: c.musicSubscriptionCompletionDelete, exact: true }).click()
    expect(await calls(page, 'delete_music_subscription_history')).toHaveLength(0)
    page.once('dialog', (dialog) => void dialog.accept())
    await first.getByRole('button', { name: c.musicSubscriptionCompletionDelete, exact: true }).click()
    await expect(first).toHaveCount(0)
    expect((await calls(page, 'delete_music_subscription_history'))[0].args).toEqual({
      id: 'completion-1',
      expected_revision: 'history-revision-1:restored:restored',
      confirmed: true,
    })
    const runs = page.getByRole('region', { name: c.musicSubscriptionHistory, exact: true })
    await expect(runs.locator('[data-history-subscription-title]')).toHaveText('Frozen Album 夜曲')
    await expect(runs.locator('[data-run-id="original-run"]')).toBeVisible()
  })

  test(`failed reads retain rows, late searches are ignored and mutations block conflicting actions in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    const panel = await open(page, c)
    await page.evaluate(() => {
      window.musicCompletionFixture.fail.music_subscription_history = 'timeout'
    })
    await panel.getByRole('button', { name: c.musicSubscriptionCompletionReload, exact: true }).click()
    await expect(panel.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(panel.locator('[data-completion-id]')).toHaveCount(30)
    await page.evaluate(() => {
      delete window.musicCompletionFixture.fail.music_subscription_history
    })
    await panel.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveCount(0)
    await page.evaluate(() => {
      window.musicCompletionFixture.hold.music_subscription_history = true
    })
    await panel.getByRole('searchbox', { name: c.musicSubscriptionCompletionSearch, exact: true }).fill('Archived')
    await panel.getByRole('button', { name: c.musicSubscriptionCompletionReload, exact: true }).click()
    await expect
      .poll(() => page.evaluate(() => window.musicCompletionFixture.pending.music_subscription_history?.length ?? 0))
      .toBe(1)
    await page.evaluate(() => {
      window.musicCompletionFixture.hold.music_subscription_history = false
    })
    await panel.getByRole('searchbox', { name: c.musicSubscriptionCompletionSearch, exact: true }).fill('31')
    await panel.getByRole('button', { name: c.musicSubscriptionCompletionReload, exact: true }).click()
    await expect(panel.locator('[data-completion-id]')).toHaveCount(1)
    await page.evaluate(() => window.musicCompletionFixture.pending.music_subscription_history.shift()?.())
    await expect(panel.locator('[data-completion-id]')).toHaveCount(1)
    await panel.getByRole('searchbox', { name: c.musicSubscriptionCompletionSearch, exact: true }).fill('')
    await panel.getByRole('button', { name: c.musicSubscriptionCompletionReload, exact: true }).click()
    await expect(panel.locator('[data-completion-id]')).toHaveCount(30)
    await page.evaluate(() => {
      window.musicCompletionFixture.hold.restore_music_subscription_history = true
    })
    page.once('dialog', (dialog) => void dialog.accept())
    await panel
      .locator('[data-completion-id="completion-1"]')
      .getByRole('button', { name: c.musicSubscriptionCompletionRestore, exact: true })
      .click()
    await expect
      .poll(() =>
        page.evaluate(() => window.musicCompletionFixture.pending.restore_music_subscription_history?.length ?? 0),
      )
      .toBe(1)
    for (const name of [c.musicSubscriptionCompletionCheck, c.musicSubscriptionCompletionReload])
      await expect(panel.getByRole('button', { name, exact: true })).toBeDisabled()
    await expect(page.getByRole('button', { name: c.musicSubscriptionRefresh, exact: true })).toBeDisabled()
    await expect(
      page
        .locator('[data-subscription-id="active-subscription"]')
        .getByRole('button', { name: c.musicSubscriptionRemove, exact: true }),
    ).toBeDisabled()
    await page.evaluate(() => window.musicCompletionFixture.pending.restore_music_subscription_history.shift()?.())
    await expect(page.locator('[data-subscription-id="restored-1"]')).toContainText(c.musicSubscriptionPaused)
    await expect(panel.locator('[data-completion-id="completion-1"]')).toHaveAttribute(
      'data-revision',
      'history-revision-1:restored',
    )
    await expect(panel).not.toContainText('PRIVATE ERROR')
  })

  test(`completion checks refresh active cards and deleting the last page clamps pagination in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    const panel = await open(page, c)
    await panel.getByRole('button', { name: c.nextPage, exact: true }).click()
    const last = panel.locator('[data-completion-id="completion-31"]')
    await expect(last).toBeVisible()
    page.once('dialog', (dialog) => void dialog.accept())
    await last.getByRole('button', { name: c.musicSubscriptionCompletionDelete, exact: true }).click()
    await expect(panel.locator('[data-completion-id]')).toHaveCount(30)
    expect((await calls(page, 'music_subscription_history')).at(-1)?.args).toEqual({ request: { page: 1, query: '' } })
    await panel.getByRole('button', { name: c.musicSubscriptionCompletionCheck, exact: true }).click()
    await expect(page.locator('[data-subscription-id="active-subscription"]')).toHaveCount(0)
    await expect(panel.locator('[data-completion-id="checked-completion"]')).toContainText('Waiting Album')
    await expect(panel).toContainText(c.musicSubscriptionCompletionChecked.replace('{count}', '1'))
    expect(await calls(page, 'reconcile_music_subscription_completions')).toHaveLength(1)
  })

  test(`completion queries count Unicode characters and retain prior results when too long in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    const panel = await open(page, c)
    const search = panel.getByRole('searchbox', { name: c.musicSubscriptionCompletionSearch, exact: true })
    const before = (await calls(page, 'music_subscription_history')).length
    await search.fill('夜'.repeat(161))
    await panel.getByRole('button', { name: c.musicSubscriptionCompletionReload, exact: true }).click()
    await expect(search).toHaveAttribute('aria-invalid', 'true')
    await expect(panel.getByRole('alert')).toContainText(c.musicSubscriptionCompletionQuery)
    await expect(panel.locator('[data-completion-id]')).toHaveCount(30)
    expect(await calls(page, 'music_subscription_history')).toHaveLength(before)
    const unicodeQuery = '夜🎵'.repeat(80)
    await search.fill(unicodeQuery)
    await panel.getByRole('button', { name: c.musicSubscriptionCompletionReload, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveCount(0)
    await expect(search).toHaveValue(unicodeQuery)
    expect((await calls(page, 'music_subscription_history')).at(-1)?.args).toEqual({
      request: { page: 1, query: unicodeQuery },
    })
    await search.fill('  %_\\ 中文  ')
    await panel.getByRole('button', { name: c.musicSubscriptionCompletionReload, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveCount(0)
    expect((await calls(page, 'music_subscription_history')).at(-1)?.args).toEqual({
      request: { page: 1, query: '%_\\ 中文' },
    })
  })

  test(`completion artwork falls back from edition to album to themed placeholder in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const requests: string[] = []
    await page.route('https://covers.test/**', async (route) => {
      requests.push(route.request().url())
      if (route.request().url().endsWith('/album.png'))
        await route.fulfill({
          contentType: 'image/png',
          body: Buffer.from(
            'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jA1cAAAAASUVORK5CYII=',
            'base64',
          ),
        })
      else await route.fulfill({ status: 404, body: '' })
    })
    await install(page, language)
    await page.goto('/')
    const panel = await open(page, c)
    await page.evaluate(() => {
      const records = window.musicCompletionFixture.history
      records[0].subscription.target.release.cover = 'https://covers.test/edition-missing.png'
      records[0].subscription.target.album.cover = 'https://covers.test/album.png'
      records[1].subscription.target.release.cover = 'https://covers.test/both-edition-missing.png'
      records[1].subscription.target.album.cover = 'https://covers.test/both-album-missing.png'
    })
    await panel.getByRole('button', { name: c.musicSubscriptionCompletionReload, exact: true }).click()
    const first = panel.locator('[data-completion-id="completion-1"]')
    await first.scrollIntoViewIfNeeded()
    await expect(first.locator('img')).toHaveAttribute('src', 'https://covers.test/album.png')
    await expect.poll(() => first.locator('img').evaluate((image) => (image as HTMLImageElement).naturalWidth)).toBe(1)
    const second = panel.locator('[data-completion-id="completion-2"]')
    await second.scrollIntoViewIfNeeded()
    await expect(second.locator('.completion-cover-placeholder')).toBeVisible()
    await expect(second.locator('img')).toHaveCount(0)
    await expect(second).toContainText('Archived Album 02')
    await panel.getByRole('button', { name: c.musicSubscriptionCompletionReload, exact: true }).click()
    await expect(second.locator('.completion-cover-placeholder')).toBeVisible()
    expect(requests.filter((url) => url.endsWith('/edition-missing.png'))).toHaveLength(1)
    expect(requests.filter((url) => url.endsWith('/both-edition-missing.png'))).toHaveLength(1)
    expect(requests.filter((url) => url.endsWith('/both-album-missing.png'))).toHaveLength(1)
  })

  test(`stale completion revisions require reload and inactive panels ignore late mutations in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    const panel = await open(page, c)
    const first = panel.locator('[data-completion-id="completion-1"]')
    await page.evaluate(() => {
      window.musicCompletionFixture.history[0].revision = 'external-revision'
    })
    page.once('dialog', (dialog) => void dialog.accept())
    await first.getByRole('button', { name: c.musicSubscriptionCompletionRestore, exact: true }).click()
    await expect(panel.getByRole('alert')).toContainText(c.musicSubscriptionCompletionStale)
    await expect(first).toHaveAttribute('data-revision', 'history-revision-1')
    await expect(page.locator('[data-subscription-id="restored-1"]')).toHaveCount(0)
    await panel.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(first).toHaveAttribute('data-revision', 'external-revision')
    await page.evaluate(() => {
      window.musicCompletionFixture.hold.delete_music_subscription_history = true
    })
    page.once('dialog', (dialog) => void dialog.accept())
    await first.getByRole('button', { name: c.musicSubscriptionCompletionDelete, exact: true }).click()
    await expect
      .poll(() =>
        page.evaluate(() => window.musicCompletionFixture.pending.delete_music_subscription_history?.length ?? 0),
      )
      .toBe(1)
    await page.getByRole('tab', { name: c.musicCatalog, exact: true }).click()
    const reads = (await calls(page, 'music_subscription_history')).length
    await page.evaluate(() => window.musicCompletionFixture.pending.delete_music_subscription_history.shift()?.())
    await expect(page.getByRole('tab', { name: c.musicCatalog, exact: true })).toHaveAttribute('aria-selected', 'true')
    expect(await calls(page, 'music_subscription_history')).toHaveLength(reads)
    await page.getByRole('tab', { name: c.musicSubscriptions, exact: true }).click()
    await expect(panel.locator('[data-completion-id]')).toHaveCount(30)
    await expect(first).toHaveCount(0)
    await expect(panel).not.toContainText(c.musicSubscriptionCompletionDeletedNotice)
    await expect(page.getByRole('button', { name: c.musicSubscriptionRefresh, exact: true })).toBeEnabled()
  })
}
