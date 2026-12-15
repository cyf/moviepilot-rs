import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { navigate } from './navigate.mjs'

// Native API adapters through real Settings, IPC, SQLite and Rust tools.
// Both profiles explicitly disable auth; this fixture never writes to the OS vault.
export async function smokeModelProtocols(page, waitForNative) {
  const requests = []
  const workflowId = 'native-model-protocols'
  const server = createServer(async (request, response) => {
    try {
      let raw = ''
      for await (const chunk of request) {
        raw += chunk
        if (raw.length > 2 * 1024 * 1024) throw Error('Oversized native model fixture request')
      }
      const body = raw ? JSON.parse(raw) : null,
        url = new URL(request.url, 'http://127.0.0.1')
      const protocol = url.pathname.startsWith('/anthropic/') ? 'anthropic' : 'gemini',
        model = `native-${protocol}`
      requests.push({ path: url.pathname, query: url.search, headers: request.headers, body, protocol })
      if (url.pathname.endsWith('/models')) {
        response.setHeader('Content-Type', 'application/json')
        response.end(
          JSON.stringify(
            protocol === 'anthropic'
              ? { data: [{ id: model }], has_more: false }
              : { models: [{ name: `models/${model}`, supportedGenerationMethods: ['generateContent'] }] },
          ),
        )
        return
      }
      assert.equal(
        url.pathname,
        protocol === 'anthropic'
          ? '/anthropic/v1/messages'
          : '/gemini/v1beta/models/native-gemini:streamGenerateContent',
      )
      if (protocol === 'anthropic') assert.equal(request.headers['anthropic-version'], '2023-06-01')
      else assert.equal(url.searchParams.get('alt'), 'sse')
      const history = protocol === 'anthropic' ? body.messages : body.contents,
        blocks = history.at(-1)[protocol === 'anthropic' ? 'content' : 'parts']
      const test = blocks.some((block) => block.text?.startsWith('Reply with OK.'))
      const result = blocks.findLast((block) =>
        protocol === 'anthropic' ? block.type === 'tool_result' : block.functionResponse,
      )
      const read =
        protocol === 'anthropic'
          ? result?.tool_use_id === `${protocol}-read`
          : result?.functionResponse?.name === 'moviepilot_dashboard'
      let text = '',
        call = null
      if (test) text = 'OK'
      else if (!result) call = { id: `${protocol}-read`, name: 'moviepilot_dashboard', args: {} }
      else if (read)
        call = { id: `${protocol}-action`, name: 'moviepilot_start_workflow', args: { workflow_id: workflowId } }
      else text = `Native ${protocol} finished`
      const prefix = text.startsWith('Native ') ? 'Native ' : text
      const event = (value) => response.write(`data: ${JSON.stringify(value)}\r\n\r\n`)
      const pause = () =>
        new Promise((resolve) => {
          const timer = setTimeout(resolve, 1200)
          response.once('close', () => {
            clearTimeout(timer)
            resolve()
          })
        })
      response.setHeader('Content-Type', 'text/event-stream; charset=utf-8')
      if (protocol === 'anthropic') {
        event({
          type: 'message_start',
          message: { type: 'message', role: 'assistant', content: [], stop_reason: null },
        })
        event({
          type: 'content_block_start',
          index: 0,
          content_block: {
            type: 'thinking',
            thinking: 'protocol-private reasoning',
            signature: 'protocol-private signature',
          },
        })
        event({ type: 'content_block_stop', index: 0 })
        if (text) {
          event({ type: 'content_block_start', index: 1, content_block: { type: 'text', text: prefix } })
          if (prefix !== text) {
            await pause()
            if (response.destroyed) return
            event({
              type: 'content_block_delta',
              index: 1,
              delta: { type: 'text_delta', text: text.slice(prefix.length) },
            })
          }
          event({ type: 'content_block_stop', index: 1 })
        }
        if (call) {
          const args = JSON.stringify(call.args)
          event({
            type: 'content_block_start',
            index: 1,
            content_block: { type: 'tool_use', id: call.id, name: call.name, input: {} },
          })
          event({
            type: 'content_block_delta',
            index: 1,
            delta: { type: 'input_json_delta', partial_json: args.slice(0, 2) },
          })
          event({
            type: 'content_block_delta',
            index: 1,
            delta: { type: 'input_json_delta', partial_json: args.slice(2) },
          })
          event({ type: 'content_block_stop', index: 1 })
        }
        event({
          type: 'message_delta',
          delta: { stop_reason: call ? 'tool_use' : 'end_turn' },
          usage: { output_tokens: 16 },
        })
        event({ type: 'message_stop' })
      } else {
        const parts = [
          { text: 'protocol-private reasoning', thought: true, thoughtSignature: 'protocol-private signature' },
        ]
        if (call) {
          const functionCall = { name: call.name, args: call.args }
          if (call.name === 'moviepilot_start_workflow') functionCall.id = call.id
          parts.push({ functionCall, thoughtSignature: 'protocol-private function signature' })
        }
        if (text) parts.push({ text: prefix })
        event({ candidates: [{ index: 0, content: { role: 'model', parts } }] })
        if (prefix !== text) {
          await pause()
          if (response.destroyed) return
        }
        event({
          candidates: [
            {
              index: 0,
              content: { role: 'model', parts: text ? [{ text: text.slice(prefix.length) }] : [] },
              finishReason: 'STOP',
            },
          ],
        })
      }
      response.end()
    } catch {
      response.statusCode = 500
      response.end(JSON.stringify({ fixture_error: 'Fixture request failed' }))
    }
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const base = `http://127.0.0.1:${server.address().port}`
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  try {
    await execute({
      type: 'save_workflow',
      args: {
        workflow: {
          id: workflowId,
          name: 'Native model protocols',
          enabled: true,
          nodes: [
            {
              id: 'wait',
              name: 'Wait',
              action: { kind: 'wait', seconds: 1 },
              join: 'all',
              max_attempts: 1,
              retry_delay_seconds: 0,
              when: '',
              inputs: {},
            },
          ],
          edges: [],
          trigger: { kind: 'manual' },
          revision: 0,
        },
      },
    })
    for (const protocol of ['anthropic', 'gemini']) {
      const name = `Native ${protocol}`,
        model = `native-${protocol}`,
        title = `${name} conversation`
      await navigate(page, '服务与连接')
      const models = page.getByRole('region', { name: 'AI 模型提供商', exact: true })
      await models.locator('summary').first().click()
      await models.getByRole('button', { name: '添加模型提供商', exact: true }).click()
      const editor = models.getByRole('form', { name: '模型提供商设置', exact: true })
      await editor.getByRole('textbox', { name: '提供商名称', exact: true }).fill(name)
      await editor.getByRole('combobox', { name: '模型 API 协议', exact: true }).selectOption(protocol)
      assert.equal(
        await editor.getByRole('textbox', { name: '模型 API 基础地址', exact: true }).inputValue(),
        protocol === 'anthropic' ? 'https://api.anthropic.com/v1' : 'https://generativelanguage.googleapis.com/v1beta',
      )
      await editor
        .getByRole('textbox', { name: '模型 API 基础地址', exact: true })
        .fill(`${base}/${protocol}/${protocol === 'anthropic' ? 'v1' : 'v1beta'}`)
      await editor.getByRole('combobox', { name: '模型 ID', exact: true }).fill(model)
      await editor.getByRole('checkbox', { name: '需要 API 密钥', exact: true }).uncheck()
      await editor.getByRole('button', { name: '保存模型提供商', exact: true }).click()
      const card = models.locator('.model-card').filter({ has: page.getByRole('heading', { name, exact: true }) })
      await card
        .getByText(protocol === 'anthropic' ? `${model} · Anthropic Messages` : `${model} · Google Gemini`, {
          exact: true,
        })
        .waitFor()
      await card.getByRole('button', { name: '加载模型目录', exact: true }).click()
      await card.getByText('可用模型（1）', { exact: true }).waitFor()
      await card.getByRole('button', { name: '测试模型（消耗令牌）', exact: true }).click()
      await card.getByRole('status').filter({ hasText: 'OK' }).waitFor()
      await card.screenshot({ path: `test-results/native/model-${protocol}-zh-Hans-dark.png`, animations: 'disabled' })
      const profile = (await execute({ type: 'model_providers' })).find((provider) => provider.config.name === name)
      assert.equal(profile.config.protocol, protocol)
      assert.equal(profile.credential_saved, false)
      await navigate(page, '智能助手')
      const assistant = page.getByRole('region', { name: '智能助手', exact: true })
      await assistant.getByRole('button', { name: '新建对话', exact: true }).click()
      await assistant.getByRole('combobox', { name: '模型提供商', exact: true }).selectOption(profile.config.id)
      await assistant.getByRole('textbox', { name: '对话标题', exact: true }).fill(title)
      await assistant.getByText('对话工具', { exact: true }).click()
      await assistant.getByRole('checkbox', { name: /启动工作流/ }).check()
      await assistant.getByRole('button', { name: '创建对话', exact: true }).click()
      const sessionId = (await execute({ type: 'agent_sessions', args: { page: 1 } })).items.find(
        (session) => session.title === title,
      ).id
      const current = () => execute({ type: 'agent_session', args: { id: sessionId } })
      const conversation = assistant.getByRole('region', { name: '当前对话', exact: true })
      await conversation.getByRole('textbox', { name: '消息', exact: true }).fill(`Native ${protocol} tool request`)
      await conversation.getByRole('button', { name: '发送消息', exact: true }).click()
      await conversation.getByRole('button', { name: '批准此操作', exact: true }).waitFor()
      let session = await current()
      assert.equal(session.messages[1].tools[0].state, 'completed')
      assert.equal(session.messages[1].tools[0].result.data.library_items, 0)
      assert.equal(
        (await execute({ type: 'workflow_runs', args: { workflow_id: workflowId, page: 1 } })).total,
        protocol === 'anthropic' ? 0 : 1,
      )
      await conversation.getByRole('button', { name: '批准此操作', exact: true }).click()
      await conversation.getByText('正在接收回复…', { exact: true }).waitFor()
      await conversation.screenshot({
        path: `test-results/native/assistant-${protocol}-streaming-zh-Hans-dark.png`,
        animations: 'disabled',
      })
      await waitForNative(
        async () => (await current()).state === 'completed',
        `${protocol} conversation did not finish`,
      )
      session = await current()
      assert.equal(session.messages.at(-1).text, `Native ${protocol} finished`)
      assert(!JSON.stringify(session).includes('protocol-private'))
      const action = session.messages
        .flatMap((message) => message.tools)
        .find((call) => call.name === 'moviepilot_start_workflow')
      assert.equal(action.state, 'completed')
      await waitForNative(
        async () =>
          (await execute({ type: 'workflow_run', args: { id: action.result.data.id } })).state === 'completed',
        `${protocol} approved workflow did not finish`,
      )
    }
    await execute({ type: 'delete_workflow', args: { id: workflowId } })
    for (const protocol of ['anthropic', 'gemini']) {
      const generated = requests.filter((request) => request.protocol === protocol && request.body)
      assert.equal(generated.length, 4)
      const continuation = generated.at(-1).body
      assert(JSON.stringify(continuation).includes('protocol-private'))
      if (protocol === 'gemini') {
        const result = generated[2].body.contents
          .flatMap((message) => message.parts)
          .find((part) => part.functionResponse?.name === 'moviepilot_dashboard').functionResponse
        assert.equal(result.id, undefined)
      }
    }
    assert(
      requests.every(
        (request) =>
          !request.headers.authorization &&
          !request.headers['x-api-key'] &&
          !request.headers['x-goog-api-key'] &&
          !request.query.includes('key='),
      ),
    )
    console.log(
      'PASS: native Anthropic/Google setup, provider presets, catalogs, streamed model tests/conversations, private signature continuity, missing Google call IDs, real dashboard tools and approved workflows without OS-vault fixture writes.',
    )
  } finally {
    await new Promise((resolve) => server.close(resolve))
  }
}
