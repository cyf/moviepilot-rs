import { expect, type Page, test } from '@playwright/test'
import type { MusicArtistSubscriptionRequest, MusicSubscription } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate } from './navigate'

type FixtureCall = {
  type: string
  args: {
    id: string
    query: string
    page: number
    release_id: string
    album_type: string | null
    album_id?: string
    target_id?: string
    request?: MusicArtistSubscriptionRequest
  }
}
declare global {
  interface Window {
    musicFixture: {
      calls: FixtureCall[]
      failSearch: boolean
      failAlbum: boolean
      failArtist: boolean
      failEdition: boolean
      failEditions: boolean
      failCatalog: boolean
      failBatch: boolean
      batchFailures: string[]
      subscriptions: MusicSubscription[]
      hold: Record<string, boolean>
      pending: Record<string, () => void>
      settled: string[]
      engineEvent: ((event: { payload: { generation: 1; topic: string } }) => void) | null
    }
  }
}

async function installMusicFixture(page: Page, language: 'en' | 'zh-Hans') {
  await page.addInitScript((language) => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const fixture = {
      calls: [] as FixtureCall[],
      failSearch: false,
      failAlbum: false,
      failArtist: false,
      failEdition: false,
      failEditions: false,
      failCatalog: false,
      failBatch: false,
      batchFailures: [] as string[],
      subscriptions: [] as MusicSubscription[],
      hold: {} as Record<string, boolean>,
      pending: {} as Record<string, () => void>,
      settled: [] as string[],
      engineEvent: null as ((event: { payload: { generation: 1; topic: string } }) => void) | null,
    }
    window.musicFixture = fixture
    const artist = (id = 'artist-1', name = '陈绮贞 Cheer Chen') => ({
      id,
      name,
      sort_name: name,
      country: 'TW',
      disambiguation: 'Singer-songwriter',
      image: null,
    })
    const album = (id = 'album-1', title = '华丽的冒险') => ({
      id,
      title,
      artist_id: 'artist-1',
      artist_name: '陈绮贞 Cheer Chen',
      release_date: '2005-09-23',
      release_type: 'Album',
      track_count: 2,
      cover: null,
    })
    const release = (id = 'release-1') => ({
      id,
      title: '华丽的冒险',
      date: id === 'release-1' ? '2005-09-23' : '2006-01-01',
      country: id === 'release-1' ? 'TW' : 'JP',
      status: 'Official',
      packaging: 'Jewel Case',
      formats: [id === 'release-3' ? 'Digital Media' : 'CD'],
      track_count: id === 'release-1' ? 2 : 3,
      cover: null,
    })
    const tracks = (releaseId: string) =>
      releaseId === 'release-1'
        ? [
            {
              id: 'track-1',
              recording_id: 'recording-1',
              title: '旅行的意义',
              number: '1',
              disc_number: 1,
              position: 1,
              artist_name: '陈绮贞 Cheer Chen',
              length_seconds: 245,
            },
            {
              id: 'track-2',
              recording_id: null,
              title: '太多',
              number: '2',
              disc_number: 1,
              position: 2,
              artist_name: '陈绮贞 Cheer Chen',
              length_seconds: null,
            },
          ]
        : [
            {
              id: `${releaseId}-track-1`,
              recording_id: 'recording-1',
              title: '旅行的意义（新版）',
              number: '1',
              disc_number: 1,
              position: 1,
              artist_name: '陈绮贞 Cheer Chen',
              length_seconds: 250,
            },
            {
              id: `${releaseId}-track-2`,
              recording_id: 'recording-2',
              title: '合唱曲',
              number: '2',
              disc_number: 1,
              position: 2,
              artist_name: 'Guest Vocalist',
              length_seconds: 180,
            },
            {
              id: `${releaseId}-track-3`,
              recording_id: 'recording-3',
              title: '第二碟曲目',
              number: '1',
              disc_number: 2,
              position: 1,
              artist_name: 'Instrumental Ensemble',
              length_seconds: 125,
            },
          ]
    const waitFor = async (key: string) => {
      if (fixture.hold[key])
        await new Promise<void>((resolve) => {
          fixture.pending[key] = resolve
        })
      fixture.settled.push(key)
    }
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {
        transformCallback: (callback: (event: { payload: { generation: 1; topic: string } }) => void) => {
          fixture.engineEvent = callback
          return 1
        },
        invoke: async (command: string, payload: { command: FixtureCall }) => {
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
          const request = JSON.parse(JSON.stringify(payload.command)) as FixtureCall
          fixture.calls.push(request)
          const { type, args } = request
          switch (type) {
            case 'get_settings':
              return {
                tmdb_url: '',
                prowlarr_url: '',
                qbittorrent_url: '',
                qbittorrent_username: '',
                library_path: '',
                path_mappings: [],
                language,
                theme: language === 'en' ? 'light' : 'dark',
                hue: language === 'en' ? 30 : 280,
                media_server_url: '',
                media_server_kind: 'jellyfin',
              }
            case 'secret_status':
              return {}
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'music_explore':
              return {
                artists: [artist()],
                albums: [album()],
                recordings: [],
                items: [],
                page: args.page,
                pages: 1,
                total: null,
              }
            case 'music_search': {
              if (fixture.failSearch) throw { code: 'music_response', message: 'Private provider response' }
              if (args.page === 2) {
                // Real desktop job events must not reset metadata pagination
                // while a newer page is still loading.
                fixture.engineEvent?.({ payload: { generation: 1, topic: 'jobs' } })
                await new Promise((resolve) => setTimeout(resolve, 400))
              }
              const pageAlbum = album(args.page === 1 ? 'album-1' : 'album-2', args.page === 1 ? '华丽的冒险' : '太阳')
              return {
                artists: [
                  { ...artist(), source: 'musicbrainz' },
                  {
                    ...artist('111239', 'Coldplay'),
                    source: 'theaudiodb',
                    country: 'United Kingdom',
                    disambiguation: null,
                  },
                ],
                albums: [
                  { ...pageAlbum, source: 'musicbrainz' },
                  {
                    ...album('2109619', 'Parachutes'),
                    source: 'theaudiodb',
                    artist_id: '111239',
                    artist_name: 'Coldplay',
                    release_date: '2000',
                    track_count: null,
                  },
                  {
                    ...album('1401853', '范特西'),
                    source: 'doubanmusic',
                    artist_id: null,
                    artist_name: '周杰伦',
                    release_date: '2001',
                    track_count: null,
                  },
                ],
                page: args.page,
                pages: 2,
                total: 21,
              }
            }
            case 'music_album':
              if (fixture.failAlbum) throw { code: 'timeout', message: 'Private endpoint' }
              await waitFor(`album:${args.id}`)
              return {
                album: album(args.id),
                release_id: 'release-1',
                selected_release: release(),
                tracks_complete: false,
                tracks: tracks('release-1'),
                related: [album('album-related', '太阳')],
              }
            case 'music_album_edition':
              if (fixture.failEdition) throw { code: 'timeout', message: 'Private endpoint' }
              await waitFor(`edition:${args.release_id}`)
              return {
                album: album(args.id),
                release_id: args.release_id,
                selected_release: release(args.release_id),
                tracks_complete: true,
                tracks: tracks(args.release_id),
                related: [album('album-related', '太阳')],
              }
            case 'music_album_releases':
              if (fixture.failEditions) throw { code: 'music_response', message: 'Private provider response' }
              await waitFor(`editions:${args.id}:${args.page}`)
              return {
                album_id: args.id,
                releases: args.page === 1 ? [release(), release('release-2')] : [release('release-3')],
                page: args.page,
                pages: 2,
                total: 26,
              }
            case 'music_artist':
              if (fixture.failArtist) throw { code: 'timeout', message: 'Private endpoint' }
              await waitFor(`artist:${args.id}`)
              return {
                artist: artist(args.id, args.id === 'artist-related' ? '卢广仲 Crowd Lu' : '陈绮贞 Cheer Chen'),
                albums: [album()],
                albums_total: 120,
                albums_complete: false,
                related: [artist('artist-related', '卢广仲 Crowd Lu')],
              }
            case 'music_artist_albums':
              if (fixture.failCatalog) throw { code: 'music_response', message: 'Private provider response' }
              await waitFor(`catalog:${args.id}:${args.album_type ?? 'all'}:${args.page}`)
              return {
                artist_id: args.id,
                albums: [
                  args.album_type === 'single'
                    ? album('single-1', '单曲作品')
                    : args.id === 'artist-related'
                      ? album('related-album', '另一位音乐人的专辑')
                      : args.page === 2
                        ? album('catalog-page-2', '第二页专辑')
                        : album(),
                ],
                page: args.page,
                pages: args.album_type === 'single' ? 1 : 2,
                total: args.album_type === 'single' ? 1 : 26,
                album_type: args.album_type,
              }
            case 'save_music_artist_subscriptions': {
              await waitFor('artist-batch')
              if (fixture.failBatch) throw { code: 'timeout', message: 'Private provider endpoint' }
              const batch = args.request
              if (!batch) throw new Error('Artist batch request is missing')
              const created: MusicSubscription[] = []
              const existing: MusicSubscription[] = []
              const failures: { album_id: string; error_code: string }[] = []
              for (const albumId of batch.album_ids) {
                const previous = fixture.subscriptions.find((item) => item.target.album.id === albumId)
                if (previous) existing.push(previous)
                else if (fixture.batchFailures.includes(albumId))
                  failures.push({ album_id: albumId, error_code: 'timeout' })
                else {
                  const selectedAlbum = album(albumId, albumId === 'catalog-page-2' ? '第二页专辑' : '华丽的冒险')
                  const subscription: MusicSubscription = {
                    id: `artist-subscription-${albumId}`,
                    revision: `artist-subscription-${albumId}-revision`,
                    target: {
                      id: `target-${albumId}`,
                      album: selectedAlbum,
                      release: release(),
                      tracks: tracks('release-1'),
                      tracks_complete: true,
                      created_at: '2026-10-29T04:00:00Z',
                    },
                    config: batch.config,
                    created_at: '2026-10-29T04:00:00Z',
                    last_run: null,
                    last_error: null,
                  }
                  fixture.subscriptions.push(subscription)
                  created.push(subscription)
                }
              }
              return { artist: artist(batch.artist_id), created, existing, failures }
            }
            case 'music_subscriptions':
              return fixture.subscriptions
            case 'music_subscription_runs':
            case 'music_subscription_history':
              return { items: [], page: 1, pages: 1, total: 0 }
            case 'search_resources':
              return { releases: [], failures: [], truncated: [], searched: 0 }
            case 'music_acquisition_target':
              return {
                id: 'target-resource',
                album: album(args.album_id),
                release: release(args.release_id),
                tracks: tracks(args.release_id),
                tracks_complete: false,
                created_at: '2026-10-26T04:00:00Z',
              }
            case 'music_acquisitions':
              return { items: [], page: 1, pages: 1, total: 0 }
            case 'music_album_coverage':
              return {
                target_id: args.target_id,
                album_id: 'album-1',
                release_id: 'release-1',
                checked_at: '2026-10-26T04:00:00Z',
                expected_tracks: 2,
                present_tracks: 0,
                missing_tracks: 2,
                catalog_complete: false,
                complete: false,
                tracks: [],
                warnings: ['catalog_incomplete'],
              }
            default:
              return []
          }
        },
      },
    })
  }, language)
}

