import { readFile } from 'node:fs/promises'
import { join } from 'node:path'
import { expect, type Page, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type { FixtureCommand } from './fixtures'

type Locale = 'en' | 'zh-Hans'
type Theme = 'light' | 'dark'
type NativeCall = { command: string; payload: Record<string, unknown> }
type NativeEvent = { event: string; id: number; payload: unknown }
type Listener = { event: string; target: { kind: string; label?: string }; handler: number }
type WindowFixture = {
  calls: NativeCall[]
  maximized: boolean
  fullscreen: boolean
  failure: string | null
  holdReads: boolean
  reads: Array<{ value: boolean; resolve: (value: boolean) => void; reject: (reason: Error) => void }>
  listeners: Map<number, Listener>
  callbacks: Map<number, (event: NativeEvent) => void>
  responses: Record<string, unknown>
  emitResize: (maximized: boolean) => void
}

declare global {
  interface Window {
    windowFixture: WindowFixture
  }
}

async function boot(
  page: Page,
  language: Locale = 'en',
  theme: Theme = 'light',
  options: { maximized?: boolean; holdReads?: boolean } = {},
) {
  await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' })
  await page.addInitScript(
    ({ language, theme, options }) => {
      const fixture: WindowFixture = {
        calls: [] as FixtureCommand[],
        maximized: options.maximized ?? false,
        fullscreen: false,
        failure: null,
        holdReads: options.holdReads ?? false,
        reads: [],
        listeners: new Map(),
        callbacks: new Map(),
        responses: {},
        emitResize(maximized) {
          fixture.maximized = maximized
          for (const [id, listener] of fixture.listeners) {
            if (listener.event === 'tauri://resize')
              fixture.callbacks.get(listener.handler)?.({
                event: listener.event,
                id,
                payload: { width: maximized ? 1920 : 1440, height: maximized ? 1080 : 900 },
              })
          }
        },
      }
      window.windowFixture = fixture
      Object.defineProperty(window, 'isTauri', { value: true })
      let callbackId = 0
      let listenerId = 0
      Object.defineProperty(window, '__TAURI_EVENT_PLUGIN_INTERNALS__', {
        value: {
          unregisterListener: (_event: string, id: number) => fixture.listeners.delete(id),
        },
      })
      Object.defineProperty(window, '__TAURI_INTERNALS__', {
        value: {
          metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
          transformCallback: (callback: (event: NativeEvent) => void) => {
            fixture.callbacks.set(++callbackId, callback)
            return callbackId
          },
          invoke: async (command: string, payload: Record<string, unknown> = {}) => {
            if (command === 'server_selection') {
              const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
              const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
              return {
                target: 'local',
                endpoint: null,
                session: { target: 'local', endpoint: null, generation: 1, settings },
              }
            }
            fixture.calls.push({ command, payload })
            if (command === 'plugin:event|listen') {
              fixture.listeners.set(++listenerId, payload as unknown as Listener)
              return listenerId
            }
            if (command === 'plugin:event|unlisten') return
            if (command.startsWith('plugin:window|')) {
              if (fixture.failure === command) throw new Error('native control failure')
              if (command === 'plugin:window|is_fullscreen') return fixture.fullscreen
              if (command === 'plugin:window|set_fullscreen') fixture.fullscreen = payload.value === true
              if (command === 'plugin:window|is_maximized') {
                const value = fixture.maximized
                if (fixture.holdReads)
                  return new Promise<boolean>((resolve, reject) => {
                    fixture.reads.push({ value, resolve, reject })
                  })
                return value
              }
              if (command === 'plugin:window|toggle_maximize') fixture.emitResize(!fixture.maximized)
              return
            }
            if (command !== 'execute') throw new Error(`Unexpected native invocation: ${command}`)
            const request = payload.command as { type: string }
            if (Object.hasOwn(fixture.responses, request.type)) return fixture.responses[request.type]
            if (request.type === 'get_settings')
              return {
                tmdb_url: 'https://api.themoviedb.org/3',
                musicbrainz_url: 'https://musicbrainz.org/ws/2',
                lrclib_url: 'https://lrclib.net',
                amll_url: 'https://api.amll.dev',
                theaudiodb_url: 'https://www.theaudiodb.com/api/v1/json',
                prowlarr_url: '',
                qbittorrent_url: '',
                qbittorrent_username: '',
                library_path: '',
                path_mappings: [],
                language,
                theme,
                hue: 250,
                media_server_url: '',
                media_server_kind: 'jellyfin',
              }
            if (request.type === 'dashboard')
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            if (request.type === 'secret_status') return {}
            return []
          },
        },
      })
    },
    { language, theme, options },
  )
  await page.goto('/')
  await expect(page.locator('.topbar.native-titlebar')).toBeVisible()
  await expect(page.locator('.window-controls')).toBeVisible()
}

const calls = (page: Page, command: string) =>
  page.evaluate(
    (name) => window.windowFixture.calls.filter((call) => call.command === `plugin:window|${name}`),
    command,
  )

test('F11 toggles native fullscreen once per press and restore exits fullscreen', async ({ page }) => {
  await boot(page)
  await page.keyboard.press('Shift+F11')
  await page.keyboard.down('F11')
  await page.keyboard.down('F11')
  await page.keyboard.up('F11')
  await expect(page.locator('.window-edges')).toHaveCount(0)
  expect((await calls(page, 'set_fullscreen')).map(({ payload }) => payload.value)).toEqual([true])
  await page.keyboard.press('F11')
  await expect(page.locator('.window-edges')).toHaveCount(1)
  await page.keyboard.press('F11')
  await page.getByRole('button', { name: en.restoreWindow, exact: true }).click()
  await expect(page.locator('.window-edges')).toHaveCount(1)
  expect((await calls(page, 'set_fullscreen')).map(({ payload }) => payload.value)).toEqual([true, false, true, false])
  expect(await calls(page, 'toggle_maximize')).toHaveLength(0)
})

test('window edges request native resizing and the app center fits after a resize', async ({ page }) => {
  await boot(page)
  await page.setViewportSize({ width: 360, height: 360 })
  const directions = ['NorthWest', 'North', 'NorthEast', 'East', 'SouthEast', 'South', 'SouthWest', 'West']
  for (const [x, y] of [
    [1, 1],
    [180, 1],
    [359, 1],
    [359, 180],
    [359, 359],
    [180, 359],
    [1, 359],
    [1, 180],
  ]) {
    await page.mouse.click(x, y)
  }
  expect((await calls(page, 'start_resize_dragging')).map(({ payload }) => payload.value)).toEqual(directions)
  expect(await calls(page, 'start_dragging')).toHaveLength(0)
  await page.locator('[data-control="apps"]').click()
  for (const width of [360, 481, 640, 720, 721, 800, 801, 900, 1024, 1920]) {
    await page.setViewportSize({ width, height: 360 })
    await expect(page.locator('.app-center-panel')).toBeInViewport({ ratio: 1 })
    await expect(page.locator('.section-nav')).toBeInViewport({ ratio: 1 })
    await expect(page.locator('.window-close')).toBeInViewport({ ratio: 1 })
    expect(await page.locator('.section-nav').evaluate((el) => el.scrollWidth - el.clientWidth), String(width)).toBe(0)
  }
})

for (const language of ['en', 'zh-Hans'] as const) {
  const c = language === 'en' ? en : zhHans
  for (const theme of ['light', 'dark'] as const) {
    test(`custom window controls use native operations and stay rightmost in ${language}/${theme}`, async ({
      page,
    }) => {
      await boot(page, language, theme)
      const controls = page.locator('.window-controls')
      const minimize = controls.getByRole('button', { name: c.minimizeWindow, exact: true })
      const maximize = controls.getByRole('button', { name: c.maximizeWindow, exact: true })
      const close = controls.getByRole('button', { name: c.closeWindow, exact: true })
      await expect(controls.getByRole('button')).toHaveCount(3)
      await expect(page.locator('html')).toHaveAttribute('data-theme', theme)
      await expect(page.locator('html')).toHaveAttribute('lang', language)
      for (const width of [721, 801, 900, 951, 1151, 1440, 360]) {
        await page.setViewportSize({ width, height: 900 })
        const bounds = await controls.boundingBox()
        const closeBounds = await close.boundingBox()
        const topbarBounds = await page.locator('.topbar').boundingBox()
        if (!bounds || !closeBounds || !topbarBounds) throw new Error('Missing native titlebar controls')
        expect(bounds.x + bounds.width).toBeLessThanOrEqual(width)
        expect(bounds.x + bounds.width).toBeGreaterThanOrEqual(width - 28)
        expect(bounds.y).toBeGreaterThanOrEqual(topbarBounds.y)
        expect(bounds.y + bounds.height).toBeLessThanOrEqual(topbarBounds.y + 64)
        expect(closeBounds.x + closeBounds.width).toBeGreaterThanOrEqual(bounds.x + bounds.width - 1)
        expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width)
        const sectionNav = page.locator('.topbar .section-nav')
        expect(
          await sectionNav.evaluate((el) => el.scrollWidth - el.clientWidth),
          `hidden navigation at ${width}`,
        ).toBeLessThanOrEqual(1)
        if (width === 1440 || width === 360)
          await page.screenshot({
            path: test.info().outputPath(`titlebar-${width}.png`),
            animations: 'disabled',
            clip: { x: 0, y: 0, width, height: 140 },
          })
      }
      await minimize.click()
      expect(await calls(page, 'minimize')).toEqual([{ command: 'plugin:window|minimize', payload: { label: 'main' } }])
      await maximize.click()
      const restore = controls.getByRole('button', { name: c.restoreWindow, exact: true })
      await expect(restore).toBeVisible()
      expect(await calls(page, 'toggle_maximize')).toHaveLength(1)
      await restore.click()
      await expect(maximize).toBeVisible()
      expect(await calls(page, 'toggle_maximize')).toHaveLength(2)
      await close.click()
      expect(await calls(page, 'close')).toEqual([{ command: 'plugin:window|close', payload: { label: 'main' } }])
      expect(await calls(page, 'destroy')).toHaveLength(0)
      expect(await calls(page, 'hide')).toHaveLength(0)
      expect(await calls(page, 'start_dragging')).toHaveLength(0)
      const resizeListener = await page.evaluate(() =>
        [...window.windowFixture.listeners.values()].find((listener) => listener.event === 'tauri://resize'),
      )
      expect(resizeListener?.target).toEqual({ kind: 'Window', label: 'main' })
    })
  }

  test(`external maximize and restore events update localized window state in ${language}`, async ({ page }) => {
    await boot(page, language, 'dark', { maximized: true })
    const controls = page.locator('.window-controls')
    await expect(controls.getByRole('button', { name: c.restoreWindow, exact: true })).toBeVisible()
    await page.evaluate(() => window.windowFixture.emitResize(false))
    await expect(controls.getByRole('button', { name: c.maximizeWindow, exact: true })).toBeVisible()
    await page.evaluate(() => window.windowFixture.emitResize(true))
    await expect(controls.getByRole('button', { name: c.restoreWindow, exact: true })).toBeVisible()
    expect(await calls(page, 'toggle_maximize')).toHaveLength(0)
  })

  test(`native window failures remain recoverable and localized in ${language}`, async ({ page }) => {
    await boot(page, language)
    await page.evaluate(() => {
      window.windowFixture.failure = 'plugin:window|minimize'
    })
    const minimize = page.locator('.window-controls').getByRole('button', { name: c.minimizeWindow, exact: true })
    await minimize.click()
    const error = page.locator('.window-control-error')
    await expect(error).toHaveAttribute('role', 'alert')
    await expect(error).toContainText(c.windowControlError)
    await expect(minimize).toBeEnabled()
    await page.getByRole('button', { name: c.dismissWindowError, exact: true }).click()
    await expect(error).toHaveCount(0)
    await page.evaluate(() => {
      window.windowFixture.failure = null
    })
    await minimize.click()
    expect(await calls(page, 'minimize')).toHaveLength(2)
    await expect(error).toHaveCount(0)
  })

  test(`native content scrolling preserves the titlebar and appearance shortcuts in ${language}`, async ({ page }) => {
    await page.setViewportSize({ width: 900, height: 650 })
    await boot(page, language, language === 'en' ? 'light' : 'dark')
    await page.locator('.section-tab[data-section="manage"]').click()
    const connections = page.locator('.sidebar .nav-item[data-page="settingsConnections"]')
    await connections.click()
    const shell = page.locator('.main-shell')
    await expect
      .poll(() => shell.evaluate((element) => element.scrollHeight - element.clientHeight))
      .toBeGreaterThan(1000)
    const before = await page.evaluate(() => ({
      topbar: document.querySelector('.topbar')?.getBoundingClientRect().toJSON(),
      sidebar: document.querySelector('.sidebar')?.getBoundingClientRect().toJSON(),
    }))
    const bounds = await shell.boundingBox()
    if (!bounds) throw new Error('Missing native scrolling content')
    await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2)
    await page.mouse.wheel(0, 2200)
    await expect.poll(() => shell.evaluate((element) => element.scrollTop)).toBeGreaterThan(1000)
    const scroll = await shell.evaluate((element) => element.scrollTop)
    const after = await page.evaluate(() => ({
      topbar: document.querySelector('.topbar')?.getBoundingClientRect().toJSON(),
      sidebar: document.querySelector('.sidebar')?.getBoundingClientRect().toJSON(),
      rootScroll: window.scrollY,
      rootWidth: document.documentElement.clientWidth,
      viewportWidth: window.innerWidth,
      closeRight: document.querySelector('.window-close')?.getBoundingClientRect().right,
    }))
    expect(after.topbar).toEqual(before.topbar)
    expect(after.sidebar).toEqual(before.sidebar)
    expect(after.rootScroll).toBe(0)
    expect(after.rootWidth).toBe(after.viewportWidth)
    expect(after.closeRight).toBe(after.viewportWidth)

    await page.getByRole('button', { name: c.themeColor, exact: true }).click()
    await page.locator('.palette-panel').getByRole('button', { name: c.openAppearanceSettings, exact: true }).click()
    const slider = page.locator('.theme-color-field').getByRole('slider', { name: c.themeColor, exact: true })
    await expect(slider).toBeFocused()
    await expect(slider).toBeInViewport({ ratio: 1 })
    await expect.poll(() => shell.evaluate((element) => element.scrollTop)).toBeLessThan(scroll)
    expect(await page.evaluate(() => window.scrollY)).toBe(0)

    await connections.click()
    await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2)
    await page.mouse.wheel(0, 2200)
    await expect.poll(() => shell.evaluate((element) => element.scrollTop)).toBeGreaterThan(1000)
    await page.locator('.brand').click()
    await expect(page.locator('.page-heading h1')).toHaveText(c.overview)
    await expect.poll(() => shell.evaluate((element) => element.scrollTop)).toBe(0)
    expect(await page.evaluate(() => window.scrollY)).toBe(0)
  })
}

