import { expect, type Locator, type Page, test } from '@playwright/test'
import type {
  DownloadTask,
  Job,
  MusicAcquisition,
  MusicAcquisitionTarget,
  MusicAlbumCoverage,
  MusicDownloadSource,
  MusicResourceCandidate,
} from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate, resolvedToken } from './navigate'

type Call = { type: string; args?: Record<string, unknown> }
type Copy = Record<keyof typeof en, string>
declare global {
  interface Window {
    musicAcquisitionFixture: {
      calls: Call[]
      targets: MusicAcquisitionTarget[]
      acquisitions: MusicAcquisition[]
      coverage: Record<string, MusicAlbumCoverage>
      source: MusicDownloadSource
      fail: Record<string, string>
      hold: Record<string, boolean>
      pending: Record<string, () => void>
      settled: string[]
    }
  }
}
async function install(page: Page, language: 'en' | 'zh-Hans') {
  await page.addInitScript((language) => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const album = {
      id: 'group-night',
      title: '夜曲',
      artist_id: 'artist-group',
      artist_name: 'Group Artist',
      release_date: '2001-01-01',
      release_type: 'Album',
      track_count: 3,
      cover: null,
    }
    const target = (edition: string): MusicAcquisitionTarget => ({
      id: `target-${edition}`,
      album,
      release: {
        id: edition,
        title: edition === 'edition-cn' ? '夜曲 Deluxe' : '夜曲 Original',
        artist_name: 'Edition Artist',
        date: '2026-10-26',
        country: edition === 'edition-cn' ? 'CN' : 'TW',
        status: 'Official',
        packaging: 'Jewel Case',
        formats: ['CD'],
        track_count: 3,
        disc_count: 2,
        cover: null,
      },
      tracks: [1, 2, 3].map((number) => ({
        id: `${edition}-track-${number}`,
        recording_id: number < 3 ? 'recording-repeated' : 'recording-other',
        title: `Track ${number}`,
        number: number === 3 ? '1' : String(number),
        position: number === 3 ? 1 : number,
        disc_number: number === 3 ? 2 : 1,
        artist_name: 'Track Artist',
        length_seconds: 180,
      })),
      tracks_complete: true,
      created_at: '2026-10-26T04:00:00Z',
    })
    const targets = ['edition-tw', 'edition-cn'].map(target)
    const task = (id: string, releaseId: string, state: DownloadTask['state']): DownloadTask => ({
      downloader_id: null,
      classification_policy_revision: null,
      classification: null,
      recognition_rules: null,
      requested_directory: null,
      id,
      release_id: releaseId,
      release_title: 'Edition Artist 夜曲 Deluxe FLAC 24bit 96kHz',
      media: null,
      info_hash: null,
      torrent_hash: null,
      reference: null,
      connection_key: 'reviewed',
      state,
      progress: 0,
      downloader_state: null,
      error_code: null,
      content_path: null,
      created_at: '2026-10-26T04:00:00Z',
      accepted_at: null,
      last_seen_at: null,
      checked_at: null,
      library_item_ids: [],
      organized_at: null,
    })
    const coverage = (value: MusicAcquisitionTarget): MusicAlbumCoverage => ({
      target_id: value.id,
      album_id: value.album.id,
      release_id: value.release.id,
      expected_tracks: 3,
      present_tracks: 1,
      missing_tracks: 2,
      catalog_complete: true,
      complete: false,
      checked_at: '2026-10-26T04:00:00Z',
      warnings: [],
      tracks: value.tracks.map((track, index) => ({
        track_id: track.id,
        disc_number: track.disc_number,
        position: track.position,
        title: track.title,
        present: index === 0,
        destinations: index === 0 ? [{ destination_id: 'destination-1', path: '/Library/夜曲/01.FLAC' }] : [],
      })),
    })
    const fixture: Window['musicAcquisitionFixture'] = {
      calls: [],
      targets,
      acquisitions: [
        {
          id: 'saved-acquisition',
          target: targets[0],
          task: task('saved-task', 'saved-resource', 'uncertain'),
          review: null,
        },
      ],
      coverage: Object.fromEntries(targets.map((value) => [value.id, coverage(value)])),
      source: {
        task_id: 'task-1',
        target_id: targets[1].id,
        path: '/Mounted/Music/夜曲/01.FLAC',
        scan_root: '/Mounted/Music/夜曲',
        is_directory: false,
      },
      fail: {},
      hold: {},
      pending: {},
      settled: [],
    }
    window.musicAcquisitionFixture = fixture
    const candidate = (id: string): MusicResourceCandidate => ({
      release: {
        guid: id,
        title: id === 'resource-1' ? 'Edition Artist 夜曲 Deluxe FLAC 24bit 96kHz' : 'Unknown Collection',
        description: '',
        labels: [],
        indexer: 'Music indexer',
        download_url: `magnet:?xt=urn:btih:${id}`,
        size: 1024 ** 3,
        seeders: 7,
        protocol: 'torrent',
        info_hash: null,
        attributes: { published_at: null, download_volume_factor: null, promotion_expires_at: null },
      },
      audio:
        id === 'resource-1'
          ? {
              codecs: ['FLAC'],
              lossless: true,
              sample_rate_hz: 96000,
              bit_depth: 24,
              bitrate_bps: null,
              quality: 'hires',
              quality_score: 96,
              conflicts: [],
            }
          : {
              codecs: [],
              lossless: null,
              sample_rate_hz: null,
              bit_depth: null,
              bitrate_bps: null,
              quality: null,
              quality_score: 0,
              conflicts: [],
            },
      title_matches: id === 'resource-1',
      artist_matches: id === 'resource-1',
      edition: 'unproven',
      matching: {
        status: id === 'resource-1' ? 'matched' : 'rejected',
        reasons: [id === 'resource-1' ? 'matched' : 'title_mismatch'],
        title_matches: id === 'resource-1',
        artist_matches: id === 'resource-1',
      },
      policy_evaluation: { accepted: true, reasons: [] },
    })
    const job = (kind: string): Job => ({
      id: `${kind}-job`,
      kind,
      title: 'Recorded job',
      state: 'completed',
      detail: '',
      localized_detail: null,
      created_at: '2026-10-26T04:00:00Z',
      subscription_search: null,
    })
    let scan: Job | null = null
    const reply = async <T>(key: string, value: T): Promise<T> => {
      const frozen: T = JSON.parse(JSON.stringify(value))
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
            throw { code: fixture.fail[request.type], message: 'Private fixture response' }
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
                hue: language === 'en' ? 25 : 305,
                media_server_url: '',
                media_server_kind: 'jellyfin',
              }
            case 'secret_status':
              return {}
            case 'downloader_connections':
              return { instances: [], default_id: null }
            case 'media_server_connections':
              return []
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'music_explore':
              return { albums: [album], artists: [], page: 1, pages: 1 }
            case 'music_album':
            case 'music_album_edition': {
              const value = targets.find((value) => value.release.id === (args.release_id ?? 'edition-tw'))
              if (!value) throw new Error('Unreviewed edition')
              return reply(`edition:${value.release.id}`, {
                album,
                release_id: value.release.id,
                selected_release: value.release,
                tracks: value.tracks,
                tracks_complete: value.tracks_complete,
                related: [],
              })
            }
            case 'music_album_releases':
              return {
                album_id: album.id,
                releases: targets.map((value) => value.release),
                page: 1,
                pages: 1,
                total: 2,
              }
            case 'music_acquisition_target': {
              const value = targets.find((value) => value.release.id === args.release_id)
              if (!value || args.album_id !== value.album.id) throw new Error('Wrong album target')
              return reply(`target:${value.release.id}`, value)
            }
            case 'search_music_resources': {
              const value = targets.find((value) => value.id === args.target_id)
              if (!value) throw new Error('Wrong search target')
              return reply(`search:${args.query ?? 'default'}`, {
                id: `search:${args.query ?? 'default'}`,
                matching_version: 1,
                policy: args.policy,
                target: value,
                query: args.query ?? 'Edition Artist 夜曲 Deluxe',
                candidates: [candidate('resource-1'), candidate('resource-2')],
                failures: [{ site_id: 'site-offline', name: 'Offline source', code: 'timeout', retryable: true }],
                truncated: ['Limited source'],
                searched: 3,
              })
            }
            case 'download_destination':
              return reply(`route:${args.download_directory ?? 'default'}`, {
                downloader_id: args.downloader_id ?? 'legacy',
                name: args.downloader_id ? 'Explicit downloader' : 'Routed downloader',
                default_directory: '/Downloads/Music',
                requested_directory: args.download_directory,
                fingerprint: `route:${args.downloader_id ?? 'inherit'}:${args.download_directory ?? 'default'}`,
              })
            case 'submit_music_resource': {
              const value = targets.find((value) => value.id === args.target_id)
              if (
                !value ||
                args.expected_destination !== `route:${args.downloader_id ?? 'inherit'}:${args.directory ?? 'default'}`
              )
                throw new Error('Unreviewed submission')
              const item = task(`task-${fixture.acquisitions.length}`, String(args.release_id), 'awaiting')
              item.requested_directory = args.directory as string | null
              item.downloader_id = args.downloader_id as string | null
              fixture.acquisitions.unshift({ id: `acquisition-${item.id}`, target: value, task: item, review: null })
              return job('music_acquisition')
            }
            case 'music_acquisitions':
              return reply(`history:${args.page}`, {
                items: args.page === 1 ? fixture.acquisitions : [],
                page: args.page,
                pages: 2,
                total: fixture.acquisitions.length,
              })
            case 'reconcile_downloads':
              for (const item of fixture.acquisitions)
                if (item.task.state === 'awaiting') {
                  item.task.state = 'downloading'
                  item.task.progress = 0.5
                }
              return { checked: fixture.acquisitions.length, matched: 1, completed: 0, issues: 0 }
            case 'music_album_coverage':
              return reply(`coverage:${args.target_id}`, fixture.coverage[String(args.target_id)])
            case 'music_download_source':
              return reply(`source:${args.task_id}`, { ...fixture.source, task_id: args.task_id })
            case 'scan_music_download':
              scan = job('music_library_scan')
              return scan
            case 'music_library':
              return {
                root: scan ? fixture.source.scan_root : null,
                files: [],
                last_scan: scan ? '2026-10-26T04:00:00Z' : null,
                scan,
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
}
async function open(page: Page, c: Copy) {
  await navigate(page, c.music)
  await page.getByRole('button', { name: c.musicOpenAlbum.replace('{name}', '夜曲'), exact: true }).click()
  const album = page.getByRole('dialog', { name: c.musicAlbumDetails, exact: true })
  await album
    .getByRole('region', { name: c.musicEditions, exact: true })
    .getByRole('button', { name: /edition-cn/ })
    .click()
  await expect(album.getByText('edition-cn', { exact: true }).first()).toBeVisible()
  await album.getByRole('button', { name: c.findReleases, exact: true }).click()
  const dialog = page.getByRole('dialog', { name: c.musicAcquisition, exact: true })
  await expect(dialog.locator('[data-target-id]')).toHaveAttribute('data-target-id', 'target-edition-cn')
  return dialog
}
async function search(dialog: Locator, c: Copy) {
  await dialog.getByRole('button', { name: c.musicAcquisitionSearch, exact: true }).click()
  await expect(dialog.locator('[data-resource-id]')).toHaveCount(2)
}
async function review(dialog: Locator, c: Copy) {
  await dialog
    .locator('[data-resource-id="resource-1"]')
    .getByRole('button', {
      name: c.musicAcquisitionReview.replace('{title}', 'Edition Artist 夜曲 Deluxe FLAC 24bit 96kHz'),
      exact: true,
    })
    .click()
  return dialog.getByRole('region', { name: c.musicAcquisitionDownloadReview, exact: true })
}
async function calls(page: Page, type: string) {
  return page.evaluate((type) => window.musicAcquisitionFixture.calls.filter((call) => call.type === type), type)
}
async function release(page: Page, key: string) {
  await page.evaluate((key) => {
    const f = window.musicAcquisitionFixture
    delete f.hold[key]
    f.pending[key]()
    delete f.pending[key]
  }, key)
  await page.waitForFunction((key) => window.musicAcquisitionFixture.settled.includes(key), key)
  await page.evaluate(
    () => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))),
  )
}
for (const language of ['en', 'zh-Hans'] as const) {
  test(`reviewed album resource submission, local coverage and completed source scan in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await install(page, language)
    await page.goto('/')
    const dialog = await open(page, c)
    await expect(dialog).toHaveCSS('color', await resolvedToken(page, '--text'))
    expect((await calls(page, 'music_acquisition_target'))[0].args).toEqual({
      album_id: 'group-night',
      release_id: 'edition-cn',
    })
    const target = dialog.getByRole('region', { name: c.musicAcquisitionTarget, exact: true })
    await expect(target.getByRole('heading', { name: '夜曲 Deluxe', exact: true })).toBeVisible()
    await target.locator('summary').click()
    await expect(
      target.getByText(`${c.musicLibraryReleaseTrackIds}: edition-cn-track-2`, { exact: true }),
    ).toBeVisible()
    const coverage = dialog.getByRole('region', { name: c.musicAcquisitionCoverage, exact: true })
    await expect(coverage.locator('[data-track-id="edition-cn-track-1"]')).toContainText(
      c.musicAcquisitionCoveragePresent,
    )
    await expect(coverage.locator('[data-track-id="edition-cn-track-2"]')).toContainText(
      c.musicAcquisitionCoverageMissing,
    )
    await search(dialog, c)
    expect((await calls(page, 'search_music_resources'))[0].args).toEqual({
      target_id: 'target-edition-cn',
      query: null,
      policy: {
        qualities: [],
        format_pattern: null,
        min_bitrate_bps: null,
        min_bit_depth: null,
        min_sample_rate_hz: null,
      },
    })
    expect(await calls(page, 'search_resources')).toHaveLength(0)
    await expect(dialog.getByText(c.musicAcquisitionEditionUnproven, { exact: true })).toHaveCount(2)
    await expect(dialog.getByText(c.musicAcquisitionFailures, { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.musicAcquisitionListingFacts, { exact: true })).toHaveCount(2)
    await dialog.locator('[data-resource-id="resource-1"]').scrollIntoViewIfNeeded()
    await dialog.screenshot({ path: `test-results/ui/music-album-resources-${language}.png`, animations: 'disabled' })
    const download = await review(dialog, c)
    await expect(download.getByText('Routed downloader', { exact: true })).toBeVisible()
    await expect(download.getByRole('checkbox')).toHaveCount(0)
    await download.getByRole('combobox', { name: c.downloaderTarget, exact: true }).selectOption('legacy')
    await download.getByRole('textbox', { name: c.downloadDirectory, exact: true }).fill('/Downloads/Albums')
    await expect(download.getByText('/Downloads/Albums', { exact: true })).toBeVisible()
    await download.getByRole('button', { name: c.musicAcquisitionSubmit, exact: true }).click()
    expect((await calls(page, 'submit_music_resource'))[0].args).toEqual({
      target_id: 'target-edition-cn',
      release_id: 'resource-1',
      directory: '/Downloads/Albums',
      downloader_id: 'legacy',
      expected_destination: 'route:legacy:/Downloads/Albums',
      expected_search: 'search:default',
      allow_candidate: false,
    })
    await expect(dialog.getByText(c.musicAcquisitionSubmitted, { exact: true })).toBeVisible()
    const history = dialog.getByRole('region', { name: c.musicAcquisitionHistory, exact: true })
    const item = history.locator('[data-acquisition-id="acquisition-task-1"]')
    await expect(item.getByText(c.downloadTask_awaiting, { exact: true })).toBeVisible()
    await history.getByRole('button', { name: c.musicAcquisitionCheck, exact: true }).click()
    await expect(item.getByText(c.downloadTask_downloading, { exact: true })).toBeVisible()
    await expect(item.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '50')
    await history.evaluate((element) => element.scrollIntoView({ block: 'start' }))
    await dialog.screenshot({
      path: `test-results/ui/music-album-download-history-${language}.png`,
      animations: 'disabled',
    })
    await page.evaluate(() => {
      const task = window.musicAcquisitionFixture.acquisitions[0].task
      task.state = 'completed'
      task.progress = 1
    })
    await history.getByRole('button', { name: c.musicAcquisitionRefresh, exact: true }).click()
    await expect(item.getByText(c.downloadTask_completed, { exact: true })).toBeVisible()
    await item.getByRole('button', { name: c.musicAcquisitionOpenSource, exact: true }).click()
    await expect(dialog).toHaveCount(0)
    await expect(page.getByRole('tab', { name: c.musicLocalLibrary, exact: true })).toHaveAttribute(
      'aria-selected',
      'true',
    )
    const source = page.getByRole('region', { name: c.musicAcquisitionDownloadedFiles, exact: true })
    await expect(
      source.getByText(c.musicAcquisitionScanParent.replace('{path}', '/Mounted/Music/夜曲'), { exact: true }),
    ).toBeVisible()
    expect(await calls(page, 'scan_music_download')).toHaveLength(0)
    await source.getByRole('button', { name: c.musicAcquisitionScanDownload, exact: true }).click()
    expect((await calls(page, 'scan_music_download'))[0].args).toEqual({ task_id: 'task-1' })
    expect(await calls(page, 'scan_music_library')).toHaveLength(0)
    expect(await calls(page, 'confirm_music_recognition')).toHaveLength(0)
    expect(errors).toEqual([])
  })

  test(`album searches retain failed results and ignore late queries in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    const dialog = await open(page, c)
    await search(dialog, c)
    const query = dialog.getByRole('textbox', { name: c.musicAcquisitionQuery, exact: true })
    await query.fill('failed query')
    await page.evaluate(() => {
      window.musicAcquisitionFixture.fail.search_music_resources = 'timeout'
    })
    await dialog.getByRole('button', { name: c.musicAcquisitionSearch, exact: true }).click()
    const failure = dialog
      .getByRole('alert')
      .filter({ hasText: c.errorTimeout })
      .filter({ has: page.getByRole('button', { name: c.browseRetry, exact: true }) })
    await expect(failure).toBeVisible()
    await expect(dialog.locator('[data-resource-id]')).toHaveCount(2)
    await expect(dialog.locator('[data-resource-id="resource-1"]').getByRole('button')).toBeDisabled()
    await query.fill('new draft')
    await page.evaluate(() => {
      delete window.musicAcquisitionFixture.fail.search_music_resources
    })
    await failure.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect
      .poll(async () => (await calls(page, 'search_music_resources')).at(-1)?.args?.query)
      .toBe('failed query')
    await expect(dialog.getByText(c.musicAcquisitionDraftChanged, { exact: true })).toBeVisible()
    await query.fill('Slow')
    await page.evaluate(() => {
      window.musicAcquisitionFixture.hold['search:Slow'] = true
    })
    await dialog.getByRole('button', { name: c.musicAcquisitionSearch, exact: true }).click()
    await page.waitForFunction(() => !!window.musicAcquisitionFixture.pending['search:Slow'])
    await query.fill('Fast')
    await dialog.getByRole('button', { name: c.musicAcquisitionSearch, exact: true }).click()
    const applied = dialog.getByRole('heading', {
      name: c.musicAcquisitionResults.replace('{query}', 'Fast'),
      exact: true,
    })
    await expect(applied).toBeVisible()
    await release(page, 'search:Slow')
    await expect(applied).toBeVisible()
    const unknown = dialog.locator('[data-resource-id="resource-2"]')
    await expect(unknown.getByText(c.musicAcquisitionUnknown, { exact: true })).toHaveCount(6)
    await expect(unknown.getByText(c.musicAcquisitionEditionUnproven, { exact: true })).toBeVisible()
    await expect(unknown.getByText(c.musicAcquisitionArtistUnknown, { exact: true })).toBeVisible()
    await expect(dialog.getByRole('region', { name: c.musicAcquisitionTarget, exact: true })).toContainText(
      'edition-cn',
    )
    expect(await calls(page, 'submit_music_resource')).toHaveLength(0)
  })

  test(`album download routing rejects stale replies and retains actionable submission failures in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    const dialog = await open(page, c)
    await search(dialog, c)
    await page.evaluate(() => {
      window.musicAcquisitionFixture.hold['route:default'] = true
    })
    const download = await review(dialog, c)
    const submit = download.getByRole('button', { name: c.musicAcquisitionSubmit, exact: true })
    await page.waitForFunction(() => !!window.musicAcquisitionFixture.pending['route:default'])
    await expect(submit).toBeDisabled()
    const directory = download.getByRole('textbox', { name: c.downloadDirectory, exact: true })
    await directory.fill('/Downloads/New')
    await expect(download.getByText('/Downloads/New', { exact: true })).toBeVisible()
    await release(page, 'route:default')
    await expect(download.getByText('/Downloads/New', { exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.musicAcquisitionFixture.fail.download_destination = 'timeout'
    })
    await directory.fill('/Downloads/Failed')
    await expect(download.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(submit).toBeDisabled()
    await page.evaluate(() => {
      delete window.musicAcquisitionFixture.fail.download_destination
    })
    await download.getByRole('button', { name: c.musicAcquisitionRouteRetry, exact: true }).click()
    await expect(submit).toBeEnabled()
    await page.evaluate(() => {
      window.musicAcquisitionFixture.fail.submit_music_resource = 'authentication'
    })
    await submit.click()
    await expect(download.getByRole('alert')).toContainText(c.errorAuthentication)
    await expect(submit).toBeDisabled()
    await expect(download.getByText('Private fixture response', { exact: true })).toHaveCount(0)
    expect(await calls(page, 'submit_music_resource')).toHaveLength(1)
    const history = dialog.getByRole('region', { name: c.musicAcquisitionHistory, exact: true })
    await expect(history.getByText(c.musicAcquisitionReviewNeeded, { exact: true })).toBeVisible()
    await page.evaluate(() => {
      delete window.musicAcquisitionFixture.fail.submit_music_resource
    })
    await download.getByRole('button', { name: c.musicAcquisitionRouteRetry, exact: true }).click()
    await submit.click()
    expect((await calls(page, 'submit_music_resource'))[1].args?.expected_destination).toBe(
      'route:inherit:/Downloads/Failed',
    )
    await page.setViewportSize({ width: 520, height: 850 })
    expect(await dialog.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
    await page.screenshot({ path: `test-results/ui/music-acquisition-${language}.png`, animations: 'disabled' })
    await page.keyboard.press('Escape')
    const album = page.getByRole('dialog', { name: c.musicAlbumDetails, exact: true })
    await expect(album.getByText('edition-cn', { exact: true }).first()).toBeVisible()
  })

  test(`local album coverage retains failures and excludes stale or incomplete catalog claims in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    const dialog = await open(page, c)
    const coverage = dialog.getByRole('region', { name: c.musicAcquisitionCoverage, exact: true })
    await expect(coverage.getByText(c.musicAcquisitionCoverageIncomplete, { exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.musicAcquisitionFixture.fail.music_album_coverage = 'timeout'
    })
    await coverage.getByRole('button', { name: c.musicAcquisitionCoverageRefresh, exact: true }).click()
    await expect(coverage.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(coverage.locator('[data-track-id="edition-cn-track-1"]')).toContainText(
      c.musicAcquisitionCoveragePresent,
    )
    await page.evaluate(() => {
      const f = window.musicAcquisitionFixture
      delete f.fail.music_album_coverage
      const value = f.coverage['target-edition-cn']
      value.present_tracks = 3
      value.missing_tracks = 0
      value.expected_tracks = null
      value.catalog_complete = false
      value.complete = false
      value.warnings = ['catalog_total_unknown', 'catalog_incomplete', 'destination_unverified', 'destination_limit']
    })
    await coverage.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(coverage.getByText(c.musicAcquisitionCoverageUnknown, { exact: true })).toBeVisible()
    await expect(coverage.getByText(c.musicAcquisitionWarning_destination_limit, { exact: true })).toBeVisible()
    await expect(coverage.getByText(c.musicAcquisitionCoverageComplete, { exact: true })).toHaveCount(0)
    await page.evaluate(() => {
      window.musicAcquisitionFixture.hold['coverage:target-edition-cn'] = true
    })
    await coverage.getByRole('button', { name: c.musicAcquisitionCoverageRefresh, exact: true }).click()
    await page.waitForFunction(() => !!window.musicAcquisitionFixture.pending['coverage:target-edition-cn'])
    await dialog
      .getByRole('button', { name: c.musicAcquisitionOpenTarget.replace('{title}', '夜曲 Original'), exact: true })
      .click()
    await expect(dialog.locator('[data-target-id]')).toHaveAttribute('data-target-id', 'target-edition-tw')
    await expect(coverage.locator('[data-track-id="edition-tw-track-1"]')).toBeVisible()
    await release(page, 'coverage:target-edition-cn')
    await expect(coverage.locator('[data-track-id="edition-cn-track-1"]')).toHaveCount(0)
    await expect(coverage.locator('[data-track-id="edition-tw-track-1"]')).toBeVisible()
  })

  test(`album history opens independently and source failures or closed replies never trigger a scan in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    await navigate(page, c.music)
    await page.evaluate(() => {
      const f = window.musicAcquisitionFixture
      f.acquisitions[0].task.state = 'completed'
      f.fail.music_download_source = 'path_mapping'
    })
    const historyButton = page.getByRole('button', { name: c.musicAcquisitionHistory, exact: true })
    await historyButton.click()
    const dialog = page.getByRole('dialog', { name: c.musicAcquisition, exact: true })
    await expect(dialog.locator('[data-target-id]')).toHaveCount(0)
    expect(await calls(page, 'music_acquisition_target')).toHaveLength(0)
    const history = dialog.getByRole('region', { name: c.musicAcquisitionHistory, exact: true })
    await history.getByRole('button', { name: c.musicAcquisitionOpenSource, exact: true }).click()
    await expect(history.getByRole('alert')).toContainText(c.errorMapping)
    expect(await calls(page, 'scan_music_download')).toHaveLength(0)
    await page.evaluate(() => {
      const f = window.musicAcquisitionFixture
      delete f.fail.music_download_source
      f.hold['source:saved-task'] = true
    })
    await history.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await page.waitForFunction(() => !!window.musicAcquisitionFixture.pending['source:saved-task'])
    await page.keyboard.press('Escape')
    await historyButton.click()
    await release(page, 'source:saved-task')
    await expect(page.getByRole('tab', { name: c.musicCatalog, exact: true })).toHaveAttribute('aria-selected', 'true')
    expect(await calls(page, 'scan_music_download')).toHaveLength(0)
    await history
      .getByRole('navigation', { name: c.musicAcquisitionHistory, exact: true })
      .getByRole('button', { name: c.nextPage, exact: true })
      .click()
    await expect(history.getByText(c.musicAcquisitionEmptyHistory, { exact: true })).toBeVisible()
    await history
      .getByRole('navigation', { name: c.musicAcquisitionHistory, exact: true })
      .getByRole('button', { name: c.previousPage, exact: true })
      .click()
    await expect(history.locator('[data-acquisition-id="saved-acquisition"]')).toBeVisible()
  })

  test(`failed downloader reconciliation releases a superseded history read in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    const dialog = await open(page, c)
    const history = dialog.getByRole('region', { name: c.musicAcquisitionHistory, exact: true })
    await page.evaluate(() => {
      const f = window.musicAcquisitionFixture
      f.hold['history:1'] = true
      f.fail.reconcile_downloads = 'timeout'
    })
    const refresh = history.getByRole('button', { name: c.musicAcquisitionRefresh, exact: true })
    await refresh.click()
    await page.waitForFunction(() => !!window.musicAcquisitionFixture.pending['history:1'])
    await history.getByRole('button', { name: c.musicAcquisitionCheck, exact: true }).click()
    await expect(history.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(refresh).toBeEnabled()
    await expect(history.locator('.loading-line')).toHaveCount(0)
    await release(page, 'history:1')
    await expect(history.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(history.locator('[data-acquisition-id="saved-acquisition"]')).toBeVisible()
    await history.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(history.getByRole('alert')).toHaveCount(0)
    await expect(refresh).toBeEnabled()
  })
}
