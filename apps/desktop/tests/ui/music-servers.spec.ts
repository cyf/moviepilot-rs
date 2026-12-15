import { expect, type Page, test } from '@playwright/test'
import type {
  MusicAcquisitionTarget,
  MusicServerPresence,
  MusicSubscription,
  MusicSubscriptionRequest,
  ServerMedia,
} from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate, resolvedToken } from './navigate'

type Call = { type: string; args?: Record<string, unknown> }
declare global {
  interface Window {
    musicServerFixture: {
      calls: Call[]
      target: MusicAcquisitionTarget
      presence: MusicServerPresence
      subscriptions: MusicSubscription[]
      holdPresence: boolean
      pendingPresence: (() => void)[]
      failPresence: boolean
      holdTracks: boolean
      pendingTracks: (() => void)[]
    }
  }
}

async function install(page: Page, language: 'en' | 'zh-Hans') {
  await page.addInitScript(
    ({ language }) => {
      const target: MusicAcquisitionTarget = {
        id: 'server-target-one',
        album: {
          id: 'album-group',
          title: 'Server 夜曲',
          artist_id: null,
          artist_name: 'Catalog Artist',
          release_date: '2026',
          release_type: 'Album',
          track_count: 2,
          cover: null,
        },
        release: {
          id: '30000000-0000-4000-8000-000000000001',
          title: 'Server 夜曲',
          date: '2026',
          country: 'CN',
          status: 'Official',
          packaging: null,
          formats: ['CD'],
          track_count: 2,
          cover: null,
          artist_name: 'Catalog Artist',
          disc_count: 1,
        },
        tracks: [1, 2].map((position) => ({
          id: `edition-track-${position}`,
          recording_id: `recording-${position}`,
          title: `Track ${position}`,
          number: String(position),
          disc_number: 1,
          position,
          artist_name: 'Catalog Artist',
          length_seconds: 180,
        })),
        tracks_complete: true,
        created_at: '2026-10-26T10:00:00Z',
      }
      const music = {
        album_id: null,
        album_title: target.release.title,
        artists: ['Catalog Artist'],
        album_artists: ['Album Artist'],
        track_count: 2,
        disc: null,
        position: null,
        release_id: null,
        release_group_id: null,
        recording_id: null,
        release_track_id: null,
        audio: [],
      }
      const album: ServerMedia = {
        id: 'remote-album',
        library_id: 'music',
        kind: 'album',
        title: target.release.title,
        year: '2026',
        overview: 'Server-reported album.',
        tmdb_id: null,
        series_id: null,
        series_title: '',
        season: null,
        episodes: [],
        paths: ['/Remote/音乐/Server Album'],
        recognition: {
          rule_priority: null,
          rule_facts: null,
          title: '',
          year: null,
          season: null,
          episodes: [],
          resolution: 0,
          source: 'unknown',
          proper: false,
        },
        music,
      }
      const track: ServerMedia = {
        ...album,
        id: 'remote-track',
        kind: 'track',
        title: 'Server 曲目',
        paths: ['/Remote/音乐/Server Album/01.flac'],
        music: {
          ...music,
          album_id: album.id,
          track_count: null,
          disc: 1,
          position: 1,
          release_id: target.release.id,
          recording_id: '50000000-0000-4000-8000-000000000001',
          audio: [{ codec: 'flac', sample_rate_hz: 96000, bit_depth: 24, bitrate_bps: 900000, channels: 2 }],
        },
      }
      const fixture: Window['musicServerFixture'] = {
        calls: [],
        target,
        presence: {
          target_id: target.id,
          checked_at: target.created_at,
          current: true,
          reported_present: true,
          exact_edition_present: false,
          sources: [
            {
              server_id: 'legacy',
              name: 'Music server',
              kind: 'jellyfin',
              current: true,
              synced_at: target.created_at,
              revision: 'snapshot-one',
              error_code: null,
              albums: [
                {
                  library_id: 'music',
                  item_id: album.id,
                  title: album.title,
                  artists: ['Catalog Artist'],
                  reported_tracks: 2,
                  expected_tracks: 2,
                  reported_present: true,
                  edition: 'unknown',
                },
              ],
            },
          ],
        },
        subscriptions: JSON.parse(localStorage.getItem('music-server-subscriptions') ?? '[]'),
        holdPresence: false,
        pendingPresence: [],
        failPresence: false,
        holdTracks: false,
        pendingTracks: [],
      }
      window.musicServerFixture = fixture
      const coverage = () => ({
        target_id: fixture.target.id,
        album_id: fixture.target.album.id,
        release_id: fixture.target.release.id,
        checked_at: fixture.target.created_at,
        expected_tracks: 2,
        present_tracks: 0,
        missing_tracks: 2,
        catalog_complete: true,
        complete: false,
        tracks: [],
        warnings: [],
      })
      const result = (command: Call): unknown => {
        const args = command.args ?? {}
        switch (command.type) {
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
              hue: 150,
              media_server_url: 'http://127.0.0.1:8096',
              media_server_kind: 'jellyfin',
              media_server_sync_enabled: true,
            }
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'downloader_connections':
            return { instances: [], default_id: null }
          case 'library_inventory':
            return { files: [], last_scan: null }
          case 'server_library_status':
            return {
              server_kind: 'jellyfin',
              libraries: [{ id: 'music', name: 'Music Library', kind: 'music', locations: ['/Remote/音乐'] }],
              synced_at: target.created_at,
              attempted_at: null,
              error_code: null,
              job_id: null,
              syncing: false,
              current: true,
              enabled: true,
              movies: 0,
              shows: 0,
              episodes: 0,
              matched: 0,
              albums: 1,
              tracks: 51,
            }
          case 'server_library_items': {
            const request = args.request as { album_id?: string; page: number; query: string }
            const items = request.album_id
              ? [request.page === 2 ? { ...track, id: 'late-track', title: 'Late server track' } : track]
              : [album]
            return {
              items: items.filter((item) => item.title.includes(request.query)),
              page: request.page,
              total: request.album_id ? 51 : 1,
              pages: request.album_id ? 2 : 1,
            }
          }
          case 'music_explore':
            return { albums: [fixture.target.album], artists: [], page: 1, pages: 1 }
          case 'music_album':
          case 'music_album_edition':
            return {
              album: fixture.target.album,
              release_id: fixture.target.release.id,
              selected_release: fixture.target.release,
              tracks: fixture.target.tracks,
              tracks_complete: true,
              related: [],
            }
          case 'music_album_releases':
            return { album_id: target.album.id, releases: [target.release], page: 1, pages: 1, total: 1 }
          case 'music_acquisition_target':
            return fixture.target
          case 'music_album_coverage':
            return coverage()
          case 'music_acquisitions':
            return { items: [], page: 1, pages: 0, total: 0 }
          case 'music_server_presence':
            if (fixture.failPresence) throw { code: 'timeout', message: 'PRIVATE ERROR' }
            return fixture.presence
          case 'music_subscriptions':
            return fixture.subscriptions
          case 'music_subscription_progress':
            return fixture.subscriptions.map((subscription) => ({
              subscription_id: subscription.id,
              revision: subscription.revision,
              state: subscription.config.enabled ? 'available' : 'paused',
              coverage: coverage(),
              quality: {
                measured_tracks: 0,
                unknown_tracks: 2,
                lowest_score: null,
                highest_score: null,
                policy_satisfied: false,
              },
              active_task_ids: [],
              active_job_id: null,
              error_code: null,
              server_presence: fixture.presence,
            }))
          case 'music_subscription_runs':
            return { items: [], page: 1, pages: 0, total: 0 }
          case 'music_subscription_history':
            return { items: [], total: 0, page: 1, pages: 1 }
          case 'save_music_subscription': {
            const request = args.request as MusicSubscriptionRequest
            const subscription: MusicSubscription = {
              id: request.id ?? 'server-subscription',
              revision: `revision-${fixture.calls.length}`,
              target: fixture.target,
              config: request.config,
              created_at: target.created_at,
              last_run: null,
              last_error: null,
            }
            fixture.subscriptions = [subscription]
            localStorage.setItem('music-server-subscriptions', JSON.stringify(fixture.subscriptions))
            return subscription
          }
          default:
            return []
        }
      }
      Object.defineProperty(window, 'isTauri', { value: true })
      Object.defineProperty(window, '__TAURI_INTERNALS__', {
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
            fixture.calls.push(structuredClone(command))
            const response = structuredClone(result(command))
            if (command.type === 'music_server_presence' && fixture.holdPresence)
              await new Promise<void>((resolve) => fixture.pendingPresence.push(resolve))
            if (
              command.type === 'server_library_items' &&
              (command.args?.request as { album_id?: string })?.album_id &&
              fixture.holdTracks
            )
              await new Promise<void>((resolve) => fixture.pendingTracks.push(resolve))
            return response
          },
        },
      })
    },
    { language },
  )
}

