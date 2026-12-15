import { expect, type Page, test } from '@playwright/test'
import { allPages, pagesOf, type Section, sections } from '@/app/navigation'
import type { Settings } from '@/shared/api/generated'
import { type Appearance, defaultHue } from '@/shared/appearance'
import { en, zhHans } from '@/shared/i18n'
import type { CommandPayload } from './fixtures'
import { navigate } from './navigate'

declare global {
  interface Window {
    themeFixture: {
      saved: Settings | null
      settings: Record<string, unknown>
      holdSave: boolean
      releaseSave: (() => void) | null
    }
  }
}

function storedAppearance(): Appearance {
  const stored = localStorage.getItem('moviepilot.appearance.v1')
  if (stored === null) throw new Error('Expected saved appearance preferences')
  return JSON.parse(stored) as Appearance
}

const baseSettings = {
  tmdb_url: 'https://api.themoviedb.org/3',
  prowlarr_url: '',
  qbittorrent_url: '',
  qbittorrent_username: '',
  library_path: '',
  path_mappings: [],
  language: 'en',
  theme: 'light',
  hue: defaultHue,
  media_server_url: '',
  media_server_kind: 'jellyfin',
}

/** Stub the Rust engine. `save_settings` round-trips through storage so a reload sees the saved hue. */
async function bootWith(page: Page, settings: Record<string, unknown>) {
  await page.addInitScript((seed) => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const fixture: Window['themeFixture'] = { saved: null, settings: seed, holdSave: false, releaseSave: null }
    window.themeFixture = fixture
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
          // Event registration is a plugin call and carries no CommandRequest body.
          if (command === 'plugin:event|listen') return 1
          if (command === 'plugin:event|unlisten') return
          const { type, args } = payload.command
          switch (type) {
            case 'get_settings':
              return { ...fixture.settings, hue: Number(localStorage.getItem('mp.test.hue') ?? fixture.settings.hue) }
            case 'save_settings':
              fixture.saved = structuredClone(args.settings)
              if (fixture.holdSave)
                await new Promise<void>((resolve) => {
                  fixture.releaseSave = resolve
                })
              localStorage.setItem('mp.test.hue', String(args.settings.hue))
              return null
            case 'secret_status':
              return {}
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            default:
              return []
          }
        },
      },
    })
  }, settings)
  await page.goto('/')
  await expect(page.locator('.app-shell')).toBeVisible()
}

const rootHue = (page: Page) => page.evaluate(() => document.documentElement.style.getPropertyValue('--hue').trim())
const tab = (page: Page, section: Section) => page.locator(`.section-tab[data-section="${section}"]`)

