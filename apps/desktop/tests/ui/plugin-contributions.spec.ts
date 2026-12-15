import { expect, test } from '@playwright/test'
import type { PluginUiUpdate } from '@/shared/api/generated'
import { en, zhHans } from '@/shared/i18n'
import type { CommandPayload } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`legacy plugin contributions remain declarative and save dynamic configuration in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeContributions, language)
    await page.goto('/')
    await navigate(page, c.plugins)
    const card = page.locator('.plugin-card')
    await card.getByRole('button', { name: c.pluginSettings, exact: true }).click()
    const dialog = page.getByRole('dialog', { name: c.pluginSettings, exact: true })
    const name = dialog.getByRole('textbox', { name: 'Greeting', exact: true })
    await expect(name).toHaveValue('Hello')
    const token = dialog.getByLabel('Token', { exact: true })
    await expect(token).toHaveValue('')
    await expect(token).toHaveAttribute('placeholder', '••••••••')
    await expect(dialog).toContainText(c.pluginUiUnsupportedElement.replace('{component}', 'script'))
    await expect(dialog.locator('script')).toHaveCount(0)
    await expect(dialog.locator('a[href^="javascript:"]')).toHaveCount(0)
    await expect(dialog.getByRole('textbox', { name: 'Detail', exact: true })).toHaveCount(0)
    await dialog.screenshot({
      path: `test-results/ui/plugin-contributions-${language}-form.png`,
      animations: 'disabled',
    })
    await name.fill('Changed 中文')
    await token.fill('REPLACEMENT_SECRET')
    await dialog.getByRole('checkbox', { name: 'Enabled', exact: true }).check()
    await expect(dialog.getByRole('textbox', { name: 'Detail', exact: true })).toHaveCount(0)
    await dialog.getByRole('checkbox', { name: 'Advanced', exact: true }).check()
    const detail = dialog.getByRole('textbox', { name: 'Detail', exact: true })
    await expect(detail).toBeVisible()
    await expect(detail).toHaveValue('')
    await dialog.screenshot({
      path: `test-results/ui/plugin-contributions-${language}-form-visible.png`,
      animations: 'disabled',
    })
    await page.evaluate(() => {
      window.contributionFixture.stale = true
    })
    await dialog.getByRole('button', { name: c.save, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.errorPluginConfigurationChanged)
    await expect(name).toHaveValue('Changed 中文')
    await expect(token).toHaveValue('REPLACEMENT_SECRET')
    await page.evaluate(() => {
      window.contributionFixture.stale = false
      window.contributionFixture.hold = true
    })
    await dialog.getByRole('button', { name: c.save, exact: true }).click()
    await expect(name).toBeDisabled()
    await page.keyboard.press('Escape')
    await expect(dialog).toBeVisible()
    await page.evaluate(() => {
      window.contributionFixture.hold = false
      window.contributionFixture.release?.()
    })
    await expect(dialog).not.toBeVisible()
    const saves = await page.evaluate(() => window.contributionFixture.saves)
    expect(saves[1].model).toEqual({
      name: 'Changed 中文',
      enabled: true,
      advanced: true,
      detail: '',
      nested: { tags: ['one', 'two'] },
    })
    expect(saves[1].secrets).toEqual({ token: 'REPLACEMENT_SECRET' })
    expect(saves[1].schema_revision).toBe('schema-1')
    await card.getByRole('button', { name: c.pluginPage, exact: true }).click()
    const pluginPage = page.getByRole('dialog', { name: c.pluginPage, exact: true })
    await expect(pluginPage).toContainText('Plugin card title')
    await expect(pluginPage).toContainText('A local plugin page')
    await pluginPage.getByRole('button', { name: 'Save via API', exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.contributionFixture.apiCalls.length)).toBe(1)
    expect(await page.evaluate(() => window.contributionFixture.apiCalls[0])).toEqual({
      id: 'dynamic',
      path: 'plugin/dynamic_ui/save',
      method: 'POST',
      params: {},
    })
    await pluginPage.screenshot({
      path: `test-results/ui/plugin-contributions-${language}-page.png`,
      animations: 'disabled',
    })
    await expect(pluginPage.getByRole('button', { name: c.save, exact: true })).toHaveCount(0)
    await pluginPage.getByRole('button', { name: c.close, exact: true }).last().click()
    await card.getByRole('button', { name: c.pluginDashboard, exact: true }).click()
    const pluginDashboard = page.getByRole('dialog', { name: c.pluginDashboard, exact: true })
    await expect(pluginDashboard.getByRole('radio', { name: 'Overview', exact: true })).toBeChecked()
    await expect(pluginDashboard).toContainText('A local plugin dashboard (Overview)')
    await pluginDashboard.getByRole('radio', { name: 'Stats', exact: true }).check()
    await expect(pluginDashboard).toContainText('A local plugin dashboard (Stats)')
    await pluginDashboard.screenshot({
      path: `test-results/ui/plugin-contributions-${language}-dashboard.png`,
      animations: 'disabled',
    })
    await expect(pluginDashboard.getByRole('button', { name: c.save, exact: true })).toHaveCount(0)
    await pluginDashboard.getByRole('button', { name: c.close, exact: true }).last().click()
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    contributionFixture: ReturnType<typeof initializeContributions>
  }
}
function initializeContributions(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const state = {
    saves: [] as PluginUiUpdate[],
    apiCalls: [] as Array<{ id: string; path: string; method: string; params: Record<string, unknown> }>,
    stale: false,
    hold: false,
    release: null as (() => void) | null,
  }
  window.contributionFixture = state
  const snapshot = (view: 'form' | 'page' | 'dashboard') => ({
    plugin_id: 'dynamic',
    installation_revision: 'installation-1',
    revision: 'configuration-1',
    schema_revision: 'schema-1',
    view,
    render_mode: 'vuetify',
    elements:
      view === 'form'
        ? [
            {
              component: 'v-row',
              content: [
                { component: 'v-text-field', props: { model: 'name', label: 'Greeting', required: true } },
                { component: 'v-switch', props: { 'v-model': 'enabled', label: 'Enabled' } },
                { component: 'v-switch', props: { 'v-model': 'advanced', label: 'Advanced' } },
                {
                  component: 'v-text-field',
                  props: { model: 'detail', label: 'Detail', show: 'enabled && advanced' },
                },
                { component: 'v-text-field', props: { modelvalue: 'token', label: 'Token', type: 'text' } },
                { component: 'script', text: "throw new Error('plugin markup executed')" },
                { component: 'a', props: { href: "javascript:throw new Error('unsafe link')" }, text: 'Unsafe link' },
              ],
            },
          ]
        : view === 'dashboard'
          ? [
              {
                component: 'v-card',
                slots: {
                  title: [{ component: 'span', text: 'Overview' }],
                  text: [{ component: 'p', text: 'A local plugin dashboard (Overview)' }],
                },
              },
            ]
          : [
              {
                component: 'v-card',
                slots: {
                  title: [{ component: 'span', text: 'Plugin card title' }],
                  text: [{ component: 'p', text: 'A local plugin page' }],
                  actions: [
                    {
                      component: 'v-btn',
                      text: 'Save via API',
                      events: {
                        click: { api: 'plugin/dynamic_ui/save', method: 'POST', params: {} },
                      },
                    },
                  ],
                },
              },
            ],
    model:
      view === 'dashboard'
        ? { title: 'Overview' }
        : { name: 'Hello', enabled: false, advanced: false, detail: '', nested: { tags: ['one', 'two'] } },
    secrets: view === 'dashboard' ? {} : { token: true },
    unsupported: view === 'form' ? ['script'] : [],
  })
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
        const { type, args } = payload.command
        switch (type) {
          case 'get_settings':
            return { language, theme: language === 'en' ? 'light' : 'dark', path_mappings: [] }
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'plugin_event_history':
            return { items: [], page: 1, pages: 1, total: 0 }
          case 'plugin_catalog':
            return [
              {
                id: 'dynamic',
                enabled: true,
                revision: 'installation-1',
                error_code: null,
                manifest: {
                  id: 'dynamic',
                  name: 'Dynamic plugin',
                  version: '1.0.0',
                  sdk_version: 1,
                  runtime: { kind: 'python' },
                  capabilities: [],
                  configuration: [],
                  contributions: { form: true, page: true, dashboard: true, dashboard_meta: true },
                },
              },
            ]
          case 'list_plugin_dashboards':
            return [
              { key: 'overview', name: 'Overview' },
              { key: 'stats', name: 'Stats' },
            ]
          case 'plugin_ui': {
            const view = args.view as 'form' | 'page' | 'dashboard'
            const value = snapshot(view)
            if (view === 'dashboard') {
              const title = args.key === 'stats' ? 'Stats' : 'Overview'
              value.elements = [
                {
                  component: 'v-card',
                  slots: {
                    title: [{ component: 'span', text: title }],
                    text: [{ component: 'p', text: `A local plugin dashboard (${title})` }],
                  },
                },
              ]
              value.model = { title }
            }
            return value
          }
          case 'save_plugin_ui': {
            state.saves.push(JSON.parse(JSON.stringify(args.update)) as PluginUiUpdate)
            if (state.stale) throw { code: 'plugin_configuration_changed', message: 'stale form' }
            if (state.hold)
              await new Promise<void>((resolve) => {
                state.release = resolve
              })
            return snapshot('form')
          }
          case 'invoke_plugin_api': {
            const request = args.request as {
              id: string
              api: string
              method: string
              params?: Record<string, unknown>
            }
            state.apiCalls.push({
              id: request.id,
              path: request.api,
              method: request.method,
              params: request.params ?? {},
            })
            return snapshot('page')
          }
          default:
            return []
        }
      },
    },
  })
  return state
}
