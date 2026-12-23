import { expect, test } from '@playwright/test'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload } from './fixtures'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`app center keyboard navigation focuses the selected page in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await page.addInitScript((language) => {
      localStorage.setItem(
        'moviepilot.appearance.v1',
        JSON.stringify({ language, theme: language === 'en' ? 'light' : 'dark', hue: 250 }),
      )
    }, language)
    await page.goto('/')
    const trigger = page.getByRole('button', { name: c.appCenter, exact: true })
    // Cover both changing sections and activating the current page again.
    for (let visit = 0; visit < 2; visit++) {
      await trigger.focus()
      await page.keyboard.press('Enter')
      const panel = page.locator('.app-center-panel')
      const search = panel.getByRole('searchbox', { name: c.appCenterSearch, exact: true })
      await expect(search).toBeFocused()
      if (visit === 0) {
        await expect(panel.getByRole('heading', { name: c.appCenter, exact: true })).toBeVisible()
        await panel.screenshot({ path: `test-results/ui/app-center-${language}.png`, animations: 'disabled' })
        await page.setViewportSize({ width: 360, height: 720 })
        const description = panel.getByText(c.intakeHint, { exact: true })
        await description.scrollIntoViewIfNeeded()
        await expect(description).toBeInViewport({ ratio: 1 })
        expect(
          await description.evaluate((el) => el.scrollWidth <= el.clientWidth && el.scrollHeight <= el.clientHeight),
        ).toBe(true)
        expect(await panel.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true)
        await panel.screenshot({ path: `test-results/ui/app-center-360-${language}.png`, animations: 'disabled' })
        await page.setViewportSize({ width: 1440, height: 1000 })
      }
      await search.fill(c.settingsAppearance)
      const entry = panel.getByRole('button', { name: c.settingsAppearance, exact: true })
      await expect(panel.locator('.app-center-entry')).toHaveCount(1)
      await page.keyboard.press('Tab')
      await expect(entry).toBeFocused()
      await page.keyboard.press('Enter')
      await expect(page.getByRole('heading', { name: c.settingsAppearance, exact: true })).toBeVisible()
      await expect(page.locator('main')).toBeFocused()
      await expect(panel).toHaveCount(0)
      await expect(trigger).toHaveAttribute('aria-expanded', 'false')
      await expect(page.locator('.sidebar [data-page="settingsAppearance"]')).toHaveAttribute('aria-current', 'page')
    }
  })
}

test('app center searches localized pages and routes to an existing page', async ({ page }) => {
  await page.goto('/')
  await page.getByRole('button', { name: 'App center', exact: true }).click()
  const panel = page.locator('.app-center-panel')
  await expect(panel).toBeVisible()
  await expect(panel.getByRole('heading', { name: 'Media', exact: true })).toBeVisible()
  await expect(panel.getByRole('button', { name: /Discover/ })).toBeVisible()

  await panel.getByRole('searchbox', { name: 'Search pages and extensions…' }).fill('appearance')
  await expect(panel.getByRole('button', { name: 'Appearance & language', exact: true })).toBeVisible()
  await expect(panel.getByRole('button', { name: /Discover/ })).toHaveCount(0)
  await panel.getByRole('button', { name: 'Appearance & language', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Appearance & language', exact: true })).toBeVisible()
  await expect(page.locator('.app-center-panel')).toHaveCount(0)
})

test('app center localizes labels and reports disabled plugin entries', async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(window, 'isTauri', { value: true })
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
              return {
                tmdb_url: '',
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
            case 'plugin_catalog':
              return [
                {
                  id: 'disabled-extension',
                  manifest: {
                    id: 'disabled-extension',
                    name: 'Disabled extension',
                    version: '1.0.0',
                    sdk_version: 1,
                    capabilities: ['hello'],
                    executable: 'extension.exe',
                    configuration: [],
                    events: [],
                  },
                  enabled: false,
                  revision: 'r1',
                  error_code: null,
                },
              ]
            default:
              return []
          }
        },
      },
    })
  })
  await page.goto('/')
  await page.getByRole('button', { name: '应用中心', exact: true }).click()
  const panel = page.locator('.app-center-panel')
  await expect(panel.getByRole('heading', { name: '媒体', exact: true })).toBeVisible()
  await panel.getByRole('searchbox', { name: '搜索页面和扩展…' }).fill('disabled')
  await expect(panel.getByRole('button', { name: /Disabled extension/ })).toBeDisabled()
  await expect(panel.getByText('已暂停', { exact: true })).toBeVisible()
})

test('app center renders contributed menus and marks missing permissions', async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(window, 'isTauri', { value: true })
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
              return {
                tmdb_url: '',
                prowlarr_url: '',
                qbittorrent_url: '',
                qbittorrent_username: '',
                library_path: '',
                path_mappings: [],
                language: 'en',
                theme: 'light',
                media_server_url: '',
                media_server_kind: 'jellyfin',
              }
            case 'secret_status':
              return {}
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'plugin_catalog':
              return [
                {
                  id: 'contributor',
                  manifest: {
                    id: 'contributor',
                    name: 'Contributor',
                    version: '1.0.0',
                    sdk_version: 1,
                    capabilities: ['hello'],
                    executable: 'extension.exe',
                    configuration: [],
                    events: [],
                    menu: [
                      {
                        id: 'open',
                        title: 'Open extension',
                        description: 'Open the contributed page',
                        path: 'pages/open',
                        section: 'tools',
                        order: 1,
                        permission: 'library.read',
                      },
                    ],
                    permissions: { operations: [], network: false, filesystem: 'none' },
                  },
                  enabled: true,
                  revision: 'r1',
                  error_code: null,
                },
              ]
            default:
              return []
          }
        },
      },
    })
  })
  await page.goto('/')
  await page.getByRole('button', { name: 'App center', exact: true }).click()
  const panel = page.locator('.app-center-panel')
  await panel.getByRole('searchbox', { name: 'Search pages and extensions…' }).fill('open extension')
  await expect(panel.getByRole('heading', { name: 'tools', exact: true })).toBeVisible()
  await expect(panel.getByRole('button', { name: /Open extension/ })).toBeDisabled()
  await expect(panel.getByText('Permission required', { exact: true })).toBeVisible()
})