test('App modal reviews lock native content scrolling and restore it after dismissal', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 650 })
  await boot(page)
  await page.evaluate(() => {
    window.windowFixture.responses.search_resources_progressively = {
      releases: Array.from({ length: 50 }, (_, index) => ({
        guid: `fixture:${index}`,
        title: `Native scrolling release ${index}`,
        indexer: 'Fixture',
        download_url: '',
        size: 2147483648,
        seeders: 5,
        protocol: 'torrent',
        description: '',
        labels: [],
        info_hash: null,
        attributes: {},
      })),
      failures: [],
      truncated: [],
      deferred: [],
      searched: 1,
    }
  })
  await page.locator('.sidebar .nav-item[data-page="search"]').click()
  await page.getByRole('textbox', { name: en.searchResources, exact: true }).fill('Native scrolling release')
  await page.locator('.resource-search').getByRole('button', { name: en.searchAction, exact: true }).click()
  const downloads = page.locator('.table-wrap').getByRole('button', { name: en.download, exact: true })
  await expect(downloads).toHaveCount(50)
  await downloads.last().click()
  const dialog = page.getByRole('dialog', {
    name: en.confirmDownload.replace('{downloader}', 'qBittorrent'),
    exact: true,
  })
  await expect(dialog).toBeVisible()
  const shell = page.locator('.main-shell')
  const scroll = await shell.evaluate((element) => element.scrollTop)
  expect(scroll).toBeGreaterThan(1000)
  await expect(shell).toHaveCSS('overflow-y', 'hidden')
  await page.mouse.move(270, 150)
  await page.mouse.wheel(0, -1600)
  expect(await shell.evaluate((element) => element.scrollTop)).toBe(scroll)
  await dialog.getByRole('button', { name: en.cancel, exact: true }).click()
  await expect(dialog).toHaveCount(0)
  await expect(downloads.last()).toBeFocused()
  await expect(shell).toHaveCSS('overflow-y', 'auto')
  const bounds = await shell.boundingBox()
  if (!bounds) throw new Error('Missing native scrolling content')
  await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2)
  await page.mouse.wheel(0, -1600)
  await expect.poll(() => shell.evaluate((element) => element.scrollTop)).toBeLessThan(scroll)
})

