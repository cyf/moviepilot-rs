import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { pathToFileURL } from 'node:url'
import { updateFixture, writeFixture } from './fixture.mjs'
import { runNativeSmoke } from './harness.mjs'
import { callMpc, daemonStatus, runMpd } from './interfaces.mjs'
import { navigate } from './navigate.mjs'

async function verifyCallbackInterfaces(profile, status, receipts, daemon) {
  assert.deepEqual(await callMpc(profile, 'media_server_callbacks'), status)
  assert.deepEqual(await callMpc(profile, 'media_server_callback_receipts', { page: 1 }), receipts)
  const messages = [
    {
      jsonrpc: '2.0',
      id: 1,
      method: 'initialize',
      params: {
        protocolVersion: '2025-11-25',
        capabilities: {},
        clientInfo: { name: 'native callback acceptance', version: '1' },
      },
    },
    { jsonrpc: '2.0', method: 'notifications/initialized' },
    { jsonrpc: '2.0', id: 2, method: 'tools/list', params: {} },
    {
      jsonrpc: '2.0',
      id: 3,
      method: 'tools/call',
      params: { name: 'mpc_media_server_callbacks', arguments: {} },
    },
    {
      jsonrpc: '2.0',
      id: 4,
      method: 'tools/call',
      params: { name: 'mpc_media_server_callback_receipts', arguments: { page: 1 } },
    },
    {
      jsonrpc: '2.0',
      id: 5,
      method: 'tools/call',
      params: { name: 'mpc_save_media_server_callbacks', arguments: {} },
    },
    {
      jsonrpc: '2.0',
      id: 6,
      method: 'tools/call',
      params: { name: 'mpc_rotate_media_server_callback_token', arguments: {} },
    },
  ]
  const stdio = await runMpd(
    profile,
    ['mcp', '--allow', 'media_server_callbacks,media_server_callback_receipts'],
    `${messages.map((message) => JSON.stringify(message)).join('\n')}\n`,
  )
  assert.equal(stdio.code, 0, stdio.stderr || stdio.stdout)
  const replies = new Map(
    stdio.stdout
      .trim()
      .split(/\r?\n/)
      .map((line) => JSON.parse(line))
      .map((reply) => [reply.id, reply]),
  )
  assert.equal(replies.size, 6)
  assert.equal(replies.get(1).result.serverInfo.name, 'MoviePilot')
  const tools = replies.get(2).result.tools
  assert.deepEqual(
    tools.map((tool) => tool.name),
    ['mpc_media_server_callback_receipts', 'mpc_media_server_callbacks'],
  )
  assert(tools.every((tool) => tool.annotations.readOnlyHint === true))
  for (const [id, expected] of [
    [3, status],
    [4, receipts],
  ]) {
    assert.equal(replies.get(id).result.isError, false, JSON.stringify(replies.get(id)))
    assert.deepEqual(replies.get(id).result.structuredContent.data, expected)
  }
  for (const id of [5, 6]) assert.equal(replies.get(id).error.code, -32602)
  for (const operation of ['save_media_server_callbacks', 'rotate_media_server_callback_token']) {
    // Selection alone must reject secret-management tools before opening a session.
    // No token-bearing arguments or mutation requests are sent to these processes.
    const denied = await runMpd(profile, ['mcp', '--allow', operation])
    assert.equal(denied.code, 2, denied.stderr || denied.stdout)
    assert.equal(denied.stdout, '')
    assert.match(denied.stderr, /^mcp_tool: /)
  }
  assert.deepEqual(await callMpc(profile, 'media_server_callbacks'), status)
  const retained = await daemonStatus(profile)
  assert.equal(retained.state, 'running')
  assert.equal(retained.pid, daemon.pid)
  assert.equal(retained.instance, daemon.instance)
}

