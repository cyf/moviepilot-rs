import { expect, type Page, test } from '@playwright/test'
import type { MusicRecognitionCacheItem, MusicRecognitionCachePage } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate } from './navigate'

type Call = { type: string; args?: Record<string, unknown> }
declare global {
  interface Window {
    musicRecognitionCacheFixture: {
      calls: Call[]
      page: MusicRecognitionCachePage
      fail: Record<string, string>
    }
  }
}

async function install(page: Page, language: 'en' | 'zh-Hans') {
  await page.addInitScript((language) => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const items: MusicRecognitionCacheItem[] = [
      {
        key: '[music:v1]recognized',
        media_id: 'recording-night',
        title: '夜曲 Track',
        artists: ['夜曲 Artist'],
        album: '夜曲 Album',
        year: '2026',
        music_type: 'recording',
        cover_url: '',
      },
      {
        key: '[music:v1]unrecognized',
        media_id: '',
        title: 'Missing Track',
        artists: ['Unknown Artist'],
        album: '',
        year: '',
        music_type: 'recording',
        cover_url: '',
      },
    ]
    const summary = (): MusicRecognitionCachePage => {
      const recognized = items.filter((item) => item.media_id).length
      return {
        count: items.length,
        recognized,
        unrecognized: items.length - recognized,
        data: [...items].sort((a, b) => a.key.localeCompare(b.key)),
      }
    }
    const fixture: Window['musicRecognitionCacheFixture'] = {
      calls: [],
      page: summary(),
      fail: {},
    }
    window.musicRecognitionCacheFixture = fixture
    const fail = (type: string) => {
      const code = fixture.fail[type]
      if (code) throw { code, message: code }
    }
    ;(window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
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
        const call = JSON.parse(JSON.stringify(payload.command)) as Call
        fixture.calls.push(call)
        switch (call.type) {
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
              memory_cache: true,
            }
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'music_explore':
            return { artists: [], albums: [], page: 1, pages: 1 }
          case 'music_subscription_runs':
          case 'music_subscription_history':
          case 'music_recording_subscription_runs':
          case 'music_recording_subscription_history':
            return { items: [], page: 1, pages: 1, total: 0 }
          case 'music_library':
            return {
              files: [],
              root: '/Music',
              last_scan: null,
              scan: null,
              page: 1,
              pages: 1,
              total: 0,
            }
          case 'music_recognition_cache':
            fail(call.type)
            fixture.page = summary()
            return fixture.page
          case 'delete_music_recognition_cache': {
            fail(call.type)
            const key = String(call.args?.key ?? '')
            const index = items.findIndex((item) => item.key === key)
            if (index < 0) throw { code: 'music_recognition_cache', message: 'missing' }
            items.splice(index, 1)
            fixture.page = summary()
            return null
          }
          case 'clear_music_recognition_cache':
            fail(call.type)
            items.splice(0, items.length)
            fixture.page = summary()
            return null
          default:
            throw new Error(call.type)
        }
      },
    }
  }, language)
}

async function openCache(page: Page, c: Record<keyof typeof en, string>) {
  await navigate(page, c.music)
  await page.getByRole('tab', { name: c.musicLocalLibrary, exact: true }).click()
  await page.getByRole('button', { name: c.musicRecognitionCache, exact: true }).click()
  return page.getByRole('dialog', { name: c.musicRecognitionCache, exact: true })
}

async function calls(page: Page, type: string) {
  return page.evaluate((type) => window.musicRecognitionCacheFixture.calls.filter((call) => call.type === type), type)
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`music recognition cache lists counts delete and clear in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await install(page, language)
    await page.goto('/')
    const dialog = await openCache(page, c)
    await expect(dialog.getByText(c.musicRecognitionCacheHint, { exact: true })).toBeVisible()
    await expect(
      dialog.getByText(
        c.musicRecognitionCacheCounts
          .replace('{count}', '2')
          .replace('{recognized}', '1')
          .replace('{unrecognized}', '1'),
        { exact: true },
      ),
    ).toBeVisible()
    await expect(dialog.getByText('夜曲 Track', { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.musicRecognitionCacheRecognized, { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.musicRecognitionCacheUnrecognized, { exact: true }).first()).toBeVisible()
    expect((await calls(page, 'music_recognition_cache')).length).toBeGreaterThan(0)
    await dialog.screenshot({
      path: `test-results/ui/music-recognition-cache-entries-${language}.png`,
      animations: 'disabled',
    })

    await dialog
      .getByRole('button', {
        name: c.musicRecognitionCacheDelete.replace('{title}', 'Missing Track'),
        exact: true,
      })
      .click()
    await expect(dialog.getByText('Missing Track', { exact: true })).toHaveCount(0)
    await expect(
      dialog.getByText(
        c.musicRecognitionCacheCounts
          .replace('{count}', '1')
          .replace('{recognized}', '1')
          .replace('{unrecognized}', '0'),
        { exact: true },
      ),
    ).toBeVisible()
    expect((await calls(page, 'delete_music_recognition_cache')).at(-1)?.args).toEqual({
      key: '[music:v1]unrecognized',
    })

    await dialog.getByRole('button', { name: c.musicRecognitionCacheClear, exact: true }).click()
    await expect(dialog.getByText(c.musicRecognitionCacheEmpty, { exact: true })).toBeVisible()
    expect((await calls(page, 'clear_music_recognition_cache')).length).toBe(1)
    expect(errors).toEqual([])
    await page.screenshot({
      path: `test-results/ui/music-recognition-cache-${language}.png`,
      fullPage: true,
    })
  })
}