test('native titlebar controls stay clickable while an HTML modal dialog is open', async ({ page }) => {
  await boot(page)
  await page.evaluate(() => {
    const dialog = document.createElement('dialog')
    dialog.id = 'native-titlebar-modal-fixture'
    dialog.innerHTML = '<p>Modal window fixture</p><button type="button">Dialog action</button>'
    document.body.append(dialog)
    dialog.showModal()
  })
  const dialog = page.locator('#native-titlebar-modal-fixture')
  await expect(dialog).toBeVisible()
  try {
    await page.getByRole('button', { name: en.maximizeWindow, exact: true }).click({ timeout: 1500 })
    await expect.poll(async () => (await calls(page, 'toggle_maximize')).length).toBe(1)
    await expect(page.getByRole('button', { name: en.restoreWindow, exact: true })).toBeVisible()
    expect(await dialog.evaluate((element) => (element as HTMLDialogElement).open)).toBe(true)
  } finally {
    await dialog.evaluate((element) => {
      ;(element as HTMLDialogElement).close()
      element.remove()
    })
  }
  await expect(page.locator('.window-controls')).toHaveCount(1)
  await expect(page.locator('.topbar .window-controls')).toHaveCount(1)
  await page.getByRole('button', { name: en.restoreWindow, exact: true }).click({ timeout: 1500 })
  await expect(page.getByRole('button', { name: en.maximizeWindow, exact: true })).toBeVisible()
  expect(await calls(page, 'toggle_maximize')).toHaveLength(2)
})

