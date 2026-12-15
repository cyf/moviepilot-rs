import { expect, test } from '@playwright/test'
import type { AgentSession, ModelProvider } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`model configuration and reviewed conversations in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans,
      errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeAssistantFixture, { language })
    await page.goto('/')
    await navigate(page, c.settingsConnections)
    const models = page.getByRole('region', { name: c.assistantModels, exact: true })
    await models.locator('summary').first().click()
    await models.getByRole('button', { name: c.assistantAddModel, exact: true }).click()
    const editor = models.getByRole('form', { name: c.assistantModelEditor, exact: true })
    await editor.getByRole('textbox', { name: c.assistantModelName, exact: true }).fill('Fixture provider')
    await editor.getByRole('combobox', { name: c.assistantProtocol, exact: true }).selectOption('openai_chat')
    for (const [protocol, url] of [
      ['anthropic', 'https://api.anthropic.com/v1'],
      ['gemini', 'https://generativelanguage.googleapis.com/v1beta'],
      ['openai_chat', 'https://api.openai.com/v1'],
    ]) {
      await editor.getByRole('combobox', { name: c.assistantProtocol, exact: true }).selectOption(protocol)
      await expect(editor.getByRole('textbox', { name: c.assistantBaseUrl, exact: true })).toHaveValue(url)
    }
    await editor.getByRole('textbox', { name: c.assistantBaseUrl, exact: true }).fill('http://127.0.0.1:12345/v1')
    await editor.getByRole('combobox', { name: c.assistantProtocol, exact: true }).selectOption('anthropic')
    await expect(editor.getByRole('textbox', { name: c.assistantBaseUrl, exact: true })).toHaveValue(
      'http://127.0.0.1:12345/v1',
    )
    await editor.getByRole('combobox', { name: c.assistantProtocol, exact: true }).selectOption('openai_chat')
    await editor.getByRole('combobox', { name: c.assistantModelId, exact: true }).fill('fixture-model')
    await editor.getByLabel(c.assistantApiKey, { exact: true }).fill('ui-isolated-key')
    await expect(editor.getByRole('checkbox', { name: c.assistantStreamReplies, exact: true })).toBeChecked()
    await editor.getByRole('checkbox', { name: c.assistantStreamReplies, exact: true }).uncheck()
    await page.evaluate(() => (window.assistantFixture.failModel = true))
    await editor.getByRole('button', { name: c.assistantSaveModel, exact: true }).click()
    await expect(models.getByRole('alert')).toHaveText(c.errorModelChanged)
    await expect(editor.getByLabel(c.assistantApiKey, { exact: true })).toHaveValue('ui-isolated-key')
    await page.evaluate(() => (window.assistantFixture.failModel = false))
    await editor.getByRole('button', { name: c.assistantSaveModel, exact: true }).click()
    await expect(editor).toHaveCount(0)
    await models.getByRole('button', { name: c.assistantEditModel, exact: true }).click()
    await expect(editor.getByRole('checkbox', { name: c.assistantStreamReplies, exact: true })).not.toBeChecked()
    await editor.getByRole('checkbox', { name: c.assistantStreamReplies, exact: true }).check()
    await editor.getByRole('button', { name: c.assistantSaveModel, exact: true }).click()
    await expect(editor).toHaveCount(0)
    await models.getByRole('button', { name: c.assistantLoadModels, exact: true }).click()
    await expect(models.locator('summary').last()).toContainText(c.assistantAvailableModels.replace('{count}', '2'))
    await models.getByRole('button', { name: c.assistantTestModel, exact: true }).click()
    await expect(models.getByRole('status')).toContainText('OK')
    await models.screenshot({ path: `test-results/ui/models-${language}.png`, animations: 'disabled' })
    await navigate(page, c.assistant)
    const assistant = page.getByRole('region', { name: c.assistant, exact: true })
    await assistant.getByRole('button', { name: c.assistantNewChat, exact: true }).click()
    await assistant.getByRole('textbox', { name: c.assistantChatTitle, exact: true }).fill('Reviewed conversation')
    await assistant.getByText(c.assistantAllowedTools, { exact: true }).click()
    await assistant.getByRole('checkbox', { name: new RegExp(c.serviceTool_moviepilot_start_workflow) }).check()
    await assistant.getByRole('button', { name: c.assistantCreate, exact: true }).click()
    const conversation = assistant.getByRole('region', { name: c.assistantConversation, exact: true })
    await conversation.getByRole('textbox', { name: c.assistantPrompt, exact: true }).fill('Run the saved workflow')
    await conversation.getByRole('button', { name: c.assistantSend, exact: true }).click()
    await expect(conversation.getByRole('button', { name: c.assistantApprove, exact: true })).toBeVisible()
    await expect(conversation.locator('.assistant-tool-call pre').first()).toContainText('saved-flow')
    await expect(conversation.getByRole('textbox', { name: c.assistantPrompt, exact: true })).toBeDisabled()
    await conversation.screenshot({
      path: `test-results/ui/assistant-approval-${language}.png`,
      animations: 'disabled',
    })
    await conversation.getByRole('button', { name: c.assistantApprove, exact: true }).click()
    await expect(conversation).toContainText('Workflow accepted.')
    await page.evaluate(() => (window.assistantFixture.failSend = true))
    await conversation.getByRole('textbox', { name: c.assistantPrompt, exact: true }).fill('Keep this draft')
    await conversation.getByRole('button', { name: c.assistantSend, exact: true }).click()
    await expect(assistant.getByRole('alert')).toHaveText(c.errorModelCredentials)
    await expect(conversation.getByRole('textbox', { name: c.assistantPrompt, exact: true })).toHaveValue(
      'Keep this draft',
    )
    await page.evaluate(() => (window.assistantFixture.failSend = false))
    await conversation.getByRole('button', { name: c.assistantSend, exact: true }).click()
    await conversation.getByRole('button', { name: c.assistantDeny, exact: true }).click()
    await expect(conversation).toContainText('Action declined.')
    await conversation.getByText(c.assistantChatSettings, { exact: true }).click()
    await conversation.getByRole('textbox', { name: c.assistantChatTitle, exact: true }).fill('Renamed conversation')
    await conversation.getByRole('button', { name: c.save, exact: true }).click()
    await expect(conversation.getByRole('heading', { name: 'Renamed conversation', exact: true })).toBeVisible()
    await page.evaluate(() => {
      const state = window.assistantFixture
      state.providers.push({
        ...state.providers[0],
        config: { ...state.providers[0].config, id: 'second-model', name: 'Second provider' },
      })
    })
    await assistant.getByRole('button', { name: c.refresh, exact: true }).click()
    await conversation.getByRole('combobox', { name: c.assistantProvider, exact: true }).selectOption('second-model')
    await conversation.getByRole('button', { name: c.assistantApplyProvider, exact: true }).click()
    expect(await page.evaluate(() => window.assistantFixture.sessions[0].provider_id)).toBe('second-model')
    await page.evaluate(() => (window.assistantFixture.streamNext = true))
    await conversation.getByRole('textbox', { name: c.assistantPrompt, exact: true }).fill('One more')
    await conversation.getByRole('button', { name: c.assistantSend, exact: true }).click()
    await expect(conversation.getByText(c.assistantStreaming, { exact: true })).toBeVisible()
    await expect(conversation.getByRole('button', { name: c.assistantApprove, exact: true })).toHaveCount(0)
    await page.evaluate(() => {
      const session = window.assistantFixture.sessions[0]
      const message = session.messages.at(-1)
      if (!message) throw new Error('Expected a streamed fixture message')
      message.text = 'Complete streamed reply 中文'
      message.incomplete = false
      session.state = 'completed'
      session.revision = crypto.randomUUID()
    })
    await expect(conversation.getByText('Complete streamed reply 中文', { exact: true })).toBeVisible()
    await expect(conversation.getByText(c.assistantStreaming, { exact: true })).toHaveCount(0)
    await page.evaluate(() => (window.assistantFixture.streamNext = true))
    await conversation.getByRole('textbox', { name: c.assistantPrompt, exact: true }).fill('Stop this streamed reply')
    await conversation.getByRole('button', { name: c.assistantSend, exact: true }).click()
    await expect(conversation.getByText(c.assistantStreaming, { exact: true })).toBeVisible()
    await conversation.getByRole('button', { name: c.assistantStop, exact: true }).click()
    await expect(conversation.getByRole('status')).toHaveText(c.assistantState_cancelled)
    await expect(conversation.getByText(c.assistantIncomplete, { exact: true })).toBeVisible()
    await conversation.screenshot({
      path: `test-results/ui/assistant-interrupted-${language}.png`,
      animations: 'disabled',
    })
    const requests = await page.evaluate(() => window.assistantFixture.requests)
    expect(requests.filter((r) => r.type === 'review_agent_tool').map((r) => r.args.allow)).toEqual([true, false])
    const creation = requests.find((r) => r.type === 'create_agent_session')
    if (!creation) throw new Error('Expected a session creation request')
    expect(creation.args.tools).toEqual(['moviepilot_dashboard', 'moviepilot_start_workflow'])
    page.once('dialog', (dialog) => dialog.accept())
    await conversation.getByRole('button', { name: c.assistantDeleteChat, exact: true }).click()
    await expect(assistant.getByText(c.assistantNoChats, { exact: true })).toBeVisible()
    await navigate(page, c.settingsConnections)
    await models.locator('summary').first().click()
    await models.getByRole('button', { name: c.assistantAddModel, exact: true }).click()
    await editor.getByRole('textbox', { name: c.assistantModelName, exact: true }).fill('Native provider')
    await editor.getByRole('combobox', { name: c.assistantProtocol, exact: true }).selectOption('anthropic')
    await editor.getByRole('textbox', { name: c.assistantBaseUrl, exact: true }).fill('http://127.0.0.1:12345/native')
    await editor.getByRole('combobox', { name: c.assistantModelId, exact: true }).fill('user-selected-native-model')
    await editor.getByRole('checkbox', { name: c.assistantRequireCredential, exact: true }).uncheck()
    await editor.getByRole('button', { name: c.assistantSaveModel, exact: true }).click()
    await expect(
      models.getByText(`user-selected-native-model · ${c.assistantAnthropic}`, { exact: true }),
    ).toBeVisible()
    await models.getByRole('button', { name: c.assistantEditModel, exact: true }).click()
    await editor.getByRole('combobox', { name: c.assistantProtocol, exact: true }).selectOption('gemini')
    await expect(editor.getByRole('textbox', { name: c.assistantBaseUrl, exact: true })).toHaveValue(
      'http://127.0.0.1:12345/native',
    )
    await editor.getByRole('button', { name: c.assistantSaveModel, exact: true }).click()
    await expect(models.getByText(`user-selected-native-model · ${c.assistantGemini}`, { exact: true })).toBeVisible()
    await page.evaluate(() => (window.assistantFixture.failCatalog = true))
    await models.getByRole('button', { name: c.assistantLoadModels, exact: true }).click()
    await expect(models.getByRole('alert')).toHaveText(c.errorModelCatalogTimeout)
    await page.evaluate(() => (window.assistantFixture.failCatalog = false))
    await models.getByRole('button', { name: c.assistantLoadModels, exact: true }).click()
    await expect(models.getByRole('alert')).toHaveCount(0)
    await models.screenshot({ path: `test-results/ui/native-model-protocols-${language}.png`, animations: 'disabled' })
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    assistantFixture: ReturnType<typeof initializeAssistantFixture>
  }
}

function initializeAssistantFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const state = {
    providers: [] as ModelProvider[],
    failCatalog: false,
    streamNext: false,
    sessions: [] as AgentSession[],
    failModel: false,
    failSend: false,
    requests: [] as FixtureCommand[],
  }
  Object.assign(window, { assistantFixture: state })
  const list = () => ({
    items: state.sessions.map((s) => ({
      id: s.id,
      title: s.title,
      provider_id: s.provider_id,
      state: s.state,
      updated_at: s.updated_at,
      message_count: s.messages.length,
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
          case 'model_providers':
            return copy(state.providers)
          case 'save_model_provider':
            if (state.failModel) throw { code: 'model_changed', message: 'Backend English detail' }
            state.providers = [
              {
                config: { ...args.config, id: args.config.id || 'model', revision: crypto.randomUUID() },
                credential_saved: args.config.credential_required && args.credential !== '',
              },
            ]
            return copy(state.providers[0])
          case 'model_catalog':
            if (state.failCatalog) throw { code: 'model_catalog_timeout', message: 'Backend English detail' }
            return ['fixture-model', 'another-model']
          case 'test_model_provider':
            return { model: 'fixture-model', reply: 'OK' }
          case 'service_tools':
            return [
              { name: 'moviepilot_dashboard', read_only: true, description: 'Dashboard', input_schema: {} },
              { name: 'moviepilot_start_workflow', read_only: false, description: 'Workflow', input_schema: {} },
            ]
          case 'agent_sessions':
            return copy(list())
          case 'create_agent_session': {
            const session: AgentSession = {
              id: crypto.randomUUID(),
              revision: crypto.randomUUID(),
              title: args.title,
              provider_id: args.provider_id,
              tools: args.tools,
              state: 'ready',
              messages: [],
              updated_at: '2026-10-22T03:00:00Z',
              error_code: null,
            }
            state.sessions.push(session)
            return copy(session)
          }
          case 'agent_session':
            return copy(state.sessions.find((s) => s.id === args.id))
          case 'send_agent_message': {
            if (state.failSend) throw { code: 'model_credentials', message: 'Backend English detail' }
            const session = state.sessions.find((s) => s.id === args.id)
            if (!session) throw new Error('Fixture session not found')
            session.messages.push({
              id: crypto.randomUUID(),
              role: 'user',
              incomplete: false,
              text: args.prompt,
              tools: [],
              created_at: '2026-10-22T03:00:00Z',
            })
            if (state.streamNext) {
              state.streamNext = false
              session.messages.push({
                id: crypto.randomUUID(),
                role: 'assistant',

                text: 'Partial reply 中文',
                incomplete: true,
                tools: [],
                created_at: '2026-10-22T03:00:01Z',
              })
              session.state = 'running'
              session.revision = crypto.randomUUID()
              return copy(session)
            }
            session.messages.push({
              id: crypto.randomUUID(),
              role: 'assistant',
              incomplete: false,
              text: language === 'en' ? 'Review this workflow.' : '请审核此工作流。',
              tools: [
                {
                  id: crypto.randomUUID(),
                  name: 'moviepilot_start_workflow',
                  arguments: { workflow_id: 'saved-flow' },
                  state: 'pending',
                  result: null,
                  error_code: null,
                },
              ],
              created_at: '2026-10-22T03:00:01Z',
            })
            session.state = 'awaiting_approval'
            session.revision = crypto.randomUUID()
            return copy(session)
          }
          case 'review_agent_tool': {
            const session = state.sessions.find((s) => s.id === args.id)
            if (!session) throw new Error('Fixture session not found')
            const call = session.messages.flatMap((m) => m.tools).find((tool) => tool.id === args.call_id)
            if (!call) throw new Error('Fixture tool call not found')
            call.state = args.allow ? 'completed' : 'denied'
            call.result = args.allow ? { data: { accepted: true } } : { error: { code: 'agent_denied' } }
            call.error_code = args.allow ? null : 'agent_denied'
            session.messages.push({
              id: crypto.randomUUID(),
              role: 'assistant',
              incomplete: false,
              text: args.allow ? 'Workflow accepted.' : 'Action declined.',
              tools: [],
              created_at: '2026-10-22T03:00:02Z',
            })
            session.state = 'completed'
            session.revision = crypto.randomUUID()
            return copy(session)
          }
          case 'stop_agent_session': {
            const session = state.sessions.find((s) => s.id === args.id)
            if (!session) throw new Error('Fixture session not found')
            session.state = 'cancelled'
            session.revision = crypto.randomUUID()
            return copy(session)
          }
          case 'rename_agent_session': {
            const session = state.sessions.find((s) => s.id === args.id)
            if (!session) throw new Error('Fixture session not found')
            session.title = args.title
            session.revision = crypto.randomUUID()
            return copy(session)
          }
          case 'set_agent_provider': {
            const session = state.sessions.find((s) => s.id === args.id)
            if (!session) throw new Error('Fixture session not found')
            session.provider_id = args.provider_id
            session.state = 'ready'
            session.revision = crypto.randomUUID()
            return copy(session)
          }
          case 'delete_agent_session':
            state.sessions = state.sessions.filter((s) => s.id !== args.id)
            return null
          default:
            return []
        }
      },
    },
  })

  return state
}