const editionName = (c: Record<keyof typeof en, string>, id: string) =>
  c.musicSelectEdition.replace(
    '{name}',
    [
      '华丽的冒险',
      id === 'release-1' ? '2005-09-23' : '2006-01-01',
      id === 'release-1' ? 'TW' : 'JP',
      id === 'release-3' ? 'Digital Media' : 'CD',
      id,
    ].join(' · '),
  )

async function lastArgs(page: Page, command: string) {
  return page.evaluate(
    (command) => window.musicFixture.calls.filter((call) => call.type === command).at(-1)?.args,
    command,
  )
}
async function hold(page: Page, key: string) {
  await page.evaluate((key) => {
    window.musicFixture.hold[key] = true
  }, key)
}
async function pending(page: Page, key: string) {
  await page.waitForFunction((key) => Boolean(window.musicFixture.pending[key]), key)
}
async function resolvePending(page: Page, key: string) {
  await page.evaluate((key) => {
    const fixture = window.musicFixture
    delete fixture.hold[key]
    fixture.pending[key]()
    delete fixture.pending[key]
  }, key)
  // Let the resolved invoke promise and React render publish before checking that
  // an older response could not overwrite the current detail or catalog.
  await page.evaluate(
    () => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))),
  )
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`artist subscriptions retain cross-page selection and partial outcomes in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await installMusicFixture(page, language)
    await page.goto('/')
    await navigate(page, c.music)
    const panel = page.getByRole('region', { name: c.music, exact: true })
    await panel
      .getByRole('button', { name: /陈绮贞 Cheer Chen/ })
      .first()
      .click()
    const dialog = page.getByRole('dialog', { name: c.musicArtistDetails, exact: true })
    const catalog = dialog.getByRole('region', { name: c.musicArtistCatalog, exact: true })
    await catalog
      .getByRole('checkbox', { name: c.musicArtistSelectAlbum.replace('{title}', '华丽的冒险'), exact: true })
      .check()
    await catalog.getByRole('button', { name: c.nextPage, exact: true }).click()
    await catalog
      .getByRole('checkbox', { name: c.musicArtistSelectAlbum.replace('{title}', '第二页专辑'), exact: true })
      .check()
    await expect(catalog.getByText(c.musicArtistSelected.replace('{count}', '2'), { exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.musicFixture.batchFailures = ['catalog-page-2']
    })
    await hold(page, 'artist-batch')
    const submit = catalog.getByRole('button', { name: c.musicArtistSubscribeSelected, exact: true })
    await submit.click()
    await pending(page, 'artist-batch')
    await expect(submit).toBeDisabled()
    await expect(catalog.getByRole('combobox')).toBeDisabled()
    await resolvePending(page, 'artist-batch')
    const results = dialog.getByRole('region', { name: c.musicArtistBatchResults, exact: true })
    await expect(results.getByRole('listitem')).toHaveCount(2)
    await expect(results).toContainText(c.musicArtistBatchCreated)
    await expect(results).toContainText(c.errorTimeout)
    const request = (await lastArgs(page, 'save_music_artist_subscriptions'))?.request
    expect(request?.album_ids).toEqual(['album-1', 'catalog-page-2'])
    expect(request?.config.enabled).toBe(false)
    expect(request?.config.server_policy).toBe('album')
    await page.evaluate(() => {
      window.musicFixture.batchFailures = []
    })
    await submit.click()
    await expect(results).toContainText(c.musicArtistBatchExisting)
    await expect(results.getByRole('status')).toHaveText(
      c.musicArtistBatchSummary.replace('{created}', '1').replace('{existing}', '1').replace('{failed}', '0'),
    )
    expect(await page.evaluate(() => window.musicFixture.subscriptions.length)).toBe(2)
    await dialog.screenshot({ path: `test-results/ui/music-artist-batch-${language}.png`, animations: 'disabled' })
    await results.getByRole('button', { name: c.musicArtistBatchOpen, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    await expect(panel.getByRole('tab', { name: c.musicSubscriptions, exact: true })).toHaveAttribute(
      'aria-selected',
      'true',
    )
    await expect(panel.locator('.music-subscription-card')).toHaveCount(2)
    expect(errors).toEqual([])
  })

  test(`artist subscription failures retain selection and stale responses preserve newer dialogs in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await installMusicFixture(page, language)
    await page.goto('/')
    await navigate(page, c.music)
    const panel = page.getByRole('region', { name: c.music, exact: true })
    await panel
      .getByRole('button', { name: /陈绮贞 Cheer Chen/ })
      .first()
      .click()
    const dialog = page.getByRole('dialog', { name: c.musicArtistDetails, exact: true })
    const catalog = dialog.getByRole('region', { name: c.musicArtistCatalog, exact: true })
    const selection = catalog.getByRole('checkbox', {
      name: c.musicArtistSelectAlbum.replace('{title}', '华丽的冒险'),
      exact: true,
    })
    await selection.check()
    await page.evaluate(() => {
      window.musicFixture.failBatch = true
    })
    await catalog.getByRole('button', { name: c.musicArtistSubscribeSelected, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(selection).toBeChecked()
    await page.evaluate(() => {
      window.musicFixture.failBatch = false
    })
    await hold(page, 'artist-batch')
    await catalog.getByRole('button', { name: c.musicArtistSubscribeSelected, exact: true }).click()
    await pending(page, 'artist-batch')
    await dialog.getByRole('button', { name: /卢广仲 Crowd Lu/ }).click()
    await expect(dialog.getByRole('heading', { name: '卢广仲 Crowd Lu', exact: true })).toBeVisible()
    await resolvePending(page, 'artist-batch')
    await expect(dialog.getByRole('region', { name: c.musicArtistBatchResults, exact: true })).toHaveCount(0)
    await expect(dialog.getByRole('heading', { name: '卢广仲 Crowd Lu', exact: true })).toBeVisible()
    await expect(catalog.getByRole('checkbox')).not.toBeChecked()
  })

  test(`music discovery, artists, tracks and resource search in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await installMusicFixture(page, language)
    await page.goto('/')
    await navigate(page, c.music)
    const panel = page.getByRole('region', { name: c.music, exact: true })
    await expect(panel.getByRole('heading', { name: c.musicExplore, exact: true })).toBeVisible()
    await expect(panel.getByRole('button', { name: /陈绮贞 Cheer Chen/ }).first()).toBeVisible()
    const source = panel.getByRole('combobox', { name: c.musicExploreMode, exact: true })
    const range = panel.getByRole('combobox', { name: c.musicExploreRange, exact: true })
    const cover = panel.getByRole('checkbox', { name: c.musicExploreWithCover, exact: true })
    await expect(range.locator('option:checked')).toHaveText(c.musicExploreRange_this_month)
    await range.selectOption('quarter')
    await cover.check()
    await expect
      .poll(() => lastArgs(page, 'music_explore'))
      .toMatchObject({
        range_name: 'quarter',
        with_cover: true,
        page: 1,
      })
    await source.selectOption('fresh')
    const days = panel.getByRole('spinbutton', { name: c.musicExploreDays, exact: true })
    await days.fill('30')
    await days.press('Enter')
    await expect.poll(() => lastArgs(page, 'music_explore')).toMatchObject({ mode: 'fresh', days: 30 })
    await source.selectOption('chart')
    await range.selectOption('this_month')
    await cover.uncheck()
    await panel.getByRole('textbox', { name: c.musicSearch, exact: true }).fill('陈绮贞')
    await panel.getByRole('button', { name: c.searchAction, exact: true }).click()
    await expect(
      panel.getByRole('heading', { name: c.musicResults.replace('{query}', '陈绮贞'), exact: true }),
    ).toBeVisible()
    await panel.getByRole('textbox', { name: c.musicSearch, exact: true }).fill('unapplied draft')
    await panel.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(panel.getByRole('heading', { name: '太阳', exact: true })).toBeVisible()
    await expect(panel.locator('.music-source-badge', { hasText: c.musicSource_musicbrainz }).first()).toBeVisible()
    await expect(panel.locator('.music-source-badge', { hasText: c.musicSource_theaudiodb }).first()).toBeVisible()
    await expect(panel.locator('.music-source-badge', { hasText: c.musicSource_doubanmusic }).first()).toBeVisible()
    await expect(panel.getByRole('heading', { name: 'Parachutes', exact: true })).toBeVisible()
    await expect(panel.getByRole('heading', { name: '范特西', exact: true })).toBeVisible()
    expect(
      await page.evaluate(() => window.musicFixture.calls.filter((call) => call.type === 'music_search').at(-1)?.args),
    ).toEqual({ query: '陈绮贞', page: 2 })
    await page.screenshot({ path: `test-results/ui/music-browse-${language}.png`, animations: 'disabled' })
    await panel.getByRole('button', { name: c.musicExplore, exact: true }).click()
    await page.screenshot({ path: `test-results/ui/music-explore-${language}.png`, animations: 'disabled' })
    await panel.getByRole('button', { name: c.musicOpenAlbum.replace('{name}', '华丽的冒险'), exact: true }).click()
    const albumDialog = page.getByRole('dialog', { name: c.musicAlbumDetails, exact: true })
    await expect(albumDialog.getByRole('list', { name: c.musicTrackList, exact: true })).toBeVisible()
    await expect(albumDialog.getByText('旅行的意义', { exact: true })).toBeVisible()
    await expect(albumDialog.getByText('4:05', { exact: true })).toBeVisible()
    await expect(albumDialog.getByText('太多', { exact: true })).toBeVisible()
    await expect(albumDialog.getByText(c.musicPartialTracks, { exact: true })).toBeVisible()
    await albumDialog.screenshot({ path: `test-results/ui/music-album-${language}.png`, animations: 'disabled' })
    await albumDialog.getByRole('button', { name: '陈绮贞 Cheer Chen', exact: true }).click()
    const artistDialog = page.getByRole('dialog', { name: c.musicArtistDetails, exact: true })
    await expect(artistDialog.getByRole('heading', { name: '陈绮贞 Cheer Chen', exact: true })).toBeVisible()
    await expect(artistDialog.getByRole('region', { name: c.musicArtistCatalog, exact: true })).toBeVisible()
    await expect(artistDialog.getByRole('button', { name: /卢广仲 Crowd Lu/ })).toBeVisible()
    await artistDialog.getByRole('button', { name: /华丽的冒险/ }).click()
    await albumDialog.getByRole('button', { name: c.findReleases, exact: true }).click()
    const acquisition = page.getByRole('dialog', { name: c.musicAcquisition, exact: true })
    await expect(acquisition.getByRole('region', { name: c.musicAcquisitionTarget, exact: true })).toBeVisible()
    expect(
      await page.evaluate(
        () => window.musicFixture.calls.filter((call) => call.type === 'music_acquisition_target').at(-1)?.args,
      ),
    ).toEqual({ album_id: 'album-1', release_id: 'release-1' })
    expect(
      await page.evaluate(() => window.musicFixture.calls.filter((call) => call.type === 'search_resources')),
    ).toHaveLength(0)
    await page.keyboard.press('Escape')
    await expect(albumDialog.getByText('release-1', { exact: true }).first()).toBeVisible()
    await page.keyboard.press('Escape')
    await navigate(page, c.music)
    await page.evaluate(() => {
      window.musicFixture.failSearch = true
    })
    await panel.getByRole('textbox', { name: c.musicSearch, exact: true }).fill('failure')
    await panel.getByRole('button', { name: c.searchAction, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(`${c.errorMusicResponse}${c.browseRetry}`)
    await expect(panel.getByRole('heading', { name: '华丽的冒险', exact: true })).toBeVisible()
    await panel.getByRole('textbox', { name: c.musicSearch, exact: true }).fill('newer draft')
    await page.evaluate(() => {
      window.musicFixture.failSearch = false
    })
    await panel.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveCount(0)
    expect(
      await page.evaluate(
        () => window.musicFixture.calls.filter((call) => call.type === 'music_search').at(-1)?.args.query,
      ),
    ).toBe('failure')
    await page.evaluate(() => {
      window.musicFixture.failAlbum = true
    })
    await panel.getByRole('button', { name: c.musicOpenAlbum.replace('{name}', '华丽的冒险'), exact: true }).click()
    await expect(albumDialog.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(albumDialog.getByRole('heading', { name: '华丽的冒险', exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.musicFixture.failAlbum = false
    })
    await albumDialog.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(albumDialog.getByRole('list', { name: c.musicTrackList, exact: true })).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(albumDialog).not.toBeVisible()
    expect(errors).toEqual([])
  })

  test(`music exact editions, disc credits and paged artist catalog in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installMusicFixture(page, language)
    await page.goto('/')
    await navigate(page, c.music)
    const panel = page.getByRole('region', { name: c.music, exact: true })
    await panel.getByRole('button', { name: c.musicOpenAlbum.replace('{name}', '华丽的冒险'), exact: true }).click()
    const albumDialog = page.getByRole('dialog', { name: c.musicAlbumDetails, exact: true })
    const editions = albumDialog.getByRole('region', { name: c.musicEditions, exact: true })
    await expect(editions.getByRole('button', { name: editionName(c, 'release-1'), exact: true })).toHaveAttribute(
      'aria-pressed',
      'true',
    )
    await expect(editions.getByText('Jewel Case', { exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.musicFixture.failEditions = true
    })
    await editions.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(editions.getByRole('alert')).toContainText(c.errorMusicResponse)
    await expect(editions.getByRole('button', { name: editionName(c, 'release-1'), exact: true })).toBeVisible()
    await expect(albumDialog.getByText('旅行的意义', { exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.musicFixture.failEditions = false
    })
    await editions.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(editions.getByRole('button', { name: editionName(c, 'release-3'), exact: true })).toBeVisible()
    expect(await lastArgs(page, 'music_album_releases')).toEqual({ id: 'album-1', page: 2 })
    await editions.getByRole('button', { name: c.previousPage, exact: true }).click()
    await page.evaluate(() => {
      window.musicFixture.failEdition = true
    })
    await editions.getByRole('button', { name: editionName(c, 'release-2'), exact: true }).click()
    await expect(albumDialog.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(albumDialog.getByText('旅行的意义', { exact: true })).toBeVisible()
    await expect(editions.getByRole('button', { name: editionName(c, 'release-1'), exact: true })).toHaveAttribute(
      'aria-pressed',
      'true',
    )
    await page.evaluate(() => {
      window.musicFixture.failEdition = false
    })
    await albumDialog.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(editions.getByRole('button', { name: editionName(c, 'release-2'), exact: true })).toHaveAttribute(
      'aria-pressed',
      'true',
    )
    expect(await lastArgs(page, 'music_album_edition')).toEqual({ id: 'album-1', release_id: 'release-2' })
    const firstDisc = albumDialog.getByRole('list', { name: c.musicDiscTracks.replace('{number}', '1'), exact: true })
    const secondDisc = albumDialog.getByRole('list', { name: c.musicDiscTracks.replace('{number}', '2'), exact: true })
    await expect(firstDisc.getByRole('listitem')).toHaveCount(2)
    await expect(firstDisc.getByText('Guest Vocalist', { exact: true })).toBeVisible()
    await expect(secondDisc.getByRole('listitem')).toHaveCount(1)
    await expect(secondDisc.getByText('第二碟曲目', { exact: true })).toBeVisible()
    await expect(secondDisc.getByText('Instrumental Ensemble', { exact: true })).toBeVisible()
    await expect(albumDialog.getByText(c.musicPartialTracks, { exact: true })).toHaveCount(0)
    await albumDialog.screenshot({ path: `test-results/ui/music-editions-${language}.png`, animations: 'disabled' })
    await albumDialog.getByRole('button', { name: '陈绮贞 Cheer Chen', exact: true }).click()
    const artistDialog = page.getByRole('dialog', { name: c.musicArtistDetails, exact: true })
    const catalog = artistDialog.getByRole('region', { name: c.musicArtistCatalog, exact: true })
    const filter = catalog.getByRole('combobox', { name: c.musicAlbumType, exact: true })
    await expect(catalog.getByRole('button', { name: /华丽的冒险/ })).toBeVisible()
    expect(await lastArgs(page, 'music_artist_albums')).toEqual({ id: 'artist-1', page: 1, album_type: null })
    await filter.selectOption('album')
    await expect(filter).toHaveValue('album')
    await expect(catalog).toHaveAttribute('aria-busy', 'false')
    await catalog.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(catalog.getByRole('button', { name: /第二页专辑/ })).toBeVisible()
    expect(await lastArgs(page, 'music_artist_albums')).toEqual({ id: 'artist-1', page: 2, album_type: 'album' })
    await page.evaluate(() => {
      window.musicFixture.failCatalog = true
    })
    await filter.selectOption('single')
    await expect(catalog.getByRole('alert')).toContainText(c.errorMusicResponse)
    await expect(catalog.getByRole('button', { name: /第二页专辑/ })).toBeVisible()
    await page.evaluate(() => {
      window.musicFixture.failCatalog = false
    })
    await catalog.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(catalog.getByRole('button', { name: /单曲作品/ })).toBeVisible()
    expect(await lastArgs(page, 'music_artist_albums')).toEqual({ id: 'artist-1', page: 1, album_type: 'single' })
    await expect(catalog.getByRole('navigation')).toHaveCount(0)
    await artistDialog.screenshot({
      path: `test-results/ui/music-artist-catalog-${language}.png`,
      animations: 'disabled',
    })
    await filter.selectOption('all')
    await catalog.getByRole('button', { name: /华丽的冒险/ }).click()
    await expect(albumDialog.getByText('旅行的意义', { exact: true })).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(albumDialog).not.toBeVisible()
  })

  test(`music metadata retry retains catalog and keyboard detail navigation in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installMusicFixture(page, language)
    await page.goto('/')
    await navigate(page, c.music)
    const panel = page.getByRole('region', { name: c.music, exact: true })
    await panel.getByRole('button', { name: c.musicOpenAlbum.replace('{name}', '华丽的冒险'), exact: true }).click()
    const albumDialog = page.getByRole('dialog', { name: c.musicAlbumDetails, exact: true })
    await expect(albumDialog.getByText('旅行的意义', { exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.musicFixture.failArtist = true
    })
    const albumArtist = albumDialog.getByRole('button', { name: '陈绮贞 Cheer Chen', exact: true })
    await albumArtist.focus()
    await page.keyboard.press('Enter')
    const artistDialog = page.getByRole('dialog', { name: c.musicArtistDetails, exact: true })
    await expect(artistDialog.getByRole('heading', { name: '陈绮贞 Cheer Chen', exact: true })).toBeFocused()
    await expect(artistDialog.getByRole('alert')).toContainText(c.errorTimeout)
    const catalog = artistDialog.getByRole('region', { name: c.musicArtistCatalog, exact: true })
    const filter = catalog.getByRole('combobox', { name: c.musicAlbumType, exact: true })
    await expect(catalog.getByRole('button', { name: /华丽的冒险/ })).toBeVisible()
    await filter.selectOption('album')
    await expect(catalog).toHaveAttribute('aria-busy', 'false')
    await catalog.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(catalog.getByRole('button', { name: /第二页专辑/ })).toBeVisible()
    const catalogRequests = await page.evaluate(
      () => window.musicFixture.calls.filter((call) => call.type === 'music_artist_albums').length,
    )
    await page.evaluate(() => {
      window.musicFixture.failArtist = false
    })
    await hold(page, 'artist:artist-1')
    await artistDialog.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await pending(page, 'artist:artist-1')
    await expect(filter).toHaveValue('album')
    await expect(catalog.getByRole('button', { name: /第二页专辑/ })).toBeVisible()
    await resolvePending(page, 'artist:artist-1')
    await expect(artistDialog.getByRole('alert')).toHaveCount(0)
    await expect(filter).toHaveValue('album')
    await expect(catalog.getByRole('navigation')).toContainText(
      c.browsePage.replace('{page}', '2').replace('{pages}', '2'),
    )
    expect(
      await page.evaluate(() => window.musicFixture.calls.filter((call) => call.type === 'music_artist_albums').length),
    ).toBe(catalogRequests)
    const catalogAlbum = catalog.getByRole('button', { name: /第二页专辑/ })
    await catalogAlbum.focus()
    await page.keyboard.press('Enter')
    await expect(albumDialog.getByRole('heading', { name: '华丽的冒险', exact: true })).toBeFocused()
    await expect(albumDialog.getByText('旅行的意义', { exact: true })).toBeVisible()
    const edition = albumDialog.getByRole('button', { name: editionName(c, 'release-2'), exact: true })
    await edition.focus()
    await page.keyboard.press('Enter')
    await expect(edition).toHaveAttribute('aria-pressed', 'true')
    await expect(edition).toBeFocused()
    await expect(albumDialog.getByText('第二碟曲目', { exact: true })).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(albumDialog).not.toBeVisible()
  })

  test(`music ignores stale editions and artist catalog pages in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => {
      errors.push(error.message)
    })
    await installMusicFixture(page, language)
    await page.goto('/')
    await navigate(page, c.music)
    const panel = page.getByRole('region', { name: c.music, exact: true })
    await hold(page, 'album:album-1')
    await panel.getByRole('button', { name: c.musicOpenAlbum.replace('{name}', '华丽的冒险'), exact: true }).click()
    await pending(page, 'album:album-1')
    const albumDialog = page.getByRole('dialog', { name: c.musicAlbumDetails, exact: true })
    const editions = albumDialog.getByRole('region', { name: c.musicEditions, exact: true })
    await editions.getByRole('button', { name: editionName(c, 'release-2'), exact: true }).click()
    await expect(albumDialog.getByText('第二碟曲目', { exact: true })).toBeVisible()
    await resolvePending(page, 'album:album-1')
    await expect(editions.getByRole('button', { name: editionName(c, 'release-2'), exact: true })).toHaveAttribute(
      'aria-pressed',
      'true',
    )
    await expect(albumDialog.getByText('第二碟曲目', { exact: true })).toBeVisible()
    await hold(page, 'edition:release-2')
    await editions.getByRole('button', { name: editionName(c, 'release-2'), exact: true }).click()
    await pending(page, 'edition:release-2')
    await editions.getByRole('button', { name: editionName(c, 'release-1'), exact: true }).click()
    await expect(albumDialog.getByText('旅行的意义', { exact: true })).toBeVisible()
    await resolvePending(page, 'edition:release-2')
    await expect(albumDialog.getByText('第二碟曲目', { exact: true })).toHaveCount(0)
    await expect(editions.getByRole('button', { name: editionName(c, 'release-1'), exact: true })).toHaveAttribute(
      'aria-pressed',
      'true',
    )
    await hold(page, 'editions:album-1:2')
    await editions.getByRole('button', { name: c.nextPage, exact: true }).click()
    await pending(page, 'editions:album-1:2')
    await page.keyboard.press('Escape')
    await panel.getByRole('button', { name: c.musicOpenAlbum.replace('{name}', '华丽的冒险'), exact: true }).click()
    await expect(editions.getByRole('button', { name: editionName(c, 'release-1'), exact: true })).toBeVisible()
    await resolvePending(page, 'editions:album-1:2')
    await expect(editions.getByRole('button', { name: editionName(c, 'release-3'), exact: true })).toHaveCount(0)
    await hold(page, 'edition:release-2')
    await editions.getByRole('button', { name: editionName(c, 'release-2'), exact: true }).click()
    await pending(page, 'edition:release-2')
    await albumDialog.getByRole('button', { name: '陈绮贞 Cheer Chen', exact: true }).click()
    const artistDialog = page.getByRole('dialog', { name: c.musicArtistDetails, exact: true })
    const catalog = artistDialog.getByRole('region', { name: c.musicArtistCatalog, exact: true })
    const filter = catalog.getByRole('combobox', { name: c.musicAlbumType, exact: true })
    await expect(catalog.getByRole('button', { name: /华丽的冒险/ })).toBeVisible()
    await resolvePending(page, 'edition:release-2')
    await expect(artistDialog).toBeVisible()
    await expect(albumDialog).toHaveCount(0)
    await hold(page, 'catalog:artist-1:single:1')
    await filter.selectOption('single')
    await pending(page, 'catalog:artist-1:single:1')
    await filter.selectOption('album')
    await expect(catalog).toHaveAttribute('aria-busy', 'false')
    await resolvePending(page, 'catalog:artist-1:single:1')
    await expect(filter).toHaveValue('album')
    await expect(catalog.getByRole('button', { name: /华丽的冒险/ })).toBeVisible()
    await expect(catalog.getByRole('button', { name: /单曲作品/ })).toHaveCount(0)
    await hold(page, 'catalog:artist-1:album:2')
    await catalog.getByRole('button', { name: c.nextPage, exact: true }).click()
    await pending(page, 'catalog:artist-1:album:2')
    await artistDialog.getByRole('button', { name: /卢广仲 Crowd Lu/ }).click()
    await expect(artistDialog.getByRole('heading', { name: '卢广仲 Crowd Lu', exact: true })).toBeVisible()
    await expect(catalog.getByRole('button', { name: /另一位音乐人的专辑/ })).toBeVisible()
    await resolvePending(page, 'catalog:artist-1:album:2')
    await expect(catalog.getByRole('button', { name: /第二页专辑/ })).toHaveCount(0)
    await expect(filter).toHaveValue('all')
    await page.keyboard.press('Escape')
    expect(errors).toEqual([])
  })
}
