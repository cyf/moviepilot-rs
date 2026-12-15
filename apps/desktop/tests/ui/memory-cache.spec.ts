import { expect, type Page, test } from '@playwright/test'
import { DEFAULT_NAMING, DEFAULT_POSTPROCESSING, type Settings } from '@/shared/api/generated'
import { en, zhHans } from '@/shared/i18n'
import type { CommandPayload, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

type MemoryCacheFixture = {
  settings: FixtureSettings
  saves: Settings[]
  commands: string[]
  reads: number
  holdSave: boolean
  failSave: boolean
  releaseSave: (() => void) | null
  emit: (topic: string) => void
}

declare global {
  interface Window {
    memoryCacheFixture: MemoryCacheFixture
  }
}

async function boot(page: Page, language: 'en' | 'zh-Hans', memoryCache?: boolean) {
  const seed: FixtureSettings = {
    language,
    theme: 'system',
    hue: 250,
    path_mappings: [],
    library_path: '/library',
    tmdb_url: 'https://api.themoviedb.org/3',
    metadata_provider: 'tmdb',
    bangumi_url: 'https://api.bgm.tv',
    anilist_url: 'https://graphql.anilist.co',
    douban_url: 'https://frodo.douban.com/api/v2',
    douban_music_url: 'https://music.douban.com',
    tvdb_url: 'https://api4.thetvdb.com/v4',
    imdb_suggestion_url: 'https://v2.sg.media-imdb.com/suggestion/x',
    imdb_graphql_url: 'https://caching.graphql.imdb.com/',
    musicbrainz_url: 'https://musicbrainz.org/ws/2',
    listenbrainz_url: 'https://api.listenbrainz.org/1',
    lrclib_url: 'https://lrclib.net',
    amll_url: 'https://api.amll.dev',
    theaudiodb_url: 'https://www.theaudiodb.com/api/v1/json',
    media_server_kind: 'jellyfin',
    naming: DEFAULT_NAMING,
    postprocessing: DEFAULT_POSTPROCESSING,
    ...(memoryCache === undefined ? {} : { memory_cache: memoryCache }),
  }
  await page.addInitScript((settings) => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const callbacks = new Map<number, (event: unknown) => void>()
    const listeners = new Set<number>()
    let callbackId = 0
    const fixture: MemoryCacheFixture = {
      settings: JSON.parse(sessionStorage.getItem('mp.test.memory-cache.settings') ?? 'null') ?? settings,
      saves: [],
      commands: [],
      reads: 0,
      holdSave: false,
      failSave: false,
      releaseSave: null,
      emit: (topic) => {
        for (const listener of listeners)
          callbacks.get(listener)?.({
            event: 'engine-event',
            id: listener,
            payload: { generation: 1, topic, message: 'Daemon settings changed' },
          })
      },
    }
    window.memoryCacheFixture = fixture
    Object.defineProperty(window, '__TAURI_EVENT_PLUGIN_INTERNALS__', {
      value: { unregisterListener: (_event: string, id: number) => listeners.delete(id) },
    })
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {
        transformCallback: (callback: (event: unknown) => void) => {
          callbacks.set(++callbackId, callback)
          return callbackId
        },
        invoke: async (command: string, payload: CommandPayload & { event?: string; handler?: number }) => {
          if (command === 'server_selection') {
            const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
            const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
            return {
              target: 'local',
              endpoint: null,
              session: { target: 'local', endpoint: null, generation: 1, settings },
            }
          }
          if (command === 'plugin:event|listen') {
            if (payload.event === 'engine-event' && payload.handler !== undefined) listeners.add(payload.handler)
            return payload.handler
          }
          if (command === 'plugin:event|unlisten') return
          const { type, args } = payload.command
          fixture.commands.push(type)
          switch (type) {
            case 'get_settings':
              fixture.reads++
              return structuredClone(fixture.settings)
            case 'save_settings': {
              const submitted = structuredClone(args.settings)
              fixture.saves.push(submitted)
              if (fixture.holdSave)
                await new Promise<void>((resolve) => {
                  fixture.releaseSave = resolve
                })
              if (fixture.failSave)
                throw { code: 'configuration', message: 'Fixture settings save failed', retryable: true }
              fixture.settings = submitted
              sessionStorage.setItem('mp.test.memory-cache.settings', JSON.stringify(submitted))
              fixture.emit('settings')
              return null
            }
            case 'secret_status':
              return {}
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'downloader_connections':
              return { instances: [], default_id: null }
            case 'music_explore':
              return { artists: [], albums: [], page: 1, pages: 1 }
            default:
              return []
          }
        },
      },
    })
  }, seed)
  await page.goto('/')
  await expect(page.locator('.app-shell')).toBeVisible()
  await expect.poll(() => page.evaluate(() => window.memoryCacheFixture.reads)).toBe(2)
  await navigate(page, language === 'en' ? en.settingsSystem : zhHans.settingsSystem)
}