for (const language of ['en', 'zh-Hans'] as const) {
  test(`palette opens appearance settings with the unsaved hue and slider focus in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const theme = language === 'en' ? 'light' : 'dark'
    await bootWith(page, { ...baseSettings, language, theme })
    const palette = page.locator('.palette-panel')
    const settingsSlider = page.locator('.theme-color-field').getByRole('slider', { name: c.themeColor, exact: true })

    // First enter Settings from Overview, then repeat while Settings is already
    // active: both paths must move focus out of the removed floating panel.
    for (const hue of [135, 315]) {
      await page.getByRole('button', { name: c.themeColor, exact: true }).click()
      await palette.getByRole('slider', { name: c.themeColor, exact: true }).fill(String(hue))
      await palette.getByRole('button', { name: c.openAppearanceSettings, exact: true }).click()
      await expect(palette).toHaveCount(0)
      await expect(page.getByRole('heading', { name: c.settingsAppearance, exact: true })).toBeVisible()
      await expect(tab(page, 'manage')).toHaveAttribute('aria-current', 'page')
      await expect(settingsSlider).toBeFocused()
      await expect(settingsSlider).toHaveValue(String(hue))
      expect(await rootHue(page)).toBe(String(hue))
      await expect(page.locator('html')).toHaveAttribute('data-theme', theme)
      expect(await page.evaluate(() => window.themeFixture.saved)).toBe(null)
      expect((await page.evaluate(storedAppearance)).hue).toBe(defaultHue)
    }

    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect(page.getByRole('status').filter({ hasText: c.settingsSaved })).toBeVisible()
    expect(await page.evaluate(() => window.themeFixture.saved?.hue)).toBe(315)
    expect((await page.evaluate(storedAppearance)).hue).toBe(315)
  })
}

test('topbar sections switch the sidebar level-2 menu', async ({ page }) => {
  await page.goto('/')
  await expect(page.locator('.section-tab')).toHaveCount(sections.length)
  await expect(tab(page, 'media')).toHaveAttribute('aria-current', 'page')

  // Only the active section's pages are reachable in the sidebar.
  for (const pageId of pagesOf('media'))
    await expect(page.getByRole('navigation').getByRole('button', { name: en[pageId], exact: true })).toBeVisible()
  const hidden = [...pagesOf('automation'), ...pagesOf('organize'), ...pagesOf('manage')]
  for (const pageId of hidden)
    await expect(page.getByRole('navigation').getByRole('button', { name: en[pageId], exact: true })).toHaveCount(0)

  // A level-1 tab leads with its section, so the sidebar swaps wholesale.
  await tab(page, 'manage').click()
  await expect(page.getByRole('heading', { name: 'Appearance & language', exact: true })).toBeVisible()
  await expect(tab(page, 'manage')).toHaveAttribute('aria-current', 'page')
  await expect(tab(page, 'media')).not.toHaveAttribute('aria-current', 'page')
  for (const pageId of pagesOf('manage'))
    await expect(page.getByRole('navigation').getByRole('button', { name: en[pageId], exact: true })).toBeVisible()
  await expect(page.getByRole('navigation').getByRole('button', { name: 'Discover', exact: true })).toHaveCount(0)

  await tab(page, 'automation').click()
  await expect(page.getByRole('heading', { name: 'Subscriptions', exact: true })).toBeVisible()
  // Every page stays in the DOM; only the active section's pages are visible.
  await expect(page.locator('.sidebar .nav-item')).toHaveCount(allPages.length)
  await expect(page.locator('.sidebar .nav-group:not([hidden]) .nav-item')).toHaveCount(pagesOf('automation').length)
})

test('the palette slider previews the hue live, sweeps the palette and resets', async ({ page }) => {
  await bootWith(page, baseSettings)
  await expect(page.locator('.palette-panel')).toHaveCount(0)
  expect(await rootHue(page)).toBe(String(defaultHue))
  const before = await page.evaluate(() => getComputedStyle(document.documentElement).backgroundColor)

  await page.getByRole('button', { name: 'Theme color', exact: true }).click()
  const panel = page.locator('.palette-panel')
  await expect(panel).toBeVisible()

  const slider = panel.getByRole('slider', { name: 'Theme color' })
  await expect(slider).toHaveAttribute('min', '0')
  await expect(slider).toHaveAttribute('max', '360')
  await expect(slider).toHaveValue(String(defaultHue))
  await expect(panel.getByRole('button', { name: 'Reset to the default color' })).toBeDisabled()

  // Dragging the hue re-derives every brand token, including the page background.
  await slider.fill('20')
  expect(await rootHue(page)).toBe('20')
  await expect(panel.locator('.theme-color-value')).toHaveText('20°')
  await expect
    .poll(() => page.evaluate(() => getComputedStyle(document.documentElement).backgroundColor))
    .not.toBe(before)

  // The extreme must still resolve to a real color rather than an invalid token.
  await slider.fill('360')
  expect(await rootHue(page)).toBe('360')
  await expect(panel.locator('.theme-color-value')).toHaveText('360°')

  const reset = panel.getByRole('button', { name: 'Reset to the default color' })
  await expect(reset).toBeEnabled()
  await reset.click()
  expect(await rootHue(page)).toBe(String(defaultHue))
  await expect(slider).toHaveValue(String(defaultHue))
})

test('palette depth and hue rail resolve in both light and dark schemes', async ({ page }) => {
  await bootWith(page, baseSettings)
  const trigger = page.getByRole('button', { name: 'Theme color', exact: true })
  const panel = page.locator('.palette-panel')

  for (const theme of ['light', 'dark'] as const) {
    if (theme === 'dark') {
      await trigger.click()
      await page.getByRole('button', { name: 'Theme: Light', exact: true }).click()
      await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark')
    }
    await trigger.click()
    await expect(panel).toBeVisible()
    const shadow = await panel.evaluate((element) => getComputedStyle(element).boxShadow)
    // An invalid shadow expression silently becomes `none`, leaving the
    // floating panel without depth even though its CSS declaration exists.
    expect(shadow).not.toBe('none')
    expect(await page.evaluate((value) => CSS.supports('box-shadow', value), shadow)).toBe(true)
    expect(shadow).not.toContain('var(')
    const rail = panel.locator('.hue-colors span')
    await expect(rail).toHaveCount(24)
    const colors = await rail.evaluateAll((segments) =>
      segments.map((segment) => getComputedStyle(segment).backgroundColor),
    )
    expect(new Set(colors).size).toBe(24)
  }
})

for (const theme of ['light', 'dark'] as const) {
  test(`palette contrast follows the live hue in ${theme} mode`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' })
    await bootWith(page, { ...baseSettings, theme, hue: 190 })
    const trigger = page.getByRole('button', { name: 'Theme color', exact: true })
    await trigger.click()
    const panel = page.locator('.palette-panel')
    const slider = panel.getByRole('slider')
    const accents = new Set<string>()
    for (const hue of [0, 30, 60, 90, 120, 150, 180, 210, 240, 270, 300, 330, 360]) {
      await slider.fill(String(hue))
      await expect.poll(() => rootHue(page)).toBe(String(hue))
      await expect(panel.locator('output')).toHaveText(`${hue}°`)
      const readings = await page.locator('.palette-panel, [data-control="hue"]').evaluateAll((elements) => {
        const context = document.createElement('canvas').getContext('2d')
        if (!context) throw new Error('A canvas context is required to measure contrast')
        function luminance(color: string) {
          if (!context) throw new Error('A canvas context is required to measure contrast')
          context.clearRect(0, 0, 1, 1)
          context.fillStyle = color
          context.fillRect(0, 0, 1, 1)
          const rgba = context.getImageData(0, 0, 1, 1).data
          const linear = (value: number) => {
            const channel = value / 255
            return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4
          }
          return linear(rgba[0] ?? 0) * 0.2126 + linear(rgba[1] ?? 0) * 0.7152 + linear(rgba[2] ?? 0) * 0.0722
        }
        return elements.map((element) => {
          const foregroundStyle = getComputedStyle(element.querySelector('output') ?? element)
          const background = getComputedStyle(element).backgroundColor
          const foregroundLuminance = luminance(foregroundStyle.color)
          const backgroundLuminance = luminance(background)
          return {
            background,
            contrast:
              (Math.max(foregroundLuminance, backgroundLuminance) + 0.05) /
              (Math.min(foregroundLuminance, backgroundLuminance) + 0.05),
          }
        })
      })
      expect(readings).toHaveLength(2)
      for (const reading of readings) expect(reading.contrast).toBeGreaterThanOrEqual(4.5)
      accents.add(readings[0].background)
    }
    expect(accents.size).toBeGreaterThan(8)
  })
}

test('palette opening, dismissal and app center switching preserve keyboard focus', async ({ page }) => {
  await bootWith(page, baseSettings)
  const trigger = page.getByRole('button', { name: 'Theme color', exact: true })
  const appCenterTrigger = page.getByRole('button', { name: 'App center', exact: true })
  const palette = page.locator('.palette-panel')
  const appCenter = page.locator('.app-center-panel')

  await trigger.click()
  await expect(trigger).toHaveAttribute('aria-expanded', 'true')
  await expect(palette.getByRole('slider', { name: 'Theme color', exact: true })).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(palette).toHaveCount(0)
  await expect(trigger).toHaveAttribute('aria-expanded', 'false')
  await expect(trigger).toBeFocused()

  await trigger.click()
  await page.getByRole('heading', { name: 'Overview', exact: true }).click()
  await expect(palette).toHaveCount(0)
  await expect(trigger).toHaveAttribute('aria-expanded', 'false')

  await trigger.click()
  await appCenterTrigger.click()
  await expect(appCenter).toBeVisible()
  await expect(palette).toHaveCount(0)
  await expect(appCenterTrigger).toHaveAttribute('aria-expanded', 'true')
  await expect(trigger).toHaveAttribute('aria-expanded', 'false')
  await trigger.click()
  await expect(palette).toBeVisible()
  await expect(appCenter).toHaveCount(0)
  await expect(trigger).toHaveAttribute('aria-expanded', 'true')
  await expect(appCenterTrigger).toHaveAttribute('aria-expanded', 'false')
  await expect(palette.getByRole('slider', { name: 'Theme color', exact: true })).toBeFocused()
})

test('reduced motion hue preview has no computed transitions during the change', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await bootWith(page, baseSettings)
  await page.getByRole('button', { name: 'Theme color', exact: true }).click()
  const slider = page.locator('.palette-panel').getByRole('slider', { name: 'Theme color', exact: true })
  await slider.fill('40')
  await expect.poll(() => rootHue(page)).toBe('40')
  const snapshot = await page.evaluate(() => {
    const selectors = [
      'html',
      'body',
      '.palette-panel',
      '.theme-color-picker',
      '.theme-color-slider',
      '.nav-item.active',
    ]
    return {
      hue: document.documentElement.style.getPropertyValue('--hue').trim(),
      reducedMotion: matchMedia('(prefers-reduced-motion: reduce)').matches,
      transitions: selectors.flatMap((selector) => {
        const node = document.querySelector(selector)
        if (!node) throw new Error(`Expected transition target ${selector}`)
        return [null, '::before', '::after'].map((pseudo) => ({
          element: `${selector}${pseudo ?? ''}`,
          durations: getComputedStyle(node, pseudo)
            .transitionDuration.split(',')
            .map((value) => Number.parseFloat(value)),
        }))
      }),
    }
  })
  expect(snapshot.reducedMotion).toBe(true)
  expect(snapshot.hue).toBe('40')
  expect(snapshot.transitions.filter((transition) => transition.durations.some((duration) => duration !== 0))).toEqual(
    [],
  )
  // Reduced motion changes preview timing, never the save-only persistence rule.
  expect(await page.evaluate(() => window.themeFixture.saved)).toBe(null)
  expect((await page.evaluate(storedAppearance)).hue).toBe(defaultHue)
})

test('hue previews immediately and persists only with Save changes', async ({ page }) => {
  await bootWith(page, baseSettings)
  await navigate(page, 'Appearance & language')

  const slider = page.locator('.theme-color-field').getByRole('slider', { name: 'Theme color' })
  await expect(slider).toHaveValue(String(defaultHue))
  await slider.fill('150')

  // Live preview reaches the palette, but neither SQLite nor the boot cache yet.
  expect(await rootHue(page)).toBe('150')
  expect((await page.evaluate(storedAppearance)).hue).toBe(defaultHue)
  expect(await page.evaluate(() => window.themeFixture.saved)).toBe(null)

  await page.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Settings saved.' })).toBeVisible()
  expect(await page.evaluate(() => window.themeFixture.saved?.hue)).toBe(150)
  expect((await page.evaluate(storedAppearance)).hue).toBe(150)

  // A reload restores the saved hue from the engine rather than the preview.
  // Navigation resets to the overview, so reopen the settings screen first.
  await page.reload()
  await expect(page.locator('.app-shell')).toBeVisible()
  expect(await rootHue(page)).toBe('150')
  await navigate(page, 'Appearance & language')
  await expect(slider).toHaveValue('150')
})

for (const change of ['slider', 'topbar reset'] as const) {
  test(`pending appearance saves preserve a newer ${change} preview`, async ({ page }) => {
    await bootWith(page, baseSettings)
    await navigate(page, 'Appearance & language')
    const slider = page.locator('.theme-color-field').getByRole('slider', { name: 'Theme color' })
    await slider.fill('150')
    await page.evaluate(() => {
      window.themeFixture.holdSave = true
    })
    await page.getByRole('button', { name: 'Save changes', exact: true }).click()
    await page.waitForFunction(() => typeof window.themeFixture.releaseSave === 'function')
    if (change === 'slider') await slider.fill('320')
    else {
      await page.getByRole('button', { name: 'Theme color', exact: true }).click()
      await page.locator('.palette-panel').getByRole('button', { name: 'Reset to the default color' }).click()
      await page.keyboard.press('Escape')
    }
    const preview = change === 'slider' ? 320 : defaultHue
    await expect(slider).toHaveValue(String(preview))
    await page.evaluate(() => {
      const release = window.themeFixture.releaseSave
      if (!release) throw new Error('Expected the appearance save request to be pending')
      release()
    })
    await expect(page.getByRole('status').filter({ hasText: 'Settings saved.' })).toBeVisible()
    expect(await rootHue(page)).toBe(String(preview))
    await expect(slider).toHaveValue(String(preview))
    expect((await page.evaluate(storedAppearance)).hue).toBe(150)
    // A restart restores the submitted snapshot, leaving newer edits as previews.
    await page.reload()
    await expect(page.locator('.app-shell')).toBeVisible()
    expect(await rootHue(page)).toBe('150')
  })
}

for (const { language, theme, hue, labels } of [
  {
    language: 'en',
    theme: 'light',
    hue: defaultHue,
    labels: { color: 'Theme color', reset: 'Reset to the default color', settings: 'Appearance & language' },
  },
  {
    language: 'zh-Hans',
    theme: 'dark',
    hue: 150,
    labels: { color: '主题色', reset: '恢复默认颜色', settings: '外观与语言' },
  },
] as const) {
  test(`hue control, palette panel and shell render in ${language}/${theme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: theme })
    await bootWith(page, { ...baseSettings, language, theme, hue })
    expect(await rootHue(page)).toBe(String(hue))

    const paletteButton = page.getByRole('button', { name: labels.color, exact: true })
    const panel = page.locator('.palette-panel')
    await paletteButton.click()
    await expect(panel).toBeVisible()
    await expect(panel.getByRole('slider', { name: labels.color })).toHaveValue(String(hue))
    await page.screenshot({ path: `test-results/ui/theme-color-${language}-${theme}.png`, animations: 'disabled' })

    // The panel is app state and survives navigation, so close it before moving on.
    await paletteButton.click()
    await expect(panel).toHaveCount(0)

    await navigate(page, labels.settings)
    const field = page.locator('.theme-color-field')
    await expect(field.getByRole('slider', { name: labels.color })).toBeVisible()
    await page.screenshot({
      path: `test-results/ui/theme-color-settings-${language}-${theme}.png`,
      fullPage: true,
      animations: 'disabled',
    })

    if (hue !== defaultHue) {
      // Reset from the Settings instance of the control.
      await field.getByRole('button', { name: labels.reset }).click()
      expect(await rootHue(page)).toBe(String(defaultHue))
      await expect(field.getByRole('button', { name: labels.reset })).toBeDisabled()
    } else {
      await expect(field.getByRole('button', { name: labels.reset })).toBeDisabled()
    }
  })
}
