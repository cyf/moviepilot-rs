import { expect, type Page, test } from '@playwright/test'
import { pagesOf, settingsPages } from '../../src/app/navigation'
import { defaultHue } from '../../src/shared/appearance'
import { en, zhHans } from '../../src/shared/i18n'

async function boot(
  page: Page,
  language: 'en' | 'zh-Hans',
  theme: 'light' | 'dark' = language === 'en' ? 'light' : 'dark',
) {
  await page.addInitScript(
    ({ language, theme }) => {
      localStorage.setItem('moviepilot.appearance.v1', JSON.stringify({ language, theme, hue: 250 }))
    },
    { language, theme },
  )
  await page.goto('/')
  await expect(page.locator('.app-shell')).toBeVisible()
}

async function expectWithinViewport(page: Page, selector: string) {
  const bounds = await page.locator(selector).boundingBox()
  const viewport = page.viewportSize()
  expect(bounds).not.toBeNull()
  expect(viewport).not.toBeNull()
  if (!bounds || !viewport) throw new Error(`Missing viewport or bounds for ${selector}`)
  expect(bounds.x, `${selector} left edge`).toBeGreaterThanOrEqual(0)
  expect(bounds.y, `${selector} top edge`).toBeGreaterThanOrEqual(0)
  expect(bounds.x + bounds.width, `${selector} right edge`).toBeLessThanOrEqual(viewport.width)
  expect(bounds.y + bounds.height, `${selector} bottom edge`).toBeLessThanOrEqual(viewport.height)
}

