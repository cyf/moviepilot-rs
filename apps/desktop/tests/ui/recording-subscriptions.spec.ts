import { expect, type Page, test } from '@playwright/test'
import type {
  MusicRecordingDownloadAcceptance,
  MusicRecordingSubscription,
  MusicRecordingSubscriptionHistory,
  MusicRecordingSubscriptionProgress,
  MusicRecordingSubscriptionRequest,
  MusicRecordingSubscriptionRun,
} from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate } from './navigate'

type Call = { type: string; args?: Record<string, unknown> }
declare global {
  interface Window {
    recordingSubscriptionsFixture: {
      calls: Call[]
      subscriptions: MusicRecordingSubscription[]
      progress: MusicRecordingSubscriptionProgress[]
      runs: MusicRecordingSubscriptionRun[]
      history: MusicRecordingSubscriptionHistory[]
      acceptance: MusicRecordingDownloadAcceptance
      fail: Record<string, string>
      hold: Record<string, boolean>
      pending: Record<string, (() => void)[]>
      emitEvent: (topic: string) => void
      serverCurrent: boolean
    }
  }
}

async function install(page: Page, language: 'en' | 'zh-Hans', seeded = false) {
  await page.emulateMedia({ colorScheme: language === 'en' ? 'light' : 'dark', reducedMotion: 'reduce' })
  await page.addInitScript(
    ({ language, seeded }) => {
      const timestamp = '2026-10-27T03:00:00Z'
      const policy = {
        qualities: [],
        format_pattern: null,
        min_bitrate_bps: null,
        min_bit_depth: null,
        min_sample_rate_hz: null,
      }
      const target = {
        id: 'recording-subscription-target',
        recording: {
          id: '11111111-1111-4111-8111-111111111111',
          title: '独立录音',
          artist_id: null,
          artist_name: '录音音乐人',
          length_seconds: 180,
          disambiguation: null,
          first_release_date: null,
          video: false,
          aliases: [],
          genres: [],
          metadata: { total_tracks: null, original_date: null, isrcs: [], artist_credits: [], contributors: [] },
        },
        created_at: timestamp,
      }
      const subscription: MusicRecordingSubscription = {
        id: 'recording-subscription',
        revision: 'revision-initial',
        activation: 'activation-initial',
        target,
        config: {
          enabled: true,
          query: 'Original recording query',
          source: 'both',
          source_policy: {
            site_ids: ['site-a'],
            include_prowlarr: true,
            allow_partial: false,
            rss_feed_ids: ['feed-a'],
          },
          interval_minutes: 30,
          audio_policy: policy,
          allow_upgrades: true,
          upgrade_until_score: 96,
          min_seeders: 2,
          required: 'FLAC',
          excluded: 'demo',
          text_match_mode: 'terms',
          downloader_id: 'legacy',
          download_directory: '/Remote/音乐',
        },
        created_at: timestamp,
        last_run: null,
        last_error: null,
        best_accepted: null,
      }
      const acceptance: MusicRecordingDownloadAcceptance = {
        task: {
          id: 'accepted-recording-task',
          release_id: 'accepted-resource',
          release_title: '录音音乐人 独立录音 FLAC 24bit 96kHz',
          media: null,
          info_hash: null,
          torrent_hash: null,
          reference: null,
          connection_key: 'recording-connection',
          state: 'awaiting',
          progress: 0,
          downloader_state: null,
          error_code: null,
          content_path: null,
          created_at: timestamp,
          accepted_at: timestamp,
          last_seen_at: null,
          checked_at: null,
          library_item_ids: [],
          organized_at: null,
          downloader_id: 'legacy',
          requested_directory: '/Remote/音乐',
          classification_policy_revision: null,
          classification: null,
          recognition_rules: null,
        },
        review: {
          search_id: 'recording-subscription-search',
          matching_version: 1,
          policy,
          candidate: {
            release: {
              guid: 'accepted-resource',
              title: '录音音乐人 独立录音 FLAC 24bit 96kHz',
              description: '',
              labels: [],
              indexer: 'Music source',
              download_url: '',
              size: 512000000,
              seeders: 5,
              protocol: 'torrent',
              info_hash: null,
              attributes: {
                media_category: 'music',
                published_at: null,
                download_volume_factor: null,
                promotion_expires_at: null,
              },
            },
            audio: {
              codecs: ['FLAC'],
              lossless: true,
              sample_rate_hz: 96000,
              bit_depth: 24,
              bitrate_bps: null,
              quality: 'hires',
              quality_score: 96,
              conflicts: [],
            },
            matching: { status: 'matched', reasons: ['matched'], title_matches: true, artist_matches: true },
            policy_evaluation: { accepted: true, reasons: [] },
          },
          allow_candidate: false,
          reviewed_at: timestamp,
        },
        accepted_at: timestamp,
        listing_score: 96,
      }
      const persisted = localStorage.getItem('recording-subscriptions-ui')
      const state = persisted ? JSON.parse(persisted) : null
      const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
      const progressFor = (sub: MusicRecordingSubscription): MusicRecordingSubscriptionProgress => ({
        subscription_id: sub.id,
        revision: sub.revision,
        activation: sub.activation,
        state: sub.config.enabled ? (sub.best_accepted ? 'upgrading' : 'searching') : 'paused',
        best_accepted: sub.best_accepted,
        active_task_ids: [],
        active_job_id: null,
        error_code: null,
      })
      const fixture: Window['recordingSubscriptionsFixture'] = {
        calls: [],
        subscriptions: state?.subscriptions ?? (seeded ? [subscription] : []),
        progress: [],
        runs: state?.runs ?? [],
        history: state?.history ?? [],
        acceptance,
        fail: {},
        hold: {},
        pending: {},
        emitEvent: () => {},
        serverCurrent: true,
      }
      fixture.progress = fixture.subscriptions.map(progressFor)
      window.recordingSubscriptionsFixture = fixture
      const persist = () =>
        localStorage.setItem(
          'recording-subscriptions-ui',
          JSON.stringify({ subscriptions: fixture.subscriptions, runs: fixture.runs, history: fixture.history }),
        )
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
              hue: 285,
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
            return { albums: [], artists: [], page: 1, pages: 1 }
          case 'music_recordings':
            return { recordings: [target.recording], total: 1, page: 1, pages: 1 }
          case 'music_recording':
            return target.recording
          case 'music_recording_releases':
            return { recording_id: target.recording.id, releases: [], total: 0, page: 1, pages: 1 }
          case 'music_recording_acquisition_target':
            return target
          case 'music_recording_acquisitions':
            return { items: [], total: 0, page: 1, pages: 1 }
          case 'sites':
            return [{ config: { id: 'site-a', name: 'Music site', enabled: true } }]
          case 'rss_feeds':
            return [
              {
                id: 'feed-a',
                revision: 'feed-revision',
                name: 'Music RSS',
                enabled: true,
                interval_minutes: 15,
                last_run: null,
                last_error: null,
              },
            ]
          case 'music_recording_subscriptions':
            return copy(fixture.subscriptions)
          case 'music_recording_subscription_progresses':
            return copy(fixture.progress)
          case 'run_music_recording_subscriptions':
            return null
          case 'music_server_recording_status': {
            const request = args.request as { target_ids: string[] }
            return {
              checked_at: timestamp,
              items: request.target_ids.map((targetId) => ({
                target_id: targetId,
                checked_at: timestamp,
                sources: [
                  {
                    server_id: 'plex-primary',
                    name: 'Plex Music',
                    kind: 'plex',
                    current: fixture.serverCurrent,
                    synced_at: timestamp,
                    error_code: fixture.serverCurrent ? null : 'server_inventory_stale',
                    revision: 'plex-revision',
                    tracks: [],
                  },
                ],
                reported_present: fixture.serverCurrent,
                current: fixture.serverCurrent,
              })),
            }
          }
          case 'save_music_recording_subscription': {
            const request = args.request as MusicRecordingSubscriptionRequest
            const old = fixture.subscriptions.find((item) => item.id === request.id)
            if (request.id && old?.revision !== request.expected_revision)
              throw { code: 'music_recording_subscription_changed' }
            const saved: MusicRecordingSubscription = {
              ...copy(old ?? subscription),
              id: request.id ?? subscription.id,
              revision: `revision-${fixture.calls.filter((call) => call.type === command.type).length}`,
              config: copy(request.config),
            }
            fixture.subscriptions = [saved, ...fixture.subscriptions.filter((item) => item.id !== saved.id)]
            fixture.progress = fixture.subscriptions.map(progressFor)
            persist()
            return copy(saved)
          }
          case 'delete_music_recording_subscription':
            fixture.subscriptions = fixture.subscriptions.filter((item) => item.id !== args.id)
            fixture.progress = fixture.progress.filter((item) => item.subscription_id !== args.id)
            persist()
            return null
          case 'music_recording_subscription_runs': {
            const items = fixture.runs.filter((run) => !args.id || run.subscription_id === args.id)
            return { items: copy(items), total: items.length, page: 1, pages: 1 }
          }
          case 'start_music_recording_subscription_search': {
            const sub = fixture.subscriptions.find((item) => item.id === args.id)
            if (!sub) throw new Error('Missing recording subscription')
            const run: MusicRecordingSubscriptionRun = {
              id: `recording-run-${fixture.runs.length + 1}`,
              subscription_id: sub.id,
              revision: sub.revision,
              activation: sub.activation,
              trigger: 'manual',
              state: 'running',
              subscription: copy(sub),
              created_at: timestamp,
              started_at: timestamp,
              finished_at: null,
              search_id: 'recording-search',
              considered: 4,
              baseline_listing_score: sub.best_accepted?.listing_score ?? null,
              baseline_acceptance_fingerprint: null,
              submitted_task_ids: [],
              error_code: null,
            }
            fixture.runs.unshift(run)
            fixture.progress = fixture.progress.map((item) =>
              item.subscription_id === sub.id ? { ...item, state: 'searching', active_job_id: run.id } : item,
            )
            persist()
            return {
              id: run.id,
              kind: 'music_recording_subscription',
              title: target.recording.title,
              state: 'running',
              detail: '',
              localized_detail: null,
              created_at: timestamp,
              subscription_search: null,
            }
          }
          case 'cancel_job':
            fixture.runs = fixture.runs.map((run) =>
              run.id === args.id ? { ...run, state: 'cancelled', finished_at: timestamp } : run,
            )
            fixture.progress = fixture.progress.map((item) =>
              item.active_job_id === args.id ? { ...item, active_job_id: null, state: 'searching' } : item,
            )
            persist()
            return null
          case 'music_recording_subscription_history': {
            const request = args.request as { page: number; query: string }
            const items = fixture.history.filter((item) =>
              `${item.subscription.target.recording.title} ${item.subscription.target.recording.artist_name}`.includes(
                request.query,
              ),
            )
            return { items: copy(items), total: items.length, page: request.page, pages: 1 }
          }
          case 'reconcile_music_recording_subscription_completions': {
            const ready = fixture.subscriptions.filter(
              (sub) =>
                sub.best_accepted &&
                (!sub.config.allow_upgrades ||
                  sub.best_accepted.listing_score >= (sub.config.upgrade_until_score ?? 100)),
            )
            for (const sub of ready) {
              if (!sub.best_accepted) throw new Error('Missing recording acceptance')
              fixture.history.unshift({
                id: `history-${fixture.history.length + 1}`,
                revision: `history-revision-${fixture.history.length + 1}`,
                subscription: copy(sub),
                acceptance: copy(sub.best_accepted),
                basis: 'download_accepted',
                completed_at: timestamp,
                restored_at: null,
              })
            }
            fixture.subscriptions = fixture.subscriptions.filter((sub) => !ready.some((item) => item.id === sub.id))
            fixture.progress = fixture.subscriptions.map(progressFor)
            persist()
            return ready.length
          }
          case 'restore_music_recording_subscription_history': {
            const record = fixture.history.find((item) => item.id === args.id)
            if (!record) throw new Error('Missing recording acceptance record')
            if (record.revision !== args.expected_revision)
              throw { code: 'music_recording_subscription_history_changed' }
            if (fixture.subscriptions.some((sub) => sub.id === record.subscription.id))
              throw { code: 'music_recording_subscription_restore_conflict' }
            const restored = {
              ...copy(record.subscription),
              revision: 'restored-revision',
              activation: 'restored-activation',
              config: { ...copy(record.subscription.config), enabled: false },
              best_accepted: null,
            }
            fixture.subscriptions.push(restored)
            fixture.progress = fixture.subscriptions.map(progressFor)
            record.restored_at = timestamp
            record.revision = 'history-restored-revision'
            persist()
            return copy(restored)
          }
          case 'delete_music_recording_subscription_history':
            fixture.history = fixture.history.filter((item) => item.id !== args.id)
            persist()
            return null
          default:
            return []
        }
      }
      Object.defineProperty(window, 'isTauri', { value: true })
      const callbacks = new Map<number, (event: unknown) => void>()
      const listeners = new Map<number, string>()
      let callbackId = 0
      fixture.emitEvent = (topic) => {
        for (const [id, event] of listeners) {
          if (event === 'engine-event')
            callbacks.get(id)?.({ event, id, payload: { generation: 1, topic, message: 'Changed' } })
        }
      }
      Object.defineProperty(window, '__TAURI_INTERNALS__', {
        configurable: true,
        value: {
          transformCallback: (callback: (event: unknown) => void) => {
            const id = ++callbackId
            callbacks.set(id, callback)
            return id
          },
          invoke: async (
            name: string,
            payload: { command?: Call; event?: string; handler?: number; eventId?: number },
          ) => {
            if (name === 'server_selection') {
              const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
              const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
              return {
                target: 'local',
                endpoint: null,
                session: { target: 'local', endpoint: null, generation: 1, settings },
              }
            }
            if (name === 'plugin:event|listen' && payload.event && payload.handler != null) {
              listeners.set(payload.handler, payload.event)
              return payload.handler
            }
            if (name === 'plugin:event|unlisten') {
              if (payload.eventId != null) listeners.delete(payload.eventId)
              return null
            }
            if (name !== 'execute' || !payload.command) return null
            const command = payload.command
            fixture.calls.push(copy(command))
            if (fixture.fail[command.type])
              throw { code: fixture.fail[command.type], message: 'PRIVATE PROVIDER ERROR' }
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
  await page.goto('/')
}

const calls = (page: Page, type: string) =>
  page.evaluate((type) => window.recordingSubscriptionsFixture.calls.filter((call) => call.type === type), type)
async function openSubscriptions(page: Page, c: Record<keyof typeof en, string>) {
  await navigate(page, c.music)
  await page.getByRole('tab', { name: c.recordingSubscriptions, exact: true }).click()
  return page.getByRole('region', { name: c.recordingSubscriptions, exact: true })
}

for (const language of ['en', 'zh-Hans'] as const) {
  const c = language === 'en' ? en : zhHans
  test(`recording subscription discovery and complete settings round trip in ${language}`, async ({ page }) => {
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await install(page, language)
    await navigate(page, c.music)
    await page.getByRole('combobox', { name: c.musicCatalogMode, exact: true }).selectOption('recordings')
    await page.getByRole('textbox', { name: c.musicRecordingSearch, exact: true }).fill('独立录音')
    await page
      .getByRole('region', { name: c.musicRecordings, exact: true })
      .getByRole('button', { name: c.searchAction, exact: true })
      .click()
    await page.locator('.recording-result').click()
    const details = page.getByRole('dialog', { name: c.musicRecordingDetails, exact: true })
    await details.getByRole('button', { name: c.recordingSubscriptionCreate, exact: true }).click()
    const acquisition = page.getByRole('dialog', { name: c.recordingAcquisition, exact: true })
    const editor = acquisition.getByRole('form', { name: c.recordingSubscriptionCreate, exact: true })
    await expect(editor).toBeVisible()
    await expect(editor.getByRole('checkbox', { name: c.musicSubscriptionEnable, exact: true })).not.toBeChecked()
    await expect(editor.getByRole('combobox', { name: c.musicServerPolicy, exact: true })).toHaveCount(0)
    await editor.getByRole('textbox', { name: c.musicSubscriptionQuery, exact: true }).fill('Recording 独立')
    await editor.getByRole('combobox', { name: c.musicSubscriptionSource, exact: true }).selectOption('both')
    await editor.getByRole('spinbutton', { name: c.musicSubscriptionInterval, exact: true }).fill('45')
    await editor.getByRole('checkbox', { name: c.subscriptionAllSites, exact: true }).uncheck()
    await editor.getByRole('checkbox', { name: 'Music site', exact: true }).check()
    await editor.getByRole('checkbox', { name: c.subscriptionProwlarr, exact: true }).uncheck()
    await editor.getByRole('checkbox', { name: c.subscriptionPartial, exact: true }).uncheck()
    await editor.getByRole('checkbox', { name: c.subscriptionAllFeeds, exact: true }).uncheck()
    await editor.getByRole('checkbox', { name: 'Music RSS', exact: true }).check()
    await editor.getByRole('checkbox', { name: c.musicResourceQuality_hires, exact: true }).check()
    await editor.getByRole('textbox', { name: c.musicResourceFormat, exact: true }).fill('FLAC|ALAC')
    await editor.getByRole('spinbutton', { name: c.musicResourceMinDepth, exact: true }).fill('24')
    await editor.getByRole('spinbutton', { name: c.musicResourceMinSampleRate, exact: true }).fill('96')
    await editor.getByRole('spinbutton', { name: c.musicSubscriptionSeeders, exact: true }).fill('3')
    await editor.getByRole('combobox', { name: c.musicSubscriptionTextMode, exact: true }).selectOption('regex')
    await editor.getByRole('textbox', { name: c.musicSubscriptionRequired, exact: true }).fill('FLAC|ALAC')
    await editor.getByRole('textbox', { name: c.musicSubscriptionExcluded, exact: true }).fill('demo|sample')
    await editor.getByRole('checkbox', { name: c.musicSubscriptionUpgrades, exact: true }).check()
    await editor.getByRole('spinbutton', { name: c.musicSubscriptionUpgradeScore, exact: true }).fill('96')
    await editor.getByRole('combobox', { name: c.downloaderTarget, exact: true }).selectOption('legacy')
    await editor.getByRole('textbox', { name: c.downloadDirectory, exact: true }).fill('/Remote/录音')
    await editor.getByRole('button', { name: c.save, exact: true }).click()
    await expect(page.getByRole('tab', { name: c.recordingSubscriptions, exact: true })).toHaveAttribute(
      'aria-selected',
      'true',
    )
    const request = (await calls(page, 'save_music_recording_subscription'))[0].args
      ?.request as MusicRecordingSubscriptionRequest
    expect(request).toEqual({
      id: null,
      expected_revision: null,
      target_id: 'recording-subscription-target',
      config: {
        enabled: false,
        query: 'Recording 独立',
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
          min_bitrate_bps: null,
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
        download_directory: '/Remote/录音',
      },
    })
    expect(await calls(page, 'submit_recording_resource')).toHaveLength(0)
    await page.reload()
    const panel = await openSubscriptions(page, c)
    await panel.getByRole('button', { name: c.recordingSubscriptionEdit, exact: true }).click()
    const persisted = panel.getByRole('form', { name: c.recordingSubscriptionEdit, exact: true })
    await expect(persisted.getByRole('textbox', { name: c.downloadDirectory, exact: true })).toHaveValue('/Remote/录音')
    await expect(persisted.getByRole('spinbutton', { name: c.musicResourceMinSampleRate, exact: true })).toHaveValue(
      '96',
    )
    await page.setViewportSize({ width: 360, height: 900 })
    expect(await panel.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
    await page.evaluate(() => window.scrollTo(0, 0))
    await page.screenshot({
      path: `test-results/ui/recording-subscription-editor-${language}.png`,
      animations: 'disabled',
    })
    expect(errors).toEqual([])
  })

  test(`recording run cancellation, acceptance archive, fresh paused restore and safe deletion in ${language}`, async ({
    page,
  }) => {
    await install(page, language, true)
    const panel = await openSubscriptions(page, c)
    const card = panel.locator('[data-subscription-id="recording-subscription"]')
    page.once('dialog', (dialog) => void dialog.accept())
    await panel.getByRole('button', { name: c.recordingSubscriptionRunAll, exact: true }).click()
    await expect(panel.getByText(c.recordingSubscriptionRunAllDone, { exact: true })).toBeVisible()
    expect(await calls(page, 'run_music_recording_subscriptions')).toHaveLength(1)
    await panel.locator('.subscription-batch-toolbar').screenshot({
      path: `test-results/ui/recording-subscription-run-all-${language}.png`,
      animations: 'disabled',
    })
    const serverBatch = panel.getByRole('region', {
      name: c.musicServerBatchRecordingHeading,
      exact: true,
    })
    const serverCard = serverBatch.locator('[data-batch-target-id="recording-subscription-target"]')
    await expect(serverBatch).toContainText(c.musicServerBatchAvailableCount)
    await expect(serverCard).toHaveAttribute('data-batch-state', 'available')
    await expect(serverCard).toContainText('Plex Music')
    expect((await calls(page, 'music_server_recording_status')).at(-1)?.args).toEqual({
      request: { target_ids: ['recording-subscription-target'] },
    })
    await serverBatch.screenshot({
      path: `test-results/ui/music-server-batch-recordings-${language}.png`,
      animations: 'disabled',
    })
    await expect(card).toContainText(c.recordingSubscriptionNoAcceptance)
    await expect(card).not.toContainText(c.musicSubscriptionCoverageUnknown)
    await card.getByRole('button', { name: c.recordingSubscriptionSearch, exact: true }).click()
    await card.getByRole('button', { name: c.cancelJob, exact: true }).click()
    expect((await calls(page, 'cancel_job'))[0].args).toEqual({ id: 'recording-run-1' })
    const run = panel.locator('[data-run-id="recording-run-1"]')
    await expect(run).toContainText(c.musicSubscription_run_cancelled)
    await run.locator('summary').click()
    await expect(run).toContainText('activation-initial')
    await expect(run).toContainText('Original recording query')
    await page.evaluate(() => {
      const fixture = window.recordingSubscriptionsFixture
      fixture.subscriptions[0].best_accepted = fixture.acceptance
      fixture.progress[0].best_accepted = fixture.acceptance
      fixture.progress[0].state = 'complete'
    })
    await panel.getByRole('button', { name: c.recordingSubscriptionRefresh, exact: true }).click()
    await expect(card).toContainText(c.recordingSubscriptionListingScore.replace('{score}', '96'))
    const history = panel.getByRole('region', { name: c.recordingSubscriptionCompletionHistory, exact: true })
    await history.getByRole('button', { name: c.musicSubscriptionCompletionCheck, exact: true }).click()
    await expect(card).toHaveCount(0)
    const record = history.locator('[data-completion-id="history-1"]')
    await expect(record).toContainText(c.recordingSubscriptionAcceptance)
    await expect(record).toContainText(c.recordingSubscriptionListingScore.replace('{score}', '96'))
    await record.getByText(c.recordingSubscriptionListingClaims, { exact: true }).click()
    await expect(record).toContainText(c.recordingSubscriptionEvidenceHint)
    await expect(record).toContainText('accepted-recording-task')
    page.once('dialog', (dialog) => void dialog.accept())
    await record.getByRole('button', { name: c.musicSubscriptionCompletionRestore, exact: true }).click()
    expect((await calls(page, 'restore_music_recording_subscription_history'))[0].args).toEqual({
      id: 'history-1',
      expected_revision: 'history-revision-1',
      confirmed: true,
    })
    await expect(card).toContainText(c.musicSubscriptionPaused)
    await expect(card).toContainText(c.recordingSubscriptionNoAcceptance)
    await expect(card.getByRole('button', { name: c.recordingSubscriptionSearch, exact: true })).toBeDisabled()
    await expect(record).toContainText(c.recordingSubscriptionAcceptance)
    await record.getByText(c.musicSubscriptionCompletionSnapshot, { exact: true }).click()
    await expect(record).toContainText('activation-initial')
    const restored = await page.evaluate(() => window.recordingSubscriptionsFixture.subscriptions[0])
    expect(restored.activation).toBe('restored-activation')
    expect(restored.best_accepted).toBeNull()
    page.once('dialog', (dialog) => void dialog.accept())
    await record.getByRole('button', { name: c.musicSubscriptionCompletionDelete, exact: true }).click()
    expect((await calls(page, 'delete_music_recording_subscription_history'))[0].args).toEqual({
      id: 'history-1',
      expected_revision: 'history-restored-revision',
      confirmed: true,
    })
    await expect(record).toHaveCount(0)
    await expect(card).toBeVisible()
    await expect(run).toBeVisible()
    expect(await calls(page, 'remove_download_task')).toHaveLength(0)
  })

  test(`recording stale revisions and mismatched activation progress are guarded in ${language}`, async ({ page }) => {
    await install(page, language, true)
    const panel = await openSubscriptions(page, c)
    const card = panel.locator('[data-subscription-id="recording-subscription"]')
    await page.evaluate(() => {
      const fixture = window.recordingSubscriptionsFixture
      fixture.progress[0].activation = 'older-activation'
      fixture.progress[0].best_accepted = fixture.acceptance
      fixture.progress[0].state = 'complete'
    })
    await panel.getByRole('button', { name: c.recordingSubscriptionRefresh, exact: true }).click()
    await expect(card.locator('[data-progress-state]')).toHaveCount(0)
    await expect(card).not.toContainText(c.recordingSubscriptionListingScore.replace('{score}', '96'))
    await card.getByRole('button', { name: c.recordingSubscriptionEdit, exact: true }).click()
    const editor = panel.getByRole('form', { name: c.recordingSubscriptionEdit, exact: true })
    await page.evaluate(() => {
      window.recordingSubscriptionsFixture.fail.save_music_recording_subscription =
        'music_recording_subscription_changed'
    })
    await editor.getByRole('button', { name: c.save, exact: true }).click()
    await expect(editor.getByRole('alert')).toHaveText(c.recordingSubscriptionStale)
    await expect(editor.getByRole('button', { name: c.save, exact: true })).toBeDisabled()
    await expect(editor).not.toContainText('PRIVATE PROVIDER ERROR')
    await editor.getByRole('button', { name: c.cancel, exact: true }).click()
    await page.evaluate(() => {
      delete window.recordingSubscriptionsFixture.fail.save_music_recording_subscription
      window.recordingSubscriptionsFixture.hold.save_music_recording_subscription = true
    })
    await card.getByRole('button', { name: c.pause, exact: true }).click()
    await expect(card.getByRole('button', { name: c.recordingSubscriptionRemove, exact: true })).toBeDisabled()
    await expect(panel.getByRole('button', { name: c.recordingSubscriptionRefresh, exact: true })).toBeDisabled()
    await page.evaluate(() => {
      window.recordingSubscriptionsFixture.pending.save_music_recording_subscription.splice(0).forEach((resolve) => {
        resolve()
      })
    })
    await expect(card).toContainText(c.musicSubscriptionPaused)
    await expect(card.getByRole('button', { name: c.recordingSubscriptionRemove, exact: true })).toBeEnabled()
  })

  test(`recording lifecycle events preserve a draft and reload after editing in ${language}`, async ({ page }) => {
    await install(page, language, true)
    const panel = await openSubscriptions(page, c)
    const card = panel.locator('[data-subscription-id="recording-subscription"]')
    await expect(card).toBeVisible()
    await card.getByRole('button', { name: c.recordingSubscriptionEdit, exact: true }).click()
    const editor = panel.getByRole('form', { name: c.recordingSubscriptionEdit, exact: true })
    await editor.getByRole('textbox', { name: c.musicSubscriptionQuery, exact: true }).fill('Unsaved draft')
    await page.clock.install()
    const before = (await calls(page, 'music_recording_subscriptions')).length
    await page.evaluate(() => {
      const fixture = window.recordingSubscriptionsFixture
      fixture.subscriptions[0].best_accepted = fixture.acceptance
      fixture.progress[0].best_accepted = fixture.acceptance
      fixture.progress[0].state = 'upgrading'
      fixture.emitEvent('music_recording_subscriptions')
    })
    await page.clock.runFor(250)
    await expect(editor.getByRole('textbox', { name: c.musicSubscriptionQuery, exact: true })).toHaveValue(
      'Unsaved draft',
    )
    expect((await calls(page, 'music_recording_subscriptions')).length).toBe(before)
    await editor.getByRole('button', { name: c.cancel, exact: true }).click()
    await expect(card).toContainText(c.recordingSubscriptionListingScore.replace('{score}', '96'))
    expect((await calls(page, 'music_recording_subscriptions')).length).toBeGreaterThan(before)
  })
}
