import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { navigate } from './navigate.mjs'

// Real IPC, SQLite, model HTTP and Rust tools. The fixture uses no OS-vault credential.
export async function smokeAssistant(page, waitForNative) {
  const requests = [],
    turns = new Map()
  const server = createServer(async (request, response) => {
    try {
      let raw = ''
      for await (const chunk of request) {
        raw += chunk
        if (raw.length > 2 * 1024 * 1024) throw Error('Oversized model fixture request')
      }
      const body = raw ? JSON.parse(raw) : null
      requests.push({ path: request.url, authorization: request.headers.authorization, body })
      response.setHeader('Content-Type', 'application/json')
      if (request.url === '/v1/models') {
        response.end(JSON.stringify({ data: [{ id: 'native-fixture' }] }))
        return
      }
      if (request.url !== '/v1/chat/completions') {
        response.statusCode = 404
        response.end('{}')
        return
      }
      const messages = body.messages,
        last = messages.at(-1),
        user = messages.findLast((message) => message.role === 'user').content
      let text = '',
        calls = []
      if (user.startsWith('Reply with OK.')) text = 'OK'
      else if (user === 'Native assistant request 4') text = 'Native assistant streaming cancellation'
      else {
        if (!turns.has(user)) turns.set(user, turns.size + 1)
        const turn = turns.get(user)
        if (last.role === 'user')
          calls = [
            {
              id: `native_read_${turn}`,
              type: 'function',
              function: { name: 'moviepilot_dashboard', arguments: '{}' },
            },
          ]
        else if (last.tool_call_id === `native_read_${turn}`)
          calls = [
            {
              id: `native_action_${turn}`,
              type: 'function',
              function: {
                name: 'moviepilot_start_workflow',
                arguments: JSON.stringify({ workflow_id: 'native-agent-acceptance' }),
              },
            },
          ]
        else text = `Native assistant turn finished: ${user}`
      }
      if (body.stream) {
        response.setHeader('Content-Type', 'text/event-stream; charset=utf-8')
        const chunk = (delta, finish_reason = null) =>
          response.write(`data: ${JSON.stringify({ choices: [{ index: 0, delta, finish_reason }] })}\r\n\r\n`)
        const prefix = text.startsWith('Native assistant') ? 'Native assistant' : text
        chunk({
          role: 'assistant',
          content: prefix,
          ...(calls.length
            ? {
                tool_calls: calls.map((call, index) => ({
                  ...call,
                  index,
                  function: { ...call.function, arguments: call.function.arguments.slice(0, 3) },
                })),
              }
            : {}),
        })
        if (text.startsWith('Native assistant'))
          await new Promise((resolve) => {
            const timer = setTimeout(resolve, user === 'Native assistant request 4' ? 2500 : 1200)
            response.once('close', () => {
              clearTimeout(timer)
              resolve()
            })
          })
        if (response.destroyed) return
        chunk(
          {
            content: text.slice(prefix.length),
            ...(calls.length
              ? {
                  tool_calls: calls.map((call, index) => ({
                    index,
                    function: { arguments: call.function.arguments.slice(3) },
                  })),
                }
              : {}),
          },
          calls.length ? 'tool_calls' : 'stop',
        )
        response.end('data: [DONE]\r\n\r\n')
      } else
        response.end(
          JSON.stringify({
            choices: [
              {
                finish_reason: calls.length ? 'tool_calls' : 'stop',
                message: { role: 'assistant', content: text, tool_calls: calls },
              },
            ],
          }),
        )
    } catch {
      response.statusCode = 500
      response.end(JSON.stringify({ fixture_error: 'Fixture request failed' }))
    }
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const base = `http://127.0.0.1:${server.address().port}/v1`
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
          id: 'native-agent-acceptance',
          name: 'Native agent acceptance',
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
    await navigate(page, '连接配置')
    const models = page.getByRole('region', { name: 'AI 模型提供商', exact: true })
    await models.locator('summary').first().click()
    await models.getByRole('button', { name: '添加模型提供商', exact: true }).click()
    const editor = models.getByRole('form', { name: '模型提供商设置', exact: true })
    await editor.getByRole('textbox', { name: '提供商名称', exact: true }).fill('Native local model')
    await editor.getByRole('combobox', { name: '模型 API 协议', exact: true }).selectOption('openai_chat')
    await editor.getByRole('textbox', { name: '模型 API 基础地址', exact: true }).fill(base)
    await editor.getByRole('combobox', { name: '模型 ID', exact: true }).fill('native-fixture')
    await editor.getByRole('checkbox', { name: '需要 API 密钥', exact: true }).uncheck()
    await editor.getByRole('button', { name: '保存模型提供商', exact: true }).click()
    await models.getByRole('heading', { name: 'Native local model', exact: true }).waitFor()
    await models.getByRole('button', { name: '加载模型目录', exact: true }).click()
    await models.getByText('可用模型（1）', { exact: true }).waitFor()
    await models.getByRole('button', { name: '测试模型（消耗令牌）', exact: true }).click()
    await models.getByRole('status').filter({ hasText: 'OK' }).waitFor()
    await models.screenshot({ path: 'test-results/native/models-zh-Hans-dark.png', animations: 'disabled' })
    const provider = (await execute({ type: 'model_providers' }))[0]
    assert.equal(provider.config.base_url, base)
    assert.equal(provider.config.credential_required, false)
    assert.equal(provider.credential_saved, false)
    await navigate(page, '智能助手')
    const assistant = page.getByRole('region', { name: '智能助手', exact: true })
    await assistant.getByRole('button', { name: '新建对话', exact: true }).click()
    await assistant.getByRole('textbox', { name: '对话标题', exact: true }).fill('Native assistant conversation')
    await assistant.getByText('对话工具', { exact: true }).click()
    await assistant.getByRole('checkbox', { name: /启动工作流/ }).check()
    await assistant.getByRole('button', { name: '创建对话', exact: true }).click()
    const conversation = assistant.getByRole('region', { name: '当前对话', exact: true })
    const current = async () => {
      const list = await execute({ type: 'agent_sessions', args: { page: 1 } })
      return execute({ type: 'agent_session', args: { id: list.items[0].id } })
    }
    async function send(number) {
      await conversation.getByRole('textbox', { name: '消息', exact: true }).fill(`Native assistant request ${number}`)
      const submit = conversation.getByRole('button', { name: '发送消息', exact: true })
      await submit.evaluate((button) => button.scrollIntoView({ block: 'center' }))
      await submit.click()
      await conversation.getByRole('button', { name: '批准此操作', exact: true }).waitFor()
    }
    await send(1)
    let session = await current()
    assert.equal(session.state, 'awaiting_approval')
    assert.equal(session.tools.length, 10)
    assert.equal(session.messages[1].tools[0].name, 'moviepilot_dashboard')
    assert.equal(session.messages[1].tools[0].state, 'completed')
    assert.equal(session.messages[1].tools[0].result.data.library_items, 0)
    assert.equal(
      (await execute({ type: 'workflow_runs', args: { workflow_id: 'native-agent-acceptance', page: 1 } })).total,
      0,
    )
    await conversation.screenshot({
      path: 'test-results/native/assistant-approval-zh-Hans-dark.png',
      animations: 'disabled',
    })
    await conversation.getByRole('button', { name: '批准此操作', exact: true }).click()
    await conversation.getByText('正在接收回复…', { exact: true }).waitFor()
    assert((await current()).messages.some((message) => message.incomplete && message.text === 'Native assistant'))
    await conversation.screenshot({
      path: 'test-results/native/assistant-streaming-zh-Hans-dark.png',
      animations: 'disabled',
    })
    await waitForNative(
      async () => (await current()).state === 'completed',
      'Native assistant did not complete its approved turn',
    )
    session = await current()
    const call = session.messages.flatMap((message) => message.tools).find((call) => call.id === 'native_action_1')
    assert.equal(call.state, 'completed')
    const runId = call.result.data.id
    await waitForNative(
      async () => (await execute({ type: 'workflow_run', args: { id: runId } })).state === 'completed',
      'Agent-approved workflow did not finish',
    )
    await send(2)
    await conversation.getByRole('button', { name: '拒绝此操作', exact: true }).click()
    await waitForNative(
      async () => (await current()).state === 'completed',
      'Native assistant did not finish the declined turn',
    )
    session = await current()
    assert.equal(
      session.messages.flatMap((message) => message.tools).find((call) => call.id === 'native_action_2').state,
      'denied',
    )
    assert.equal(
      (await execute({ type: 'workflow_runs', args: { workflow_id: 'native-agent-acceptance', page: 1 } })).total,
      1,
    )
    await send(3)
    await conversation.getByRole('button', { name: '停止助手', exact: true }).click()
    await conversation.getByRole('status').filter({ hasText: '已停止' }).waitFor()
    await conversation.getByRole('textbox', { name: '消息', exact: true }).fill('Native assistant request 4')
    await conversation.getByRole('button', { name: '发送消息', exact: true }).click()
    await conversation.getByText('正在接收回复…', { exact: true }).waitFor()
    await conversation.getByRole('button', { name: '停止助手', exact: true }).click()
    await conversation
      .getByText('回复未完成，生成已中断。文字保留在本地历史中，不会作为后续模型上下文。', { exact: true })
      .waitFor()
    await conversation.getByText('对话设置', { exact: true }).click()
    await conversation.getByRole('textbox', { name: '对话标题', exact: true }).fill('Native assistant saved')
    await conversation.getByRole('button', { name: '保存设置', exact: true }).click()
    await conversation.getByRole('heading', { name: 'Native assistant saved', exact: true }).waitFor()
    await execute({ type: 'delete_workflow', args: { id: 'native-agent-acceptance' } })
    await page.reload()
    await page.getByRole('heading', { name: '总览' }).waitFor()
    await navigate(page, '智能助手')
    await page.getByRole('button', { name: /Native assistant saved/ }).click()
    await conversation.getByRole('heading', { name: 'Native assistant saved', exact: true }).waitFor()
    await conversation.getByRole('status').filter({ hasText: '已停止' }).waitFor()
    session = await current()
    assert.equal(session.title, 'Native assistant saved')
    assert.equal(session.state, 'cancelled')
    assert.equal(
      session.messages.flatMap((message) => message.tools).find((call) => call.id === 'native_action_3').state,
      'denied',
    )
    assert.equal(session.messages.at(-1).incomplete, true)
    assert.equal(session.messages.at(-1).text, 'Native assistant')
    assert.equal((await execute({ type: 'model_providers' }))[0].config.id, provider.config.id)
    await conversation.screenshot({
      path: 'test-results/native/assistant-history-zh-Hans-dark.png',
      animations: 'disabled',
    })
    assert(requests.every((request) => request.authorization === undefined))
    assert.equal(requests.filter((request) => request.path === '/v1/chat/completions').length, 10)
    assert(
      requests
        .filter((request) => request.body)
        .every((request) => request.body.store === false && request.body.model === 'native-fixture'),
    )
    console.log(
      'PASS: native model configuration/catalog/test, actual SSE partial replies and cancellation, real Rust dashboard tools, reviewed workflow execution, denial/stop, and saved conversation/model persistence without OS-vault fixture writes.',
    )
  } finally {
    await new Promise((resolve) => server.close(resolve))
  }
}
