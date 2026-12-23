import { expect, test } from '@playwright/test'
import type { Settings } from '@/shared/api/generated'
import { type Appearance, defaultHue } from '@/shared/appearance'
import { en, errorKeys, localizedError, messageText, setLanguage, translate, zhHans } from '@/shared/i18n'
import type { CommandPayload } from './fixtures'
import { navigate, resolvedToken } from './navigate'

declare global {
  interface Window {
    appearanceFixture: {
      releaseBoot: (() => void) | null
      releaseSave: (() => void) | null
      submitted: Settings | null
      firstScreen: { language: string; theme: string | undefined } | null
    }
  }
}

function storedAppearance(): Appearance {
  const stored = localStorage.getItem('moviepilot.appearance.v1')
  if (stored === null) throw new Error('Expected saved appearance preferences')
  return JSON.parse(stored) as Appearance
}

test('both catalogs preserve interpolation parameters and translate download notices', () => {
  const baseKeys = (catalog: Record<string, string>) =>
    Object.keys(catalog)
      .filter(
        (key) => !/_((zero)|(one)|(other))$/.test(key) || !Object.hasOwn(catalog, key.slice(0, key.lastIndexOf('_'))),
      )
      .sort()
  const keys = baseKeys(en)
  const chinese: Record<string, string> = zhHans
  expect(baseKeys(chinese)).toEqual(keys)
  const parameters = (text: string) => [...text.matchAll(/\{(\w+)\}/g)].map((match) => match[1]).sort()
  for (const key of keys as Array<keyof typeof en>) {
    expect(chinese[key].trim(), key).not.toBe('')
    expect(parameters(chinese[key]), key).toEqual(parameters(en[key]))
  }
  expect(translate('subscriptionSearchCandidates', 0, 'en')).toBe('No candidates')
  expect(translate('subscriptionSearchCandidates', 1, 'en')).toBe('1 candidate')
  expect(translate('subscriptionSearchCandidates', 2, 'en')).toBe('2 candidates')
  expect(translate('subscriptionSearchCandidates', 1, 'zh-Hans')).toBe('1 个候选资源')
  setLanguage('zh-Hans')
  expect(messageText('English fallback', { kind: 'download_completed', title: 'A Film' })).toBe('下载已完成：A Film')
  expect(
    messageText('English fallback', { kind: 'download_needs_review', title: 'A Film', code: 'authentication' }),
  ).toContain('服务拒绝了凭据')
  setLanguage('en')
  expect(messageText('English fallback', { kind: 'download_completed', title: 'A Film' })).toBe(
    'Download completed: A Film',
  )
  for (const language of ['en', 'zh-Hans'] as const) {
    setLanguage(language)
    const catalog = language === 'en' ? en : zhHans
    for (const [code, key] of Object.entries(errorKeys)) {
      expect(localizedError(code, 'Untranslated provider error'), `${language}: ${code}`).toBe(catalog[key])
    }
    expect(
      messageText('English organization failure', {
        kind: 'error',
        code: 'music_organization_collision',
        message: 'A destination already exists.',
      }),
    ).toBe(catalog.musicOrganizationCollision)
    expect(localizedError('custom_provider_error', 'Provider details')).toBe('Provider details')
  }
  setLanguage('en')
})

