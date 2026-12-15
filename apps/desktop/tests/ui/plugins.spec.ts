import { expect, type Page, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type { PluginInfo, PluginInstallPreview } from '../../src/shared/api/generated'
import type { CommandArgs, CommandPayload } from './fixtures'
import { navigate } from './navigate'

async function fixture(page: Page, language: string) {
  await page.addInitScript(initializePluginFixture, language)
}
for (const language of ['en', 'zh-Hans'] as const) {
  test(`review, install, run, update and remove native plugins in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans,
      errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await fixture(page, language)
    await page.goto('/')
    await navigate(page, c.plugins)
    const source = page.getByRole('textbox', { name: c.pluginPackagePath, exact: true })
    await source.fill('invalid')
    await page.getByRole('button', { name: c.pluginReviewPackage, exact: true }).click()
    await expect(page.getByRole('alert')).toHaveText(c.errorPluginPackage)
    await source.fill('C:\\Packages\\echo')
    await page.getByRole('button', { name: c.pluginReviewPackage, exact: true }).click()
    await expect
      .poll(() => page.evaluate(() => window.pluginFixture.submissions))
      .toEqual(['invalid', 'C:\\Packages\\echo'])
    const review = page.getByRole('dialog', { name: c.pluginReviewTitle, exact: true })
    await expect(review).toContainText(c.pluginNewHint)
    await expect(review).toContainText(`SHA-256: ${'a'.repeat(64)}`)
    await page.screenshot({ path: `test-results/ui/plugin-review-${language}.png`, animations: 'disabled' })
    await review.getByRole('button', { name: c.cancel, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.pluginFixture.discards.length)).toBe(1)
    await page.getByRole('button', { name: c.pluginReviewPackage, exact: true }).click()
    await review.getByRole('button', { name: c.pluginInstall, exact: true }).click()
    const card = page
      .locator('.plugin-card')
      .filter({ has: page.getByRole('heading', { name: 'Echo plugin', exact: true }) })
    await expect(card).toContainText(c.pluginDisabled)
    await expect(card.getByRole('button', { name: c.pluginRun, exact: true })).toBeDisabled()
    await card.getByRole('button', { name: c.pluginEnable, exact: true }).click()
    await expect(card).toContainText(c.pluginEnabled)
    await card.getByRole('button', { name: c.pluginRun, exact: true }).click()
    const runner = page.getByRole('dialog', { name: c.pluginRun, exact: true }),
      params = runner.getByRole('textbox', { name: c.workflowParams, exact: true })
    await params.fill('{broken')
    await runner.getByRole('button', { name: c.pluginRun, exact: true }).click()
    await expect(runner.getByRole('alert')).toHaveText(c.pluginJsonError)
    expect(await page.evaluate(() => window.pluginFixture.calls.length)).toBe(0)
    await params.fill('{"text":"中文","optional":null}')
    await runner.getByRole('button', { name: c.pluginRun, exact: true }).click()
    await expect(runner.locator('pre')).toContainText('中文')
    await page.evaluate(() => (window.pluginFixture.hold = true))
    await params.fill('null')
    await runner.getByRole('button', { name: c.pluginRun, exact: true }).click()
    await expect(runner.getByRole('button', { name: c.close, exact: true }).first()).toBeDisabled()
    await page.keyboard.press('Escape')
    await expect(runner).toBeVisible()
    await page.evaluate(() => {
      const state = window.pluginFixture
      state.hold = false
      if (!state.release) throw new Error('Expected a pending plugin invocation')
      state.release(null)
    })
    await expect(runner.locator('pre')).toHaveText('null')
    await runner.getByRole('combobox', { name: c.workflowCapability, exact: true }).selectOption('example.fail')
    await runner.getByRole('button', { name: c.pluginRun, exact: true }).click()
    await expect(runner.getByRole('alert')).toHaveText(c.errorPluginFailure)
    await runner.getByRole('button', { name: c.close, exact: true }).last().click()
    await source.fill('C:\\Packages\\echo-v2')
    await page.getByRole('button', { name: c.pluginReviewPackage, exact: true }).click()
    await expect(review).toContainText(c.pluginUpdateHint.replace('{version}', '1.0.0'))
    await review.getByRole('button', { name: c.pluginUpdate, exact: true }).click()
    await expect(card).toContainText('v2.0.0')
    await expect(card).toContainText(c.pluginEnabled)
    await card.getByRole('button', { name: c.pluginDisable, exact: true }).click()
    await expect(card).toContainText(c.pluginDisabled)
    // A broken package must not hide other installations, and stale mutations must be explained.
    await page.evaluate(() => {
      const state = window.pluginFixture
      state.plugins.push({
        id: 'broken',
        manifest: null,
        enabled: false,
        revision: 'broken-1',
        error_code: 'plugin_manifest',
      })
      state.plugins[0].revision = 'externally-changed'
    })
    await card.getByRole('button', { name: c.pluginEnable, exact: true }).click()
    await expect(page.getByRole('alert')).toHaveText(c.errorPluginChanged)
    await page.getByRole('button', { name: c.refresh, exact: true }).click()
    const broken = page
      .locator('.plugin-card')
      .filter({ has: page.getByRole('heading', { name: 'broken', exact: true }) })
    await expect(broken).toContainText(c.errorPluginManifest)
    await expect(broken.getByRole('button', { name: c.pluginRun, exact: true })).toBeDisabled()
    await page.screenshot({ path: `test-results/ui/plugins-${language}.png`, animations: 'disabled' })
    const confirmRemoval = page.getByRole('alertdialog').getByRole('button', { name: c.remove, exact: true })
    await broken.getByRole('button', { name: c.remove, exact: true }).click()
    await confirmRemoval.click()
    await expect(broken).toHaveCount(0)
    await card.getByRole('button', { name: c.remove, exact: true }).click()
    await confirmRemoval.click()
    await expect(card).toHaveCount(0)
    await expect(page.getByText(c.noPlugins, { exact: true })).toBeVisible()
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    pluginFixture: ReturnType<typeof initializePluginFixture>
  }
}

function initializePluginFixture(language: string) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value)),
    manifest = {
      id: 'echo',
      name: 'Echo plugin',
      version: '1.0.0',
      sdk_version: 1,
      capabilities: ['example.echo', 'example.fail'],
      executable: 'echo.exe',
      configuration: [],
      events: [],
    }
  const state = {
    plugins: [] as PluginInfo[],
    preview: null as PluginInstallPreview | null,
    submissions: [] as string[],
    calls: [] as CommandArgs<'invoke_plugin'>[],
    discards: [] as string[],
    revision: 0,
    language,
    theme: language === 'en' ? 'light' : 'dark',
    hold: false,
    release: null as ((value: unknown) => void) | null,
  }
  Object.assign(window, { pluginFixture: state })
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
              language: state.language,
              theme: state.theme,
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
            return copy(state.plugins)
          case 'preview_plugin': {
            state.submissions.push(args.source)
            if (args.source === 'invalid') throw { code: 'plugin_package', message: 'raw package error' }
            const preview = {
              token: `token-${++state.revision}`,
              manifest: { ...manifest, version: state.plugins.some((p) => p.id === 'echo') ? '2.0.0' : '1.0.0' },
              files: 2,
              bytes: 1024 * 1024,
              replacing: state.plugins.some((p) => p.id === 'echo'),
              sha256: 'a'.repeat(64),
              installed_version: state.plugins.find((p) => p.id === 'echo')?.manifest?.version ?? null,
            }
            state.preview = preview
            return copy(preview)
          }
          case 'discard_plugin_preview':
            state.discards.push(args.token)
            return null
          case 'install_plugin': {
            if (!state.preview) throw new Error('Expected an installation preview')
            const plugin = {
              id: 'echo',
              manifest: copy(state.preview.manifest),
              enabled: state.plugins.find((p) => p.id === 'echo')?.enabled ?? false,
              revision: `revision-${++state.revision}`,
              error_code: null,
            }
            state.plugins = [plugin, ...state.plugins.filter((p) => p.id !== 'echo')]
            state.preview = null
            return copy(plugin)
          }
          case 'set_plugin_enabled': {
            const plugin = state.plugins.find((p) => p.id === args.id)
            expectRevision(plugin, args.revision)
            Object.assign(plugin, { enabled: args.enabled, revision: `revision-${++state.revision}` })
            return copy(plugin)
          }
          case 'uninstall_plugin': {
            const plugin = state.plugins.find((p) => p.id === args.id)
            expectRevision(plugin, args.revision)
            state.plugins = state.plugins.filter((p) => p.id !== args.id)
            return null
          }
          case 'invoke_plugin':
            state.calls.push(copy(args))
            if (state.hold) await new Promise<unknown>((resolve) => (state.release = resolve))
            if (args.method === 'example.fail') throw { code: 'plugin_failure', message: 'raw process error' }
            return args.params
          default:
            return []
        }
        function expectRevision(plugin: PluginInfo | undefined, revision: string): asserts plugin is PluginInfo {
          if (!plugin) throw new Error('Fixture plugin not found')
          if (plugin.revision !== revision) throw { code: 'plugin_changed', message: 'raw stale revision' }
        }
      },
    },
  })

  return state
}
