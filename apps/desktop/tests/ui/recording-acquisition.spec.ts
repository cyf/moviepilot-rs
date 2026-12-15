import { expect, type Page, test } from '@playwright/test'
import type {
  DownloadTask,
  MusicRecordingAcquisition,
  MusicRecordingAcquisitionTarget,
  MusicRecordingResourceCandidate,
} from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate } from './navigate'

type Call = { type: string; args?: Record<string, unknown> }
type Copy = Record<keyof typeof en, string>
declare global {
  interface Window {
    recordingAcquisitionFixture: {
      calls: Call[]
      targets: MusicRecordingAcquisitionTarget[]
      acquisitions: MusicRecordingAcquisition[]
      hold: Record<string, boolean>
      pending: Record<string, () => void>
      settled: string[]
      fail: Record<string, string>
    }
  }
}

async function install(page: Page, language: 'en' | 'zh-Hans') {
  await page.emulateMedia({ colorScheme: language === 'en' ? 'dark' : 'light', reducedMotion: 'reduce' })
  await page.addInitScript((language) => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const timestamp = '2026-10-27T01:02:03Z'
    const target = (index: number): MusicRecordingAcquisitionTarget => ({
      id: `recording-target-${index}`,
      recording: {
        id: index === 1 ? '11111111-1111-4111-8111-111111111111' : '22222222-2222-4222-8222-222222222222',
        title: index === 1 ? '独立录音' : 'Another recording',
        artist_id: null,
        artist_name: index === 1 ? '录音音乐人' : 'Other performer',
        length_seconds: 205,
        disambiguation: null,
        first_release_date: null,
        video: false,
        aliases: [],
        genres: [],
        metadata: { total_tracks: null, original_date: null, isrcs: [], artist_credits: [], contributors: [] },
      },
      created_at: timestamp,
    })
    const targets = [target(1), target(2)]
    const policy = {
      qualities: [],
      format_pattern: null,
      min_bitrate_bps: null,
      min_bit_depth: null,
      min_sample_rate_hz: null,
    }
    const candidate = (kind: 'matched' | 'candidate' | 'rejected', suffix = ''): MusicRecordingResourceCandidate => ({
      release: {
        guid: `${kind}-resource${suffix}`,
        title: `${kind === 'rejected' ? 'Different artist Different song' : '录音音乐人 独立录音'} FLAC ${kind}${suffix}`,
        description: '',
        labels: [],
        indexer: 'Recording indexer',
        download_url: '',
        size: 1024 ** 3,
        seeders: 7,
        protocol: 'torrent',
        info_hash: null,
        attributes: { published_at: null, download_volume_factor: null, promotion_expires_at: null },
      },
      audio: {
        codecs: ['FLAC'],
        lossless: true,
        sample_rate_hz: 44100,
        bit_depth: 16,
        bitrate_bps: null,
        quality: 'lossless',
        quality_score: 90,
        conflicts: [],
      },
      matching: {
        status: kind,
        reasons: [kind === 'matched' ? 'matched' : kind === 'candidate' ? 'category_unverified' : 'category_conflict'],
        title_matches: kind !== 'rejected',
        artist_matches: kind !== 'rejected',
      },
      policy_evaluation: { accepted: kind !== 'rejected', reasons: kind === 'rejected' ? ['quality_unknown'] : [] },
    })
    const task = (id: string, state: DownloadTask['state']): DownloadTask => ({
      id,
      release_id: `${id}-resource`,
      release_title: '录音音乐人 独立录音 FLAC',
      media: null,
      info_hash: null,
      torrent_hash: null,
      reference: null,
      connection_key: 'fixture-connection',
      state,
      progress: state === 'completed' ? 1 : 0,
      downloader_state: null,
      error_code: null,
      content_path: state === 'completed' ? '/Mounted/录音/track.flac' : null,
      created_at: timestamp,
      accepted_at: timestamp,
      last_seen_at: null,
      checked_at: null,
      library_item_ids: [],
      organized_at: null,
      downloader_id: null,
      requested_directory: null,
      classification_policy_revision: null,
      classification: null,
      recognition_rules: null,
    })
    const review = {
      search_id: 'saved-recording-search',
      matching_version: 1,
      policy,
      candidate: candidate('candidate'),
      allow_candidate: true,
      reviewed_at: timestamp,
    }
    const fixture: Window['recordingAcquisitionFixture'] = {
      calls: [],
      targets,
      acquisitions: [
        { id: 'saved-uncertain', target: targets[1], task: task('saved-uncertain', 'uncertain'), review },
        { id: 'saved-completed', target: targets[0], task: task('saved-completed', 'completed'), review },
      ],
      hold: {},
      pending: {},
      settled: [],
      fail: {},
    }
    window.recordingAcquisitionFixture = fixture
    const reply = async <T>(key: string, value: T): Promise<T> => {
      const frozen = JSON.parse(JSON.stringify(value)) as T
      if (fixture.hold[key])
        await new Promise<void>((resolve) => {
          fixture.pending[key] = resolve
        })
      fixture.settled.push(key)
      return frozen
    }
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {
        transformCallback: () => 1,
        invoke: async (command: string, payload: { command: Call }) => {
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
          const request = JSON.parse(JSON.stringify(payload.command)) as Call
          fixture.calls.push(request)
          const args = request.args ?? {}
          if (fixture.fail[request.type])
            throw { code: fixture.fail[request.type], message: 'Private recording fixture failure', retryable: true }
          switch (request.type) {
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
                hue: 305,
                media_server_url: '',
                media_server_kind: 'jellyfin',
              }
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'secret_status':
              return {}
            case 'music_explore':
              return { albums: [], artists: [], page: 1, pages: 1 }
            case 'music_recordings':
              return { recordings: targets.map((item) => item.recording), page: 1, pages: 1, total: 2 }
            case 'music_recording':
              return targets.find((item) => item.recording.id === args.id)?.recording
            case 'music_recording_releases':
              return { recording_id: args.id, releases: [], page: 1, pages: 1, total: 0 }
            case 'music_recording_acquisition_target':
              return reply(
                `target:${args.recording_id}`,
                targets.find((item) => item.recording.id === args.recording_id),
              )
            case 'music_server_recording_presence': {
              const present = args.target_id === targets[0]?.id
              return reply('server-presence', {
                target_id: args.target_id,
                checked_at: timestamp,
                reported_present: present,
                current: true,
                sources: [
                  {
                    server_id: 'music-server',
                    name: 'Living room music',
                    kind: 'jellyfin',
                    current: true,
                    synced_at: timestamp,
                    error_code: null,
                    revision: 'server-snapshot-r1',
                    tracks: present
                      ? [
                          {
                            library_id: 'music',
                            item_id: 'track-independent-recording',
                            title: '独立录音',
                            artists: ['录音音乐人'],
                            recording_id: '11111111-1111-4111-8111-111111111111',
                          },
                        ]
                      : [],
                  },
                ],
              })
            }
            case 'search_recording_resources':
              return reply(`search:${args.query ?? 'default'}`, {
                id: `search:${args.query ?? 'default'}`,
                matching_version: 1,
                policy: args.policy,
                target: targets.find((item) => item.id === args.target_id),
                query: args.query ?? '录音音乐人 独立录音',
                candidates: [
                  candidate('matched', args.query ? `-${args.query}` : ''),
                  candidate('candidate'),
                  candidate('rejected'),
                ],
                failures: [{ site_id: null, name: 'Unavailable source', code: 'timeout', retryable: true }],
                truncated: ['Limited source'],
                searched: 2,
              })
            case 'downloader_connections':
              return { instances: [], default_id: null }
            case 'download_destination':
              return reply(`route:${args.download_directory ?? 'default'}`, {
                downloader_id: args.downloader_id ?? 'legacy',
                name: args.downloader_id ? 'Explicit downloader' : 'Routed downloader',
                default_directory: '/Downloads/音乐',
                requested_directory: args.download_directory,
                fingerprint: `destination:${args.downloader_id ?? 'inherit'}:${args.download_directory ?? 'default'}`,
              })
            case 'submit_recording_resource': {
              const selectedTarget = targets.find((item) => item.id === args.target_id)
              if (
                !selectedTarget ||
                args.expected_destination !==
                  `destination:${args.downloader_id ?? 'inherit'}:${args.directory ?? 'default'}`
              )
                throw new Error('Unreviewed destination')
              const selectedCandidate = candidate(
                String(args.release_id).startsWith('candidate') ? 'candidate' : 'matched',
              )
              const value = task(`submitted-${fixture.acquisitions.length}`, 'awaiting')
              value.release_id = String(args.release_id)
              value.requested_directory = args.directory as string | null
              value.downloader_id = args.downloader_id as string | null
              fixture.acquisitions.unshift({
                id: value.id,
                target: selectedTarget,
                task: value,
                review: {
                  ...review,
                  search_id: String(args.expected_search),
                  candidate: selectedCandidate,
                  allow_candidate: Boolean(args.allow_candidate),
                },
              })
              return reply('submit', {
                id: 'submit-job',
                kind: 'download',
                title: 'Recording download',
                state: 'completed',
                detail: '',
                localized_detail: null,
                created_at: timestamp,
                subscription_search: null,
              })
            }
            case 'music_recording_acquisitions':
              return reply(`history:${args.page}`, {
                items: args.page === 1 ? fixture.acquisitions : [fixture.acquisitions[1]],
                page: args.page,
                pages: 2,
                total: 26,
              })
            case 'reconcile_downloads':
              for (const item of fixture.acquisitions)
                if (item.task.state === 'awaiting') {
                  item.task.state = 'completed'
                  item.task.progress = 1
                  item.task.content_path = '/Mounted/录音/track.flac'
                }
              return { checked: fixture.acquisitions.length, matched: 1, completed: 1, issues: 0 }
            case 'music_download_source':
              return reply('source', {
                task_id: args.task_id,
                target_id: targets[0].id,
                path: '/Mounted/录音/track.flac',
                is_directory: false,
                scan_root: '/Mounted/录音',
              })
            case 'music_library':
              return {
                files: [],
                root: '/Mounted/录音',
                watching: false,
                last_scan: null,
                scan: null,
                page: 1,
                pages: 1,
                total: 0,
              }
            default:
              return []
          }
        },
      },
    })
  }, language)
  await page.goto('/')
  const c = language === 'en' ? en : zhHans
  await page.locator('.app-shell').waitFor()
  if (await page.locator('.mobile-menu-button').isVisible()) {
    await page.locator('.mobile-menu-button').click()
    await page.locator('.sidebar .nav-item[data-page="music"]').click()
  } else await navigate(page, c.music)
  await page.getByRole('combobox', { name: c.musicCatalogMode, exact: true }).selectOption('recordings')
}
async function openTarget(page: Page, c: Copy) {
  const search = page.getByRole('textbox', { name: c.musicRecordingSearch, exact: true })
  await search.fill('独立录音')
  await search.press('Enter')
  await page.locator('.recording-result').first().click()
  await page
    .getByRole('dialog', { name: c.musicRecordingDetails, exact: true })
    .getByRole('button', { name: c.recordingAcquisitionOpen, exact: true })
    .click()
  await expect(page.locator('.recording-acquisition-target')).toHaveAttribute('data-target-id', 'recording-target-1')
  return page.getByRole('dialog', { name: c.recordingAcquisition, exact: true })
}
async function hold(page: Page, key: string) {
  await page.evaluate((key) => {
    window.recordingAcquisitionFixture.hold[key] = true
  }, key)
}
async function release(page: Page, key: string) {
  await expect.poll(() => page.evaluate((key) => !!window.recordingAcquisitionFixture.pending[key], key)).toBe(true)
  await page.evaluate((key) => {
    window.recordingAcquisitionFixture.hold[key] = false
    window.recordingAcquisitionFixture.pending[key]?.()
  }, key)
  await expect
    .poll(() => page.evaluate((key) => window.recordingAcquisitionFixture.settled.includes(key), key))
    .toBe(true)
}