// Real IPC/UI against an isolated harness profile. Completed receipt fixtures
// verify persistence and presentation; HTTP ingress is covered by Rust tests.
// Never create, rotate, paste or clear tokens in the shared OS credential vault.
export async function smokeCallbacks(page, waitForNative, profile) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const previousSettings = await execute({ type: 'get_settings' })
  const previous = await execute({ type: 'media_server_callbacks' })
  assert.equal(previous.config.enabled, false)
  assert.equal(previous.config.bind_address, '127.0.0.1')
  assert.equal(previous.config.port, 33262)
  assert.equal(previous.token_saved, false)
  assert.equal(previous.running, false)
  assert.equal(previous.endpoint, null)
  const prefix = `native-callback-${randomUUID()}`
  const event = {
    event: 'library.add',
    channel: 'jellyfin',
    server_name: 'Native living room 客厅',
    item_type: 'Movie',
    item_name: 'Native Movie 电影',
    item_id: 'movie-42',
    item_path: null,
    season_id: null,
    episode_id: null,
    media_source: 'themoviedb',
    media_id: '42',
    overview: null,
    percentage: null,
    ip: null,
    device_name: null,
    client: null,
    user_name: null,
    image_url: null,
    item_favorite: null,
    save_reason: null,
    item_isvirtual: null,
    media_type: 'movie',
    json_object: { private_fixture: 'RAW_NATIVE_CALLBACK_DETAILS' },
  }
  const receipts = ['processed', 'rejected'].map((state) => ({
    id: `${prefix}-${state}`,
    received_at: new Date().toISOString(),
    finished_at: new Date().toISOString(),
    source: state === 'processed' ? 'Native living room 客厅' : null,
    state,
    events: state === 'processed' ? [event] : [],
    error_code: state === 'rejected' ? 'callback_source' : null,
  }))
  try {
    await updateFixture(
      page,
      profile,
      receipts.map((receipt) => ['callback_receipts', receipt.id, receipt]),
    )
    const daemon = await daemonStatus(profile)
    assert.equal(daemon.state, 'running')
    assert(Number.isInteger(daemon.pid) && daemon.pid > 0)
    assert.equal(typeof daemon.instance, 'string')
    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      const labels = english
        ? {
            settings: 'Services & connections',
            title: 'Media server callbacks',
            address: 'Callback bind address',
            port: 'Callback port',
            enabled: 'Enable the callback listener',
            token: 'Callback access token',
            missing: 'No callback token is saved',
            disabled: 'Listener disabled',
            save: 'Save callback settings',
            saved: 'Callback settings saved.',
            refresh: 'Refresh callback status',
            rotate: 'Create or rotate callback token',
            rotatePrompt:
              'Create a new callback token? The previous token will stop working. Listener settings will stay as saved.',
            rotateConfirm: 'Confirm callback token rotation',
            cancel: 'Cancel',
            credentialError:
              'Save or generate a callback token of 16–256 visible ASCII characters before enabling the listener.',
            receipts: 'Callback receipts',
            processed: 'Processed',
            rejected: 'Rejected',
            sourceError:
              'The callback source does not identify one enabled media server. Use its exact saved instance name.',
            item: 'Item: Native Movie 电影',
            identity: 'Metadata: themoviedb · 42',
          }
        : {
            settings: '服务与连接',
            title: '媒体服务器回调',
            address: '回调监听地址',
            port: '回调端口',
            enabled: '启用回调监听',
            token: '回调访问令牌',
            missing: '尚未保存回调令牌',
            disabled: '监听已停用',
            save: '保存回调设置',
            saved: '回调设置已保存。',
            refresh: '刷新回调状态',
            rotate: '生成或轮换回调令牌',
            rotatePrompt: '生成新的回调令牌？原令牌将立即失效，监听设置将保持已保存的状态。',
            rotateConfirm: '确认轮换回调令牌',
            cancel: '取消',
            credentialError: '启用监听前，请先保存或生成由 16–256 个可见 ASCII 字符组成的回调令牌。',
            receipts: '回调回执',
            processed: '已处理',
            rejected: '已拒绝',
            sourceError: '回调来源未能对应唯一的已启用媒体服务器，请使用已保存实例的完整名称。',
            item: '条目：Native Movie 电影',
            identity: '元数据：themoviedb · 42',
          }
      await execute({
        type: 'save_settings',
        args: { settings: { ...previousSettings, language, theme: english ? 'light' : 'dark' } },
      })
      await page.reload()
      await navigate(page, labels.settings)
      const panel = page.getByRole('region', { name: labels.title, exact: true })
      const address = panel.getByRole('textbox', { name: labels.address, exact: true })
      await waitForNative(() => address.inputValue().then((value) => value === '127.0.0.1'), 'Callback settings absent')
      assert.equal(await page.locator('html').getAttribute('lang'), language)
      assert.equal(await page.locator('html').getAttribute('data-theme'), english ? 'light' : 'dark')
      const enabled = panel.getByRole('checkbox', { name: labels.enabled, exact: true })
      const token = panel.getByLabel(labels.token, { exact: true })
      assert.equal(await enabled.isChecked(), false)
      assert.equal(await token.inputValue(), '')
      assert.equal(await token.getAttribute('type'), 'password')
      await panel.getByText(labels.disabled, { exact: true }).waitFor()
      await panel.getByText(labels.missing, { exact: true }).waitFor()
      const beforeSave = await execute({ type: 'media_server_callbacks' })
      const port = english ? 33263 : 33264
      await panel.getByRole('spinbutton', { name: labels.port, exact: true }).fill(String(port))
      await panel.getByRole('button', { name: labels.save, exact: true }).click()
      await panel.getByRole('status').filter({ hasText: labels.saved }).waitFor()
      const saved = await execute({ type: 'media_server_callbacks' })
      assert.notEqual(saved.config.revision, beforeSave.config.revision)
      assert.equal(saved.config.port, port)
      assert.equal(saved.config.enabled, false)
      assert.equal(saved.token_saved, false)
      assert.equal(saved.running, false)
      assert.equal(saved.endpoint, null)
      if (english)
        await verifyCallbackInterfaces(
          profile,
          saved,
          await execute({ type: 'media_server_callback_receipts', args: { page: 1 } }),
          daemon,
        )
      await panel.getByRole('button', { name: labels.rotate, exact: true }).click()
      await panel.getByText(labels.rotatePrompt, { exact: true }).waitFor()
      await panel.getByRole('button', { name: labels.rotateConfirm, exact: true }).waitFor()
      await panel.getByRole('button', { name: labels.cancel, exact: true }).click()
      assert.equal(await panel.getByRole('button', { name: labels.rotateConfirm, exact: true }).count(), 0)
      assert.deepEqual(await execute({ type: 'media_server_callbacks' }), saved)
      await enabled.check()
      await panel.getByRole('button', { name: labels.save, exact: true }).click()
      await panel.getByRole('alert').filter({ hasText: labels.credentialError }).waitFor()
      assert.deepEqual(await execute({ type: 'media_server_callbacks' }), saved)
      await panel.getByText(labels.disabled, { exact: true }).waitFor()
      assert.equal(await enabled.isChecked(), true)
      await enabled.uncheck()
      await panel.getByRole('button', { name: labels.refresh, exact: true }).click()
      const history = panel.getByRole('region', { name: labels.receipts, exact: true })
      const processed = history.locator(`[data-receipt-id="${receipts[0].id}"]`)
      const rejected = history.locator(`[data-receipt-id="${receipts[1].id}"]`)
      await processed.getByText(labels.processed, { exact: true }).waitFor()
      await rejected.getByText(labels.rejected, { exact: true }).waitFor()
      await rejected.getByText(labels.sourceError, { exact: true }).waitFor()
      await processed.locator('summary').click()
      await processed.getByText('library.add', { exact: true }).waitFor()
      await processed.getByText(labels.item, { exact: true }).waitFor()
      await processed.getByText(labels.identity, { exact: true }).waitFor()
      assert(!(await history.textContent()).includes('RAW_NATIVE_CALLBACK_DETAILS'))
      await history.screenshot({
        path: `test-results/native/callbacks-seeded-${language}-${english ? 'light' : 'dark'}.png`,
        animations: 'disabled',
      })
      await page.reload()
      await navigate(page, labels.settings)
      await waitForNative(
        () =>
          panel
            .getByRole('spinbutton', { name: labels.port, exact: true })
            .inputValue()
            .then((value) => value === String(port)),
        'Disabled callback settings did not persist across reload',
      )
      assert.equal(await enabled.isChecked(), false)
      assert.deepEqual(await execute({ type: 'media_server_callbacks' }), saved)
      const persisted = await execute({ type: 'media_server_callback_receipts', args: { page: 1 } })
      for (const receipt of receipts)
        assert.deepEqual(
          persisted.items.find((item) => item.id === receipt.id),
          receipt,
        )
    }
    console.log(
      'PASS: native disabled callback settings, missing-token enable rejection, cancelled inline rotation, and seeded receipt persistence/rendering in English/light and Chinese/dark. Actual CLI and opt-in stdio MCP return the same status/receipts from the same daemon; MCP refuses configuration save and token rotation. No OS-vault writes. Seeded receipts do not test HTTP ingress; authenticated ingestion is tested separately in Rust with memory vaults.',
    )
  } finally {
    try {
      const current = await execute({ type: 'media_server_callbacks' })
      await execute({
        type: 'save_media_server_callbacks',
        args: { config: { ...previous.config, revision: current.config.revision }, token: null },
      })
    } finally {
      try {
        await execute({ type: 'save_settings', args: { settings: previousSettings } })
      } finally {
        await updateFixture(
          page,
          profile,
          [],
          [],
          receipts.map((receipt) => ['callback_receipts', receipt.id]),
        )
      }
    }
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  await runNativeSmoke(smokeCallbacks, { prefix: 'callbacks', prepare: (profile) => writeFixture(profile, []) })
