import { expect, test } from '@playwright/test'
import type { ServiceToolCall } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`MCP settings, scoped tools, token lifecycle and history in ${language}`, async ({ page, context }) => {
    const c = language === 'en' ? en : zhHans,
      errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await context.grantPermissions(['clipboard-read', 'clipboard-write'])
    await page.addInitScript(initializeMcpFixture, { language })
    await page.goto('/')
    await navigate(page, c.settingsConnections)
    const panel = page.getByRole('region', { name: c.mcpTitle, exact: true })
    await panel.getByRole('button', { name: c.mcpTitle, exact: true }).click()
    await expect(panel.getByText(c.mcpStopped, { exact: true })).toBeVisible()
    const enabled = panel.getByRole('checkbox', { name: c.mcpEnable, exact: true })
    const generate = panel.getByRole('button', { name: c.mcpCreateToken, exact: true })
    await enabled.check()
    await expect(generate).toBeDisabled()
    await panel.getByRole('button', { name: c.mcpSave, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorMcpCredentials)
    await enabled.uncheck()
    await generate.click()
    const token = panel.getByLabel(c.mcpNewToken, { exact: true })
    await expect(token).toHaveValue('abcdef0123456789'.repeat(4))
    await panel.getByRole('button', { name: c.mcpCopyToken, exact: true }).click()
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('abcdef0123456789'.repeat(4))
    await expect(panel.getByRole('button', { name: c.mcpCopied, exact: true })).toBeVisible()
    await enabled.check()
    await panel.getByRole('spinbutton', { name: c.mcpPort, exact: true }).fill('33262')
    await panel.getByRole('textbox', { name: c.mcpBindAddress, exact: true }).fill('127.0.0.1')
    const action = panel.getByRole('checkbox', { name: new RegExp(c.serviceTool_moviepilot_start_workflow) })
    await action.check()
    await panel.getByRole('button', { name: c.mcpSave, exact: true }).click()
    await expect(panel.getByText('http://127.0.0.1:33262/mcp', { exact: true })).toBeVisible()
    await expect(panel.getByText('http://127.0.0.1:33262/api', { exact: true })).toBeVisible()
    await panel.getByRole('button', { name: c.test, exact: true }).click()
    await expect(panel.getByRole('status').filter({ hasText: c.mcpTestSuccess.replace('{count}', '2') })).toBeVisible()
    const saved = await page.evaluate(() => window.mcpFixture.config)
    expect(saved).toMatchObject({
      enabled: true,
      bind_address: '127.0.0.1',
      port: 33262,
      tools: ['moviepilot_dashboard', 'moviepilot_start_workflow'],
    })
    expect(JSON.stringify(await page.evaluate(() => window.mcpFixture.requests))).not.toContain('abcdef0123456789')
    const search = panel.getByRole('searchbox', { name: c.mcpFindTools, exact: true })
    await search.fill('music_recording')
    const operationName = c.mcpOperationName.replace('{name}', 'music_recording_subscriptions')
    const operation = panel.getByRole('checkbox', { name: new RegExp(operationName) })
    await expect(operation).not.toBeChecked()
    await expect(action).toHaveCount(0)
    await operation.check()
    await panel.getByRole('checkbox', { name: c.mcpSelectedOnly, exact: true }).check()
    await expect(operation).toBeChecked()
    await search.fill('does-not-exist')
    await expect(panel.getByText(c.mcpNoMatchingTools, { exact: true })).toBeVisible()
    await search.fill('')
    await expect(action).toBeChecked()
    await expect(operation).toBeChecked()
    await panel.getByRole('button', { name: c.mcpSave, exact: true }).click()
    expect(await page.evaluate(() => window.mcpFixture.config.tools)).toEqual([
      'moviepilot_dashboard',
      'moviepilot_start_workflow',
      'mpc_music_recording_subscriptions',
    ])
    await panel.getByRole('checkbox', { name: c.mcpSelectedOnly, exact: true }).uncheck()
    await panel.getByRole('button', { name: c.mcpTitle, exact: true }).click()
    await panel.getByRole('button', { name: c.mcpTitle, exact: true }).click()
    await expect(token).toHaveCount(0)
    await page.evaluate(() => {
      const state = window.mcpFixture
      state.history = [
        {
          id: 'call',
          tool: 'moviepilot_start_workflow',
          state: 'interrupted',
          started_at: '2026-10-22T01:00:00Z',
          finished_at: '2026-10-22T01:01:00Z',
          error_code: 'tool_interrupted',
        },
        {
          id: 'recording-call',
          tool: 'mpc_music_recording_subscriptions',
          state: 'completed',
          started_at: '2026-10-22T01:02:00Z',
          finished_at: '2026-10-22T01:02:01Z',
          error_code: null,
        },
      ]
    })
    await panel.getByRole('button', { name: c.mcpReload, exact: true }).click()
    await expect(action).toBeChecked()
    await expect(panel.locator('.mcp-history')).toContainText(c.serviceToolState_interrupted)
    await expect(panel.locator('.mcp-history')).toContainText(c.errorToolInterrupted)
    await expect(panel.locator('.mcp-history')).toContainText(operationName)
    await page.evaluate(() => (window.mcpFixture.failSave = true))
    await action.uncheck()
    await panel.getByRole('button', { name: c.mcpSave, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorMcpChanged)
    await panel.getByRole('button', { name: c.mcpReload, exact: true }).click()
    await expect(action).toBeChecked()
    await page.evaluate(() => (window.mcpFixture.delayRotation = true))
    await panel.getByRole('button', { name: c.mcpRotateToken, exact: true }).click()
    await expect.poll(() => page.evaluate(() => typeof window.mcpFixture.resolveRotation)).toBe('function')
    await panel.getByRole('button', { name: c.mcpTitle, exact: true }).click()
    await panel.getByRole('button', { name: c.mcpTitle, exact: true }).click()
    await page.evaluate(() => {
      const resolve = window.mcpFixture.resolveRotation
      if (!resolve) throw new Error('Expected a pending token rotation')
      resolve()
    })
    await expect(panel.getByRole('button', { name: c.mcpRotateToken, exact: true })).toBeEnabled()
    await expect(token).toHaveCount(0)
    await panel.screenshot({
      path: `test-results/ui/mcp-${language}.png`,
      animations: 'disabled',
      style: '.fluent-topbar { visibility: hidden }',
    })
    const remotePanel = page.getByRole('region', { name: c.remoteConnectionTitle, exact: true })
    await page.evaluate(() => {
      window.mcpFixture.remoteEndpoint = 'http://192.0.2.10:33261'
      window.mcpFixture.remoteError = 'remote_version'
    })
    await remotePanel.getByRole('button', { name: c.remoteConnectionTitle, exact: true }).click()
    await expect(remotePanel).toContainText(c.remoteConnectionConfiguredOffline)
    await expect(remotePanel).toContainText(c.errorRemoteVersion)
    const remoteToken = 'fedcba9876543210'.repeat(4)
    await remotePanel
      .getByRole('textbox', { name: c.remoteConnectionEndpoint, exact: true })
      .fill('http://192.0.2.10:33261/api')
    await remotePanel.getByLabel(c.remoteConnectionToken, { exact: true }).fill(remoteToken)
    await remotePanel.getByRole('button', { name: c.remoteConnectionConnect, exact: true }).click()
    await expect(remotePanel.getByRole('status')).toHaveText(c.remoteConnectionRemote)
    await expect(remotePanel).toContainText('http://192.0.2.10:33261')
    await expect(remotePanel).toContainText(c.remoteConnectionVersion.replace('{version}', '0.1.0'))
    await expect(page.locator('body')).not.toContainText(remoteToken)
    await remotePanel.screenshot({
      path: `test-results/ui/remote-connection-${language}.png`,
      animations: 'disabled',
    })
    await remotePanel.getByRole('button', { name: c.remoteConnectionDisconnect, exact: true }).click()
    await expect(remotePanel.getByRole('status')).toHaveText(c.remoteConnectionLocal)
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    mcpFixture: ReturnType<typeof initializeMcpFixture>
  }
}

function initializeMcpFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const state = {
    config: {
      revision: 'initial',
      enabled: false,
      bind_address: '127.0.0.1',
      port: 33261,
      tools: ['moviepilot_dashboard'],
    },
    token: false,
    history: [] as ServiceToolCall[],
    failSave: false,
    requests: [] as FixtureCommand[],
    delayRotation: false,
    resolveRotation: null as (() => void) | null,
    remoteEndpoint: null as string | null,
    remoteConnected: false,
    remoteError: null as string | null,
  }
  Object.assign(window, { mcpFixture: state })
  const status = () => ({
    config: copy(state.config),
    credential_saved: state.token,
    running: state.config.enabled,
    endpoint: state.config.enabled ? `http://127.0.0.1:${state.config.port}/mcp` : null,
    api_endpoint: state.config.enabled ? `http://127.0.0.1:${state.config.port}/api` : null,
    error_code: null,
  })
  const remoteStatus = () => ({
    configured: state.remoteEndpoint !== null,
    connected: state.remoteConnected,
    endpoint: state.remoteEndpoint,
    server_version: state.remoteConnected ? '0.1.0' : null,
    error_code: state.remoteConnected ? null : state.remoteError,
  })
  Object.defineProperty(window, '__TAURI_INTERNALS__', {
    value: {
      transformCallback: () => 1,
      invoke: async (command: string, payload: CommandPayload & { endpoint?: string; token?: string }) => {
        if (command === 'plugin:event|listen') return 1
        if (command === 'plugin:event|unlisten') return
        if (command === 'remote_status') return remoteStatus()
        if (command === 'connect_remote') {
          if (payload.token !== 'fedcba9876543210'.repeat(4) || payload.endpoint !== 'http://192.0.2.10:33261/api')
            throw { code: 'remote_credentials', message: 'Remote fixture rejected the connection' }
          state.remoteEndpoint = 'http://192.0.2.10:33261'
          state.remoteConnected = true
          state.remoteError = null
          return remoteStatus()
        }
        if (command === 'disconnect_remote') {
          state.remoteConnected = false
          state.remoteEndpoint = null
          return remoteStatus()
        }
        const { type, args } = copy(payload.command)
        state.requests.push(copy(payload.command))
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
          case 'mcp_state':
            return status()
          case 'service_tools':
            return [
              { name: 'moviepilot_dashboard', description: 'Dashboard', read_only: true, input_schema: {} },
              {
                name: 'mpc_music_recording_subscriptions',
                description: 'Recording subscriptions',
                read_only: true,
                input_schema: {},
              },
              {
                name: 'moviepilot_start_workflow',
                description: 'Run workflow',
                read_only: false,
                input_schema: {},
              },
            ]
          case 'service_tool_history':
            return copy(state.history)
          case 'save_mcp_config':
            if (state.failSave) throw { code: 'mcp_changed', message: 'Backend English detail' }
            if (args.config.enabled && !state.token)
              throw { code: 'mcp_credentials', message: 'Backend English detail' }
            state.config = { ...args.config, revision: crypto.randomUUID() }
            return status()
          case 'rotate_mcp_token':
            if (state.delayRotation)
              await new Promise<void>((resolve) => {
                state.resolveRotation = resolve
              })
            state.token = true
            state.config.revision = crypto.randomUUID()
            return { token: 'abcdef0123456789'.repeat(4), state: status() }
          case 'test_mcp_server':
            return { protocol_version: '2025-11-25', tools: state.config.tools }
          default:
            return []
        }
      },
    },
  })

  return state
}
