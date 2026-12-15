import { expect, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type { CommandPayload } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`plugin settings preserve typed values and keep credentials private in ${language}`, async ({ page }) => {
    const zh = language === 'zh-Hans',
      c = zh ? zhHans : en,
      warnings: string[] = []
    page.on('pageerror', (error) => warnings.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) warnings.push(message.text())
    })
    await page.addInitScript(initializePluginSettingsFixture, language)
    await page.goto('/')
    await navigate(page, c.plugins)
    const card = page.locator('.plugin-card'),
      dialog = page.getByRole('dialog', { name: c.pluginSettings, exact: true })
    const open = async () => {
      await card.getByRole('button', { name: c.pluginSettings, exact: true }).click()
      await expect(dialog.getByRole('textbox', { name: zh ? '问候语' : 'Greeting', exact: true })).toHaveValue(
        /Hello|Changed/,
      )
    }
    await open()
    const token = dialog.getByLabel(zh ? 'API 令牌' : 'API token', { exact: true })
    await expect(token).toHaveValue('')
    await expect(token).toHaveAttribute('placeholder', '••••••••')
    await expect(dialog).toContainText(c.pluginSecretKeep)
    await dialog.getByRole('textbox', { name: zh ? '问候语' : 'Greeting', exact: true }).fill('Changed 中文')
    await dialog.getByRole('spinbutton', { name: zh ? '重复次数' : 'Repetitions', exact: true }).fill('3')
    await dialog.getByRole('checkbox', { name: zh ? '启用示例' : 'Example enabled', exact: true }).uncheck()
    await dialog.getByRole('combobox', { name: zh ? '示例模式' : 'Example mode', exact: true }).selectOption('detailed')
    await dialog.screenshot({ path: `test-results/ui/plugin-settings-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: c.save, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    let saves = await page.evaluate(() => window.pluginSettingsFixture.saves)
    expect(saves[0].values).toEqual({ name: 'Changed 中文', count: 3, enabled: false, mode: 'detailed' })
    expect(saves[0].secrets).toEqual({})
    await open()
    await token.fill('REPLACEMENT_TOKEN')
    await page.evaluate(() => (window.pluginSettingsFixture.hold = true))
    await dialog.getByRole('button', { name: c.save, exact: true }).click()
    await expect(dialog.getByRole('button', { name: c.cancel, exact: true })).toBeDisabled()
    await expect(token).toBeDisabled()
    await page.keyboard.press('Escape')
    await expect(dialog).toBeVisible()
    await page.evaluate(() => {
      const state = window.pluginSettingsFixture
      state.hold = false
      state.release(null)
    })
    await expect(dialog).not.toBeVisible()
    await open()
    await expect(token).toHaveValue('')
    await dialog
      .getByRole('checkbox', {
        name: c.pluginSecretClear.replace('{field}', zh ? 'API 令牌' : 'API token'),
        exact: true,
      })
      .check()
    await expect(token).toBeDisabled()
    await dialog.getByRole('button', { name: c.save, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    saves = await page.evaluate(() => window.pluginSettingsFixture.saves)
    expect(saves[1].secrets).toEqual({ token: 'REPLACEMENT_TOKEN' })
    expect(saves[2].secrets).toEqual({ token: null })
    await open()
    await expect(token).toHaveAttribute('placeholder', '')
    await expect(dialog).toContainText(c.pluginSecretMissing)
    await page.evaluate(() => (window.pluginSettingsFixture.installation = 'installation-2'))
    await dialog.getByRole('button', { name: c.save, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.errorPluginConfigurationChanged)
    await dialog.getByRole('button', { name: c.pluginSettingsReload, exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveCount(0)
    await expect(token).toHaveValue('')
    await dialog.getByRole('button', { name: c.pluginSettingsReset, exact: true }).click()
    await page.getByRole('alertdialog').getByRole('button', { name: c.pluginSettingsReset, exact: true }).click()
    await expect(dialog.getByRole('textbox', { name: zh ? '问候语' : 'Greeting', exact: true })).toHaveValue('Hello')
    await expect(dialog.getByRole('spinbutton', { name: zh ? '重复次数' : 'Repetitions', exact: true })).toHaveValue(
      '1',
    )
    await expect(dialog.getByRole('checkbox', { name: zh ? '启用示例' : 'Example enabled', exact: true })).toBeChecked()
    await expect(dialog.getByRole('combobox', { name: zh ? '示例模式' : 'Example mode', exact: true })).toHaveValue(
      'brief',
    )
    await expect(token).toHaveAttribute('placeholder', '')
    await dialog.getByRole('button', { name: c.cancel, exact: true }).click()
    await page.reload()
    await navigate(page, c.plugins)
    await expect(card.getByRole('button', { name: c.pluginSettings, exact: true })).toBeVisible()
    expect(warnings).toEqual([])
  })
}

declare global {
  interface Window {
    pluginSettingsFixture: ReturnType<typeof initializePluginSettingsFixture>
  }
}

function initializePluginSettingsFixture(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const fields = [
    {
      key: 'name',
      kind: 'string',
      label: { en: 'Greeting', 'zh-Hans': '问候语' },
      description: { en: 'Text for the next call', 'zh-Hans': '下次调用使用的文字' },
      required: true,
      default: 'Hello',
      min: null,
      max: null,
      options: [],
    },
    {
      key: 'count',
      kind: 'integer',
      label: { en: 'Repetitions', 'zh-Hans': '重复次数' },
      description: { en: '' },
      required: true,
      default: 1,
      min: 1,
      max: 10,
      options: [],
    },
    {
      key: 'enabled',
      kind: 'boolean',
      label: { en: 'Example enabled', 'zh-Hans': '启用示例' },
      description: { en: '' },
      required: false,
      default: true,
      min: null,
      max: null,
      options: [],
    },
    {
      key: 'mode',
      kind: 'select',
      label: { en: 'Example mode', 'zh-Hans': '示例模式' },
      description: { en: '' },
      required: false,
      default: 'brief',
      min: null,
      max: null,
      options: [
        { value: 'brief', label: { en: 'Brief', 'zh-Hans': '简洁' } },
        { value: 'detailed', label: { en: 'Detailed', 'zh-Hans': '详细' } },
      ],
    },
    {
      key: 'token',
      kind: 'secret',
      label: { en: 'API token', 'zh-Hans': 'API 令牌' },
      description: { en: '' },
      required: false,
      default: null,
      min: null,
      max: null,
      options: [],
    },
  ]
  const state = {
    installation: 'installation-1',
    revision: 'configuration-1',
    values: { name: 'Hello', count: 1, enabled: true, mode: 'brief' },
    present: true,
    saves: [],
    hold: false,
    release: null as (() => void) | null,
  }
  Object.assign(window, { pluginSettingsFixture: state })
  const snapshot = () => ({
    plugin_id: 'configured',
    installation_revision: state.installation,
    revision: state.revision,
    fields,
    values: structuredClone(state.values),
    secrets: { token: state.present },
    invalid_fields: [],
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
            return {
              tmdb_url: 'https://api.themoviedb.org/3',
              prowlarr_url: '',
              qbittorrent_url: '',
              qbittorrent_username: '',
              library_path: '',
              path_mappings: [],
              language,
              theme: language === 'en' ? 'light' : 'dark',
              media_server_url: '',
              media_server_kind: 'jellyfin',
            }
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'plugin_event_history':
            return { items: [], page: 1, pages: 1, total: 0 }
          case 'plugin_catalog':
            return [
              {
                id: 'configured',
                manifest: {
                  id: 'configured',
                  name: 'Configured plugin',
                  version: '1.0.0',
                  sdk_version: 1,
                  executable: 'configured.exe',
                  capabilities: ['run'],
                  configuration: fields,
                },
                enabled: false,
                revision: state.installation,
                error_code: null,
              },
            ]
          case 'plugin_configuration':
            return snapshot()
          case 'save_plugin_configuration': {
            const input = structuredClone(args.configuration)
            state.saves.push(input)
            if (state.hold) await new Promise<void>((resolve) => (state.release = resolve))
            if (input.installation_revision !== state.installation || input.revision !== state.revision)
              throw { code: 'plugin_configuration_changed', message: 'Raw stale settings' }
            state.values = input.values
            if ('token' in input.secrets) state.present = input.secrets.token !== null
            state.revision += '-saved'
            return snapshot()
          }
          case 'reset_plugin_configuration': {
            if (
              args.id !== 'configured' ||
              args.installation_revision !== state.installation ||
              args.revision !== state.revision
            )
              throw { code: 'plugin_configuration_changed', message: 'Raw stale settings' }
            state.values = { name: 'Hello', count: 1, enabled: true, mode: 'brief' }
            state.present = false
            state.revision += '-reset'
            return snapshot()
          }
          default:
            return []
        }
      },
    },
  })

  return state
}