async function openScrolledSettings(page: Page) {
  await page.locator('.section-tab[data-section="manage"]').click()
  await page.locator('.sidebar .nav-item[data-page="settingsConnections"]').click()
  await page.evaluate(async () => {
    await document.fonts.ready
    window.scrollTo(0, document.documentElement.scrollHeight)
  })
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeGreaterThan(1000)
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`sidebar width persists independently of the mobile drawer in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await boot(page, language)
    await page.locator('.section-tab[data-section="manage"]').click()
    const sidebar = page.locator('.sidebar')
    const toggle = page.getByRole('button', { name: c.collapseSidebar, exact: true })
    const main = page.locator('main')
    const originalWidth = await main.evaluate((el) => el.clientWidth)
    for (const label of [c.manageGeneral, c.manageServices, c.manageRules])
      await expect(sidebar.getByText(label, { exact: true })).toBeVisible()
    await toggle.press('Enter')
    const expand = page.getByRole('button', { name: c.expandSidebar, exact: true })
    await expect(expand).toHaveAttribute('aria-expanded', 'false')
    expect(await main.evaluate((el) => el.clientWidth)).toBeGreaterThan(originalWidth)
    const sites = sidebar.getByRole('button', { name: c.sites, exact: true })
    await expect(sites).toHaveAttribute('title', c.sites)
    await expect(sites.locator('svg')).toBeVisible()
    await expect(sites.getByText(c.sites)).toBeHidden()
    await sites.press('Enter')
    await expect(sites).toHaveAttribute('aria-current', 'page')
    await page.screenshot({ path: `test-results/ui/sidebar-compact-${language}.png`, animations: 'disabled' })
    await page.reload()
    await expect(expand).toBeVisible()
    await expand.focus()
    await page.setViewportSize({ width: 360, height: 700 })
    const drawer = page.getByRole('button', { name: c.openNavigation })
    await expect(drawer).toBeFocused()
    await drawer.click()
    await expect(sidebar.getByText(c.overview, { exact: true })).toBeVisible()
    await page.setViewportSize({ width: 1100, height: 700 })
    await expect(expand).toBeVisible()
    await expand.click()
    await expect(sidebar.getByText(c.overview, { exact: true })).toBeVisible()
    await page.reload()
    await expect(toggle).toHaveAttribute('aria-expanded', 'true')
  })

  test(`connections menu jumps to a provider and to remote access in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await boot(page, language)
    await page.locator('.section-tab[data-section="manage"]').click()
    await page.locator('.sidebar .nav-item[data-page="settingsConnections"]').click()
    const jump = page.getByRole('button', { name: c.jumpToSetting, exact: true })
    await jump.press('Enter')
    const provider = page.getByRole('menuitem', { name: 'Prowlarr', exact: true })
    await expect(provider).toBeVisible()
    await page.screenshot({ path: `test-results/ui/settings-jump-${language}.png`, animations: 'disabled' })
    await provider.click()
    const field = page
      .locator('.service-form')
      .filter({ has: page.getByRole('heading', { name: 'Prowlarr' }) })
      .locator('input')
      .first()
    await expect(field).toBeFocused()
    await expect(field).toBeInViewport({ ratio: 1 })
    await page.setViewportSize({ width: 360, height: 480 })
    await jump.click()
    await page.getByRole('menuitem', { name: c.mcpTitle, exact: true }).press('Enter')
    const remote = page.getByRole('button', { name: c.mcpTitle, exact: true })
    await expect(remote).toBeFocused()
    await expect(remote).toBeInViewport({ ratio: 1 })
  })

  test(`settings pages open directly from Manage in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await boot(page, language)
    await page.locator('.section-tab[data-section="manage"]').click()
    const sidebar = page.locator('.sidebar')
    for (const route of settingsPages) {
      const entry = sidebar.getByRole('button', { name: c[route], exact: true })
      await entry.click()
      await expect(entry).toHaveAttribute('aria-current', 'page')
      await expect(page.getByRole('heading', { name: c[route], level: 1, exact: true })).toBeVisible()
      await expect(page.locator('main').getByRole('navigation')).toHaveCount(0)
      const fields = page.locator('main').getByRole('combobox', { name: c.language, exact: true })
      await expect(fields).toHaveCount(route === 'settingsAppearance' ? 1 : 0)
      await page.screenshot({ path: `test-results/ui/${route}-${language}.png`, animations: 'disabled' })
      if (route === 'settingsConnections') {
        await page.setViewportSize({ width: 360, height: 720 })
        const tmdb = page.locator('.service-form').filter({ has: page.getByRole('heading', { name: 'TMDB' }) })
        const footer = tmdb.locator('.service-footer')
        await expect(footer.getByRole('button')).toBeVisible()
        expect(await footer.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true)
        await tmdb.screenshot({ path: `test-results/ui/connections-360-${language}.png`, animations: 'disabled' })
        await page.setViewportSize({ width: 1440, height: 1000 })
      }
    }
    await sidebar.getByRole('button', { name: c.settingsAppearance, exact: true }).click()
    await page.setViewportSize({ width: 360, height: 700 })
    await expect(page.locator('.setting-row')).toHaveCount(3)
    for (const control of ['.setting-row select', '.theme-color-inline input']) {
      for (const element of await page.locator(control).all()) await expect(element).toBeInViewport({ ratio: 1 })
    }
    await page.screenshot({ path: `test-results/ui/settings-360-${language}.png`, animations: 'disabled' })
  })

  for (const theme of ['light', 'dark'] as const) {
    for (const width of [360, 900]) {
      test(`section focus outline remains visible in ${theme} ${language} at ${width}px`, async ({ page }) => {
        await page.setViewportSize({ width, height: 650 })
        await page.emulateMedia({ forcedColors: 'none', colorScheme: theme, reducedMotion: 'reduce' })
        await boot(page, language, theme)

        // Move from the home link through Workspace to Automation using the
        // keyboard. Selection stays on Workspace, so its background cannot
        // disguise a missing focus indicator on the next section.
        await page.locator('.brand').focus()
        await page.keyboard.press('Tab')
        await page.keyboard.press('Tab')
        const automation = page.locator('.section-tab[data-section="automation"]')
        await expect(automation).toBeFocused()
        await expect(page.locator('.section-tab[data-section="media"]')).toHaveAttribute('aria-current', 'page')
        await expect(automation).not.toHaveAttribute('aria-current', 'page')

        const geometry = await automation.evaluate((button) => {
          const navigation = button.closest<HTMLElement>('.section-nav')
          if (!navigation) throw new Error('Missing section navigation')
          const style = getComputedStyle(button)
          const bounds = button.getBoundingClientRect()
          const clip = navigation.getBoundingClientRect()
          const outlineWidth = Number.parseFloat(style.outlineWidth)
          const expansion = outlineWidth + Number.parseFloat(style.outlineOffset)
          return {
            focusVisible: button.matches(':focus-visible'),
            outlineWidth,
            outlineStyle: style.outlineStyle,
            outline: {
              left: bounds.left - expansion,
              top: bounds.top - expansion,
              right: bounds.right + expansion,
              bottom: bounds.bottom + expansion,
            },
            clip: {
              left: clip.left + navigation.clientLeft,
              top: clip.top + navigation.clientTop,
              right: clip.left + navigation.clientLeft + navigation.clientWidth,
              bottom: clip.top + navigation.clientTop + navigation.clientHeight,
            },
          }
        })
        const screenshot = test.info().outputPath('section-focus.png')
        await page.screenshot({ path: screenshot, animations: 'disabled', clip: { x: 0, y: 0, width, height: 120 } })
        await test.info().attach('section keyboard focus', { path: screenshot, contentType: 'image/png' })

        expect(geometry.focusVisible).toBe(true)
        expect(geometry.outlineStyle).not.toBe('none')
        expect(geometry.outlineWidth).toBeGreaterThan(0)
        // Compare the painted outline's actual extent with the scrollport,
        // allowing fractional layout rounding. A CSS declaration alone cannot
        // prove that the focus indicator escapes ancestor clipping.
        expect(geometry.outline.left, 'focus outline left edge').toBeGreaterThanOrEqual(geometry.clip.left - 0.5)
        expect(geometry.outline.top, 'focus outline top edge').toBeGreaterThanOrEqual(geometry.clip.top - 0.5)
        expect(geometry.outline.right, 'focus outline right edge').toBeLessThanOrEqual(geometry.clip.right + 0.5)
        expect(geometry.outline.bottom, 'focus outline bottom edge').toBeLessThanOrEqual(geometry.clip.bottom + 0.5)
      })
    }
  }

  for (const theme of ['light', 'dark'] as const) {
    for (const width of [720, 1440]) {
      test(`sidebar focus outline stays visible while scrolling in ${theme} ${language} at ${width}px`, async ({
        page,
      }) => {
        // Short windows force the page list to scroll, including in the drawer.
        await page.setViewportSize({ width, height: 248 })
        await page.emulateMedia({ forcedColors: 'none', colorScheme: theme, reducedMotion: 'reduce' })
        await boot(page, language, theme)
        const sidebar = page.locator('.sidebar')
        if (width === 720) {
          await page.locator('.mobile-menu-button').focus()
          await page.keyboard.press('Enter')
        } else {
          await sidebar.locator('.nav-item[data-page="discover"]').focus()
          await page.keyboard.press('Shift+Tab')
        }

        for (const [index, target] of pagesOf('media').entries()) {
          if (index > 0) await page.keyboard.press('Tab')
          const item = sidebar.locator(`.nav-item[data-page="${target}"]`)
          await expect(item).toBeFocused()
          if (target !== 'overview' && target !== 'search') continue
          const geometry = await item.evaluate((button) => {
            const navigation = button.closest<HTMLElement>('nav')
            if (!navigation) throw new Error('Missing sidebar navigation')
            const style = getComputedStyle(button)
            const bounds = button.getBoundingClientRect()
            const clip = navigation.getBoundingClientRect()
            const outlineWidth = Number.parseFloat(style.outlineWidth)
            const expansion = outlineWidth + Number.parseFloat(style.outlineOffset)
            return {
              focusVisible: button.matches(':focus-visible'),
              outlineWidth,
              outlineStyle: style.outlineStyle,
              scrolls: navigation.scrollHeight > navigation.clientHeight,
              outline: {
                left: bounds.left - expansion,
                top: bounds.top - expansion,
                right: bounds.right + expansion,
                bottom: bounds.bottom + expansion,
              },
              clip: {
                left: clip.left + navigation.clientLeft,
                top: clip.top + navigation.clientTop,
                right: clip.left + navigation.clientLeft + navigation.clientWidth,
                bottom: clip.top + navigation.clientTop + navigation.clientHeight,
              },
            }
          })
          expect(geometry.focusVisible).toBe(true)
          expect(geometry.outlineStyle).not.toBe('none')
          expect(geometry.outlineWidth).toBeGreaterThan(0)
          expect(geometry.scrolls).toBe(true)
          expect(geometry.outline.left, `${target} focus left edge`).toBeGreaterThanOrEqual(geometry.clip.left - 0.5)
          expect(geometry.outline.top, `${target} focus top edge`).toBeGreaterThanOrEqual(geometry.clip.top - 0.5)
          expect(geometry.outline.right, `${target} focus right edge`).toBeLessThanOrEqual(geometry.clip.right + 0.5)
          expect(geometry.outline.bottom, `${target} focus bottom edge`).toBeLessThanOrEqual(geometry.clip.bottom + 0.5)
        }
      })
    }
  }

  test(`system contrast keeps the selected section and page distinct from keyboard focus in ${language}`, async ({
    page,
  }) => {
    await page.emulateMedia({
      forcedColors: 'active',
      colorScheme: language === 'en' ? 'light' : 'dark',
      reducedMotion: 'reduce',
    })
    await boot(page, language)
    const automation = page.locator('.section-tab[data-section="automation"]')
    await automation.click()
    await expect(automation).toHaveAttribute('aria-current', 'page')
    const subscriptions = page.locator('.sidebar .nav-item[data-page="subscriptions"]')
    await expect(subscriptions).toHaveAttribute('aria-current', 'page')

    // Forced colors removes the hue wash, so rendered markers must still
    // contrast with the controls and remain separate from the focus outline.
    for (const [control, edge] of [
      [automation, 'borderBottom'],
      [subscriptions, 'borderLeft'],
    ] as const) {
      const marker = await control.evaluate((element, edge) => {
        const style = getComputedStyle(element, '::after')
        return {
          content: style.content,
          width: style.getPropertyValue(edge === 'borderBottom' ? 'border-bottom-width' : 'border-left-width'),
          color: style.getPropertyValue(edge === 'borderBottom' ? 'border-bottom-color' : 'border-left-color'),
          background: getComputedStyle(element).backgroundColor,
        }
      }, edge)
      expect(marker.content).not.toBe('none')
      expect(Number.parseFloat(marker.width)).toBeGreaterThan(0)
      expect(marker.color).not.toBe(marker.background)
    }
    // Keep selection on Automation while moving keyboard focus to System.
    await page.keyboard.press('Tab')
    const organize = page.locator('.section-tab[data-section="organize"]')
    await expect(organize).toBeFocused()
    await expect(organize).toHaveCSS('outline-style', 'solid')
    await expect(organize).toHaveCSS('outline-offset', '-2px')
    await expect(automation).toHaveAttribute('aria-current', 'page')
    await expect(organize).not.toHaveAttribute('aria-current', 'page')
    await page.screenshot({
      path: `test-results/ui/navigation-system-contrast-${language}.png`,
      animations: 'disabled',
    })
  })

  test(`sidebar accepts clicks on its first rendered frame in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await page.emulateMedia({ reducedMotion: 'no-preference' })
    await boot(page, language)
    await page.evaluate(() => document.fonts.ready)
    const sidebar = page.locator('.sidebar')
    const music = sidebar.locator('.nav-item[data-page="music"]')
    const before = await music.boundingBox()
    if (!before) throw new Error('Missing Music navigation bounds')
    await page.mouse.move(before.x + before.width / 2, before.y + before.height / 2)
    await page.mouse.down()
    await expect(music).toBeFocused()
    const after = await music.boundingBox()
    if (!after) throw new Error('Missing Music navigation bounds after the delay')
    await page.mouse.up()
    expect(after.y).toBe(before.y)
    await expect(music).toHaveAttribute('aria-current', 'page')
    await expect(page.locator('.page-heading h1')).toHaveText(c.music)
    await expect(page.getByRole('region', { name: c.music, exact: true })).toBeVisible()
  })

  for (const route of ['topbar', 'sidebar', 'app-center'] as const) {
    test(`changing pages through ${route} starts below the topbar in ${language}`, async ({ page }) => {
      const c = language === 'en' ? en : zhHans
      await boot(page, language)
      await openScrolledSettings(page)
      if (route === 'topbar') await page.locator('.section-tab[data-section="media"]').click()
      else if (route === 'sidebar') await page.locator('.sidebar .nav-item[data-page="notifications"]').click()
      else {
        await page.getByRole('button', { name: c.appCenter, exact: true }).click()
        await page.locator('.app-center-entry').filter({ hasText: c.overview }).click()
        await expect(page.locator('main')).toBeFocused()
        await expect(page.locator('.app-center-panel')).toHaveCount(0)
      }
      await expect(page.locator('.page-heading h1')).toHaveText(route === 'sidebar' ? c.notifications : c.overview)
      await expect.poll(() => page.evaluate(() => window.scrollY)).toBe(0)
      const topbar = await page.locator('.topbar').boundingBox()
      const heading = await page.locator('.page-heading h1').boundingBox()
      if (!topbar || !heading) throw new Error('Missing navigation bounds')
      expect(heading.y).toBeGreaterThanOrEqual(topbar.y + topbar.height)
    })
  }

  for (const route of ['sidebar', 'app-center'] as const) {
    test(`reselecting settings through ${route} preserves its scroll and visible focus in ${language}`, async ({
      page,
    }) => {
      const c = language === 'en' ? en : zhHans
      await boot(page, language)
      await openScrolledSettings(page)
      const scroll = await page.evaluate(() => window.scrollY)
      if (route === 'sidebar') {
        const active = page.locator('.sidebar .nav-item[data-page="settingsConnections"]')
        await active.click()
        await expect(active).toBeFocused()
      } else {
        await page.getByRole('button', { name: c.appCenter, exact: true }).click()
        await page
          .locator('.app-center-panel')
          .getByRole('button', { name: c.settingsConnections, exact: true })
          .click()
        await expect(page.locator('main')).toBeFocused()
        await expect(page.locator('.app-center-panel')).toHaveCount(0)
      }
      await expect(page.locator('.page-heading h1')).toHaveText(c.settingsConnections)
      await expect.poll(() => page.evaluate(() => window.scrollY)).toBe(scroll)
    })
  }

  for (const kind of ['palette', 'app-center'] as const) {
    test(`pointer wheel reaches the last ${kind} control in a short narrow ${language} window`, async ({ page }) => {
      const c = language === 'en' ? en : zhHans
      await page.setViewportSize({ width: 360, height: 360 })
      await boot(page, language)
      await page.getByRole('button', { name: kind === 'palette' ? c.themeColor : c.appCenter, exact: true }).click()
      const panel = page.locator(`.${kind}-panel`)
      await expect(panel).toHaveCSS('overflow-y', 'auto')
      const initial = await panel.evaluate((element) => ({
        scrollTop: element.scrollTop,
        overflows: element.scrollHeight > element.clientHeight,
      }))
      if (kind === 'app-center') expect(initial.overflows).toBe(true)
      expect(initial.scrollTop).toBe(0)
      const bounds = await panel.boundingBox()
      if (!bounds) throw new Error(`Missing bounds for ${kind} panel`)
      await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2)
      // A real wheel gesture must scroll the panel. Focus and scrollTop writes
      // can also scroll overflow:hidden, masking a broken CSS cascade.
      await page.mouse.wheel(0, 5000)
      if (initial.overflows) await expect.poll(() => panel.evaluate((element) => element.scrollTop)).toBeGreaterThan(0)
      const lastControl =
        kind === 'palette'
          ? panel.getByRole('button', { name: c.openAppearanceSettings, exact: true })
          : panel.locator('.app-center-entry').last()
      await expect(lastControl).toBeInViewport({ ratio: 1 })
      await expectWithinViewport(page, `.${kind}-panel`)
    })
  }

  test(`appearance settings action stays keyboard reachable in a short narrow ${language} window`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await page.setViewportSize({ width: 360, height: 360 })
    await boot(page, language)
    await page.getByRole('button', { name: c.themeColor, exact: true }).click()
    const palette = page.locator('.palette-panel')
    const slider = palette.getByRole('slider', { name: c.themeColor, exact: true })
    await expect(slider).toBeFocused()
    await page.keyboard.press('ArrowRight')
    const action = palette.getByRole('button', { name: c.openAppearanceSettings, exact: true })
    await page.keyboard.press('Tab')
    await expect(action).toBeFocused()
    await expect(action).toBeInViewport({ ratio: 1 })
    await expectWithinViewport(page, '.palette-panel')
    await page.keyboard.press('Enter')
    await expect(palette).toHaveCount(0)
    const settingsSlider = page.locator('.theme-color-field').getByRole('slider', { name: c.themeColor, exact: true })
    await expect(settingsSlider).toBeFocused()
    await expect(settingsSlider).toBeInViewport({ ratio: 1 })
    await expect(settingsSlider).toHaveValue(String(defaultHue + 1))
    const cachedAppearance = await page.evaluate(() => localStorage.getItem('moviepilot.appearance.v1'))
    if (!cachedAppearance) throw new Error('Appearance cache was not persisted')
    expect(JSON.parse(cachedAppearance).hue).toBe(defaultHue)
  })

  test(`resizing closes the navigation drawer and keeps focus on visible controls in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await page.setViewportSize({ width: 720, height: 900 })
    await boot(page, language)
    const menu = page.getByRole('button', { name: c.openNavigation, exact: true })
    const sidebar = page.locator('.sidebar')
    const activePage = sidebar.locator('.nav-item[data-page="overview"]')
    await menu.click()
    await expect(menu).toHaveAttribute('aria-expanded', 'true')
    await expect(activePage).toBeFocused()
    await page.setViewportSize({ width: 1440, height: 900 })
    await expect(sidebar).toBeVisible()
    await expect(sidebar).not.toHaveClass(/open/)
    await expect(page.locator('.sidebar-scrim')).toHaveCount(0)
    await expect(activePage).toBeFocused()
    await page.setViewportSize({ width: 720, height: 900 })
    await expect(sidebar).toBeHidden()
    await expect(menu).toHaveAttribute('aria-expanded', 'false')
    await expect(menu).toBeFocused()
    await page.setViewportSize({ width: 1440, height: 900 })
    await expect(menu).toBeHidden()
    await expect(activePage).toBeFocused()
  })

  for (const width of [360, 720]) {
    test(`icon-only brand returns to the workspace by keyboard at ${width}px in ${language}`, async ({ page }) => {
      const c = language === 'en' ? en : zhHans
      await page.setViewportSize({ width, height: 360 })
      await boot(page, language)
      await page.locator('.section-tab[data-section="automation"]').click()
      await expect(page.locator('.page-heading h1')).toHaveText(c.subscriptions)

      const home = page.getByRole('link', { name: `MoviePilot · ${c.overview}`, exact: true })
      await expect(home).toBeVisible()
      await home.focus()
      await page.keyboard.press('Enter')
      await expect(page.locator('.page-heading h1')).toHaveText(c.overview)
      await expect(page.locator('.section-tab[data-section="media"]')).toHaveAttribute('aria-current', 'page')
      await page.getByRole('button', { name: c.openNavigation, exact: true }).click()
      await expect(page.locator('.sidebar .nav-item[data-page="overview"]')).toHaveAttribute('aria-current', 'page')
    })

    test(`short ${width}px windows keep both topbar panels reachable in ${language}`, async ({ page }) => {
      const c = language === 'en' ? en : zhHans
      const errors: string[] = []
      page.on('pageerror', (error) => {
        errors.push(error.message)
      })
      await page.setViewportSize({ width, height: 360 })
      await boot(page, language)
      const appCenterTrigger = page.getByRole('button', { name: c.appCenter, exact: true })
      const appCenter = page.locator('.app-center-panel')
      await appCenterTrigger.click()
      await expect(appCenter.getByRole('searchbox', { name: c.appCenterSearch, exact: true })).toBeFocused()
      await expectWithinViewport(page, '.app-center-panel')
      // Reach the last page with the keyboard. Its focus must scroll the panel
      // rather than land below the bottom edge of a short desktop window.
      const entries = appCenter.locator('.app-center-entry')
      const count = await entries.count()
      expect(count).toBeGreaterThan(10)
      for (let index = 0; index < count; index++) await page.keyboard.press('Tab')
      await expect(entries.last()).toBeFocused()
      await expect(entries.last()).toBeInViewport({ ratio: 1 })
      await expectWithinViewport(page, '.app-center-panel')
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width)
      await page.screenshot({
        path: `test-results/ui/navigation-app-center-${language}-${width}.png`,
        animations: 'disabled',
      })
      await page.keyboard.press('Escape')
      await expect(appCenter).toHaveCount(0)
      await expect(appCenterTrigger).toBeFocused()
      const paletteTrigger = page.getByRole('button', { name: c.themeColor, exact: true })
      const palette = page.locator('.palette-panel')
      await paletteTrigger.click()
      const slider = palette.getByRole('slider', { name: c.themeColor, exact: true })
      await expect(slider).toBeFocused()
      await expectWithinViewport(page, '.palette-panel')
      await page.keyboard.press('ArrowRight')
      await expect(slider).toHaveValue(String(defaultHue + 1))
      await page.keyboard.press('End')
      await expect(slider).toHaveValue('360')
      await page.keyboard.press('Home')
      await expect(slider).toHaveValue('0')
      expect(await page.evaluate(() => document.documentElement.style.getPropertyValue('--hue').trim())).toBe('0')
      expect(await page.evaluate(() => JSON.parse(localStorage.getItem('moviepilot.appearance.v1') ?? '{}').hue)).toBe(
        defaultHue,
      )
      await palette.evaluate((element) => {
        element.scrollTop = element.scrollHeight
      })
      await expect(palette.getByRole('button', { name: c.openAppearanceSettings, exact: true })).toBeInViewport({
        ratio: 1,
      })
      await page.screenshot({
        path: `test-results/ui/navigation-palette-${language}-${width}.png`,
        animations: 'disabled',
      })
      await page.keyboard.press('Escape')
      await expect(palette).toHaveCount(0)
      await expect(paletteTrigger).toBeFocused()
      expect(errors).toEqual([])
    })
  }
}
