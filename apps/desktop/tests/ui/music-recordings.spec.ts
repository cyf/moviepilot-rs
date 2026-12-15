import { expect, type Page, test } from '@playwright/test'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate } from './navigate'

declare global {
  interface Window {
    recordingFixture: {
      calls: Array<{ type: string; args?: Record<string, unknown> }>
      failSearch: boolean
      failDetail: boolean
      failReleases: boolean
      failEdition: boolean
      hold: string | null
      pending: (() => void) | null
      resumeSettings: (() => void) | null
      settled: string[]
    }
  }
}

async function boot(page: Page, language: 'en' | 'zh-Hans', deferSettingsRefresh = false) {
  const options = { language, deferSettingsRefresh }
  await page.addInitScript(({ language, deferSettingsRefresh }) => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const fixture = {
      calls: [] as Array<{ type: string; args?: Record<string, unknown> }>,
      failSearch: false,
      failDetail: false,
      failReleases: false,
      failEdition: false,
      hold: null as string | null,
      pending: null as (() => void) | null,
      resumeSettings: null as (() => void) | null,
      settled: [] as string[],
    }
    window.recordingFixture = fixture
    const firstId = '11111111-1111-4111-8111-111111111111'
    const secondId = '22222222-2222-4222-8222-222222222222'
    const groupId = '33333333-3333-4333-8333-333333333333'
    const releaseId = '44444444-4444-4444-8444-444444444444'
    const artistId = '55555555-5555-4555-8555-555555555555'
    const recording = (id = firstId) => ({
      id,
      title: id === firstId ? '旅行的意义' : 'Another recording',
      artist_id: artistId,
      artist_name: '陈绮贞 & Guest',
      length_seconds: id === firstId ? 245 : null,
      disambiguation: id === firstId ? 'live, 2006' : null,
      first_release_date: id === firstId ? '2006-02' : null,
      video: id === firstId ? false : null,
      aliases: id === firstId ? ['Travel is meaningful'] : [],
      genres: id === firstId ? ['folk'] : [],
      metadata: {
        total_tracks: null,
        original_date: id === firstId ? '2006-02' : null,
        isrcs: id === firstId ? ['TWABC0600001'] : [],
        artist_credits: [
          { id: artistId, name: '陈绮贞', sort_name: null, joinphrase: ' & ' },
          { id: null, name: 'Guest', sort_name: null, joinphrase: '' },
        ],
        contributors: [{ role: 'composer', name: 'Composer name', artist_id: null, attributes: [] }],
      },
    })
    const album = {
      id: groupId,
      title: 'Context album',
      artist_id: artistId,
      artist_name: '陈绮贞 & Guest',
      release_date: '2005',
      release_type: 'Album',
      track_count: 1,
      cover: null,
    }
    const release = (id = releaseId) => ({
      id,
      title: 'Exact context edition',
      date: '2006-02-03',
      country: 'TW',
      status: 'Official',
      packaging: 'Jewel Case',
      formats: ['CD'],
      track_count: 1,
      cover: null,
    })
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {
        transformCallback: () => 1,
        invoke: async (command: string, payload: { command: { type: string; args?: Record<string, unknown> } }) => {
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
          const request = payload.command
          const { type, args = {} } = request
          fixture.calls.push(request)
          if (fixture.hold === type) {
            fixture.hold = null
            await new Promise<void>((resolve) => {
              fixture.pending = resolve
            })
          }
          fixture.settled.push(type)
          const error = { code: 'music_response', message: 'Fixture metadata failure', retryable: true }
          switch (type) {
            case 'get_settings': {
              const refresh = fixture.calls.filter((call) => call.type === 'get_settings').length === 2
              if (deferSettingsRefresh && refresh)
                await new Promise<void>((resolve) => {
                  fixture.resumeSettings = resolve
                })
              return {
                tmdb_url: 'https://api.themoviedb.org/3',
                musicbrainz_url:
                  deferSettingsRefresh && refresh ? 'https://music.example/ws/2' : 'https://musicbrainz.org/ws/2',
                lrclib_url: 'https://lrclib.net',
                amll_url: 'https://api.amll.dev',
                theaudiodb_url: 'https://www.theaudiodb.com/api/v1/json',
                prowlarr_url: '',
                qbittorrent_url: '',
                qbittorrent_username: '',
                library_path: '',
                path_mappings: [],
                theme: language === 'en' ? 'light' : 'dark',
                language,
                hue: 310,
                media_server_url: '',
                media_server_kind: 'jellyfin',
              }
            }
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'secret_status':
              return {}
            case 'music_explore':
            case 'music_search':
              return { artists: [], albums: [], page: 1, pages: 1, total: 0 }
            case 'music_recordings':
              if (fixture.failSearch) throw error
              return {
                recordings:
                  args.query === 'empty'
                    ? []
                    : Number(args.page) === 1
                      ? [recording(), recording(secondId)]
                      : [recording(secondId)],
                page: Number(args.page),
                pages: args.query === 'empty' ? 1 : 2,
                total: args.query === 'empty' ? 0 : 26,
              }
            case 'music_recording':
              if (fixture.failDetail) throw error
              return recording(String(args.id))
            case 'music_recording_releases':
              if (fixture.failReleases) throw error
              return {
                recording_id: args.id,
                releases: [
                  {
                    album,
                    release: release(Number(args.page) === 1 ? releaseId : '66666666-6666-4666-8666-666666666666'),
                  },
                ],
                page: Number(args.page),
                pages: 2,
                total: 26,
              }
            case 'music_album_edition':
              if (fixture.failEdition) throw error
              return {
                album,
                release_id: args.release_id,
                selected_release: release(String(args.release_id)),
                tracks: [
                  {
                    id: 'release-track-distinct',
                    recording_id: firstId,
                    title: '旅行的意义',
                    number: '1',
                    disc_number: 1,
                    position: 1,
                    artist_name: album.artist_name,
                    length_seconds: 245,
                  },
                ],
                tracks_complete: true,
                related: [],
              }
            case 'music_album_releases':
              return { album_id: args.id, releases: [release()], page: 1, pages: 1, total: 1 }
            case 'music_artist':
              return {
                artist: {
                  id: args.id,
                  name: '陈绮贞',
                  sort_name: 'Chen',
                  country: 'TW',
                  disambiguation: null,
                  image: null,
                },
                albums: [],
                albums_total: 0,
                albums_complete: true,
                related: [],
              }
            case 'music_artist_albums':
              return { artist_id: args.id, albums: [], page: 1, pages: 1, total: 0, album_type: null }
            default:
              return []
          }
        },
      },
    })
  }, options)
  await page.goto('/')
  const c = language === 'en' ? en : zhHans
  await page.locator('.app-shell').waitFor()
  if (await page.locator('.mobile-menu-button').isVisible()) {
    await page.locator('.mobile-menu-button').click()
    await page.locator('.sidebar .nav-item[data-page="music"]').click()
  } else await navigate(page, c.music)
  await page.getByRole('combobox', { name: c.musicCatalogMode, exact: true }).selectOption('recordings')
  await expect(page.getByRole('region', { name: c.musicRecordings, exact: true })).toBeVisible()
}

