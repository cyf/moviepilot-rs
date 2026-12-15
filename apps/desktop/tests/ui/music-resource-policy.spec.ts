import { expect, type Locator, type Page, test } from '@playwright/test'
import type {
  DownloadTask,
  MusicAcquisition,
  MusicAcquisitionTarget,
  MusicAudioPolicy,
  MusicResourceCandidate,
  MusicResourceSearch,
} from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate, resolvedToken } from './navigate'

type Call = { type: string; args?: Record<string, unknown> }
type Copy = Record<keyof typeof en, string>
declare global {
  interface Window {
    musicPolicyFixture: {
      calls: Call[]
      searches: MusicResourceSearch[]
      acquisitions: MusicAcquisition[]
      fail: Record<string, string>
      hold: Record<string, boolean>
      pending: Record<string, () => void>
      settled: string[]
    }
  }
}

async function install(page: Page, language: 'en' | 'zh-Hans') {
  await page.addInitScript((language) => {
    const fixture: Window['musicPolicyFixture'] = {
      calls: [],
      searches: [],
      acquisitions: JSON.parse(localStorage.getItem('music-policy-history') ?? '[]'),
      fail: {},
      hold: {},
      pending: {},
      settled: [],
    }
    window.musicPolicyFixture = fixture
    const target: MusicAcquisitionTarget = {
      id: 'target-policy',
      album: {
        id: 'group-policy',
        title: 'Album 夜曲',
        artist_id: null,
        artist_name: 'Group Artist',
        release_date: '2001',
        release_type: 'Album',
        track_count: 1,
        cover: null,
      },
      release: {
        id: 'edition-policy',
        title: 'Album 夜曲',
        date: '2026-01-01',
        country: 'CN',
        status: 'Official',
        packaging: null,
        formats: ['CD'],
        track_count: 1,
        disc_count: 1,
        artist_name: 'Edition Artist',
        cover: null,
      },
      tracks: [
        {
          id: 'edition-track',
          recording_id: 'recording-policy',
          title: '夜曲',
          number: '1',
          disc_number: 1,
          position: 1,
          artist_name: 'Edition Artist',
          length_seconds: 180,
        },
      ],
      tracks_complete: true,
      created_at: '2026-10-26T04:00:00Z',
    }
    const candidate = (id: string): MusicResourceCandidate => ({
      release: {
        guid: id,
        title: `${id} Album 夜曲 FLAC 24bit 96kHz`,
        description: 'PRIVATE DESCRIPTION',
        labels: ['PRIVATE LABEL'],
        indexer: 'Fixture indexer',
        download_url: 'https://user:PRIVATE_PASSWORD@example.test/file?token=PRIVATE_TOKEN',
        size: 1024 ** 3,
        seeders: 5,
        protocol: 'torrent',
        info_hash: null,
        attributes: { published_at: null, download_volume_factor: null, promotion_expires_at: null },
      },
      audio: {
        codecs: ['FLAC'],
        lossless: true,
        sample_rate_hz: id === 'policy-blocked' ? null : 96000,
        bit_depth: 24,
        bitrate_bps: 900000,
        quality: 'hires',
        quality_score: 3,
        conflicts: id === 'policy-blocked' ? ['sample_rate'] : [],
      },
      title_matches: id !== 'rejected',
      artist_matches: id !== 'candidate',
      edition: 'unproven',
      matching: {
        status: id === 'rejected' ? 'rejected' : id === 'candidate' ? 'candidate' : 'matched',
        title_matches: id !== 'rejected',
        artist_matches: id !== 'candidate',
        reasons:
          id === 'rejected'
            ? ['title_mismatch']
            : id === 'candidate'
              ? ['artist_unverified', 'edition_unverified']
              : ['matched', 'edition_unverified'],
      },
      policy_evaluation: {
        accepted: id !== 'policy-blocked',
        reasons: id === 'policy-blocked' ? ['sample_rate_conflict'] : [],
      },
    })
    const reply = async <T>(key: string, value: T): Promise<T> => {
      const frozen: T = JSON.parse(JSON.stringify(value))
      if (fixture.hold[key])
        await new Promise<void>((resolve) => {
          fixture.pending[key] = resolve
        })
      fixture.settled.push(key)
      return frozen
    }
    Object.defineProperty(window, 'isTauri', { value: true })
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
          const request: Call = JSON.parse(JSON.stringify(payload.command))
          fixture.calls.push(request)
          const args = request.args ?? {}
          if (fixture.fail[request.type]) throw { code: fixture.fail[request.type], message: 'PRIVATE PROVIDER ERROR' }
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
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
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
            case 'search_music_resources': {
              const search: MusicResourceSearch = {
                id: `policy-search-${fixture.searches.length + 1}`,
                target,
                query: String(args.query ?? 'Edition Artist Album 夜曲'),
                policy: args.policy as MusicAudioPolicy,
                matching_version: 1,
                candidates: ['matched', 'candidate', 'rejected', 'policy-blocked'].map(candidate),
                failures: [],
                truncated: [],
                searched: 1,
              }
              fixture.searches.push(search)
              return reply(`search:${fixture.searches.length}`, search)
            }
            case 'download_destination':
              return {
                downloader_id: args.downloader_id ?? 'legacy',
                name: 'Configured downloader',
                default_directory: '/Downloads/音乐',
                requested_directory: args.download_directory,
                fingerprint: `route:${args.downloader_id ?? 'inherit'}:${args.download_directory ?? 'default'}`,
              }
            case 'submit_music_resource': {
              const search = fixture.searches.find((search) => search.id === args.expected_search)
              const resource = search?.candidates.find((candidate) => candidate.release.guid === args.release_id)
              if (
                !search ||
                !resource ||
                resource.matching.status === 'rejected' ||
                !resource.policy_evaluation.accepted ||
                (resource.matching.status === 'candidate' && !args.allow_candidate)
              )
                throw new Error('Unreviewed resource submitted')
              const safe: MusicResourceCandidate = JSON.parse(JSON.stringify(resource))
              safe.release.download_url = ''
              safe.release.description = ''
              safe.release.labels = []
              const task: DownloadTask = {
                id: `task-${fixture.acquisitions.length}`,
                release_id: resource.release.guid,
                release_title: resource.release.title,
                downloader_id: args.downloader_id as string | null,
                requested_directory: args.directory as string | null,
                classification_policy_revision: null,
                classification: null,
                recognition_rules: null,
                media: null,
                info_hash: null,
                torrent_hash: null,
                reference: null,
                connection_key: 'fixture',
                state: 'awaiting',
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
              }
              fixture.acquisitions.unshift({
                id: `acquisition-${task.id}`,
                target,
                task,
                review: {
                  search_id: search.id,
                  matching_version: search.matching_version,
                  policy: search.policy,
                  candidate: safe,
                  allow_candidate: Boolean(args.allow_candidate),
                  reviewed_at: '2026-10-26T04:00:00Z',
                },
              })
              localStorage.setItem('music-policy-history', JSON.stringify(fixture.acquisitions))
              return {
                id: 'submission-job',
                kind: 'music_acquisition',
                title: resource.release.title,
                state: 'completed',
                detail: '',
                created_at: '2026-10-26T04:00:00Z',
                localized_detail: null,
                subscription_search: null,
              }
            }
            case 'music_acquisitions':
              return { items: fixture.acquisitions, page: 1, pages: 1, total: fixture.acquisitions.length }
            case 'music_album_coverage':
              return {
                target_id: target.id,
                album_id: target.album.id,
                release_id: target.release.id,
                checked_at: '2026-10-26T04:00:00Z',
                expected_tracks: 1,
                present_tracks: 0,
                missing_tracks: 1,
                catalog_complete: true,
                complete: false,
                tracks: [
                  {
                    track_id: 'edition-track',
                    disc_number: 1,
                    position: 1,
                    title: '夜曲',
                    present: false,
                    destinations: [],
                  },
                ],
                warnings: [],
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
  await page.getByRole('button', { name: c.musicOpenAlbum.replace('{name}', 'Album 夜曲'), exact: true }).click()
  await page
    .getByRole('dialog', { name: c.musicAlbumDetails, exact: true })
    .getByRole('button', { name: c.findReleases, exact: true })
    .click()
  const dialog = page.getByRole('dialog', { name: c.musicAcquisition, exact: true })
  await expect(dialog.locator('[data-target-id]')).toHaveAttribute('data-target-id', 'target-policy')
  return dialog
}
async function calls(page: Page, type: string) {
  return page.evaluate((type) => window.musicPolicyFixture.calls.filter((call) => call.type === type), type)
}
async function search(dialog: Locator, c: Copy, id: number) {
  await dialog.getByRole('button', { name: c.musicAcquisitionSearch, exact: true }).click()
  await expect(dialog.locator('[data-search-id]')).toHaveAttribute('data-search-id', `policy-search-${id}`)
}
async function select(dialog: Locator, c: Copy, id: string) {
  await dialog.locator(`[data-resource-id="${id}"]`).getByRole('button').click()
  return dialog.getByRole('region', { name: c.musicAcquisitionDownloadReview, exact: true })
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`audio requirements freeze base units and persist a safe reviewed search in ${language}`, async ({ page }) => {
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
    await dialog.getByRole('checkbox', { name: c.musicResourceQuality_hires, exact: true }).check()
    await dialog.getByRole('textbox', { name: c.musicResourceFormat, exact: true }).fill('FLAC|ALAC')
    await dialog.getByRole('spinbutton', { name: c.musicResourceMinBitrate, exact: true }).fill('320')
    await dialog.getByRole('spinbutton', { name: c.musicResourceMinDepth, exact: true }).fill('24')
    await dialog.getByRole('spinbutton', { name: c.musicResourceMinSampleRate, exact: true }).fill('96')
    await search(dialog, c, 1)
    expect((await calls(page, 'search_music_resources'))[0].args).toEqual({
      target_id: 'target-policy',
      query: null,
      policy: {
        qualities: ['hires'],
        format_pattern: 'FLAC|ALAC',
        min_bitrate_bps: 320000,
        min_bit_depth: 24,
        min_sample_rate_hz: 96000,
      },
    })
    for (const id of ['rejected', 'policy-blocked'])
      await expect(dialog.locator(`[data-resource-id="${id}"]`).getByRole('button')).toBeDisabled()
    await expect(dialog.locator('[data-resource-id="rejected"]')).toContainText(
      c.musicResourceMatchReason_title_mismatch,
    )
    await expect(dialog.locator('[data-resource-id="policy-blocked"]')).toContainText(
      c.musicResourcePolicyReason_sample_rate_conflict,
    )
    await expect(dialog.locator('[data-resource-id="policy-blocked"]')).toContainText(
      c.musicResourceAudioConflict_sample_rate,
    )
    const matched = dialog.locator('[data-resource-id="matched"]')
    await expect(matched).toContainText(c.musicResourceMatch_matched)
    await expect(matched).toContainText(c.musicAcquisitionEditionUnproven)
    await expect(matched).toContainText(c.musicAcquisitionListingFacts)
    const review = await select(dialog, c, 'matched')
    await expect(review.getByRole('checkbox')).toHaveCount(0)
    await review.getByRole('textbox', { name: c.downloadDirectory, exact: true }).fill('/Downloads/夜曲')
    await expect(review.getByText('/Downloads/夜曲', { exact: true })).toBeVisible()
    await expect(review.getByRole('button', { name: c.musicAcquisitionSubmit, exact: true })).toBeEnabled()
    await review.getByRole('button', { name: c.musicAcquisitionSubmit, exact: true }).click()
    expect((await calls(page, 'submit_music_resource'))[0].args).toMatchObject({
      target_id: 'target-policy',
      release_id: 'matched',
      expected_search: 'policy-search-1',
      allow_candidate: false,
      expected_destination: 'route:inherit:/Downloads/夜曲',
    })
    const coverage = dialog.getByRole('region', { name: c.musicAcquisitionCoverage, exact: true })
    await expect(coverage).toContainText(c.musicAcquisitionCoverageIncomplete)
    await page.setViewportSize({ width: 520, height: 850 })
    expect(await dialog.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
    await dialog.getByRole('group', { name: c.musicResourcePolicy, exact: true }).scrollIntoViewIfNeeded()
    await dialog.screenshot({ path: `test-results/ui/music-resource-policy-${language}.png`, animations: 'disabled' })
    await page.setViewportSize({ width: 1440, height: 1000 })
    await page.reload()
    await navigate(page, c.music)
    await page.getByRole('button', { name: c.musicAcquisitionHistory, exact: true }).click()
    const history = page.getByRole('dialog', { name: c.musicAcquisition, exact: true })
    const snapshot = history.getByRole('group', { name: c.musicResourceReviewSnapshot, exact: true })
    await snapshot.locator('summary').click()
    await expect(snapshot).toContainText('policy-search-1')
    await expect(snapshot).toContainText(c.musicResourceMatchedReviewed)
    await expect(snapshot).toContainText('320 kbps')
    await expect(snapshot).toContainText('96 kHz')
    await expect(snapshot).toContainText(c.musicAcquisitionListingFacts)
    for (const secret of [
      'PRIVATE_PASSWORD',
      'PRIVATE_TOKEN',
      'PRIVATE DESCRIPTION',
      'PRIVATE LABEL',
      'PRIVATE PROVIDER ERROR',
    ])
      await expect(history).not.toContainText(secret)
    expect(await calls(page, 'execute_music_organization')).toHaveLength(0)
    expect(await calls(page, 'confirm_music_recognition')).toHaveLength(0)
    expect(errors).toEqual([])
  })

  test(`candidate confirmation resets after query or policy edits in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    const dialog = await open(page, c)
    await search(dialog, c, 1)
    let review = await select(dialog, c, 'candidate')
    const submit = () => review.getByRole('button', { name: c.musicAcquisitionSubmit, exact: true })
    await expect(submit()).toBeDisabled()
    await review.getByRole('checkbox', { name: c.musicResourceCandidateConsent, exact: true }).check()
    await expect(submit()).toBeEnabled()
    const minimum = dialog.getByRole('spinbutton', { name: c.musicResourceMinSampleRate, exact: true })
    await minimum.fill('44.1')
    await expect(review).toHaveCount(0)
    await minimum.fill('')
    for (const id of ['matched', 'candidate'])
      await expect(dialog.locator(`[data-resource-id="${id}"]`).getByRole('button')).toBeDisabled()
    const query = dialog.getByRole('textbox', { name: c.musicAcquisitionQuery, exact: true })
    await query.fill(' ')
    await query.fill('')
    await expect(dialog.getByText(c.musicAcquisitionDraftChanged, { exact: true })).toBeVisible()
    await expect(dialog.locator('[data-resource-id="candidate"]').getByRole('button')).toBeDisabled()
    expect(await calls(page, 'submit_music_resource')).toHaveLength(0)
    // Keep scaled values within the command's unsigned integer transport range.
    await minimum.fill('5000000')
    await dialog.getByRole('button', { name: c.musicAcquisitionSearch, exact: true }).click()
    expect(await minimum.evaluate((element) => (element as HTMLInputElement).validity.rangeOverflow)).toBe(true)
    expect(await calls(page, 'search_music_resources')).toHaveLength(1)
    await minimum.fill('')
    await search(dialog, c, 2)
    review = await select(dialog, c, 'candidate')
    await expect(review.getByRole('checkbox', { name: c.musicResourceCandidateConsent, exact: true })).not.toBeChecked()
    await expect(submit()).toBeDisabled()
    await review.getByRole('checkbox', { name: c.musicResourceCandidateConsent, exact: true }).check()
    await submit().click()
    expect((await calls(page, 'submit_music_resource'))[0].args).toMatchObject({
      expected_search: 'policy-search-2',
      allow_candidate: true,
    })
    const saved = dialog.getByRole('group', { name: c.musicResourceReviewSnapshot, exact: true })
    await saved.locator('summary').click()
    await expect(saved).toContainText(c.musicResourceCandidateAllowed)
  })

  test(`late and failed policy searches retain results while frozen retries cannot authorize draft edits in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    const dialog = await open(page, c)
    await search(dialog, c, 1)
    const minimum = dialog.getByRole('spinbutton', { name: c.musicResourceMinSampleRate, exact: true })
    await minimum.fill('96')
    await page.evaluate(() => {
      window.musicPolicyFixture.hold['search:2'] = true
    })
    await dialog.getByRole('button', { name: c.musicAcquisitionSearch, exact: true }).click()
    await page.waitForFunction(() => !!window.musicPolicyFixture.pending['search:2'])
    await minimum.fill('192')
    await search(dialog, c, 3)
    await page.evaluate(() => {
      const f = window.musicPolicyFixture
      delete f.hold['search:2']
      f.pending['search:2']()
    })
    await page.waitForFunction(() => window.musicPolicyFixture.settled.includes('search:2'))
    await expect(dialog.locator('[data-search-id]')).toHaveAttribute('data-search-id', 'policy-search-3')
    await page.evaluate(() => {
      window.musicPolicyFixture.fail.search_music_resources = 'music_audio_policy'
    })
    await dialog.getByRole('button', { name: c.musicAcquisitionSearch, exact: true }).click()
    const failure = dialog.getByRole('alert').filter({ hasText: c.musicResourcePolicyError })
    await expect(failure).toBeVisible()
    await expect(failure).not.toContainText('PRIVATE PROVIDER ERROR')
    await expect(dialog.locator('[data-search-id]')).toHaveAttribute('data-search-id', 'policy-search-3')
    await expect(dialog.locator('[data-resource-id="matched"]').getByRole('button')).toBeDisabled()
    await dialog.getByRole('spinbutton', { name: c.musicResourceMinBitrate, exact: true }).fill('640')
    await page.evaluate(() => {
      delete window.musicPolicyFixture.fail.search_music_resources
    })
    await failure.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(dialog.locator('[data-search-id]')).toHaveAttribute('data-search-id', 'policy-search-4')
    expect((await calls(page, 'search_music_resources')).at(-1)?.args).toMatchObject({
      policy: { min_sample_rate_hz: 192000, min_bitrate_bps: null },
    })
    await expect(dialog.locator('[data-resource-id="matched"]').getByRole('button')).toBeDisabled()
    await expect(dialog.getByText(c.musicAcquisitionDraftChanged, { exact: true })).toBeVisible()
    await search(dialog, c, 5)
    expect((await calls(page, 'search_music_resources')).at(-1)?.args).toMatchObject({
      policy: { min_sample_rate_hz: 192000, min_bitrate_bps: 640000 },
    })
    await expect(dialog.locator('[data-resource-id="matched"]').getByRole('button')).toBeEnabled()
    expect(await calls(page, 'submit_music_resource')).toHaveLength(0)
  })
}