test('window controls follow the newest modal and return through the remaining modal to the header', async ({
  page,
}) => {
  await boot(page)
  await page.evaluate(() => {
    for (const id of ['early-window-modal', 'late-window-modal']) {
      const dialog = document.createElement('dialog')
      dialog.id = id
      dialog.innerHTML = `<p>${id}</p><button type="button">Dialog action</button>`
      document.body.append(dialog)
    }
    // Reverse DOM order deliberately: modal stacking follows opening order.
    ;(document.getElementById('late-window-modal') as HTMLDialogElement).showModal()
  })
  await expect(page.locator('#late-window-modal .window-controls')).toHaveCount(1)
  await page.evaluate(() => (document.getElementById('early-window-modal') as HTMLDialogElement).showModal())
  await expect(page.locator('#early-window-modal .window-controls')).toHaveCount(1)
  await expect(page.locator('.window-controls')).toHaveCount(1)
  await page.getByRole('button', { name: en.maximizeWindow, exact: true }).click({ timeout: 1500 })
  await expect(page.getByRole('button', { name: en.restoreWindow, exact: true })).toBeVisible()
  await page.evaluate(() => {
    const dialog = document.getElementById('early-window-modal') as HTMLDialogElement
    dialog.close()
    dialog.remove()
  })
  await expect(page.locator('#late-window-modal .window-controls')).toHaveCount(1)
  await page.getByRole('button', { name: en.restoreWindow, exact: true }).click({ timeout: 1500 })
  await expect(page.getByRole('button', { name: en.maximizeWindow, exact: true })).toBeVisible()
  await page.evaluate(() => {
    const dialog = document.getElementById('late-window-modal') as HTMLDialogElement
    dialog.close()
    dialog.remove()
  })
  await expect(page.locator('.topbar .window-controls')).toHaveCount(1)
  await expect(page.locator('.window-controls')).toHaveCount(1)
  expect(await calls(page, 'toggle_maximize')).toHaveLength(2)
})