for (const language of ['en', 'zh-Hans'] as const) {
  for (const theme of ['light', 'dark'] as const) {
    test(`${language} ${theme} appearance keeps readable controls against the opposite OS theme`, async ({ page }) => {
      await page.emulateMedia({ colorScheme: theme === 'light' ? 'dark' : 'light' })
      await page.addInitScript(
        (appearance) => {
          localStorage.setItem('moviepilot.appearance.v1', JSON.stringify(appearance))
        },
        { language, theme },
      )
      await page.goto('/')
      await expect(page.locator('html')).toHaveAttribute('lang', language)
      await expect(page.locator('html')).toHaveAttribute('data-theme', theme)
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme)
      const chinese = language === 'zh-Hans'
      await navigate(page, chinese ? '外观与语言' : 'Appearance & language')
      await expect(page.getByRole('combobox', { name: chinese ? '主题' : 'Theme', exact: true })).toHaveValue(theme)
      await expect(page.getByRole('combobox', { name: chinese ? '语言' : 'Language', exact: true })).toHaveValue(
        language,
      )
      const c = chinese ? zhHans : en
      for (const [label, minimum] of [
        [c.settingsAppearance, 4],
        [c.settingsConnections, 12],
        [c.settingsOrganization, 4],
      ] as const) {
        await navigate(page, label)
        // Measure rendered styles, including inherited backgrounds, rather than comparing palette declarations.
        const contrasts = await page.evaluate(() => {
          // Computed colors now come back in the declared color space (oklch), so
          // parsing the numbers as 0-255 rgb channels measures nonsense. Paint the
          // color through a canvas instead: fillStyle accepts any CSS color and the
          // readback is always 8-bit sRGB.
          const canvas = document.createElement('canvas')
          canvas.width = canvas.height = 1
          const context = canvas.getContext('2d')
          if (!context) throw new Error('A canvas context is required to measure contrast')
          const toSrgb = (color: string) => {
            context.clearRect(0, 0, 1, 1)
            context.fillStyle = color
            context.fillRect(0, 0, 1, 1)
            const [r, g, b] = context.getImageData(0, 0, 1, 1).data
            if (r === undefined || g === undefined || b === undefined) throw new Error('Expected RGB pixel data')
            return [r, g, b] as const
          }
          const luminance = (color: string) => {
            const linear = (value: number) => {
              const channel = value / 255
              return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4
            }
            const [r, g, b] = toSrgb(color)
            return linear(r) * 0.2126 + linear(g) * 0.7152 + linear(b) * 0.0722
          }
          const contrast = (a: string, b: string) => {
            const first = luminance(a),
              second = luminance(b)
            return (Math.max(first, second) + 0.05) / (Math.min(first, second) + 0.05)
          }
          const background = (element: Element): string => {
            const color = getComputedStyle(element).backgroundColor
            return color === 'rgba(0, 0, 0, 0)' && element.parentElement ? background(element.parentElement) : color
          }
          return [
            '.settings-section-heading p',
            '.settings-save p',
            '.settings-save .settings-submit',
            '.service-letter.tmdb',
            '.service-letter.prowlarr',
            '.service-letter.jellyfin',
            '.stat-icon.green',
            '.stat-icon.purple',
            '.stat-icon.amber',
            '.settings-form label',
            '.service-footer small',
            '.service-footer .text-button',
            '.service-form-heading .badge',
            '.settings-form select',
            '.settings-form input[type="url"]',
            '.settings-form textarea',
          ].flatMap((selector) =>
            Array.from(document.querySelectorAll(selector)).map((element) => {
              const style = getComputedStyle(element),
                bg = background(element)
              const control = element.closest('.fui-Input') ?? element
              return {
                selector,
                fontSize: Number.parseFloat(style.fontSize),
                text: contrast(style.color, bg),
                border: element.matches('input,select,textarea')
                  ? contrast(getComputedStyle(control).borderTopColor, bg)
                  : null,
              }
            }),
          )
        })
        expect(contrasts.length).toBeGreaterThan(minimum)
        for (const result of contrasts) {
          if (result.selector.startsWith('.service-')) {
            expect(result.fontSize, result.selector).toBeGreaterThanOrEqual(
              result.selector.includes('.badge') ? 12 : 13,
            )
          }
          expect(result.text, `${result.selector} text contrast`).toBeGreaterThanOrEqual(4.5)
          if (result.border !== null)
            expect(result.border, `${result.selector} border contrast`).toBeGreaterThanOrEqual(3)
        }
      }
      await navigate(page, c.settingsOrganization)
      const automaticMovies = page.getByRole('checkbox', { name: c.libraryAutoMatchMovies, exact: true })
      await expect(automaticMovies).toBeVisible()
      await expect(automaticMovies).not.toBeChecked()
      await automaticMovies.locator('..').screenshot({
        path: `test-results/ui/automatic-movie-matching-${language}-${theme}.png`,
        animations: 'disabled',
      })
      const automaticTv = page.getByRole('checkbox', { name: c.libraryAutoMatchTv, exact: true })
      await expect(automaticTv).toBeVisible()
      await expect(automaticTv).not.toBeChecked()
      await page.screenshot({
        path: `test-results/ui/automatic-tv-matching-${language}-${theme}.png`,
        animations: 'disabled',
      })
      await navigate(page, c.settingsAppearance)
      await page.screenshot({ path: `test-results/ui/appearance-${language}-${theme}.png`, animations: 'disabled' })
      await page.reload()
      await expect(page.locator('html')).toHaveAttribute('lang', language)
      await expect(page.locator('html')).toHaveAttribute('data-theme', theme)
    })
  }
}

test('cached appearance applies while the application module is still loading', async ({ page }) => {
  await page.emulateMedia({ colorScheme: 'light' })
  await page.addInitScript(() => {
    localStorage.setItem('moviepilot.appearance.v1', JSON.stringify({ language: 'zh-Hans', theme: 'dark' }))
  })
  let releaseModule!: () => void
  const moduleReady = new Promise<void>((resolve) => {
    releaseModule = resolve
  })
  let requested = false
  await page.route(
    (url) => url.pathname === '/src/app/App.tsx',
    async (route) => {
      requested = true
      await moduleReady
      await route.continue()
    },
  )
  try {
    await page.goto('/', { waitUntil: 'commit' })
    await expect.poll(() => requested).toBe(true)
    await expect(page.locator('html')).toHaveAttribute('lang', 'zh-Hans')
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark')
    await expect(page.locator('html')).toHaveCSS('color-scheme', 'dark')
    await expect(page.locator('html')).toHaveCSS('background-color', await resolvedToken(page, '--bg'))
    await expect(page.locator('.app-shell')).toHaveCount(0)
  } finally {
    releaseModule()
  }
  await expect(page.getByRole('heading', { name: '总览' })).toBeVisible()
})

