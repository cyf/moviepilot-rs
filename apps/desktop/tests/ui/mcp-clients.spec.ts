import { expect, test } from '@playwright/test'
import type { AgentSession, McpClient } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`external MCP setup and reviewed assistant calls in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeMcpClientsFixture, { language })
    await page.goto('/')
    await navigate(page, c.settingsConnections)
    const panel = page.getByRole('region', { name: c.mcpClientsTitle, exact: true })
    await panel.getByRole('button', { name: c.mcpClientsTitle, exact: true }).click()
    await expect(panel.getByText(c.mcpClientEmpty, { exact: true })).toBeVisible()
    await panel.getByRole('button', { name: c.mcpClientAdd, exact: true }).click()
    const editor = panel.getByRole('form', { name: c.mcpClientEditor, exact: true })
    await editor.getByRole('textbox', { name: c.mcpClientName, exact: true }).fill('Fixture external')
    await editor.getByRole('textbox', { name: c.mcpClientUrl, exact: true }).fill('https://fixture.example/mcp')
    await editor.getByRole('button', { name: c.mcpClientAddHeader, exact: true }).click()
    await editor.getByRole('textbox', { name: c.mcpClientHeaderName, exact: true }).fill('Authorization')
    await editor.getByLabel(c.mcpClientSecretValue, { exact: true }).fill('Bearer fixture-only-secret')
    await editor.getByRole('button', { name: c.mcpClientSave, exact: true }).click()
    const server = panel.getByRole('article')
    const tools = server.getByRole('button', { name: c.mcpClientTools.replace('{count}', '1'), exact: true })
    await expect(server.getByRole('heading', { name: 'Fixture external', exact: true })).toBeVisible()
    await expect(panel.getByText(`${c.mcpClientHeaderName}: Authorization`, { exact: true })).toBeVisible()
    await expect(panel).not.toContainText('fixture-only-secret')
    await page.evaluate(() => {
      window.mcpClientsFixture.failDiscovery = true
    })
    await server.getByRole('button', { name: c.mcpClientDiscover, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorMcpClientResponse)
    await page.evaluate(() => {
      window.mcpClientsFixture.failDiscovery = false
    })
    await server.getByRole('button', { name: c.mcpClientDiscover, exact: true }).click()
    await expect(tools).toBeVisible()
    await server.getByRole('button', { name: c.mcpClientEdit, exact: true }).click()
    await editor.getByRole('button', { name: c.mcpClientAddHeader, exact: true }).click()
    await expect(editor.getByLabel(c.mcpClientSecretValue, { exact: true })).toHaveValue('')
    await editor.getByRole('button', { name: c.cancel, exact: true }).click()
    await tools.click()
    await expect(server.getByText('echo', { exact: true })).toBeVisible()
    await panel.screenshot({ path: `test-results/ui/mcp-clients-${language}.png` })
    await server.getByRole('button', { name: c.mcpClientEdit, exact: true }).click()
    await editor.getByRole('combobox', { name: c.mcpClientTransport, exact: true }).selectOption('stdio')
    await editor.getByRole('textbox', { name: c.mcpClientCommand, exact: true }).fill('fixture-mcp')
    await editor.getByRole('textbox', { name: c.mcpClientArguments, exact: true }).fill('[invalid]')
    await editor.getByRole('button', { name: c.mcpClientSave, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorMcpClientConfiguration)
    await editor.getByRole('textbox', { name: c.mcpClientArguments, exact: true }).fill('["spaces ; & $() 中文"]')
    await editor.getByRole('checkbox', { name: c.mcpClientClearCredentials, exact: true }).check()
    await editor.getByRole('button', { name: c.mcpClientSave, exact: true }).click()
    await expect(server.getByText(c.mcpClientNoCredentials, { exact: true })).toBeVisible()
    const saved = await page.evaluate(() => {
      const request = window.mcpClientsFixture.requests.filter((request) => request.type === 'save_mcp_client').at(-1)
      if (!request) throw new Error('Expected a saved MCP client request')
      return request.args
    })
    expect(saved.config.arguments).toEqual(['spaces ; & $() 中文'])
    expect(saved.credentials).toEqual({ headers: {}, environment: {} })
    await server.getByRole('button', { name: c.mcpClientStartDiscover, exact: true }).click()
    await expect(tools).toBeVisible()
    await navigate(page, c.assistant)
    const assistant = page.getByRole('region', { name: c.assistant, exact: true })
    await assistant.getByRole('button', { name: c.assistantNewChat, exact: true }).click()
    await assistant.getByRole('textbox', { name: c.assistantChatTitle, exact: true }).fill('External conversation')
    await assistant.getByText(c.assistantAllowedTools, { exact: true }).click()
    const remote = assistant.getByRole('checkbox', { name: /Fixture external \/ echo/ })
    await expect(remote).not.toBeChecked()
    await remote.check()
    await assistant.getByRole('button', { name: c.assistantCreate, exact: true }).click()
    const conversation = assistant.getByRole('region', { name: c.assistantConversation, exact: true })
    for (const allow of [false, true]) {
      await conversation
        .getByRole('textbox', { name: c.assistantPrompt, exact: true })
        .fill('Use selected external tool')
      await conversation.getByRole('button', { name: c.assistantSend, exact: true }).click()
      await expect(conversation.getByRole('button', { name: c.assistantApprove, exact: true })).toBeVisible()
      expect(await page.evaluate(() => window.mcpClientsFixture.calls)).toBe(0)
      await expect(conversation.locator('pre').last()).toContainText('中文 input')
      await conversation
        .getByRole('button', { name: allow ? c.assistantApprove : c.assistantDeny, exact: true })
        .click()
      await expect(conversation.getByRole('button', { name: c.assistantApprove, exact: true })).toHaveCount(0)
    }
    expect(await page.evaluate(() => window.mcpClientsFixture.calls)).toBe(1)
    await conversation.locator('.assistant-tool-call').last().locator('summary').click()
    await expect(conversation.getByText(/External 中文 result/)).toBeVisible()
    await conversation.screenshot({ path: `test-results/ui/mcp-client-conversation-${language}.png` })
    await navigate(page, c.settingsConnections)
    const access = page.getByRole('region', { name: c.mcpTitle, exact: true })
    await access.getByRole('button', { name: c.mcpTitle, exact: true }).click()
    await expect(access.getByText('Fixture external / echo', { exact: true })).toBeVisible()
    await expect(access.getByText('old_remote_alias', { exact: true })).toBeVisible()
    await panel.getByRole('button', { name: c.mcpClientsTitle, exact: true }).click()
    await server.getByRole('button', { name: c.remove, exact: true }).click()
    await page.getByRole('alertdialog').getByRole('button', { name: c.remove, exact: true }).click()
    await expect(panel.getByText(c.mcpClientEmpty, { exact: true })).toBeVisible()
    await navigate(page, c.assistant)
    await assistant.getByRole('button', { name: 'External conversation', exact: false }).click()
    await expect(conversation.locator('.assistant-tool-call').last().locator('summary')).toContainText(
      'Fixture external / echo',
    )
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    mcpClientsFixture: ReturnType<typeof initializeMcpClientsFixture>
  }
}

function initializeMcpClientsFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const state = {
    clients: [] as McpClient[],
    sessions: [] as AgentSession[],
    requests: [] as FixtureCommand[],
    failDiscovery: false,
    calls: 0,
  }
  Object.assign(window, { mcpClientsFixture: state })
  const listing = () => ({
    items: state.sessions.map((session) => ({
      id: session.id,
      title: session.title,
      provider_id: session.provider_id,
      state: session.state,
      updated_at: session.updated_at,
      message_count: session.messages.length,
    })),
    page: 1,
    total: state.sessions.length,
    pages: 1,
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
        const { type, args } = copy(payload.command)
        state.requests.push(copy(payload.command))
        switch (type) {
          case 'get_settings':
            return {
              language,
              theme: language === 'en' ? 'light' : 'dark',
              tmdb_url: 'https://api.themoviedb.org/3',
              prowlarr_url: '',
              qbittorrent_url: '',
              qbittorrent_username: '',
              library_path: '',
              path_mappings: [],
              media_server_url: '',
              media_server_kind: 'jellyfin',
            }
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'mcp_clients':
            return copy(state.clients)
          case 'mcp_client_tools':
            return copy(state.clients.filter((client) => client.config.enabled).flatMap((client) => client.tools))
          case 'save_mcp_client': {
            const old = state.clients.find((client) => client.config.id === args.config.id)
            const names = args.credentials
              ? [
                  ...Object.keys(args.credentials.headers).map((key) => `header:${key}`),
                  ...Object.keys(args.credentials.environment).map((key) => `env:${key}`),
                ]
              : old?.credential_names || []
            const client = {
              config: {
                ...args.config,
                id: args.config.id || crypto.randomUUID(),
                revision: crypto.randomUUID(),
              },
              credential_saved: names.length > 0,
              credential_names: names,
              tools: [],
              discovered_at: null,
            }
            state.clients = [...state.clients.filter((item) => item.config.id !== client.config.id), client]
            return copy(client)
          }
          case 'discover_mcp_client': {
            if (state.failDiscovery) throw { code: 'mcp_client_response', message: 'Backend English detail' }
            const client = state.clients.find((item) => item.config.id === args.id)
            if (!client) throw new Error('Fixture client not found')
            client.tools = [
              {
                name: 'mcp_fixture_echo',
                original_name: 'echo',
                server_id: client.config.id,
                server_revision: client.config.revision,
                server_name: client.config.name,
                description: 'External fixture description',
                input_schema: { type: 'object', properties: { message: { type: 'string' } } },
              },
            ]
            client.discovered_at = '2026-10-22T10:00:00Z'
            return copy(client)
          }
          case 'delete_mcp_client':
            state.clients = state.clients.filter((client) => client.config.id !== args.id)
            return null
          case 'model_providers':
            return [
              {
                config: {
                  id: 'model',
                  name: 'Fixture model',
                  enabled: true,
                  protocol: 'openai_chat',
                  model: 'fixture',
                },
                credential_saved: false,
              },
            ]
          case 'service_tools':
            return [
              {
                name: 'moviepilot_dashboard',
                read_only: true,
                description: 'Dashboard',
                input_schema: { type: 'object' },
              },
            ]
          case 'mcp_state':
            return {
              config: { revision: 'fixture', port: 33261, enabled: false, tools: ['moviepilot_dashboard'] },
              running: false,
              credential_saved: false,
              endpoint: null,
              error_code: null,
            }
          case 'service_tool_history':
            return [
              {
                id: 'external-call',
                tool: 'mcp_fixture_echo',
                source_label: 'Fixture external / echo',
                state: 'completed',
                started_at: '2026-10-22T10:00:00Z',
                finished_at: '2026-10-22T10:00:01Z',
                error_code: null,
              },
              {
                id: 'old-call',
                tool: 'old_remote_alias',
                state: 'interrupted',
                started_at: '2026-10-22T10:00:00Z',
                finished_at: '2026-10-22T10:00:01Z',
                error_code: null,
              },
            ]
          case 'agent_sessions':
            return copy(listing())
          case 'create_agent_session': {
            const session: AgentSession = {
              id: crypto.randomUUID(),
              revision: crypto.randomUUID(),
              title: args.title,
              provider_id: args.provider_id,
              tools: args.tools,
              state: 'ready',
              messages: [],
              updated_at: '2026-10-22T10:00:00Z',
              error_code: null,
            }
            state.sessions.push(session)
            return copy(session)
          }
          case 'agent_session':
            return copy(state.sessions.find((session) => session.id === args.id))
          case 'send_agent_message': {
            const session = state.sessions.find((item) => item.id === args.id)
            if (!session) throw new Error('Fixture session not found')
            session.messages.push({
              id: crypto.randomUUID(),
              role: 'user',
              incomplete: false,
              text: args.prompt,
              tools: [],
              created_at: session.updated_at,
            })
            session.messages.push({
              id: crypto.randomUUID(),
              role: 'assistant',
              incomplete: false,
              text: '',
              tools: [
                {
                  id: crypto.randomUUID(),
                  name: 'mcp_fixture_echo',
                  source_label: 'Fixture external / echo',
                  arguments: { message: '中文 input' },
                  state: 'pending',
                  result: null,
                  error_code: null,
                },
              ],
              created_at: session.updated_at,
            })
            session.state = 'awaiting_approval'
            session.revision = crypto.randomUUID()
            return copy(session)
          }
          case 'review_agent_tool': {
            const session = state.sessions.find((item) => item.id === args.id)
            if (!session) throw new Error('Fixture session not found')
            const call = session.messages.flatMap((message) => message.tools).find((item) => item.id === args.call_id)
            if (!call) throw new Error('Fixture tool call not found')
            call.state = args.allow ? 'completed' : 'denied'
            call.result = args.allow
              ? { data: { content: [{ type: 'text', text: 'External 中文 result' }] } }
              : { error: { code: 'agent_denied' } }
            if (args.allow) state.calls++
            session.state = 'completed'
            session.revision = crypto.randomUUID()
            return copy(session)
          }
          default:
            return []
        }
      },
    },
  })

  return state
}
