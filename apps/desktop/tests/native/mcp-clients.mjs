import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { readFile, writeFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { join } from 'node:path'
import { navigate } from './navigate.mjs'

// Real IPC and all outbound transports. No fixture values enter the shared OS vault.
export async function smokeMcpClients(page, waitForNative, root) {
  const calls = { streamable_http: 0, sse: 0 }
  const requests = []
  const streams = new Map()
  const program = join(root, 'mcp-stdio.mjs')
  const pidFile = join(root, 'mcp-stdio-pid')
  const callFile = join(root, 'mcp-stdio-calls')
  await writeFile(
    program,
    `
import {createInterface} from 'node:readline';
import {writeFile,appendFile} from 'node:fs/promises';
await writeFile(process.argv[2],String(process.pid));
setTimeout(()=>process.exit(0),30000).unref();
for await(const line of createInterface({input:process.stdin})){
  const request=JSON.parse(line);if(!request.id)continue;
  let result;
  if(request.method==='initialize')result={protocolVersion:'2025-11-25',capabilities:{tools:{}},serverInfo:{name:'Native stdio fixture',version:'1'}};
  else if(request.method==='tools/list')result={tools:[{name:'echo',description:'Native external fixture',inputSchema:{type:'object',properties:{message:{type:'string'}},required:['message'],additionalProperties:false}}]};
  else if(request.method==='tools/call'){await appendFile(process.argv[3],'call\\n');result={content:[{type:'text',text:request.params.arguments.message}],structuredContent:{transport:'stdio',message:request.params.arguments.message}};}
  else throw Error('Unexpected MCP method');
  process.stdout.write(JSON.stringify({jsonrpc:'2.0',id:request.id,result})+'\\n');
}
`,
    'utf8',
  )
  const tool = {
    name: 'echo',
    description: 'Native external fixture',
    inputSchema: {
      type: 'object',
      properties: { message: { type: 'string' } },
      required: ['message'],
      additionalProperties: false,
    },
  }
  const rpc = (body, transport) => {
    let result
    if (body.method === 'initialize')
      result = {
        protocolVersion: '2025-11-25',
        capabilities: { tools: {} },
        serverInfo: { name: `Native ${transport} fixture`, version: '1' },
      }
    else if (body.method === 'tools/list') result = { tools: [tool] }
    else if (body.method === 'tools/call') {
      assert.equal(body.params.name, 'echo')
      calls[transport]++
      result = {
        content: [{ type: 'text', text: body.params.arguments.message }],
        structuredContent: { transport, message: body.params.arguments.message },
      }
    } else throw Error(`Unexpected MCP method: ${body.method}`)
    return { jsonrpc: '2.0', id: body.id, result }
  }
  const server = createServer(async (request, response) => {
    try {
      const url = new URL(request.url, 'http://127.0.0.1')
      if (request.method === 'DELETE') {
        response.statusCode = 204
        response.end()
        return
      }
      let raw = ''
      for await (const chunk of request) {
        raw += chunk
        if (raw.length > 2 * 1024 * 1024) throw Error('Oversized native fixture request')
      }
      const body = raw ? JSON.parse(raw) : null
      requests.push({ path: url.pathname, headers: request.headers, body })
      if (url.pathname === '/model/chat/completions') {
        const last = body.messages.at(-1)
        const remote = body.tools?.filter((tool) => tool.function.name.startsWith('mcp_')) || []
        assert.equal(remote.length, 1)
        const result =
          last.role === 'tool'
            ? {
                choices: [
                  { finish_reason: 'stop', message: { role: 'assistant', content: 'Native remote completed' } },
                ],
              }
            : {
                choices: [
                  {
                    finish_reason: 'tool_calls',
                    message: {
                      role: 'assistant',
                      content: '',
                      tool_calls: [
                        {
                          id: randomUUID(),
                          type: 'function',
                          function: {
                            name: remote[0].function.name,
                            arguments: JSON.stringify({ message: 'Native external 中文' }),
                          },
                        },
                      ],
                    },
                  },
                ],
              }
        response.setHeader('Content-Type', 'application/json')
        response.end(JSON.stringify(result))
        return
      }
      if (url.pathname === '/sse') {
        const id = randomUUID()
        streams.set(id, response)
        response.setHeader('Content-Type', 'text/event-stream')
        response.write(`event: endpoint\ndata: /messages?session=${id}\n\n`)
        response.on('close', () => streams.delete(id))
        return
      }
      if (!body?.id) {
        response.statusCode = 202
        response.end()
        return
      }
      if (url.pathname === '/messages') {
        const stream = streams.get(url.searchParams.get('session'))
        assert(stream)
        stream.write(`data: ${JSON.stringify(rpc(body, 'sse'))}\n\n`)
        response.statusCode = 202
        response.end()
        return
      }
      assert.equal(url.pathname, '/mcp')
      if (body.method === 'initialize') response.setHeader('Mcp-Session-Id', randomUUID())
      else {
        assert(request.headers['mcp-session-id'])
        assert.equal(request.headers['mcp-protocol-version'], '2025-11-25')
      }
      response.setHeader('Content-Type', 'text/event-stream; charset=utf-8')
      const frame = Buffer.from(`data: ${JSON.stringify(rpc(body, 'streamable_http'))}\r\n\r\n`)
      for (let offset = 0; offset < frame.length; offset += 7) {
        if (response.destroyed) return
        response.write(frame.subarray(offset, offset + 7))
        await new Promise((resolve) => setTimeout(resolve, 1))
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
  const stdioCalls = async () => {
    try {
      return (await readFile(callFile, 'utf8')).trim().split('\n').filter(Boolean).length
    } catch (error) {
      if (error.code === 'ENOENT') return 0
      throw error
    }
  }
  const count = (transport) => (transport === 'stdio' ? stdioCalls() : Promise.resolve(calls[transport]))
  const assertNoChild = async () => {
    const pid = Number(await readFile(pidFile, 'utf8'))
    await waitForNative(() => {
      try {
        process.kill(pid, 0)
        return false
      } catch (error) {
        if (error.code === 'ESRCH') return true
        throw error
      }
    }, 'MCP stdio child remained running after its operation')
  }
  const sessions = []
  let model
  try {
    model = await execute({
      type: 'save_model_provider',
      args: {
        config: {
          id: '',
          revision: '',
          name: 'Native MCP model',
          enabled: true,
          protocol: 'openai_chat',
          base_url: `${base}/model`,
          model: 'native-mcp',
          credential_required: false,
          max_output_tokens: 512,
          stream: false,
        },
        credential: null,
      },
    })
    for (const transport of ['streamable_http', 'stdio', 'sse']) {
      const name = `Native MCP ${transport}`
      await navigate(page, '服务与连接')
      const panel = page.getByRole('region', { name: '外部 MCP 服务器', exact: true })
      await panel.getByRole('button', { name: '外部 MCP 服务器', exact: true }).click()
      await panel.getByRole('button', { name: '添加 MCP 服务器', exact: true }).click()
      const editor = panel.getByRole('form', { name: 'MCP 服务器设置', exact: true })
      await editor.getByRole('textbox', { name: '服务器名称', exact: true }).fill(name)
      await editor.getByRole('combobox', { name: '传输方式', exact: true }).selectOption(transport)
      if (transport === 'stdio') {
        await editor.getByRole('textbox', { name: '可执行程序', exact: true }).fill(process.execPath)
        await editor
          .getByRole('textbox', { name: '参数（JSON 数组）', exact: true })
          .fill(JSON.stringify([program, pidFile, callFile]))
        await editor.getByRole('textbox', { name: '工作目录（可选绝对路径）', exact: true }).fill(root)
      } else
        await editor
          .getByRole('textbox', { name: 'MCP 端点地址', exact: true })
          .fill(`${base}/${transport === 'sse' ? 'sse' : 'mcp'}`)
      await editor.getByRole('button', { name: '保存 MCP 服务器', exact: true }).click()
      const card = panel.getByRole('article').filter({ has: page.getByRole('heading', { name, exact: true }) })
      await card
        .getByRole('button', { name: transport === 'stdio' ? '启动服务器并发现工具' : '连接并发现工具', exact: true })
        .click()
      await card.getByRole('button', { name: '已发现工具（1）', exact: true }).waitFor()
      const client = (await execute({ type: 'mcp_clients' })).find((client) => client.config.name === name)
      assert.equal(client.credential_saved, false)
      assert.equal(client.tools.length, 1)
      assert.equal(await count(transport), 0)
      if (transport === 'stdio') await assertNoChild()
      await card.screenshot({
        path: `test-results/native/mcp-client-${transport}-zh-Hans-dark.png`,
        animations: 'disabled',
      })
      await navigate(page, '智能助手')
      const assistant = page.getByRole('region', { name: '智能助手', exact: true })
      await assistant.getByRole('button', { name: '新建对话', exact: true }).click()
      await assistant.getByRole('combobox', { name: '模型提供商', exact: true }).selectOption(model.config.id)
      await assistant.getByRole('textbox', { name: '对话标题', exact: true }).fill(name)
      await assistant.getByText('对话工具', { exact: true }).click()
      const checkbox = assistant.getByRole('checkbox', { name: new RegExp(`${name} / echo`) })
      assert(!(await checkbox.isChecked()))
      await checkbox.check()
      await assistant.getByRole('button', { name: '创建对话', exact: true }).click()
      const sessionId = (await execute({ type: 'agent_sessions', args: { page: 1 } })).items.find(
        (session) => session.title === name,
      ).id
      sessions.push(sessionId)
      const current = () => execute({ type: 'agent_session', args: { id: sessionId } })
      const conversation = assistant.getByRole('region', { name: '当前对话', exact: true })
      for (const allow of [false, true]) {
        await conversation.getByRole('textbox', { name: '消息', exact: true }).fill(`Use ${transport} external tool`)
        await conversation.getByRole('button', { name: '发送消息', exact: true }).click()
        await conversation.getByRole('button', { name: '批准此操作', exact: true }).waitFor()
        assert.equal(await count(transport), 0)
        await conversation.getByRole('button', { name: allow ? '批准此操作' : '拒绝此操作', exact: true }).click()
        await waitForNative(
          async () => (await current()).state === 'completed',
          `${transport} remote conversation did not finish`,
        )
      }
      assert.equal(await count(transport), 1)
      const session = await current(),
        completed = session.messages.flatMap((message) => message.tools).find((call) => call.state === 'completed')
      assert.equal(completed.source_label, `${name} / echo`)
      assert.equal(completed.result.data.structuredContent.transport, transport)
      assert.equal(completed.result.data.structuredContent.message, 'Native external 中文')
      if (transport === 'stdio') await assertNoChild()
      const displayedCall = conversation.locator('.assistant-tool-call').last()
      await displayedCall.locator('summary').filter({ hasText: '已完成' }).waitFor()
      await displayedCall.locator('summary').click()
      await displayedCall.getByText('工具结果', { exact: true }).waitFor()
      await displayedCall.locator('pre').last().filter({ hasText: 'Native external 中文' }).waitFor()
      await conversation.screenshot({
        path: `test-results/native/mcp-client-conversation-${transport}-zh-Hans-dark.png`,
        animations: 'disabled',
      })
    }
    await page.reload()
    await page.getByRole('heading', { name: '总览' }).waitFor()
    const clients = await execute({ type: 'mcp_clients' })
    assert.equal(clients.length, 3)
    assert(clients.every((client) => client.tools.length === 1 && client.discovered_at && !client.credential_saved))
    for (const id of sessions) {
      const session = await execute({ type: 'agent_session', args: { id } })
      assert.equal(session.state, 'completed')
      assert.deepEqual(
        session.messages.flatMap((message) => message.tools).map((call) => call.state),
        ['denied', 'completed'],
      )
    }
    assert(
      requests.every(
        (request) =>
          !request.headers.authorization && !request.headers['x-api-key'] && !request.headers['x-goog-api-key'],
      ),
    )
    await navigate(page, '服务与连接')
    const access = page.getByRole('region', { name: '远程 API 与 MCP', exact: true })
    await access.getByRole('button', { name: '远程 API 与 MCP', exact: true }).click()
    await access.getByText('Native MCP stdio / echo', { exact: true }).waitFor()
    await access.screenshot({ path: 'test-results/native/mcp-client-history-zh-Hans-dark.png', animations: 'disabled' })
    await access.getByRole('button', { name: '远程 API 与 MCP', exact: true }).click()
    const panel = page.getByRole('region', { name: '外部 MCP 服务器', exact: true })
    await panel.getByRole('button', { name: '外部 MCP 服务器', exact: true }).click()
    await panel
      .getByRole('article')
      .filter({ has: page.getByRole('heading', { name: 'Native MCP streamable_http', exact: true }) })
      .getByRole('button', { name: '删除', exact: true })
      .click()
    await page.getByRole('alertdialog').getByRole('button', { name: '删除', exact: true }).click()
    await waitForNative(
      async () => (await execute({ type: 'mcp_clients' })).length === 2,
      'MCP connection removal did not persist',
    )
    for (const client of await execute({ type: 'mcp_clients' }))
      await execute({ type: 'delete_mcp_client', args: { id: client.config.id, revision: client.config.revision } })
    await execute({ type: 'delete_model_provider', args: { id: model.config.id, revision: model.config.revision } })
    console.log(
      'PASS: native external MCP stdio/Streamable HTTP/legacy SSE setup/discovery, fragmented HTTP Unicode, explicit scopes and exact approval/denial, one external call per approval, saved results/reload/removal and stdio child cleanup without OS-vault fixture writes.',
    )
  } finally {
    for (const response of streams.values()) response.destroy()
    server.closeAllConnections()
    await new Promise((resolve) => server.close(resolve))
  }
}