test('three reverse-order modals restore window controls by opening order instead of DOM order', async ({ page }) => {
  await boot(page)
  const ids = ['first-window-modal', 'middle-window-modal', 'last-window-modal']
  await page.evaluate((ids) => {
    for (const id of ids) {
      const dialog = document.createElement('dialog')
      dialog.id = id
      dialog.innerHTML = `<p>${id}</p><button type="button">Close ${id}</button>`
      dialog.querySelector('button')?.addEventListener('click', () => dialog.close())
      document.body.append(dialog)
    }
    // All opens share one mutation batch; stacking follows opening order.
    for (const id of [...ids].reverse()) (document.getElementById(id) as HTMLDialogElement).showModal()
  }, ids)
  await expect(page.locator('#first-window-modal .window-controls')).toHaveCount(1)
  // Rewriting an older modal's open attribute does not reorder its top layer.
  await page.evaluate(() => document.getElementById('middle-window-modal')?.setAttribute('open', ''))
  await expect(page.locator('#first-window-modal .window-controls')).toHaveCount(1)
  await expect(page.locator('.window-controls')).toHaveCount(1)
  await page.getByRole('button', { name: en.maximizeWindow, exact: true }).click({ timeout: 1500 })
  await expect(page.getByRole('button', { name: en.restoreWindow, exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Close first-window-modal', exact: true }).click()
  await expect(page.locator('#middle-window-modal .window-controls')).toHaveCount(1)
  await page.evaluate(() => {
    const middle = document.getElementById('middle-window-modal') as HTMLDialogElement
    const last = document.getElementById('last-window-modal') as HTMLDialogElement
    middle.close()
    last.close()
    last.showModal()
    middle.showModal()
  })
  await expect(page.locator('#middle-window-modal .window-controls')).toHaveCount(1)
  await page.getByRole('button', { name: en.restoreWindow, exact: true }).click({ timeout: 1500 })
  await expect(page.getByRole('button', { name: en.maximizeWindow, exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Close middle-window-modal', exact: true }).click()
  await expect(page.locator('#last-window-modal .window-controls')).toHaveCount(1)
  await page.getByRole('button', { name: en.maximizeWindow, exact: true }).click({ timeout: 1500 })
  await expect(page.getByRole('button', { name: en.restoreWindow, exact: true })).toBeVisible()
  await page.evaluate((ids) => {
    // Remove the last open modal without close(), as a React unmount would.
    for (const id of ids) document.getElementById(id)?.remove()
  }, ids)
  await expect(page.locator('.topbar .window-controls')).toHaveCount(1)
  await expect(page.locator('.window-controls')).toHaveCount(1)
  await page.getByRole('button', { name: en.restoreWindow, exact: true }).click({ timeout: 1500 })
  await expect(page.getByRole('button', { name: en.maximizeWindow, exact: true })).toBeVisible()
  expect(await calls(page, 'toggle_maximize')).toHaveLength(4)
})

test('browser preview keeps the topbar without native controls or native dragging', async ({ page }) => {
  await page.goto('/')
  await expect(page.locator('.topbar')).toBeVisible()
  await expect(page.locator('.topbar')).not.toHaveClass(/native-titlebar/)
  await expect(page.locator('.window-controls')).toHaveCount(0)
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.locator('.topbar').dispatchEvent('mousedown', { button: 0, buttons: 1, detail: 1 })
  await page.locator('.topbar').dispatchEvent('mousedown', { button: 0, buttons: 1, detail: 2 })
  expect(errors).toEqual([])
})

test('blank titlebar dragging is primary-only and a double press toggles maximize once', async ({ page }) => {
  await boot(page)
  const titlebar = page.locator('.topbar')
  await titlebar.dispatchEvent('mousedown', { button: 1, buttons: 4, detail: 1 })
  await titlebar.dispatchEvent('mousedown', { button: 2, buttons: 2, detail: 1 })
  await titlebar.dispatchEvent('mousedown', { button: 0, buttons: 1, detail: 3 })
  expect(await calls(page, 'start_dragging')).toHaveLength(0)
  expect(await calls(page, 'toggle_maximize')).toHaveLength(0)
  await titlebar.dispatchEvent('mousedown', { button: 0, buttons: 1, detail: 1 })
  await expect.poll(async () => (await calls(page, 'start_dragging')).length).toBe(1)
  await titlebar.dispatchEvent('mousedown', { button: 0, buttons: 1, detail: 2 })
  await titlebar.dispatchEvent('dblclick', { button: 0, buttons: 0, detail: 2 })
  await expect(
    page.locator('.window-controls').getByRole('button', { name: en.restoreWindow, exact: true }),
  ).toBeVisible()
  expect(await calls(page, 'toggle_maximize')).toHaveLength(1)
  expect(await calls(page, 'start_dragging')).toHaveLength(1)
})

test('interactive titlebar children and palette controls never initiate dragging', async ({ page }) => {
  await boot(page)
  for (const target of [
    '.topbar .brand img',
    '.section-tab[data-section="automation"] span',
    '.topbar-tools button',
    '.window-controls button',
  ]) {
    await page.locator(target).first().dispatchEvent('mousedown', { button: 0, buttons: 1, detail: 1 })
    await page.locator(target).first().dispatchEvent('mousedown', { button: 0, buttons: 1, detail: 2 })
  }
  await page.locator('.topbar-tools').getByRole('button', { name: en.themeColor, exact: true }).click()
  const slider = page.locator('.palette-panel').getByRole('slider', { name: en.themeColor, exact: true })
  await slider.dispatchEvent('mousedown', { button: 0, buttons: 1, detail: 1 })
  await slider.dispatchEvent('mousedown', { button: 0, buttons: 1, detail: 2 })
  await page
    .locator('.palette-panel .hue-label')
    .first()
    .dispatchEvent('mousedown', { button: 0, buttons: 1, detail: 1 })
  expect(await calls(page, 'start_dragging')).toHaveLength(0)
  expect(await calls(page, 'toggle_maximize')).toHaveLength(0)
})

test('macOS borderless resize echoes do not loop through maximized state queries', async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'userAgent', { value: 'Mozilla/5.0 (Macintosh; Intel Mac OS X)' })
  })
  await boot(page)
  await expect.poll(async () => (await calls(page, 'is_maximized')).length).toBe(1)
  await page.evaluate(() => {
    window.windowFixture.emitResize(true)
    window.windowFixture.emitResize(false)
  })
  await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 200)))
  expect(await calls(page, 'is_maximized')).toHaveLength(1)
  await page.setViewportSize({ width: 1920, height: 1080 })
  await page.evaluate(() => window.windowFixture.emitResize(true))
  await expect(page.getByRole('button', { name: en.restoreWindow, exact: true })).toBeVisible()
  expect(await calls(page, 'is_maximized')).toHaveLength(2)
})

