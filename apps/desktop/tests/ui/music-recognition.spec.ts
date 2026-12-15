import { expect, type Locator, type Page, test } from '@playwright/test'
import type {
  MusicAlbum,
  MusicAlbumDetails,
  MusicArtist,
  MusicCueTrackBinding,
  MusicFileBinding,
  MusicLibraryFile,
  MusicRecognitionCandidate,
  MusicRecognitionCandidates,
  MusicRecognitionDiagnostic,
  MusicRecognitionReview,
  MusicRelease,
  MusicTrack,
} from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate, resolvedToken } from './navigate'

type Call = { type: string; args?: Record<string, unknown> }
type Copy = Record<keyof typeof en, string>
declare global {
  interface Window {
    musicRecognitionFixture: {
      calls: Call[]
      binding: MusicFileBinding | null
      generation: number
      fail: Record<string, string>
      hold: Record<string, boolean>
      pending: Record<string, () => void>
      settled: string[]
      truncated: boolean
      complete: boolean
      blocked: boolean
      cue: boolean
      exactCue: boolean
      imageCue: boolean
      cueBindings: MusicCueTrackBinding[]
      signature: string
      stale: boolean
      reviewLifetime: number
      reviews: Record<string, MusicRecognitionReview>
    }
  }
}

async function installFixture(page: Page, language: 'en' | 'zh-Hans') {
  await page.addInitScript((language) => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const saved = window.sessionStorage.getItem('music-recognition-binding')
    const restored = saved ? (JSON.parse(saved) as MusicFileBinding) : null
    const fixture: Window['musicRecognitionFixture'] = {
      calls: [],
      binding: restored,
      generation: Number(restored?.revision.replace('decision-', '')) || 1,
      fail: {},
      hold: {},
      pending: {},
      settled: [],
      truncated: false,
      complete: true,
      blocked: false,
      cue: false,
      exactCue: false,
      imageCue: false,
      cueBindings: [],
      signature: 'signature-night',
      stale: false,
      reviewLifetime: 60_000,
      reviews: {},
    }
    window.musicRecognitionFixture = fixture
    const artist: MusicArtist = {
      id: 'artist-night',
      name: '夜曲 Artist',
      sort_name: 'Artist, 夜曲',
      country: 'CN',
      disambiguation: '',
      image: null,
    }
    const album: MusicAlbum = {
      id: 'album-night',
      title: '夜曲 Album',
      artist_id: artist.id,
      artist_name: artist.name,
      release_date: '2026-10-25',
      release_type: 'Album',
      track_count: 2,
      cover: null,
    }
    const release = (id = 'edition-cn'): MusicRelease => ({
      id,
      title: id === 'edition-cn' ? album.title : '夜曲 Album (Deluxe)',
      date: id === 'edition-cn' ? '2026-10-25' : '2026-10-26',
      country: id === 'edition-cn' ? 'CN' : 'JP',
      status: 'Official',
      packaging: 'Jewel Case',
      formats: ['CD'],
      track_count: 2,
      cover: null,
    })
    const tracks: MusicTrack[] = [
      {
        id: 'release-track-one',
        recording_id: 'recording-one',
        title: '夜曲',
        number: '3',
        disc_number: 2,
        position: 3,
        artist_name: artist.name,
        length_seconds: 180,
      },
      {
        id: 'release-track-two',
        recording_id: 'recording-two',
        title: '夜曲 (Live)',
        number: '4',
        disc_number: 2,
        position: 4,
        artist_name: 'Other Artist',
        length_seconds: 182,
      },
    ]
    const file = (): MusicLibraryFile => ({
      id: 'file-night',
      path: '/Music/夜曲.flac',
      size: 7000000,
      signature: fixture.signature,
      availability: 'present',
      checked_at: '2026-10-25T04:00:00Z',
      evidence: {
        parser_version: 'audio-fixture-v1',
        status: fixture.cue ? 'partial' : 'read',
        tags: [
          { key: 'title', values: ['夜曲'], source: 'tag', tag_type: 'Vorbis' },
          { key: 'artists', values: [artist.name], source: 'tag', tag_type: 'Vorbis' },
          { key: 'album', values: [album.title], source: 'tag', tag_type: 'Vorbis' },
        ],
        track: { numbers: [3], totals: [4] },
        disc: { numbers: [2], totals: [2] },
        identity: {
          recording_ids: ['recording-one'],
          release_track_ids: ['release-track-one'],
          release_ids: ['edition-cn'],
          release_group_ids: [album.id],
        },
        properties: {
          source: 'stream',
          container: 'flac',
          codec: 'flac',
          duration_ms: 180000,
          sample_rate: 96000,
          bit_depth: 24,
          bitrate_bps: 2800000,
          channels: 2,
          lossless: true,
          quality: 'hires',
        },
        warnings: fixture.exactCue
          ? [{ code: 'cue_logical_tracks', field: null }]
          : fixture.cue
            ? [{ code: 'cue_not_supported', field: null }]
            : [],
        filename: { source: 'filename', name: '夜曲.flac', directory: '/Music' },
        cue: fixture.exactCue
          ? {
              kind: fixture.imageCue ? 'image' : 'tracks',
              title: album.title,
              performer: artist.name,
              files: [{ name: '夜曲.flac', format: 'WAVE' }],
              tracks: fixture.imageCue
                ? [
                    {
                      number: 3,
                      title: tracks[0].title,
                      performer: artist.name,
                      file_index: 0,
                      start_frames: 0,
                      duration_frames: 6_750,
                      isrc: null,
                    },
                    {
                      number: 4,
                      title: tracks[1].title,
                      performer: tracks[1].artist_name,
                      file_index: 0,
                      start_frames: 6_750,
                      duration_frames: 6_750,
                      isrc: null,
                    },
                  ]
                : [
                    {
                      number: 3,
                      title: tracks[0].title,
                      performer: artist.name,
                      file_index: 0,
                      start_frames: 0,
                      duration_frames: 13_500,
                      isrc: null,
                    },
                  ],
            }
          : null,
      },
    })
    const candidate = (trackId = tracks[0].id, editionId = 'edition-cn'): MusicRecognitionCandidate => ({
      album,
      release: release(editionId),
      track: tracks.find((item) => item.id === trackId) ?? tracks[0],
      source: trackId === tracks[0].id && editionId === 'edition-cn' ? 'tag_identity' : 'manual',
      reason: trackId === tracks[0].id && editionId === 'edition-cn' ? 'release_track_id' : 'explicit_selection',
    })
    const details = (editionId = 'edition-cn'): MusicAlbumDetails => ({
      album,
      release_id: editionId,
      selected_release: release(editionId),
      tracks,
      tracks_complete: fixture.complete,
      related: [],
    })
    const diagnostic = (
      field: MusicRecognitionDiagnostic['field'],
      observed: string,
      value = observed,
    ): MusicRecognitionDiagnostic => ({
      field,
      status: observed === value ? 'match' : 'conflict',
      observed: [observed],
      candidate: [value],
    })
    const reply = async <T>(key: string, value: T): Promise<T> => {
      const snapshot = JSON.parse(JSON.stringify(value)) as T
      if (fixture.hold[key])
        await new Promise<void>((resolve) => {
          fixture.pending[key] = resolve
        })
      fixture.settled.push(key)
      return snapshot
    }
    Object.defineProperty(window, '__TAURI_EVENT_PLUGIN_INTERNALS__', {
      value: { unregisterListener: () => undefined },
    })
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
          const args = request.args ?? {}
          fixture.calls.push(request)
          if (fixture.fail[request.type]) throw { code: fixture.fail[request.type], message: 'Private fixture detail' }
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
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'music_explore':
              return { artists: [], albums: [], page: 1, pages: 1 }
            case 'music_library':
              return {
                root: '/Music',
                watching: false,
                files: [file()],
                last_scan: null,
                scan: null,
                page: 1,
                pages: 1,
                total: 1,
              }
            case 'music_recognition':
              return reply('state', {
                file: file(),
                binding: fixture.binding,
                binding_stale: fixture.stale,
                revision: `generation-${fixture.generation}`,
                cue_bindings: fixture.cueBindings.map((binding) => ({ binding, stale: false })),
              })
            case 'music_recognition_candidates': {
              const response: MusicRecognitionCandidates = {
                file_id: 'file-night',
                artists: args.query ? [artist] : [],
                albums: [album],
                editions: [],
                proposals: args.query ? [] : [candidate()],
                truncated: fixture.truncated,
                page: Number(args.page),
                pages: args.query ? 2 : 1,
                total: args.query ? 21 : 1,
              }
              if (args.fingerprint === true)
                return reply('search:fingerprint', {
                  ...response,
                  proposals: [],
                  editions: [details('edition-cn')],
                  fingerprint_recording_id: tracks[0].recording_id,
                })
              if (args.query === 'empty') return reply('search:empty', { ...response, artists: [], albums: [] })
              return reply(`search:${args.query ?? 'tags'}:${args.page}`, response)
            }
            case 'music_artist_albums':
              return { artist_id: artist.id, albums: [album], album_type: args.album_type, page: 1, pages: 1, total: 1 }
            case 'music_album':
              return reply('album', details())
            case 'music_album_edition':
              return reply(`edition:${args.release_id}`, details(String(args.release_id)))
            case 'music_album_releases':
              return { album_id: album.id, releases: [release(), release('edition-jp')], page: 1, pages: 1, total: 2 }
            case 'preview_music_recognition':
            case 'preview_music_cue_recognition': {
              const chosen = candidate(String(args.track_id), String(args.release_id))
              const diagnostics = [
                diagnostic('recording_id', tracks[0].recording_id ?? '', chosen.track.recording_id ?? ''),
                diagnostic('release_track_id', tracks[0].id, chosen.track.id),
                diagnostic('release_id', 'edition-cn', chosen.release.id),
                diagnostic('release_group_id', album.id),
                diagnostic('title', tracks[0].title, chosen.track.title),
                diagnostic('artist', artist.name, chosen.track.artist_name),
                diagnostic('album', album.title),
                diagnostic('version', 'Studio', chosen.track.id === tracks[0].id ? 'Studio' : 'Live'),
                diagnostic('track', '3', chosen.track.number),
                diagnostic('disc', '2'),
                diagnostic('duration', '180000', fixture.blocked ? '360000' : '180000'),
                {
                  field: 'stream' as const,
                  status: fixture.cue ? ('conflict' as const) : ('match' as const),
                  observed: [fixture.cue ? 'partial' : 'read'],
                  candidate: ['readable_audio'],
                },
                {
                  field: 'tracklist' as const,
                  status: fixture.complete ? ('match' as const) : ('conflict' as const),
                  observed: [],
                  candidate: [fixture.complete ? 'complete' : 'incomplete'],
                },
              ]
              const review: MusicRecognitionReview = {
                id: `review-${fixture.generation}-${Object.keys(fixture.reviews).length + 1}`,
                file_id: 'file-night',
                source_signature: fixture.signature,
                expires_at: new Date(Date.now() + fixture.reviewLifetime).toISOString(),
                candidate: chosen,
                diagnostics,
                can_confirm: !fixture.blocked && !fixture.cue,
                requires_correction: chosen.track.id !== tracks[0].id || chosen.release.id !== 'edition-cn',
                cue_track_number:
                  request.type === 'preview_music_cue_recognition' ? Number(args.cue_track_number) : null,
              }
              fixture.reviews[review.id] = review
              return reply(`review:${args.track_id}`, review)
            }
            case 'confirm_music_recognition': {
              const review = fixture.reviews[String(args.review_id)]
              fixture.binding = {
                id: review.id,
                revision: `decision-${++fixture.generation}`,
                file_id: review.file_id,
                source_signature: review.source_signature,
                selected_at: new Date().toISOString(),
                candidate: review.candidate,
                diagnostics: review.diagnostics,
                correction: Boolean(args.correction),
                previous_binding_id: fixture.binding?.id ?? null,
                cue_track_number: review.cue_track_number ?? null,
              }
              window.sessionStorage.setItem('music-recognition-binding', JSON.stringify(fixture.binding))
              return reply('save', fixture.binding)
            }
            case 'confirm_music_cue_track_recognition': {
              const review = fixture.reviews[String(args.review_id)]
              const binding: MusicCueTrackBinding = {
                id: review.id,
                revision: `cue-decision-${++fixture.generation}`,
                file_id: review.file_id,
                cue_track_number: review.cue_track_number ?? 0,
                source_signature: review.source_signature,
                selected_at: new Date().toISOString(),
                candidate: review.candidate,
                diagnostics: review.diagnostics,
                correction: Boolean(args.correction),
              }
              fixture.cueBindings = [
                ...fixture.cueBindings.filter((item) => item.cue_track_number !== binding.cue_track_number),
                binding,
              ]
              return reply('save-cue', binding)
            }
            case 'delete_music_recognition':
              fixture.binding = null
              fixture.generation++
              window.sessionStorage.removeItem('music-recognition-binding')
              return reply('remove', null)
            case 'delete_music_cue_track_recognition':
              fixture.cueBindings = fixture.cueBindings.filter(
                (item) => item.cue_track_number !== args.cue_track_number,
              )
              return reply('remove-cue', null)
            case 'discard_music_recognition':
              return null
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
  await page.getByRole('tab', { name: c.musicLocalLibrary, exact: true }).click()
  await page.getByRole('button', { name: c.musicIdentifyFile.replace('{name}', '夜曲.flac'), exact: true }).click()
  const dialog = page.getByRole('dialog', { name: c.musicRecognition, exact: true })
  await expect(dialog.getByRole('button', { name: c.musicRecognitionTagged, exact: true })).toBeEnabled()
  return dialog
}
async function chooseProposal(dialog: Locator) {
  await dialog.locator('button[data-track-id="release-track-one"]').click()
}
async function review(dialog: Locator, c: Copy) {
  return dialog.getByRole('region', { name: c.musicRecognitionReview, exact: true })
}
async function calls(page: Page, type: string) {
  return page.evaluate((type) => window.musicRecognitionFixture.calls.filter((call) => call.type === type), type)
}
async function releasePending(page: Page, key: string) {
  await page.evaluate((key) => {
    const fixture = window.musicRecognitionFixture
    delete fixture.hold[key]
    fixture.pending[key]()
    delete fixture.pending[key]
  }, key)
  await page.waitForFunction((key) => window.musicRecognitionFixture.settled.includes(key), key)
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`audio fingerprint lookup stays explicit in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.goto('/')
    const dialog = await open(page, c)
    expect((await calls(page, 'music_recognition_candidates')).every((call) => !call.args.fingerprint)).toBe(true)
    await dialog.getByRole('button', { name: c.musicRecognitionFingerprint, exact: true }).click()
    const results = dialog.getByRole('region', { name: c.musicRecognitionFingerprintResults, exact: true })
    await results.getByRole('button', { name: /edition-cn/ }).click()
    const match = dialog.getByText(c.musicRecognitionFingerprintMatch, { exact: true })
    await expect(match).toBeVisible()
    expect((await calls(page, 'music_recognition_candidates')).at(-1)?.args).toEqual({
      file_id: 'file-night',
      query: null,
      page: 1,
      fingerprint: true,
    })
    await dialog.screenshot({ path: `test-results/ui/music-fingerprint-${language}.png`, animations: 'disabled' })
    await match.scrollIntoViewIfNeeded()
    await dialog.screenshot({ path: `test-results/ui/music-fingerprint-track-${language}.png`, animations: 'disabled' })
    await page.keyboard.press('Escape')
    await navigate(page, c.settingsConnections)
    const key = page.getByLabel(c.acoustidApiKey, { exact: false })
    await expect(key).toHaveAttribute('type', 'password')
    await key.locator('..').screenshot({ path: `test-results/ui/acoustid-key-${language}.png`, animations: 'disabled' })
  })

  test(`reviewed music identity persists, corrects and removes in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await installFixture(page, language)
    await page.goto('/')
    let dialog = await open(page, c)
    await expect(page.locator('html')).toHaveAttribute('data-theme', language === 'en' ? 'light' : 'dark')
    await expect(dialog).toHaveCSS('color', await resolvedToken(page, '--text'))
    await expect(dialog.getByText(c.musicRecognitionUnbound, { exact: true })).toBeVisible()
    expect(await calls(page, 'confirm_music_recognition')).toHaveLength(0)
    await chooseProposal(dialog)
    const proposal = await review(dialog, c)
    await expect(proposal).toBeVisible()
    await expect(proposal.locator('[data-field="recording_id"]')).toContainText('recording-one')
    await expect(proposal.locator('[data-field="release_track_id"]')).toContainText('release-track-one')
    await expect(proposal.locator('[data-field="title"]')).toContainText(c.musicRecognitionMatch)
    await expect(proposal.locator('[data-field="stream"]')).toContainText(c.musicAudioStatus_read)
    await expect(proposal.locator('[data-field="stream"]')).toContainText(c.musicRecognitionReadableAudio)
    await expect(proposal.locator('[data-field="tracklist"]')).toContainText(c.musicRecognitionTrackListComplete)
    await expect(proposal.locator('[data-field="stream"]').getByText('readable_audio', { exact: true })).toHaveCount(0)
    await expect(proposal.locator('[data-field="tracklist"]').getByText('complete', { exact: true })).toHaveCount(0)
    const save = proposal.getByRole('button', { name: c.musicRecognitionSave, exact: true })
    await expect(save).toBeDisabled()
    await proposal.getByRole('checkbox', { name: c.musicRecognitionConfirm, exact: true }).check()
    await expect(save).toBeEnabled()
    await save.click()
    await expect(dialog.getByText(c.musicRecognitionSaved, { exact: true })).toBeVisible()
    const submission = await calls(page, 'confirm_music_recognition')
    expect(submission).toHaveLength(1)
    expect(submission[0].args).toEqual({ review_id: 'review-1-1', confirmed: true, correction: false })
    await page.reload()
    dialog = await open(page, c)
    const current = dialog.getByRole('region', { name: c.musicRecognitionCurrent, exact: true })
    await expect(current.getByText('release-track-one', { exact: true })).toBeVisible()
    expect(await calls(page, 'music_recognition_candidates')).toHaveLength(0)
    // Manual browsing chooses an exact edition and track; no title-only binding.
    await dialog.getByRole('textbox', { name: c.musicRecognitionSearch, exact: true }).fill('夜曲 Artist')
    await dialog.getByRole('button', { name: c.searchAction, exact: true }).click()
    await dialog
      .getByRole('button', { name: c.musicRecognitionChooseArtist.replace('{name}', '夜曲 Artist'), exact: true })
      .click()
    const artistCatalog = dialog.getByRole('region', { name: c.musicArtistCatalog, exact: true })
    await artistCatalog.getByRole('button', { name: /夜曲 Album/ }).click()
    await dialog
      .getByRole('radio', {
        name: c.musicRecognitionChooseTrack
          .replace('{disc}', '2')
          .replace('{number}', '4')
          .replace('{title}', '夜曲 (Live)'),
        exact: true,
      })
      .check()
    await dialog.getByRole('button', { name: c.musicRecognitionPreview, exact: true }).click()
    const corrected = await review(dialog, c)
    await expect(corrected.locator('[data-field="version"]')).toContainText(c.musicRecognitionConflict)
    await expect(corrected.locator('[data-field="artist"]')).toContainText('Other Artist')
    await corrected.getByRole('checkbox', { name: c.musicRecognitionConfirm, exact: true }).check()
    await expect(corrected.getByRole('button', { name: c.musicRecognitionSave, exact: true })).toBeDisabled()
    await corrected.getByRole('checkbox', { name: c.musicRecognitionCorrection, exact: true }).check()
    await corrected.getByRole('button', { name: c.musicRecognitionSave, exact: true }).click()
    await expect(current.getByText('release-track-two', { exact: true })).toBeVisible()
    await expect(current.getByText(c.musicRecognitionCorrectionSaved, { exact: true })).toBeVisible()
    await expect(
      current.getByText(c.musicRecognitionPrevious.replace('{id}', 'review-1-1'), { exact: true }),
    ).toBeVisible()
    await expect(
      dialog
        .getByRole('region', { name: c.musicRecognitionObserved, exact: true })
        .getByText('recording-one', { exact: true }),
    ).toBeVisible()
    const remove = current.getByRole('button', { name: c.musicRecognitionRemove, exact: true })
    await expect(remove).toBeDisabled()
    await current.getByRole('checkbox', { name: c.musicRecognitionRemoveConfirm, exact: true }).check()
    await remove.click()
    await expect(dialog.getByText(c.musicRecognitionRemoved, { exact: true })).toBeVisible()
    await expect(current.getByText(c.musicRecognitionUnbound, { exact: true })).toBeVisible()
    expect((await calls(page, 'delete_music_recognition'))[0].args).toEqual({
      file_id: 'file-night',
      revision: 'decision-3',
      confirmed: true,
    })
    await page.reload()
    dialog = await open(page, c)
    await expect(dialog.getByText(c.musicRecognitionUnbound, { exact: true })).toBeVisible()
    expect(errors).toEqual([])
  })

  test(`multi-file CUE selects one exact logical track identity in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.goto('/')
    await page.evaluate(() => {
      window.musicRecognitionFixture.exactCue = true
    })
    const dialog = await open(page, c)
    await expect(dialog.getByText(c.musicCueExactTrack.replace('{number}', '03'), { exact: false })).toBeVisible()
    await expect(dialog.getByText(c.musicCueExactTrackHint, { exact: false })).toBeVisible()
    await expect(dialog.locator('.cue-track-table tr.selected')).toContainText('夜曲')
    await dialog.screenshot({
      path: `test-results/ui/music-cue-identity-${language}.png`,
      animations: 'disabled',
    })
    await chooseProposal(dialog)
    const proposal = await review(dialog, c)
    await proposal.getByRole('checkbox', { name: c.musicRecognitionConfirm, exact: true }).check()
    await expect(proposal.getByRole('button', { name: c.musicRecognitionSave, exact: true })).toBeEnabled()
    await proposal.getByRole('button', { name: c.musicRecognitionSave, exact: true }).click()
    expect((await calls(page, 'preview_music_cue_recognition'))[0].args).toMatchObject({
      file_id: 'file-night',
      cue_track_number: 3,
      album_id: 'album-night',
      release_id: 'edition-cn',
      track_id: 'release-track-one',
    })
    const current = dialog.getByRole('region', { name: c.musicRecognitionCurrent, exact: true })
    await expect(current.getByText(c.musicCueExactTrack.replace('{number}', '03'), { exact: true })).toBeVisible()
    await current.screenshot({
      path: `test-results/ui/music-cue-binding-${language}.png`,
      animations: 'disabled',
    })
  })

  test(`image CUE stores independent logical track identities in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.goto('/')
    await page.evaluate(() => {
      window.musicRecognitionFixture.exactCue = true
      window.musicRecognitionFixture.imageCue = true
    })
    const dialog = await open(page, c)
    const selector = dialog.getByRole('combobox', { name: c.musicCueChooseExactTrack, exact: true })
    await expect(selector).toHaveValue('3')
    await selector.selectOption('4')
    await chooseProposal(dialog)
    const proposal = await review(dialog, c)
    await proposal.getByRole('checkbox', { name: c.musicRecognitionConfirm, exact: true }).check()
    await proposal.getByRole('button', { name: c.musicRecognitionSave, exact: true }).click()
    expect((await calls(page, 'confirm_music_cue_track_recognition'))[0].args).toEqual({
      review_id: 'review-1-1',
      confirmed: true,
      correction: false,
    })
    const current = dialog.getByRole('region', { name: c.musicRecognitionCurrent, exact: true })
    const binding = current.locator('.cue-track-bindings article')
    await expect(binding).toContainText(c.musicCueExactTrack.replace('{number}', '04'))
    await expect(binding).toContainText('夜曲')
    await current.screenshot({
      path: `test-results/ui/music-cue-image-binding-${language}.png`,
      animations: 'disabled',
    })
    page.once('dialog', (dialog) => dialog.accept())
    await binding.getByRole('button', { name: c.musicCueTrackRemove, exact: true }).click()
    await expect(binding).toHaveCount(0)
    expect((await calls(page, 'delete_music_cue_track_recognition'))[0].args).toEqual({
      file_id: 'file-night',
      cue_track_number: 4,
      revision: 'cue-decision-2',
      confirmed: true,
    })
  })

  test(`music recognition exposes partial, blocked and expired reviews in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.goto('/')
    let dialog = await open(page, c)
    await page.evaluate(() => {
      window.musicRecognitionFixture.truncated = true
      window.musicRecognitionFixture.complete = false
      window.musicRecognitionFixture.blocked = true
    })
    await dialog.getByRole('button', { name: c.musicRecognitionTagged, exact: true }).click()
    await expect(dialog.getByText(c.musicRecognitionCandidatesPartial, { exact: true })).toBeVisible()
    await dialog
      .getByRole('button', {
        name: c.musicRecognitionChooseAlbum.replace('{name}', '夜曲 Artist · 夜曲 Album'),
        exact: true,
      })
      .click()
    await expect(dialog.getByText(c.musicRecognitionTrackListPartial, { exact: true })).toBeVisible()
    await chooseProposal(dialog)
    let selection = await review(dialog, c)
    await expect(selection.getByText(c.musicRecognitionBlocked, { exact: true })).toBeVisible()
    await expect(selection.getByRole('checkbox', { name: c.musicRecognitionConfirm, exact: true })).toBeDisabled()
    await expect(selection.getByRole('button', { name: c.musicRecognitionSave, exact: true })).toBeDisabled()
    await expect(selection.locator('[data-field="tracklist"]')).toContainText(c.musicRecognitionTrackListIncomplete)
    await expect(selection.locator('[data-field="tracklist"]').getByText('incomplete', { exact: true })).toHaveCount(0)
    expect(await calls(page, 'confirm_music_recognition')).toHaveLength(0)
    await page.evaluate(() => {
      window.musicRecognitionFixture.blocked = false
      window.musicRecognitionFixture.reviewLifetime = -1
    })
    await chooseProposal(dialog)
    await expect(selection.getByText(c.musicRecognitionExpired, { exact: true })).toBeVisible()
    await expect(selection.getByRole('button', { name: c.musicRecognitionSave, exact: true })).toBeDisabled()
    await page.evaluate(() => {
      window.musicRecognitionFixture.reviewLifetime = 60_000
    })
    await chooseProposal(dialog)
    await expect(selection.getByText(c.musicRecognitionExpired, { exact: true })).toHaveCount(0)
    await selection.getByRole('checkbox', { name: c.musicRecognitionConfirm, exact: true }).check()
    await expect(selection.getByRole('checkbox', { name: c.musicRecognitionCorrection, exact: true })).toHaveCount(0)
    await expect(selection.getByRole('button', { name: c.musicRecognitionSave, exact: true })).toBeEnabled()
    await page.evaluate(() => {
      window.musicRecognitionFixture.cue = true
    })
    await dialog.getByRole('button', { name: c.musicRecognitionReload, exact: true }).click()
    await expect(dialog.getByText(c.musicAudioWarning_cue_not_supported, { exact: true })).toBeVisible()
    await chooseProposal(dialog)
    await expect(selection.locator('[data-field="stream"]')).toContainText(c.musicAudioStatus_partial)
    await expect(selection.locator('[data-field="stream"]')).toContainText(c.musicRecognitionReadableAudio)
    await expect(selection.getByRole('button', { name: c.musicRecognitionSave, exact: true })).toBeDisabled()
    await page.setViewportSize({ width: 520, height: 850 })
    await expect(dialog).toBeVisible()
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
    await page.keyboard.press('Escape')
    await expect(dialog).toHaveCount(0)
    expect(await calls(page, 'confirm_music_recognition')).toHaveLength(0)
    await page.setViewportSize({ width: 1440, height: 1000 })
    dialog = await open(page, c)
    selection = await review(dialog, c)
    await expect(selection).toHaveCount(0)
    await expect(dialog.getByText(c.musicRecognitionUnbound, { exact: true })).toBeVisible()
  })

  test(`music recognition retries and ignores stale responses in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.goto('/')
    let dialog = await open(page, c)
    await page.evaluate(() => {
      window.musicRecognitionFixture.fail.music_recognition = 'timeout'
    })
    await dialog.getByRole('button', { name: c.musicRecognitionReload, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(dialog.getByRole('button', { name: c.musicRecognitionTagged, exact: true })).toBeDisabled()
    await page.evaluate(() => {
      delete window.musicRecognitionFixture.fail.music_recognition
    })
    await dialog.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(dialog.getByRole('button', { name: c.musicRecognitionTagged, exact: true })).toBeEnabled()
    await page.evaluate(() => {
      window.musicRecognitionFixture.fail.music_recognition_candidates = 'authentication'
    })
    await dialog.getByRole('button', { name: c.musicRecognitionTagged, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.errorAuthentication)
    await expect(dialog.locator('button[data-track-id="release-track-one"]')).toBeVisible()
    await page.evaluate(() => {
      delete window.musicRecognitionFixture.fail.music_recognition_candidates
    })
    await dialog.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveCount(0)
    await page.evaluate(() => {
      window.musicRecognitionFixture.fail.preview_music_recognition = 'timeout'
    })
    await chooseProposal(dialog)
    await expect(dialog.getByRole('alert')).toContainText(c.errorTimeout)
    expect(await calls(page, 'confirm_music_recognition')).toHaveLength(0)
    await page.evaluate(() => {
      delete window.musicRecognitionFixture.fail.preview_music_recognition
    })
    await dialog.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    let selection = await review(dialog, c)
    await expect(selection).toBeVisible()
    await selection.getByRole('checkbox', { name: c.musicRecognitionConfirm, exact: true }).check()
    await page.evaluate(() => {
      window.musicRecognitionFixture.fail.confirm_music_recognition = 'music_recognition_changed'
    })
    await selection.getByRole('button', { name: c.musicRecognitionSave, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.musicRecognitionSourceChanged)
    await expect(dialog.getByText(c.musicRecognitionUnbound, { exact: true })).toBeVisible()
    await page.evaluate(() => {
      delete window.musicRecognitionFixture.fail.confirm_music_recognition
      window.musicRecognitionFixture.signature = 'changed-signature'
    })
    await dialog.getByRole('button', { name: c.musicRecognitionReload, exact: true }).click()
    await expect(selection).toHaveCount(0)
    await chooseProposal(dialog)
    selection = await review(dialog, c)
    await selection.getByRole('checkbox', { name: c.musicRecognitionConfirm, exact: true }).check()
    await page.evaluate(() => {
      window.musicRecognitionFixture.fail.confirm_music_recognition = 'timeout'
    })
    await selection.getByRole('button', { name: c.musicRecognitionSave, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.errorTimeout)
    await page.evaluate(() => {
      delete window.musicRecognitionFixture.fail.confirm_music_recognition
    })
    await dialog.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(dialog.getByText(c.musicRecognitionSaved, { exact: true })).toBeVisible()
    const submissions = await calls(page, 'confirm_music_recognition')
    expect(submissions.at(-1)?.args).toEqual(submissions.at(-2)?.args)
    // A held preview is invalidated by another selection and discarded on arrival.
    await page.evaluate(() => {
      window.musicRecognitionFixture.hold['review:release-track-one'] = true
    })
    await chooseProposal(dialog)
    await page.waitForFunction(() => Boolean(window.musicRecognitionFixture.pending['review:release-track-one']))
    const heldReviewId = await page.evaluate(() => Object.values(window.musicRecognitionFixture.reviews).at(-1)?.id)
    await dialog
      .getByRole('button', {
        name: c.musicRecognitionChooseAlbum.replace('{name}', '夜曲 Artist · 夜曲 Album'),
        exact: true,
      })
      .click()
    await releasePending(page, 'review:release-track-one')
    await expect(selection).toHaveCount(0)
    expect((await calls(page, 'discard_music_recognition')).some((call) => call.args?.review_id === heldReviewId)).toBe(
      true,
    )
    // A previous failed/slow query must not overwrite the latest results.
    await page.evaluate(() => {
      window.musicRecognitionFixture.hold['search:slow:1'] = true
    })
    await dialog.getByRole('textbox', { name: c.musicRecognitionSearch, exact: true }).fill('slow')
    await dialog.getByRole('button', { name: c.searchAction, exact: true }).click()
    await page.waitForFunction(() => Boolean(window.musicRecognitionFixture.pending['search:slow:1']))
    await dialog.getByRole('textbox', { name: c.musicRecognitionSearch, exact: true }).fill('empty')
    await dialog.getByRole('button', { name: c.searchAction, exact: true }).click()
    await expect(dialog.getByText(c.musicRecognitionNoResults, { exact: true })).toBeVisible()
    await releasePending(page, 'search:slow:1')
    await expect(
      dialog.getByRole('heading', { name: c.musicRecognitionResults.replace('{query}', 'empty'), exact: true }),
    ).toBeVisible()
    await expect(dialog.getByText(c.musicRecognitionNoResults, { exact: true })).toBeVisible()
    // Closing a pending preview cannot leak it into the next file review.
    await dialog.getByRole('button', { name: c.musicRecognitionTagged, exact: true }).click()
    await page.evaluate(() => {
      window.musicRecognitionFixture.hold['review:release-track-one'] = true
    })
    await chooseProposal(dialog)
    await page.waitForFunction(() => Boolean(window.musicRecognitionFixture.pending['review:release-track-one']))
    await page.keyboard.press('Escape')
    dialog = await open(page, c)
    await releasePending(page, 'review:release-track-one')
    await expect(await review(dialog, c)).toHaveCount(0)
    await expect(
      dialog
        .getByRole('region', { name: c.musicRecognitionCurrent, exact: true })
        .getByText('release-track-one', { exact: true }),
    ).toBeVisible()
    const current = dialog.getByRole('region', { name: c.musicRecognitionCurrent, exact: true })
    await current.getByRole('checkbox', { name: c.musicRecognitionRemoveConfirm, exact: true }).check()
    await page.evaluate(() => {
      window.musicRecognitionFixture.fail.delete_music_recognition = 'timeout'
    })
    await current.getByRole('button', { name: c.musicRecognitionRemove, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(current.getByText('release-track-one', { exact: true })).toBeVisible()
    await page.evaluate(() => {
      delete window.musicRecognitionFixture.fail.delete_music_recognition
    })
    await dialog.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(dialog.getByText(c.musicRecognitionRemoved, { exact: true })).toBeVisible()
    const removals = await calls(page, 'delete_music_recognition')
    expect(removals).toHaveLength(2)
    expect(removals[0].args).toEqual(removals[1].args)
  })
}