for (const language of ['en', 'zh-Hans'] as const) {
  const c = language === 'en' ? en : zhHans

  test(`memory cache defaults on for older profiles and applies only when saved (${language})`, async ({ page }) => {
    await boot(page, language)
    const toggle = page.getByRole('checkbox', { name: c.memoryCache, exact: true })
    await expect(toggle).toBeChecked()
    await expect(toggle).toHaveAccessibleDescription(c.memoryCacheHint)
    await toggle.uncheck()
    await navigate(page, c.settingsOrganization)
    const watcher = page.getByRole('checkbox', { name: c.libraryWatch, exact: true })
    await expect(watcher).not.toBeChecked()
    await expect(watcher).toHaveAccessibleDescription(c.libraryWatchHint)
    await watcher.check()
    const nfoImport = page.getByRole('checkbox', { name: c.libraryAutoImportNfo, exact: true })
    await expect(nfoImport).not.toBeChecked()
    await nfoImport.check()
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      await nfoImport.scrollIntoViewIfNeeded()
      await nfoImport.locator('..').screenshot({
        path: `test-results/ui/library-nfo-${language}-${colorScheme}.png`,
        animations: 'disabled',
      })
    }
    await navigate(page, c.settingsConnections)
    const originalArtwork = page.getByRole('checkbox', { name: c.tmdbOriginalArtwork, exact: true })
    await expect(originalArtwork).not.toBeChecked()
    await originalArtwork.check()
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      await originalArtwork.locator('../..').screenshot({
        path: `test-results/ui/tmdb-artwork-${language}-${colorScheme}.png`,
        animations: 'disabled',
      })
    }
    const proxy = page.getByRole('textbox', { name: c.rssProxyUrl })
    await proxy.fill('http://proxy.example:8080')
    const username = page.getByRole('textbox', { name: c.rssProxyUsername, exact: true })
    await username.fill('fixture')
    const password = page.getByLabel(c.rssProxyPassword, { exact: true })
    await expect(password).toHaveAttribute('type', 'password')
    await proxy.evaluate((element) => element.scrollIntoView({ block: 'center' }))
    await proxy
      .locator('..')
      .screenshot({ path: `test-results/ui/rss-proxy-settings-${language}.png`, animations: 'disabled' })
    for (const [field, control] of [
      ['username', username],
      ['password', password],
    ] as const) {
      await control
        .locator('..')
        .screenshot({ path: `test-results/ui/rss-proxy-${field}-${language}.png`, animations: 'disabled' })
    }
    expect(await page.evaluate(() => window.memoryCacheFixture.saves)).toEqual([])
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect(page.getByRole('status').filter({ hasText: c.settingsSaved })).toBeVisible()
    expect(await page.evaluate(() => window.memoryCacheFixture.settings.memory_cache)).toBe(false)
    expect(await page.evaluate(() => window.memoryCacheFixture.settings.library_watch_enabled)).toBe(true)
    expect(await page.evaluate(() => window.memoryCacheFixture.settings.library_auto_import_nfo)).toBe(true)
    expect(await page.evaluate(() => window.memoryCacheFixture.settings.tmdb_original_artwork)).toBe(true)
    expect(await page.evaluate(() => window.memoryCacheFixture.settings.http_proxy_url)).toBe(
      'http://proxy.example:8080',
    )
    expect(await page.evaluate(() => window.memoryCacheFixture.saves.map((settings) => settings.memory_cache))).toEqual(
      [false],
    )
    expect(await page.evaluate(() => window.memoryCacheFixture.commands)).not.toContain('cancel_job')
    expect(await page.evaluate(() => window.memoryCacheFixture.commands)).not.toContain('set_secret')
    await navigate(page, c.settingsSystem)
    await toggle.scrollIntoViewIfNeeded()
    await page.screenshot({ path: `test-results/ui/memory-cache-${language}.png`, animations: 'disabled' })
    await page.reload()
    await navigate(page, c.settingsSystem)
    await expect(toggle).not.toBeChecked()
    await navigate(page, c.settingsConnections)
    await expect(originalArtwork).toBeChecked()
    await expect(proxy).toHaveValue('http://proxy.example:8080')
    await expect(username).toHaveValue('fixture')
  })

  test(`memory cache reflects saved daemon settings and preserves an unsaved choice across remote saves (${language})`, async ({
    page,
  }) => {
    await boot(page, language, false)
    const toggle = page.getByRole('checkbox', { name: c.memoryCache, exact: true })
    await expect(toggle).not.toBeChecked()
    await page.evaluate(() => {
      const fixture = window.memoryCacheFixture
      fixture.settings.memory_cache = true
      fixture.emit('settings')
    })
    await expect(toggle).toBeChecked()
    await toggle.uncheck()
    // A remote save can temporarily agree with the draft. It must not silently
    // turn that explicit unsaved choice into an untouched field on the next read.
    await page.evaluate(() => {
      const fixture = window.memoryCacheFixture
      fixture.settings.memory_cache = false
      fixture.settings.library_path = '/remote-first'
      fixture.emit('refresh')
    })
    await navigate(page, c.settingsOrganization)
    await expect(page.getByLabel(c.libraryPath)).toHaveValue('/remote-first')
    await navigate(page, c.settingsSystem)
    await expect(toggle).not.toBeChecked()
    await page.evaluate(() => {
      const fixture = window.memoryCacheFixture
      fixture.settings.memory_cache = true
      fixture.settings.library_path = '/remote-second'
      fixture.emit('settings')
    })
    await navigate(page, c.settingsOrganization)
    await expect(page.getByLabel(c.libraryPath)).toHaveValue('/remote-second')
    await navigate(page, c.settingsSystem)
    await expect(toggle).not.toBeChecked()
    expect(await page.evaluate(() => window.memoryCacheFixture.saves)).toEqual([])
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect(page.getByRole('status').filter({ hasText: c.settingsSaved })).toBeVisible()
    expect(await page.evaluate(() => window.memoryCacheFixture.settings.memory_cache)).toBe(false)
    // Once saved, an external preference change should synchronize normally.
    await page.evaluate(() => {
      const fixture = window.memoryCacheFixture
      fixture.settings.memory_cache = true
      fixture.emit('settings')
    })
    await expect(toggle).toBeChecked()
  })

  test(`memory cache keeps edits made while saving and retries a failed save (${language})`, async ({ page }) => {
    await boot(page, language, true)
    const toggle = page.getByRole('checkbox', { name: c.memoryCache, exact: true })
    await toggle.uncheck()
    await page.evaluate(() => {
      window.memoryCacheFixture.holdSave = true
    })
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.memoryCacheFixture.saves.length)).toBe(1)
    await toggle.check()
    await page.evaluate(() => {
      const fixture = window.memoryCacheFixture
      fixture.holdSave = false
      fixture.releaseSave?.()
    })
    await expect(page.getByRole('status').filter({ hasText: c.settingsSaved })).toBeVisible()
    await expect(toggle).toBeChecked()
    expect(await page.evaluate(() => window.memoryCacheFixture.settings.memory_cache)).toBe(false)
    await page.evaluate(() => {
      const fixture = window.memoryCacheFixture
      fixture.failSave = true
      fixture.emit('refresh')
    })
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.memoryCacheFixture.saves.length)).toBe(2)
    await expect(page.getByRole('alert')).toBeVisible()
    await expect(toggle).toBeChecked()
    await page.evaluate(() => {
      const fixture = window.memoryCacheFixture
      fixture.failSave = false
      fixture.emit('settings')
    })
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.memoryCacheFixture.settings.memory_cache)).toBe(true)
    await expect(toggle).toBeChecked()
  })
}