test('a late initial maximized read cannot replace a newer resize result', async ({ page }) => {
  await boot(page, 'en', 'light', { holdReads: true })
  await expect.poll(() => page.evaluate(() => window.windowFixture.reads.length)).toBe(1)
  await expect
    .poll(() =>
      page.evaluate(() =>
        [...window.windowFixture.listeners.values()].some((listener) => listener.event === 'tauri://resize'),
      ),
    )
    .toBe(true)
  await page.evaluate(() => {
    window.windowFixture.holdReads = false
    window.windowFixture.emitResize(true)
  })
  const restore = page.locator('.window-controls').getByRole('button', { name: en.restoreWindow, exact: true })
  await expect(restore).toBeVisible()
  await page.evaluate(() => window.windowFixture.reads[0]?.resolve(false))
  await expect(restore).toBeVisible()
})

test('out-of-order resize state reads preserve the latest native window state', async ({ page }) => {
  await boot(page)
  await expect(
    page.locator('.window-controls').getByRole('button', { name: en.maximizeWindow, exact: true }),
  ).toBeEnabled()
  await page.evaluate(() => {
    window.windowFixture.holdReads = true
    window.windowFixture.emitResize(false)
    window.windowFixture.emitResize(true)
  })
  await expect.poll(() => page.evaluate(() => window.windowFixture.reads.length)).toBe(2)
  await page.evaluate(() => window.windowFixture.reads[1]?.resolve(true))
  const restore = page.locator('.window-controls').getByRole('button', { name: en.restoreWindow, exact: true })
  await expect(restore).toBeVisible()
  await page.evaluate(() => window.windowFixture.reads[0]?.resolve(false))
  await expect(restore).toBeVisible()
})

