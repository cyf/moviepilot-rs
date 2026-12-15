import { expect, type Page, test } from '@playwright/test'
import type {
  MusicAcquisitionTarget,
  MusicAlbumCoverage,
  MusicSubscription,
  MusicSubscriptionConfig,
  MusicSubscriptionProgress,
  MusicSubscriptionRequest,
  MusicSubscriptionRun,
} from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate, resolvedToken } from './navigate'

type Call = { type: string; args?: Record<string, unknown> }
type Copy = Record<keyof typeof en, string>
declare global {
  interface Window {
    musicSubscriptionsFixture: {
      calls: Call[]
      subscriptions: MusicSubscription[]
      runs: MusicSubscriptionRun[]
      progress: MusicSubscriptionProgress[]
      fail: Record<string, string>
      hold: Record<string, boolean>
      pending: Record<string, (() => void)[]>
      serverCurrent: boolean
    }
  }
}

async function install(page: Page, language: 'en' | 'zh-Hans', seeded = false) {
  await page.addInitScript(
    ({ language, seeded }) => {
      const target: MusicAcquisitionTarget = {
        id: 'subscription-target',
        album: {
          id: 'album-subscriptions',
          title: 'Album 夜曲',
          artist_id: null,
          artist_name: 'Album Artist',
          release_date: '2001',
          release_type: 'Album',
          track_count: 2,
          cover: null,
        },
        release: {
          id: 'edition-subscriptions',
          title: 'Album 夜曲',
          date: '2001',
          country: 'CN',
          status: 'Official',
          packaging: null,
          formats: ['CD'],
          track_count: 2,
          disc_count: 1,
          artist_name: 'Edition Artist',
          cover: null,
        },
        tracks: [1, 2].map((position) => ({
          id: `track-${position}`,
          recording_id: `recording-${position}`,
          title: `Track ${position}`,
          number: String(position),
          disc_number: 1,
          position,
          artist_name: 'Edition Artist',
          length_seconds: 180,
        })),
        tracks_complete: true,
        created_at: '2026-10-26T04:00:00Z',
      }
      const config: MusicSubscriptionConfig = {
        enabled: true,
        query: 'Original query',
        source: 'both',
        source_policy: { site_ids: ['site-a'], include_prowlarr: true, allow_partial: false, rss_feed_ids: ['feed-a'] },
        interval_minutes: 30,
        audio_policy: {
          qualities: ['lossless'],
          format_pattern: 'FLAC',
          min_bitrate_bps: null,
          min_bit_depth: 16,
          min_sample_rate_hz: 44100,
        },
        allow_upgrades: true,
        upgrade_until_score: 96,
        min_seeders: 2,
        required: 'FLAC',
        excluded: 'demo',
        text_match_mode: 'terms',
        downloader_id: 'legacy',
        download_directory: '/Music/下载',
      }
      const subscription: MusicSubscription = {
        id: 'subscription-one',
        revision: 'revision-one',
        target,
        config,
        created_at: target.created_at,
        last_run: '2026-10-26T05:00:00Z',
        last_error: null,
      }
      const coverage: MusicAlbumCoverage = {
        target_id: target.id,
        album_id: target.album.id,
        release_id: target.release.id,
        checked_at: target.created_at,
        expected_tracks: 2,
        present_tracks: 0,
        missing_tracks: 2,
        catalog_complete: true,
        complete: false,
        tracks: target.tracks.map((track) => ({
          track_id: track.id,
          disc_number: 1,
          position: track.position,
          title: track.title,
          present: false,
          destinations: [],
        })),
        warnings: [],
      }
      const persisted = localStorage.getItem('music-subscriptions-test')
      const subscriptions = persisted ? JSON.parse(persisted) : seeded ? [subscription] : []
      const fixture: Window['musicSubscriptionsFixture'] = {
        calls: [],
        subscriptions,
        runs: seeded
          ? [
              {
                id: 'historic-run',
                subscription_id: subscription.id,
                revision: subscription.revision,
                trigger: 'rss',
                state: 'completed',
                subscription: JSON.parse(JSON.stringify(subscription)),
                created_at: target.created_at,
                started_at: target.created_at,
                finished_at: target.created_at,
                search_id: 'historic-search',
                considered: 5,
                baseline_fingerprint: 'historic-receipt-snapshot',
                baseline_highest_score: 90,
                upgrade: true,
                submitted_task_ids: ['historic-task'],
                error_code: null,
              },
            ]
          : [],
        progress: [],
        fail: {},
        hold: {},
        pending: {},
        serverCurrent: true,
      }
      window.musicSubscriptionsFixture = fixture
      const progressFor = (sub: MusicSubscription): MusicSubscriptionProgress => ({
        subscription_id: sub.id,
        revision: sub.revision,
        state: sub.config.enabled ? 'review' : 'paused',
        coverage,
        quality: {
          measured_tracks: 0,
          unknown_tracks: 2,
          lowest_score: null,
          highest_score: null,
          policy_satisfied: false,
        },
        active_task_ids: ['unverified-task'],
        active_job_id: null,
        error_code: null,
      })
      fixture.progress = subscriptions.map(progressFor)
      function result(command: Call): unknown {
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
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'downloader_connections':
            return { instances: [], default_id: null }
          case 'music_explore':
            return { albums: [target.album], artists: [], page: 1, pages: 1 }
          case 'music_album':
          case 'music_album_edition':
            return {
              album: target.album,
              release_id: target.release.id,
              selected_release: target.release,
              tracks: target.tracks,
              tracks_complete: true,
              related: [],
            }
          case 'music_album_releases':
            return { album_id: target.album.id, releases: [target.release], page: 1, pages: 1, total: 1 }
          case 'music_acquisition_target':
            return target
          case 'music_album_coverage':
            return coverage
          case 'music_acquisitions':
            return { items: [], page: 1, pages: 1, total: 0 }
          case 'rss_feeds':
            return [
              {
                id: 'feed-a',
                revision: 'feed-revision',
                name: 'Music feed',
                enabled: true,
                interval_minutes: 15,
                last_run: null,
                last_error: null,
              },
            ]
          case 'sites':
            return [{ config: { id: 'site-a', name: 'Music site', enabled: true } }]
          case 'music_subscriptions':
            return JSON.parse(JSON.stringify(fixture.subscriptions))
          case 'music_subscription_progress':
            return JSON.parse(JSON.stringify(fixture.progress))
          case 'run_music_subscriptions':
            return null
          case 'music_server_album_status': {
            const request = args.request as { target_ids: string[] }
            return {
              checked_at: target.created_at,
              items: request.target_ids.map((targetId) => ({
                target_id: targetId,
                checked_at: target.created_at,
                sources: [
                  {
                    server_id: 'jellyfin-primary',
                    name: 'Living Room',
                    kind: 'jellyfin',
                    current: fixture.serverCurrent,
                    synced_at: target.created_at,
                    error_code: fixture.serverCurrent ? null : 'server_inventory_stale',
                    revision: 'server-revision',
                    albums: [],
                  },
                ],
                reported_present: fixture.serverCurrent,
                exact_edition_present: fixture.serverCurrent,
                current: fixture.serverCurrent,
              })),
            }
          }
          case 'music_subscription_history':
            return { items: [], total: 0, page: 1, pages: 1 }
          case 'music_subscription_runs': {
            const items = fixture.runs.filter(
              (run) => !args.subscription_id || run.subscription_id === args.subscription_id,
            )
            return { items: JSON.parse(JSON.stringify(items)), page: 1, pages: 1, total: items.length }
          }
          case 'save_music_subscription': {
            const request = args.request as MusicSubscriptionRequest
            const old = fixture.subscriptions.find((sub) => sub.id === request.id)
            if (request.id && (!old || old.revision !== request.expected_revision))
              throw { code: 'music_subscription_changed', message: 'PRIVATE ERROR' }
            const sub: MusicSubscription = {
              id: request.id ?? 'subscription-created',
              revision: `revision-${fixture.calls.filter((call) => call.type === 'save_music_subscription').length}`,
              target,
              config: JSON.parse(JSON.stringify(request.config)),
              created_at: old?.created_at ?? target.created_at,
              last_run: old?.last_run ?? null,
              last_error: null,
            }
            fixture.subscriptions = [sub, ...fixture.subscriptions.filter((item) => item.id !== sub.id)]
            fixture.progress = fixture.subscriptions.map(progressFor)
            localStorage.setItem('music-subscriptions-test', JSON.stringify(fixture.subscriptions))
            return JSON.parse(JSON.stringify(sub))
          }
          case 'delete_music_subscription': {
            const sub = fixture.subscriptions.find((item) => item.id === args.id)
            if (sub?.revision !== args.expected_revision)
              throw { code: 'music_subscription_changed', message: 'PRIVATE ERROR' }
            fixture.subscriptions = fixture.subscriptions.filter((item) => item.id !== args.id)
            fixture.progress = fixture.progress.filter((item) => item.subscription_id !== args.id)
            localStorage.setItem('music-subscriptions-test', JSON.stringify(fixture.subscriptions))
            return null
          }
          case 'start_music_subscription_search': {
            const sub = fixture.subscriptions.find((item) => item.id === args.id)
            if (!sub) throw new Error('Expected a saved music subscription')
            if (!sub.config.enabled || sub.config.source === 'rss') throw new Error('Invalid manual search')
            const id = `run-${fixture.runs.length + 1}`
            fixture.runs.unshift({
              id,
              subscription_id: sub.id,
              revision: sub.revision,
              trigger: 'manual',
              state: 'running',
              subscription: JSON.parse(JSON.stringify(sub)),
              created_at: target.created_at,
              started_at: target.created_at,
              finished_at: null,
              search_id: null,
              considered: 0,
              baseline_fingerprint: null,
              baseline_highest_score: null,
              upgrade: false,
              submitted_task_ids: [],
              error_code: null,
            })
            fixture.progress = fixture.progress.map((item) =>
              item.subscription_id === sub.id ? { ...item, active_job_id: id, state: 'searching' } : item,
            )
            return {
              id,
              kind: 'music_subscription_search',
              title: sub.target.release.title,
              state: 'running',
              detail: '',
              localized_detail: null,
              created_at: target.created_at,
              subscription_search: null,
            }
          }
          case 'cancel_job': {
            fixture.runs = fixture.runs.map((run) =>
              run.id === args.id ? { ...run, state: 'cancelled', finished_at: target.created_at } : run,
            )
            fixture.progress = fixture.progress.map((item) =>
              item.active_job_id === args.id ? { ...item, active_job_id: null, state: 'review' } : item,
            )
            return null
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
            fixture.calls.push(JSON.parse(JSON.stringify(command)))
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
    },
    { language, seeded },
  )
}
async function calls(page: Page, type: string) {
  return page.evaluate((type) => window.musicSubscriptionsFixture.calls.filter((call) => call.type === type), type)
}
async function openSubscriptions(page: Page, c: Copy) {
  await navigate(page, c.music)
  await page.getByRole('tab', { name: c.musicSubscriptions, exact: true }).click()
  return page.getByRole('region', { name: c.musicSubscriptions, exact: true })
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`exact-edition subscription copies draft audio and saves all settings in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await install(page, language)
    await page.goto('/')
    await navigate(page, c.music)
    expect(await calls(page, 'save_music_subscription')).toHaveLength(0)
    await expect(page.getByRole('button', { name: c.musicSubscriptionCreate, exact: true })).toHaveCount(0)
    await page.getByRole('button', { name: c.musicOpenAlbum.replace('{name}', 'Album 夜曲'), exact: true }).click()
    await page
      .getByRole('dialog', { name: c.musicAlbumDetails, exact: true })
      .getByRole('button', { name: c.findReleases, exact: true })
      .click()
    const acquisition = page.getByRole('dialog', { name: c.musicAcquisition, exact: true })
    await expect(acquisition.locator('[data-target-id]')).toHaveAttribute('data-target-id', 'subscription-target')
    await acquisition.getByRole('textbox', { name: c.musicAcquisitionQuery, exact: true }).fill('Draft 艺人 album')
    await acquisition.getByRole('checkbox', { name: c.musicResourceQuality_hires, exact: true }).check()
    await acquisition.getByRole('spinbutton', { name: c.musicResourceMinBitrate, exact: true }).fill('320')
    await acquisition.getByRole('spinbutton', { name: c.musicResourceMinDepth, exact: true }).fill('24')
    await acquisition.getByRole('spinbutton', { name: c.musicResourceMinSampleRate, exact: true }).fill('96')
    await acquisition.getByRole('button', { name: c.musicSubscriptionCreate, exact: true }).click()
    const editor = acquisition.getByRole('form', { name: c.musicSubscriptionCreate, exact: true })
    await expect(editor).toHaveCSS('color', await resolvedToken(page, '--text'))
    await expect(editor.getByRole('checkbox', { name: c.musicSubscriptionEnable, exact: true })).not.toBeChecked()
    await expect(editor.getByRole('textbox', { name: c.musicSubscriptionQuery, exact: true })).toHaveValue(
      'Draft 艺人 album',
    )
    await editor.getByRole('combobox', { name: c.musicSubscriptionSource, exact: true }).selectOption('both')
    await editor.getByRole('spinbutton', { name: c.musicSubscriptionInterval, exact: true }).fill('45')
    await editor.getByRole('checkbox', { name: c.subscriptionAllSites, exact: true }).uncheck()
    await editor.getByRole('checkbox', { name: 'Music site', exact: true }).check()
    await editor.getByRole('checkbox', { name: c.subscriptionProwlarr, exact: true }).uncheck()
    await editor.getByRole('checkbox', { name: c.subscriptionPartial, exact: true }).uncheck()
    await editor.getByRole('checkbox', { name: c.subscriptionAllFeeds, exact: true }).uncheck()
    await editor.getByRole('checkbox', { name: 'Music feed', exact: true }).check()
    await editor.getByRole('textbox', { name: c.musicResourceFormat, exact: true }).fill('FLAC|ALAC')
    await editor.getByRole('spinbutton', { name: c.musicSubscriptionSeeders, exact: true }).fill('3')
    await editor.getByRole('combobox', { name: c.musicSubscriptionTextMode, exact: true }).selectOption('regex')
    await editor.getByRole('textbox', { name: c.musicSubscriptionRequired, exact: true }).fill('FLAC|ALAC')
    await editor.getByRole('textbox', { name: c.musicSubscriptionExcluded, exact: true }).fill('demo|sample')
    await editor.getByRole('checkbox', { name: c.musicSubscriptionUpgrades, exact: true }).check()
    await editor.getByRole('spinbutton', { name: c.musicSubscriptionUpgradeScore, exact: true }).fill('96')
    await editor.getByRole('combobox', { name: c.downloaderTarget, exact: true }).selectOption('legacy')
    await editor.getByRole('textbox', { name: c.downloadDirectory, exact: true }).fill('/Remote/音乐')
    await editor.getByRole('heading').evaluate((heading) => heading.scrollIntoView({ block: 'start' }))
    await acquisition.screenshot({
      path: `test-results/ui/music-album-subscription-editor-${language}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: c.save, exact: true }).click()
    await expect(page.getByRole('tab', { name: c.musicSubscriptions, exact: true })).toHaveAttribute(
      'aria-selected',
      'true',
    )
    const request = (await calls(page, 'save_music_subscription'))[0].args?.request as MusicSubscriptionRequest
    expect(request).toEqual({
      id: null,
      expected_revision: null,
      target_id: 'subscription-target',
      config: {
        enabled: false,
        query: 'Draft 艺人 album',
        source: 'both',
        source_policy: {
          site_ids: ['site-a'],
          include_prowlarr: false,
          allow_partial: false,
          rss_feed_ids: ['feed-a'],
        },
        interval_minutes: 45,
        audio_policy: {
          qualities: ['hires'],
          format_pattern: 'FLAC|ALAC',
          min_bitrate_bps: 320000,
          min_bit_depth: 24,
          min_sample_rate_hz: 96000,
        },
        allow_upgrades: true,
        upgrade_until_score: 96,
        min_seeders: 3,
        required: 'FLAC|ALAC',
        excluded: 'demo|sample',
        text_match_mode: 'regex',
        downloader_id: 'legacy',
        download_directory: '/Remote/音乐',
        server_policy: 'album',
      },
    })
    expect(await calls(page, 'search_music_resources')).toHaveLength(0)
    expect(await calls(page, 'submit_music_resource')).toHaveLength(0)
    await page.reload()
    const panel = await openSubscriptions(page, c)
    await panel.getByRole('button', { name: c.musicSubscriptionEdit, exact: true }).click()
    const persisted = panel.getByRole('form', { name: c.musicSubscriptionEdit, exact: true })
    await expect(persisted.getByRole('spinbutton', { name: c.musicResourceMinSampleRate, exact: true })).toHaveValue(
      '96',
    )
    await expect(persisted.getByRole('textbox', { name: c.downloadDirectory, exact: true })).toHaveValue('/Remote/音乐')
    await expect(persisted.getByRole('checkbox', { name: c.musicSubscriptionEnable, exact: true })).not.toBeChecked()
    await page.setViewportSize({ width: 360, height: 900 })
    expect(await panel.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
    await persisted.screenshot({
      path: `test-results/ui/music-subscriptions-${language}-360.png`,
      animations: 'disabled',
    })
    expect(errors).toEqual([])
  })

  test(`album search cancellation, revisioned pause and frozen history in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language, true)
    await page.goto('/')
    const panel = await openSubscriptions(page, c)
    const card = panel.locator('[data-subscription-id="subscription-one"]')
    page.once('dialog', (dialog) => void dialog.accept())
    await panel.getByRole('button', { name: c.musicSubscriptionRunAll, exact: true }).click()
    await expect(panel.getByText(c.musicSubscriptionRunAllDone, { exact: true })).toBeVisible()
    expect(await calls(page, 'run_music_subscriptions')).toHaveLength(1)
    await panel.locator('.subscription-batch-toolbar').screenshot({
      path: `test-results/ui/music-subscription-run-all-${language}.png`,
      animations: 'disabled',
    })
    const serverBatch = panel.getByRole('region', {
      name: c.musicServerBatchAlbumHeading,
      exact: true,
    })
    const serverCard = serverBatch.locator('[data-batch-target-id="subscription-target"]')
    await expect(serverBatch).toContainText(c.musicServerBatchAvailableCount)
    await expect(serverCard).toHaveAttribute('data-batch-state', 'available')
    await expect(serverCard).toContainText('Living Room')
    expect((await calls(page, 'music_server_album_status')).at(-1)?.args).toEqual({
      request: { target_ids: ['subscription-target'] },
    })
    await page.evaluate(() => {
      window.musicSubscriptionsFixture.serverCurrent = false
    })
    await serverBatch.getByRole('button', { name: c.musicServerBatchRefresh, exact: true }).click()
    await expect(serverCard).toHaveAttribute('data-batch-state', 'stale')
    await expect(serverCard).toContainText(c.musicServerBatchNeedsSync)
    await page.evaluate(() => {
      const fixture = window.musicSubscriptionsFixture
      fixture.serverCurrent = true
      fixture.fail.music_server_album_status = 'timeout'
    })
    await serverBatch.getByRole('button', { name: c.musicServerBatchRefresh, exact: true }).click()
    await expect(serverBatch.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(serverCard).toHaveAttribute('data-batch-state', 'stale')
    await page.evaluate(() => {
      delete window.musicSubscriptionsFixture.fail.music_server_album_status
    })
    await serverBatch.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(serverCard).toHaveAttribute('data-batch-state', 'available')
    await expect(serverBatch).toContainText(c.musicServerBatchExact)
    await serverBatch.screenshot({
      path: `test-results/ui/music-server-batch-albums-${language}.png`,
      animations: 'disabled',
    })
    await expect(card).toContainText(c.musicSubscriptionVerified.replace('{present}', '0').replace('{missing}', '2'))
    await expect(card).toContainText(c.musicSubscriptionPending.replace('{count}', '1'))
    await expect(card).toContainText(c.musicSubscriptionPolicyUnsatisfied)
    await card.getByRole('button', { name: c.musicSubscriptionSearch, exact: true }).click()
    await expect(card.getByRole('button', { name: c.cancelJob, exact: true })).toBeVisible()
    await card.getByRole('button', { name: c.cancelJob, exact: true }).click()
    expect((await calls(page, 'cancel_job'))[0].args).toEqual({ id: 'run-2' })
    await expect(panel.locator('[data-run-id="run-2"]')).toContainText(c.musicSubscription_run_cancelled)
    const historic = panel.locator('[data-run-id="historic-run"]')
    await historic.locator('summary').click()
    await expect(historic).toContainText('revision-one')
    await expect(historic).toContainText('Original query')
    await expect(historic).toContainText(c.source_both)
    await expect(historic).toContainText('site-a')
    await expect(historic).toContainText('feed-a')
    await expect(historic).toContainText('44.1 kHz')
    await expect(historic).toContainText('historic-task')
    await expect(historic).toContainText(c.musicSubscriptionUpgradeRun)
    await expect(historic).toContainText(c.musicSubscriptionBaselineScore.replace('{score}', '90'))
    await card.getByRole('button', { name: c.pause, exact: true }).click()
    await expect(card).toContainText(c.musicSubscriptionPaused)
    const paused = (await calls(page, 'save_music_subscription'))[0].args?.request as MusicSubscriptionRequest
    expect(paused.expected_revision).toBe('revision-one')
    expect(paused.config.enabled).toBe(false)
    expect(paused.config.audio_policy.min_sample_rate_hz).toBe(44100)
    await expect(card.getByRole('button', { name: c.musicSubscriptionSearch, exact: true })).toBeDisabled()
    await card.getByRole('button', { name: c.resume, exact: true }).click()
    await expect(card.getByRole('button', { name: c.musicSubscriptionSearch, exact: true })).toBeEnabled()
    const resumed = (await calls(page, 'save_music_subscription'))[1].args?.request as MusicSubscriptionRequest
    expect(resumed.expected_revision).toBe('revision-1')
    expect(resumed.config.enabled).toBe(true)
    await card.getByRole('button', { name: c.musicSubscriptionEdit, exact: true }).click()
    const editor = panel.getByRole('form', { name: c.musicSubscriptionEdit, exact: true })
    await editor.getByRole('textbox', { name: c.musicSubscriptionQuery, exact: true }).fill('Changed query')
    await editor.getByRole('button', { name: c.save, exact: true }).click()
    await expect(editor).toHaveCount(0)
    await expect(historic).toContainText('Original query')
    await expect(historic).not.toContainText('Changed query')
    page.once('dialog', (dialog) => void dialog.accept())
    await card.getByRole('button', { name: c.musicSubscriptionRemove, exact: true }).click()
    await expect(card).toHaveCount(0)
    expect((await calls(page, 'delete_music_subscription'))[0].args).toEqual({
      id: 'subscription-one',
      expected_revision: 'revision-3',
    })
    await expect(historic).toBeVisible()
  })

  test(`subscription pending mutations and delayed stale progress cannot bypass review in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language, true)
    await page.goto('/')
    const panel = await openSubscriptions(page, c)
    const card = panel.locator('[data-subscription-id="subscription-one"]')
    await expect(card.locator('[data-progress-state]')).toHaveAttribute('data-progress-state', 'review')
    await page.evaluate(() => {
      window.musicSubscriptionsFixture.hold.music_subscription_progress = true
    })
    await panel.getByRole('button', { name: c.musicSubscriptionRefresh, exact: true }).click()
    await expect
      .poll(() =>
        page.evaluate(() => window.musicSubscriptionsFixture.pending.music_subscription_progress?.length ?? 0),
      )
      .toBe(1)
    await expect(card.getByRole('button', { name: c.musicSubscriptionEdit, exact: true })).toBeEnabled()
    await card.getByRole('button', { name: c.musicSubscriptionEdit, exact: true }).click()
    const editor = panel.getByRole('form', { name: c.musicSubscriptionEdit, exact: true })
    await page.evaluate(() => {
      window.musicSubscriptionsFixture.fail.save_music_subscription = 'music_subscription_changed'
    })
    await editor.getByRole('textbox', { name: c.musicSubscriptionQuery, exact: true }).fill('Unsaved query')
    await editor.getByRole('button', { name: c.save, exact: true }).click()
    await expect(editor.getByRole('alert')).toContainText(c.musicSubscriptionStale)
    await expect(editor.getByRole('button', { name: c.save, exact: true })).toBeDisabled()
    await editor.getByRole('button', { name: c.cancel, exact: true }).click()
    await page.evaluate(() => {
      const f = window.musicSubscriptionsFixture
      delete f.fail.save_music_subscription
      f.hold.save_music_subscription = true
      f.hold.music_subscription_progress = false
    })
    await card.getByRole('button', { name: c.pause, exact: true }).click()
    await expect
      .poll(() => page.evaluate(() => window.musicSubscriptionsFixture.pending.save_music_subscription?.length ?? 0))
      .toBe(1)
    for (const name of [c.musicSubscriptionEdit, c.musicSubscriptionRemove, c.musicSubscriptionRefresh])
      await expect(panel.getByRole('button', { name, exact: true })).toBeDisabled()
    await page.evaluate(() => window.musicSubscriptionsFixture.pending.music_subscription_progress.shift()?.())
    await expect(card).toHaveAttribute('data-revision', 'revision-one')
    await page.evaluate(() => window.musicSubscriptionsFixture.pending.save_music_subscription.shift()?.())
    await expect(card).toHaveAttribute('data-revision', 'revision-2')
    await expect(card.locator('[data-progress-state]')).toHaveAttribute('data-progress-state', 'paused')
    await expect(card.getByRole('button', { name: c.musicSubscriptionSearch, exact: true })).toBeDisabled()
    await expect(panel).not.toContainText('PRIVATE ERROR')
    await page.evaluate(() => {
      window.musicSubscriptionsFixture.fail.music_subscription_runs = 'timeout'
    })
    await panel.getByRole('button', { name: c.musicSubscriptionRefresh, exact: true }).click()
    await expect(
      panel.getByRole('region', { name: c.musicSubscriptionHistory, exact: true }).getByRole('alert'),
    ).toContainText(c.errorTimeout)
    await expect(panel.locator('[data-run-id="historic-run"]')).toBeVisible()
  })
}