test('saved appearance precedes the first screen and saving captures only submitted preferences', async ({ page }) => {
  await page.emulateMedia({ colorScheme: 'light' })
  await page.addInitScript(() => {
    localStorage.setItem('moviepilot.appearance.v1', JSON.stringify({ language: 'en', theme: 'light' }))
    Object.defineProperty(window, 'isTauri', { value: true })
    const fixture: Window['appearanceFixture'] = {
      releaseBoot: null,
      releaseSave: null,
      submitted: null,
      firstScreen: null,
    }
    window.appearanceFixture = fixture
    new MutationObserver(() => {
      if (document.querySelector('.app-shell') && !fixture.firstScreen) {
        fixture.firstScreen = { language: document.documentElement.lang, theme: document.documentElement.dataset.theme }
      }
    }).observe(document, { childList: true, subtree: true })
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
          switch (payload.command.type) {
            case 'get_settings':
              await new Promise<void>((resolve) => {
                fixture.releaseBoot = resolve
              })
              return {
                tmdb_url: 'https://api.themoviedb.org/3',
                prowlarr_url: '',
                qbittorrent_url: '',
                qbittorrent_username: '',
                library_path: '',
                path_mappings: [],
                language: 'zh-Hans',
                theme: 'dark',
                media_server_url: '',
                media_server_kind: 'jellyfin',
              }
            case 'secret_status':
              return {}
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'save_settings':
              fixture.submitted = structuredClone(payload.command.args.settings)
              await new Promise<void>((resolve) => {
                fixture.releaseSave = resolve
              })
              return null
            default:
              return []
          }
        },
      },
    })
  })
  await page.goto('/')
  await expect.poll(() => page.evaluate(() => typeof window.appearanceFixture?.releaseBoot)).toBe('function')
  await expect(page.locator('.app-shell')).toHaveCount(0)
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light')
  await page.evaluate(() => {
    const release = window.appearanceFixture.releaseBoot
    if (!release) throw new Error('Expected the startup request to be pending')
    release()
  })
  await expect(page.getByRole('heading', { name: '总览' })).toBeVisible()
  expect(await page.evaluate(() => window.appearanceFixture.firstScreen)).toEqual({
    language: 'zh-Hans',
    theme: 'dark',
  })
  await navigate(page, '外观与语言')
  await page.getByRole('combobox', { name: '语言', exact: true }).selectOption('en')
  await page.getByRole('combobox', { name: 'Theme', exact: true }).selectOption('light')
  expect(await page.evaluate(storedAppearance)).toEqual({
    language: 'zh-Hans',
    theme: 'dark',
    hue: defaultHue,
  })
  await page.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect.poll(() => page.evaluate(() => typeof window.appearanceFixture.releaseSave)).toBe('function')
  // Further edits while the IPC request is pending remain an unsaved preview.
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('system')
  await page.evaluate(() => {
    const release = window.appearanceFixture.releaseSave
    if (!release) throw new Error('Expected the appearance save request to be pending')
    release()
  })
  await expect(page.getByRole('status').filter({ hasText: '设置已保存。' })).toBeVisible()
  expect(await page.evaluate(storedAppearance)).toEqual({
    language: 'en',
    theme: 'light',
    hue: defaultHue,
  })
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'system')
})

for (const storage of ['corrupt', 'unavailable']) {
  test(`appearance startup survives ${storage} cache storage`, async ({ page }) => {
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.emulateMedia({ colorScheme: 'dark' })
    await page.addInitScript((storage) => {
      if (storage === 'corrupt') localStorage.setItem('moviepilot.appearance.v1', '{invalid json')
      else {
        for (const method of ['getItem', 'setItem'])
          Object.defineProperty(Storage.prototype, method, {
            value: () => {
              throw new DOMException('Storage unavailable', 'SecurityError')
            },
          })
      }
    }, storage)
    await page.goto('/')
    await expect(page.getByRole('heading', { name: 'Overview' })).toBeVisible()
    await expect(page.locator('html')).toHaveAttribute('lang', 'en')
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'system')
    await expect(page.locator('html')).toHaveCSS('color-scheme', 'dark')
    await navigate(page, 'Appearance & language')
    await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
    await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('light')
    await expect(page.locator('html')).toHaveCSS('color-scheme', 'light')
    await expect(page.getByRole('heading', { name: '外观与语言', exact: true })).toBeVisible()
    expect(errors).toEqual([])
  })
}