test('an obsolete state read failure does not replace a newer successful window state', async ({ page }) => {
  await boot(page, 'en', 'light', { holdReads: true })
  await expect.poll(() => page.evaluate(() => window.windowFixture.reads.length)).toBe(1)
  await expect
    .poll(() =>
      page.evaluate(() =>
        [...window.windowFixture.listeners.values()].some((listener) => listener.event === 'tauri://resize'),
      ),
    )
    .toBe(true)
  await page.evaluate(() => {
    window.windowFixture.holdReads = false
    window.windowFixture.emitResize(true)
  })
  const restore = page.locator('.window-controls').getByRole('button', { name: en.restoreWindow, exact: true })
  await expect(restore).toBeVisible()
  await page.evaluate(() => window.windowFixture.reads[0]?.reject(new Error('obsolete initial state failure')))
  await expect(restore).toBeVisible()
  await expect(page.locator('.window-control-error')).toHaveCount(0)
})

test('an unfinished window operation disables controls and rejects repeated activation', async ({ page }) => {
  await boot(page)
  const controls = page.locator('.window-controls')
  await expect(controls.getByRole('button', { name: en.maximizeWindow, exact: true })).toBeEnabled()
  await page.evaluate(() => {
    window.windowFixture.holdReads = true
  })
  await controls.getByRole('button', { name: en.maximizeWindow, exact: true }).click()
  await expect.poll(() => page.evaluate(() => window.windowFixture.reads.length)).toBe(2)
  await expect(controls).toHaveAttribute('aria-busy', 'true')
  for (const button of await controls.getByRole('button').all()) {
    await expect(button).toBeDisabled()
    // Synthetic activation bypasses native disabled behavior, so the command
    // guard must also reject duplicates while its first operation is pending.
    await button.dispatchEvent('click')
  }
  expect(await calls(page, 'toggle_maximize')).toHaveLength(1)
  expect(await calls(page, 'minimize')).toHaveLength(0)
  expect(await calls(page, 'close')).toHaveLength(0)
  await page.evaluate(() => {
    for (const read of window.windowFixture.reads) read.resolve(read.value)
    window.windowFixture.holdReads = false
  })
  await expect(controls).toHaveAttribute('aria-busy', 'false')
  await expect(controls.getByRole('button', { name: en.restoreWindow, exact: true })).toBeEnabled()
})

