import { expect, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type { CommandPayload, FixtureCommand, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`music lyrics lookup uses reviewed recording fields in ${language}`, async ({ page }) => {
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.addInitScript(initializeLyrics, language)
    await page.goto('/')
    const c = language === 'en' ? en : zhHans
    await navigate(page, c.music)
    await page.getByRole('tab', { name: c.musicLyrics, exact: true }).click()
    const panel = page.getByRole('region', { name: c.musicLyricsTitle, exact: true })
    await panel.getByRole('textbox', { name: c.musicLyricsTitleField, exact: true }).fill('夜曲')
    await panel.getByRole('textbox', { name: c.musicLyricsArtist, exact: true }).fill('周杰伦')
    await panel.getByRole('textbox', { name: c.musicLyricsAlbum, exact: true }).fill('十一月的萧邦')
    await panel.getByRole('spinbutton', { name: c.musicLyricsDuration, exact: true }).fill('226')
    await panel.getByRole('textbox', { name: c.musicLyricsIsrc, exact: true }).fill('TWK970500001')
    await panel.getByRole('textbox', { name: c.musicLyricsVersion, exact: true }).fill('Album version')
    await panel.getByRole('button', { name: c.musicLyricsLookup, exact: true }).click()
    const result = panel.getByRole('region', { name: c.musicLyricsResult, exact: true })
    await expect(result).toContainText('LRCLIB')
    await expect(result).toContainText(c.musicLyricsScore.replace('{score}', '95'))
    await expect(result.locator('pre')).toContainText('[00:01.00]一群嗜血的蚂蚁')
    expect(await page.evaluate(() => window.lyricsFixture.calls.at(-1)?.args)).toEqual({
      query: {
        title: '夜曲',
        artist: '周杰伦',
        album: '十一月的萧邦',
        duration_seconds: 226,
        isrc: 'TWK970500001',
        version: 'Album version',
      },
    })
    await panel
      .getByRole('textbox', { name: c.musicLyricsAudioPath, exact: true })
      .fill('/Music/周杰伦/十一月的萧邦/夜曲.flac')
    await panel.getByRole('combobox', { name: c.musicLyricsScrapePolicy, exact: true }).selectOption('missing_only')
    page.once('dialog', (dialog) => void dialog.accept())
    await panel.getByRole('button', { name: c.musicLyricsScrapeSave, exact: true }).click()
    await expect(panel.getByText(c.musicLyricsScrapeStatus_existing, { exact: true })).toBeVisible()
    expect(await page.evaluate(() => window.lyricsFixture.calls.at(-1)?.args)).toEqual({
      request: {
        audio_path: '/Music/周杰伦/十一月的萧邦/夜曲.flac',
        query: {
          title: '夜曲',
          artist: '周杰伦',
          album: '十一月的萧邦',
          duration_seconds: 226,
          isrc: 'TWK970500001',
          version: 'Album version',
        },
        policy: 'missing_only',
      },
    })
    await panel.screenshot({
      path: `test-results/ui/lyrics-${language}.png`,
      animations: 'disabled',
    })
    await panel.getByRole('textbox', { name: c.musicLyricsTitleField, exact: true }).fill('missing')
    await panel.getByRole('button', { name: c.musicLyricsLookup, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorMusicLyricsResponse)
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    lyricsFixture: { calls: FixtureCommand[] }
  }
}

function initializeLyrics(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const settings: FixtureSettings = {
    tmdb_url: 'https://api.themoviedb.org/3',
    prowlarr_url: '',
    qbittorrent_url: '',
    qbittorrent_username: '',
    library_path: '/Music',
    path_mappings: [],
    language,
    theme: language === 'en' ? 'light' : 'dark',
    media_server_url: '',
    media_server_kind: 'jellyfin',
  }
  const state = { calls: [] as FixtureCommand[] }
  Object.assign(window, { lyricsFixture: state })
  Object.defineProperty(window, '__TAURI_INTERNALS__', {
    value: {
      transformCallback: () => 1,
      invoke: async (command: string, payload: CommandPayload) => {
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
        state.calls.push(structuredClone(request))
        switch (request.type) {
          case 'get_settings':
            return structuredClone(settings)
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'music_explore':
            return { artists: [], albums: [], recordings: [], items: [], page: 1, pages: 1, total: 0 }
          case 'lookup_music_lyrics':
            if (request.args.query.title === 'missing')
              throw { code: 'lyrics_response', message: 'Private provider detail' }
            return {
              lyrics: {
                provider: 'LRCLIB',
                provider_id: 'lyrics-1',
                instrumental: false,
                plain_lyrics: '一群嗜血的蚂蚁',
                synced_lyrics: '[00:01.00]一群嗜血的蚂蚁',
                lyricsfile: null,
                match_score: 95,
              },
            }
          case 'scrape_music_lyrics':
            if (!request.args.request.audio_path.startsWith('/Music/'))
              throw { code: 'unsafe_path', message: 'Private path detail' }
            return {
              status: 'existing',
              path: '/Music/周杰伦/十一月的萧邦/夜曲.lrc',
              lyrics: null,
            }
          default:
            return []
        }
      },
    },
  })
}