async function acquisition(page: Page, c: Record<keyof typeof en, string>) {
  await navigate(page, c.music)
  await page.getByRole('button', { name: c.musicOpenAlbum.replace('{name}', 'Server 夜曲'), exact: true }).click()
  await page
    .getByRole('dialog', { name: c.musicAlbumDetails, exact: true })
    .getByRole('button', { name: c.findReleases, exact: true })
    .click()
  return page.getByRole('dialog', { name: c.musicAcquisition, exact: true })
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`server albums and tracks retain reported facts and discard late navigation in ${language}`, async ({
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
    await navigate(page, c.library)
    await page.getByRole('button', { name: c.serverLibrary, exact: true }).click()
    const panel = page.getByRole('region', { name: c.serverLibrary, exact: true })
    await expect(panel).toContainText(c.musicServerSummary.replace('{albums}', '1').replace('{tracks}', '51'))
    await expect(panel.getByRole('heading', { name: 'Server 夜曲 2026', exact: true })).toBeVisible()
    await expect(panel).toContainText(c.musicServerEdition_unknown)
    await panel.getByRole('button', { name: c.musicServerTracks, exact: true }).click()
    await expect(panel.getByRole('heading', { name: 'Server 曲目 2026', exact: true })).toBeVisible()
    const request = await page.evaluate(
      () =>
        window.musicServerFixture.calls.filter((call) => call.type === 'server_library_items').at(-1)?.args?.request,
    )
    expect(request).toMatchObject({ album_id: 'remote-album', series_id: null, library_id: 'music', page: 1 })
    await panel.getByRole('button', { name: c.serverItemDetails, exact: true }).click()
    const detail = page.getByRole('dialog', { name: c.serverItemDetails, exact: true })
    await expect(detail).toContainText('96000 Hz')
    await expect(detail).toContainText('50000000-0000-4000-8000-000000000001')
    await expect(detail).toContainText(c.musicServerAudioHint)
    await expect(detail).toHaveCSS('background-color', await resolvedToken(page, '--surface'))
    await detail.getByRole('button', { name: c.close, exact: true }).click()
    await page.evaluate(() => {
      window.musicServerFixture.holdTracks = true
    })
    await panel.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.musicServerFixture.pendingTracks.length)).toBe(1)
    await panel.getByRole('button', { name: `${c.serverBack} · Server 夜曲`, exact: true }).click()
    await expect(panel.getByRole('heading', { name: 'Server 夜曲 2026', exact: true })).toBeVisible()
    await page.evaluate(() => window.musicServerFixture.pendingTracks.shift()?.())
    await expect(panel.getByRole('heading', { name: 'Late server track 2026', exact: true })).toHaveCount(0)
    await page.setViewportSize({ width: 360, height: 850 })
    expect(await panel.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
    const title = await panel.getByRole('heading', { name: 'Server 夜曲 2026', exact: true }).boundingBox()
    expect(title?.width).toBeGreaterThan(100)
    expect(title?.height).toBeLessThan(100)
    await panel.screenshot({ path: `test-results/ui/music-server-library-${language}-360.png`, animations: 'disabled' })
    expect(errors).toEqual([])
  })

  test(`reported server presence stays separate from local proof and saves edition policy in ${language}`, async ({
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
    const dialog = await acquisition(page, c)
    const presence = dialog.getByRole('region', { name: c.musicServerPresenceHeading, exact: true })
    await expect(presence).toContainText(c.musicServerPresencePresent)
    await expect(presence).toContainText(c.musicServerEdition_unknown)
    await expect(dialog.getByRole('region', { name: c.musicAcquisitionCoverage, exact: true })).toContainText(
      c.musicAcquisitionCoverageIncomplete,
    )
    await dialog.getByRole('button', { name: c.musicSubscriptionCreate, exact: true }).click()
    const editor = dialog.getByRole('form', { name: c.musicSubscriptionCreate, exact: true })
    await expect(editor.getByRole('combobox', { name: c.musicServerPolicy, exact: true })).toHaveValue('album')
    await editor.getByRole('combobox', { name: c.musicServerPolicy, exact: true }).selectOption('edition')
    await editor.getByRole('button', { name: c.save, exact: true }).click()
    const saved = await page.evaluate(() => window.musicServerFixture.subscriptions[0])
    expect(saved.config.server_policy).toBe('edition')
    expect(saved.config.enabled).toBe(false)
    await page.reload()
    await navigate(page, c.music)
    await page.getByRole('tab', { name: c.musicSubscriptions, exact: true }).click()
    const subscriptions = page.getByRole('region', { name: c.musicSubscriptions, exact: true })
    await subscriptions.getByRole('button', { name: c.musicSubscriptionEdit, exact: true }).click()
    await expect(subscriptions.getByRole('combobox', { name: c.musicServerPolicy, exact: true })).toHaveValue('edition')
    await subscriptions.getByRole('button', { name: c.cancel, exact: true }).click()
    // Legacy documents retain their former local-only meaning when reopened.
    for (const legacy of ['missing', 'null'] as const) {
      await page.evaluate((mode) => {
        const config = window.musicServerFixture.subscriptions[0].config
        if (mode === 'null') config.server_policy = null
        else delete config.server_policy
      }, legacy)
      await subscriptions.getByRole('button', { name: c.musicSubscriptionRefresh, exact: true }).click()
      await subscriptions.getByRole('button', { name: c.musicSubscriptionEdit, exact: true }).click()
      await expect(subscriptions.getByRole('combobox', { name: c.musicServerPolicy, exact: true })).toHaveValue(
        'ignore',
      )
      await subscriptions.getByRole('button', { name: c.save, exact: true }).click()
      expect(await page.evaluate(() => window.musicServerFixture.subscriptions[0].config.server_policy)).toBe('ignore')
    }
    expect(errors).toEqual([])
  })

  test(`server presence preserves old evidence on errors and rejects closed late replies in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    let dialog = await acquisition(page, c)
    let presence = dialog.getByRole('region', { name: c.musicServerPresenceHeading, exact: true })
    await expect(presence).toContainText(c.musicServerPresencePresent)
    await page.evaluate(() => {
      window.musicServerFixture.failPresence = true
    })
    await presence.getByRole('button', { name: c.musicServerPresenceRefresh, exact: true }).click()
    await expect(presence.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(presence).toContainText('Music server')
    await page.evaluate(() => {
      const f = window.musicServerFixture
      f.failPresence = false
      f.holdPresence = true
    })
    await presence.getByRole('button', { name: c.musicServerPresenceRefresh, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.musicServerFixture.pendingPresence.length)).toBe(1)
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    await page.evaluate(() => {
      const f = window.musicServerFixture
      f.target.id = 'server-target-two'
      f.presence.target_id = f.target.id
      f.presence.current = false
      f.presence.sources[0].current = false
      f.presence.sources[0].name = 'Changed server'
      f.presence.sources[0].error_code = 'server_inventory_stale'
      f.holdPresence = false
    })
    await page
      .getByRole('dialog', { name: c.musicAlbumDetails, exact: true })
      .getByRole('button', { name: c.findReleases, exact: true })
      .click()
    dialog = page.getByRole('dialog', { name: c.musicAcquisition, exact: true })
    presence = dialog.getByRole('region', { name: c.musicServerPresenceHeading, exact: true })
    await expect(presence).toContainText('Changed server')
    await expect(presence).toContainText(c.musicServerPresenceStale)
    await expect(presence).not.toContainText(c.musicServerPresencePresent)
    await page.evaluate(() => window.musicServerFixture.pendingPresence.shift()?.())
    await expect(presence).toContainText('Changed server')
    await expect(presence).not.toContainText('Music server')
    await presence.screenshot({ path: `test-results/ui/music-server-presence-${language}.png`, animations: 'disabled' })
  })
}