test('a settings refresh restarts the first pending recording search', async ({ page }) => {
  await boot(page, 'en', true)
  const panel = page.getByRole('region', { name: en.musicRecordings, exact: true })
  const search = panel.getByRole('textbox', { name: en.musicRecordingSearch, exact: true })
  await page.evaluate(() => {
    window.recordingFixture.hold = 'music_recordings'
  })
  await search.fill('first recording')
  await search.press('Enter')
  await expect.poll(() => page.evaluate(() => !!window.recordingFixture.pending)).toBe(true)
  await expect.poll(() => page.evaluate(() => !!window.recordingFixture.resumeSettings)).toBe(true)
  await page.evaluate(() => window.recordingFixture.resumeSettings?.())
  await expect(panel.locator('.recording-result')).toHaveCount(2)
  expect(
    await page.evaluate(() =>
      window.recordingFixture.calls.filter((call) => call.type === 'music_recordings').map((call) => call.args),
    ),
  ).toEqual([
    { query: 'first recording', page: 1 },
    { query: 'first recording', page: 1 },
  ])
  await page.evaluate(() => window.recordingFixture.pending?.())
})

for (const language of ['en', 'zh-Hans'] as const) {
  test(`recording catalog preserves applied paging and exact edition context in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const warnings: string[] = []
    page.on('console', (message) => {
      if (/not found|missing/i.test(message.text())) warnings.push(message.text())
    })
    await boot(page, language)
    const panel = page.getByRole('region', { name: c.musicRecordings, exact: true })
    const search = panel.getByRole('textbox', { name: c.musicRecordingSearch, exact: true })
    await search.fill('旅行 & live')
    await search.press('Enter')
    await expect(panel.locator('.recording-result')).toHaveCount(2)
    await expect(panel.locator('.recording-result').first()).toContainText('live, 2006')
    await expect(panel.locator('.recording-result').first()).toContainText('4:05')
    await page.screenshot({ path: `test-results/ui/music-recording-search-${language}.png`, animations: 'disabled' })
    await search.fill('unsaved draft')
    await panel.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(panel.locator('.recording-result')).toHaveCount(1)
    expect(
      await page.evaluate(
        () => window.recordingFixture.calls.filter((call) => call.type === 'music_recordings').at(-1)?.args,
      ),
    ).toEqual({ query: '旅行 & live', page: 2 })
    await panel.getByRole('button', { name: c.previousPage, exact: true }).click()
    await panel.locator('.recording-result').first().click()
    const detail = page.getByRole('dialog', { name: c.musicRecordingDetails, exact: true })
    await expect(detail).toBeVisible()
    await expect(detail).toContainText('TWABC0600001')
    await expect(detail).toContainText('2006-02')
    await expect(detail).toContainText('Travel is meaningful')
    await expect(detail).toContainText('folk')
    await expect(detail.getByRole('region', { name: c.musicRecordingContributors, exact: true })).toContainText(
      c.musicRecordingRole_composer,
    )
    await expect(detail.locator('.recording-facts')).toContainText('11111111-1111-4111-8111-111111111111')
    const releases = detail.getByRole('region', { name: c.musicRecordingReleases, exact: true })
    await expect(releases.locator('.recording-release')).toHaveCount(1)
    await detail.screenshot({ path: `test-results/ui/music-recording-detail-${language}.png`, animations: 'disabled' })
    await releases.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(releases.locator('.recording-release')).toContainText('66666666-6666-4666-8666-666666666666')
    await page.evaluate(() => {
      window.recordingFixture.failEdition = true
    })
    await releases.locator('.recording-release').click()
    const album = page.getByRole('dialog', { name: c.musicAlbumDetails, exact: true })
    await expect(detail).toHaveCount(0)
    await expect(album.getByRole('alert')).toBeVisible()
    await expect(album.getByRole('button', { name: c.findReleases, exact: true })).toBeDisabled()
    expect(
      await page.evaluate(() => window.recordingFixture.calls.filter((call) => call.type === 'music_album')),
    ).toEqual([])
    expect(
      await page.evaluate(
        () => window.recordingFixture.calls.filter((call) => call.type === 'music_album_edition').at(-1)?.args,
      ),
    ).toEqual({ id: '33333333-3333-4333-8333-333333333333', release_id: '66666666-6666-4666-8666-666666666666' })
    await page.evaluate(() => {
      window.recordingFixture.failEdition = false
    })
    await album.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(album.getByText('66666666-6666-4666-8666-666666666666', { exact: true })).toBeVisible()
    await expect(album.getByRole('button', { name: c.findReleases, exact: true })).toBeEnabled()
    expect(warnings).toEqual([])
  })

  test(`recording failures keep results and late replies cannot reopen details in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await boot(page, language)
    const panel = page.getByRole('region', { name: c.musicRecordings, exact: true })
    const search = panel.getByRole('textbox', { name: c.musicRecordingSearch, exact: true })
    await search.fill('recording')
    await search.press('Enter')
    await expect(panel.locator('.recording-result')).toHaveCount(2)
    await page.evaluate(() => {
      window.recordingFixture.failSearch = true
    })
    await panel.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(panel.getByRole('alert')).toBeVisible()
    await expect(panel.locator('.recording-result')).toHaveCount(2)
    await page.evaluate(() => {
      window.recordingFixture.failSearch = false
    })
    await panel.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(panel.locator('.recording-result')).toHaveCount(1)
    await panel.getByRole('button', { name: c.previousPage, exact: true }).click()
    await page.evaluate(() => {
      window.recordingFixture.failDetail = true
    })
    await panel.locator('.recording-result').first().click()
    const detail = page.getByRole('dialog', { name: c.musicRecordingDetails, exact: true })
    await expect(detail.getByRole('alert')).toBeVisible()
    await expect(detail.locator('.recording-release')).toHaveCount(1)
    await page.evaluate(() => {
      window.recordingFixture.failDetail = false
    })
    await detail.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(detail.getByRole('alert')).toHaveCount(0)
    await page.evaluate(() => {
      window.recordingFixture.failReleases = true
    })
    await detail.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(detail.getByRole('alert')).toBeVisible()
    await expect(detail.locator('.recording-release')).toContainText('44444444-4444-4444-8444-444444444444')
    await page.keyboard.press('Escape')
    await expect(detail).toHaveCount(0)
    await page.evaluate(() => {
      window.recordingFixture.failReleases = false
      window.recordingFixture.hold = 'music_recording'
    })
    await panel.locator('.recording-result').first().click()
    await expect.poll(() => page.evaluate(() => !!window.recordingFixture.pending)).toBe(true)
    await page.keyboard.press('Escape')
    await panel.locator('.recording-result').nth(1).click()
    await expect(detail.getByRole('heading', { name: 'Another recording', exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.recordingFixture.pending?.()
    })
    await expect
      .poll(() =>
        page.evaluate(() => window.recordingFixture.settled.filter((type) => type === 'music_recording').length),
      )
      .toBe(4)
    await expect(detail.getByRole('heading', { name: 'Another recording', exact: true })).toBeVisible()
    await expect(detail.locator('.recording-facts')).toContainText(c.musicUnknown)
    await detail.getByRole('button', { name: '陈绮贞 & Guest', exact: true }).click()
    await expect(page.getByRole('dialog', { name: c.musicArtistDetails, exact: true })).toBeVisible()
    await expect(
      page
        .getByRole('dialog', { name: c.musicArtistDetails, exact: true })
        .getByRole('heading', { name: '陈绮贞', exact: true }),
    ).toBeVisible()
  })

  test(`recording mode invalidates pending searches and fits narrow ${language} windows`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await page.setViewportSize({ width: 360, height: 780 })
    await boot(page, language)
    const panel = page.getByRole('region', { name: c.musicRecordings, exact: true })
    const search = panel.getByRole('textbox', { name: c.musicRecordingSearch, exact: true })
    await search.fill('first')
    await search.press('Enter')
    await expect(panel.locator('.recording-result')).toHaveCount(2)
    await page.evaluate(() => {
      window.recordingFixture.hold = 'music_recordings'
    })
    await search.fill('delayed')
    await search.press('Enter')
    await expect.poll(() => page.evaluate(() => !!window.recordingFixture.pending)).toBe(true)
    await page.getByRole('combobox', { name: c.musicCatalogMode, exact: true }).selectOption('albums')
    await page.evaluate(() => {
      window.recordingFixture.pending?.()
    })
    await expect
      .poll(() =>
        page.evaluate(() => window.recordingFixture.settled.filter((type) => type === 'music_recordings').length),
      )
      .toBe(2)
    await page.getByRole('combobox', { name: c.musicCatalogMode, exact: true }).selectOption('recordings')
    await expect(
      panel.getByRole('heading', { name: c.musicResults.replace('{query}', 'first'), exact: true }),
    ).toBeVisible()
    await panel.locator('.recording-result').first().click()
    const detail = page.getByRole('dialog', { name: c.musicRecordingDetails, exact: true })
    await expect(detail.locator('.recording-release')).toHaveCount(1)
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(360)
    const bounds = await detail.boundingBox()
    expect(bounds).not.toBeNull()
    if (!bounds) throw new Error('Missing recording dialog bounds')
    expect(bounds.x).toBeGreaterThanOrEqual(0)
    expect(bounds.x + bounds.width).toBeLessThanOrEqual(360)
    await page.screenshot({ path: `test-results/ui/music-recordings-${language}-360.png`, animations: 'disabled' })
    await detail.getByRole('button', { name: c.close, exact: true }).click()
    await expect(panel.locator('.recording-result').first()).toBeFocused()
    await search.fill('empty')
    await search.press('Enter')
    await expect(panel.getByRole('heading', { name: c.musicRecordingEmpty, exact: true })).toBeVisible()
  })
}