test('window listeners unregister when the application unmounts', async ({ page }) => {
  await boot(page)
  await expect
    .poll(() =>
      page.evaluate(() =>
        [...window.windowFixture.listeners.values()].some((listener) => listener.event === 'tauri://resize'),
      ),
    )
    .toBe(true)
  const entry = await page.locator('script[type="module"][src^="/src/main.tsx"]').getAttribute('src')
  if (!entry) throw new Error('Missing desktop entry point')
  await page.evaluate(async (entry: string) => {
    const { desktopRoot } = await import(entry)
    desktopRoot?.unmount()
  }, entry)
  await expect.poll(() => page.evaluate(() => window.windowFixture.listeners.size)).toBe(0)
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          window.windowFixture.calls.filter(
            (call) => call.command === 'plugin:event|unlisten' && call.payload.event === 'tauri://resize',
          ).length,
      ),
    )
    .toBe(1)
})

test('desktop configuration uses one undecorated window with scoped control permissions', async () => {
  const native = join(__dirname, '../../native')
  const config = JSON.parse(await readFile(join(native, 'tauri.conf.json'), 'utf8'))
  const capability = JSON.parse(await readFile(join(native, 'capabilities/main.json'), 'utf8'))
  expect(config.app.windows).toHaveLength(1)
  expect(config.app.windows[0]).toMatchObject({
    label: 'main',
    decorations: false,
    resizable: true,
    minWidth: 360,
    minHeight: 360,
  })
  expect(capability.windows).toEqual(['main'])
  expect(capability.permissions).toEqual(
    expect.arrayContaining([
      'core:default',
      'core:window:allow-minimize',
      'core:window:allow-toggle-maximize',
      'core:window:allow-close',
      'core:window:allow-start-dragging',
      'core:window:allow-start-resize-dragging',
      'core:window:allow-set-fullscreen',
    ]),
  )
})