for (const language of ['en', 'zh-Hans'] as const) {
  const c = language === 'en' ? en : zhHans
  test(`recording acquisition reviews recording identity, candidate consent, destination and completed source in ${language}`, async ({
    page,
  }) => {
    const warnings: string[] = []
    page.on('console', (message) => {
      if (/not found|missing/i.test(message.text())) warnings.push(message.text())
    })
    await install(page, language)
    const dialog = await openTarget(page, c)
    await expect(dialog.locator('.recording-acquisition-target')).toContainText('11111111-1111-4111-8111-111111111111')
    const availability = dialog.locator('.music-recording-server')
    await expect(availability).toContainText(c.musicServerRecordingPresencePresent)
    await expect(availability).toContainText('Living room music')
    await expect(availability).toContainText(c.musicServerRecordingPresenceHeading)
    await page.screenshot({
      path: `test-results/ui/recording-server-presence-${language}.png`,
      animations: 'disabled',
    })
    await expect(dialog).not.toContainText(c.musicAcquisitionTracks)
    await dialog.getByRole('button', { name: c.recordingAcquisitionSearch, exact: true }).click()
    await expect(dialog.locator('.recording-resource')).toHaveCount(3)
    const matched = dialog.locator('[data-resource-id="matched-resource"]')
    await expect(matched).toContainText(c.recordingAcquisitionMatched)
    await expect(matched).toContainText(c.recordingAcquisitionMatchReason)
    await expect(matched).not.toContainText(c.musicResourceMatch_matched)
    await expect(matched).not.toContainText(c.musicResourceMatchReason_matched)
    await expect(dialog).toContainText(c.musicAcquisitionFailures)
    await expect(dialog).toContainText('Limited source')
    await expect(dialog.locator('[data-resource-id="rejected-resource"]').getByRole('button')).toBeDisabled()
    await dialog.locator('[data-resource-id="candidate-resource"]').getByRole('button').click()
    const review = dialog.locator('.recording-download-review')
    const submit = review.getByRole('button', { name: c.recordingAcquisitionSubmit, exact: true })
    await expect(review).toContainText(c.recordingAcquisitionCategoryUnknown)
    await expect(submit).toBeDisabled()
    await review.evaluate((element) => element.scrollIntoView({ block: 'start' }))
    await dialog.screenshot({
      path: `test-results/ui/music-recording-download-review-${language}.png`,
      animations: 'disabled',
    })
    await review.getByRole('checkbox', { name: c.recordingAcquisitionCandidateConsent, exact: true }).check()
    await review.getByRole('combobox', { name: c.downloaderTarget, exact: true }).selectOption('legacy')
    await review.getByRole('textbox', { name: c.downloadDirectory, exact: true }).fill('/Downloads/单曲')
    await expect(review).toContainText('Explicit downloader')
    await expect(submit).toBeEnabled()
    await hold(page, 'submit')
    await submit.click()
    await expect(submit).toBeDisabled()
    await expect(dialog.getByRole('textbox', { name: c.recordingAcquisitionQuery, exact: true })).toBeDisabled()
    await expect(dialog.getByRole('button', { name: c.close, exact: true })).toBeDisabled()
    await release(page, 'submit')
    await expect(dialog).toContainText(c.recordingAcquisitionSubmitted)
    const submitted = await page.evaluate(() =>
      window.recordingAcquisitionFixture.calls.filter((call) => call.type === 'submit_recording_resource'),
    )
    expect(submitted).toHaveLength(1)
    expect(submitted[0]?.args).toEqual({
      target_id: 'recording-target-1',
      release_id: 'candidate-resource',
      directory: '/Downloads/单曲',
      downloader_id: 'legacy',
      expected_destination: 'destination:legacy:/Downloads/单曲',
      expected_search: 'search:default',
      allow_candidate: true,
    })
    const history = dialog.locator('.recording-acquisition-history')
    await expect(history.locator('[data-acquisition-id="submitted-2"]')).toContainText(c.downloadTask_awaiting)
    await dialog.getByRole('button', { name: c.recordingAcquisitionCheck, exact: true }).click()
    const entry = history.locator('[data-acquisition-id="submitted-2"]')
    await expect(entry).toContainText(c.downloadTask_completed)
    await entry.locator('summary').click()
    await expect(entry).toContainText(c.musicResourceCandidateAllowed)
    await entry.getByRole('button', { name: c.musicAcquisitionOpenSource, exact: true }).click()
    await expect(dialog).toHaveCount(0)
    await expect(page.getByRole('region', { name: c.musicAcquisitionDownloadedFiles, exact: true })).toContainText(
      '/Mounted/录音/track.flac',
    )
    expect(warnings).toEqual([])
    expect(
      await page.evaluate(() =>
        window.recordingAcquisitionFixture.calls.some((call) =>
          ['music_acquisition_target', 'submit_music_resource'].includes(call.type),
        ),
      ),
    ).toBe(false)
  })

  test(`recording search and destination discard obsolete replies and invalidate edited policy in ${language}`, async ({
    page,
  }) => {
    await install(page, language)
    const dialog = await openTarget(page, c)
    await hold(page, 'search:default')
    await dialog.getByRole('button', { name: c.recordingAcquisitionSearch, exact: true }).click()
    await dialog.getByRole('textbox', { name: c.recordingAcquisitionQuery, exact: true }).fill('new')
    await dialog.getByRole('button', { name: c.recordingAcquisitionSearch, exact: true }).click()
    await expect(dialog.locator('[data-resource-id="matched-resource-new"]')).toBeVisible()
    await release(page, 'search:default')
    await expect(dialog.locator('[data-resource-id="matched-resource-new"]')).toBeVisible()
    await expect(dialog.locator('[data-resource-id="matched-resource"]')).toHaveCount(0)
    await dialog.locator('[data-resource-id="matched-resource-new"]').getByRole('button').click()
    const review = dialog.locator('.recording-download-review')
    await hold(page, 'route:/old')
    const directory = review.getByRole('textbox', { name: c.downloadDirectory, exact: true })
    await directory.fill('/old')
    await expect.poll(() => page.evaluate(() => !!window.recordingAcquisitionFixture.pending['route:/old'])).toBe(true)
    await directory.fill('/current')
    await expect(review.locator('.recording-route')).toContainText('/current')
    await release(page, 'route:/old')
    await expect(review.locator('.recording-route')).toContainText('/current')
    await expect(review.locator('.recording-route')).not.toContainText('/old')
    await dialog.getByRole('textbox', { name: c.musicResourceFormat, exact: true }).fill('FLAC')
    await expect(review).toHaveCount(0)
    await expect(dialog).toContainText(c.musicAcquisitionDraftChanged)
    await expect(dialog.locator('[data-resource-id="matched-resource-new"]').getByRole('button')).toBeDisabled()
    await page.evaluate(() => {
      window.recordingAcquisitionFixture.fail.search_recording_resources = 'music_recording_catalog_changed'
    })
    await dialog.getByRole('button', { name: c.recordingAcquisitionSearch, exact: true }).click()
    await expect(dialog).toContainText(c.recordingAcquisitionEndpointChanged)
    await expect(dialog.locator('[data-resource-id="matched-resource-new"]')).toBeVisible()
    await page.evaluate(() => {
      delete window.recordingAcquisitionFixture.fail.search_recording_resources
    })
    await dialog.locator('.error-banner').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(dialog.locator('[data-resource-id="matched-resource-new"]').getByRole('button')).toBeEnabled()
    const last = await page.evaluate(
      () =>
        window.recordingAcquisitionFixture.calls.filter((call) => call.type === 'search_recording_resources').at(-1)
          ?.args,
    )
    expect(last?.policy).toEqual({
      qualities: [],
      format_pattern: 'FLAC',
      min_bitrate_bps: null,
      min_bit_depth: null,
      min_sample_rate_hz: null,
    })
  })

  test(`recording history works without catalog selection and retains evidence after paging failures in ${language}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 360, height: 760 })
    await install(page, language)
    await page.getByRole('button', { name: c.recordingAcquisitionHistory, exact: true }).click()
    const dialog = page.getByRole('dialog', { name: c.recordingAcquisition, exact: true })
    await expect(dialog.locator('.recording-acquisition-target')).toHaveCount(0)
    const history = dialog.locator('.recording-acquisition-history')
    await expect(history.locator('.recording-history-row')).toHaveCount(2)
    await dialog.screenshot({
      path: `test-results/ui/music-recording-download-history-${language}.png`,
      animations: 'disabled',
    })
    await expect(history.locator('[data-acquisition-id="saved-uncertain"]')).toContainText(
      c.musicAcquisitionReviewNeeded,
    )
    await expect(
      history
        .locator('[data-acquisition-id="saved-uncertain"]')
        .getByRole('button', { name: c.musicAcquisitionOpenSource, exact: true }),
    ).toHaveCount(0)
    await page.evaluate(() => {
      window.recordingAcquisitionFixture.fail.music_recording_acquisitions = 'timeout'
    })
    await history.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(history.getByRole('alert')).toBeVisible()
    await expect(history.locator('.recording-history-row')).toHaveCount(2)
    await page.evaluate(() => {
      delete window.recordingAcquisitionFixture.fail.music_recording_acquisitions
    })
    await history.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(history.locator('.recording-history-row')).toHaveCount(1)
    await expect(history).toContainText(c.browsePage.replace('{page}', '2').replace('{pages}', '2'))
    await history
      .locator('.recording-history-row')
      .getByRole('button', { name: c.recordingAcquisitionReopen.replace('{title}', '独立录音'), exact: true })
      .click()
    await expect(dialog.locator('.recording-acquisition-target')).toContainText('独立录音')
    expect(
      await page.evaluate(() =>
        window.recordingAcquisitionFixture.calls.filter((call) => call.type === 'music_recording_acquisition_target'),
      ),
    ).toHaveLength(0)
    const geometry = await dialog.evaluate((element) => ({
      inner: element.clientWidth,
      width: element.scrollWidth,
      body: document.documentElement.scrollWidth,
      viewport: window.innerWidth,
    }))
    expect(geometry.width).toBeLessThanOrEqual(geometry.inner + 1)
    expect(geometry.body).toBeLessThanOrEqual(geometry.viewport)
    await page.screenshot({ path: test.info().outputPath(`recording-history-${language}.png`) })
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    await page.reload()
    await page.locator('.app-shell').waitFor()
    if (await page.locator('.mobile-menu-button').isVisible()) {
      await page.locator('.mobile-menu-button').click()
      await page.locator('.sidebar .nav-item[data-page="music"]').click()
    } else await navigate(page, c.music)
    await page.getByRole('combobox', { name: c.musicCatalogMode, exact: true }).selectOption('recordings')
    await page.getByRole('button', { name: c.recordingAcquisitionHistory, exact: true }).click()
    await expect(page.locator('.recording-history-row')).toHaveCount(2)
  })

  test(`failed recording destination and submission require a fresh review without losing history in ${language}`, async ({
    page,
  }) => {
    await install(page, language)
    const dialog = await openTarget(page, c)
    await dialog.getByRole('button', { name: c.recordingAcquisitionSearch, exact: true }).click()
    await page.evaluate(() => {
      window.recordingAcquisitionFixture.fail.download_destination = 'download_connection_changed'
    })
    await dialog.locator('[data-resource-id="matched-resource"]').getByRole('button').click()
    const review = dialog.locator('.recording-download-review')
    const submit = review.getByRole('button', { name: c.recordingAcquisitionSubmit, exact: true })
    await expect(review.locator('.error-banner')).toBeVisible()
    await expect(submit).toBeDisabled()
    await page.evaluate(() => {
      delete window.recordingAcquisitionFixture.fail.download_destination
    })
    await review
      .locator('.error-banner')
      .getByRole('button', { name: c.musicAcquisitionRouteRetry, exact: true })
      .click()
    await expect(submit).toBeEnabled()
    await page.evaluate(() => {
      window.recordingAcquisitionFixture.fail.submit_recording_resource = 'music_resource_changed'
    })
    await submit.click()
    await expect(review).toContainText(c.recordingAcquisitionResourceChanged)
    await expect(submit).toBeDisabled()
    await expect(dialog.locator('.recording-history-row')).toHaveCount(2)
    await page.evaluate(() => {
      delete window.recordingAcquisitionFixture.fail.submit_recording_resource
    })
    await review
      .locator('.error-banner')
      .getByRole('button', { name: c.musicAcquisitionRouteRetry, exact: true })
      .click()
    await expect(submit).toBeEnabled()
    await submit.click()
    await expect(dialog).toContainText(c.recordingAcquisitionSubmitted)
    await expect(dialog.locator('.recording-history-row')).toHaveCount(3)
    expect(
      await page.evaluate(() =>
        window.recordingAcquisitionFixture.calls.filter((call) => call.type === 'submit_recording_resource'),
      ),
    ).toHaveLength(2)
  })

  test(`history target adoption supersedes a pending catalog target and source failures retain the review in ${language}`, async ({
    page,
  }) => {
    await install(page, language)
    const recordingId = '11111111-1111-4111-8111-111111111111'
    await hold(page, `target:${recordingId}`)
    const search = page.getByRole('textbox', { name: c.musicRecordingSearch, exact: true })
    await search.fill('独立录音')
    await search.press('Enter')
    await page.locator('.recording-result').first().click()
    await page.getByRole('button', { name: c.recordingAcquisitionOpen, exact: true }).click()
    const dialog = page.getByRole('dialog', { name: c.recordingAcquisition, exact: true })
    await dialog
      .locator('[data-acquisition-id="saved-uncertain"]')
      .getByRole('button', { name: c.recordingAcquisitionReopen.replace('{title}', 'Another recording'), exact: true })
      .click()
    await expect(dialog.locator('.recording-acquisition-target')).toHaveAttribute(
      'data-target-id',
      'recording-target-2',
    )
    await release(page, `target:${recordingId}`)
    await expect(dialog.locator('.recording-acquisition-target')).toHaveAttribute(
      'data-target-id',
      'recording-target-2',
    )
    const completed = dialog.locator('[data-acquisition-id="saved-completed"]')
    await hold(page, 'source')
    await completed.getByRole('button', { name: c.musicAcquisitionOpenSource, exact: true }).click()
    await expect.poll(() => page.evaluate(() => !!window.recordingAcquisitionFixture.pending.source)).toBe(true)
    await completed
      .getByRole('button', { name: c.recordingAcquisitionReopen.replace('{title}', '独立录音'), exact: true })
      .click()
    await release(page, 'source')
    await expect(dialog).toBeVisible()
    await expect(dialog.locator('.recording-acquisition-target')).toHaveAttribute(
      'data-target-id',
      'recording-target-1',
    )
    await page.evaluate(() => {
      window.recordingAcquisitionFixture.fail.music_download_source = 'music_download_source'
    })
    await completed.getByRole('button', { name: c.musicAcquisitionOpenSource, exact: true }).click()
    await expect(completed).toContainText(c.musicAcquisitionSourceUnavailable)
    await expect(dialog).toBeVisible()
    await page.evaluate(() => {
      delete window.recordingAcquisitionFixture.fail.music_download_source
    })
    await completed.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(dialog).toHaveCount(0)
    await expect(page.getByRole('region', { name: c.musicAcquisitionDownloadedFiles, exact: true })).toBeVisible()
  })
}
