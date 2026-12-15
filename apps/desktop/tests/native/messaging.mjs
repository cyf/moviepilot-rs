import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { pathToFileURL } from 'node:url'
import { writeFixture } from './fixture.mjs'
import { runNativeSmoke } from './harness.mjs'
import { callMpc, daemonStatus, runMpd } from './interfaces.mjs'
import { navigate } from './navigate.mjs'

async function verifyInterfaces(profile, expectedStatus, expectedHistory, daemon) {
  assert.deepEqual(await callMpc(profile, 'telegram_status'), expectedStatus)
  assert.deepEqual(await callMpc(profile, 'telegram_history', { page: 0 }), expectedHistory)
  const messages = [
    {
      jsonrpc: '2.0',
      id: 1,
      method: 'initialize',
      params: {
        protocolVersion: '2025-11-25',
        capabilities: {},
        clientInfo: { name: 'native Telegram acceptance', version: '1' },
      },
    },
    { jsonrpc: '2.0', method: 'notifications/initialized' },
    { jsonrpc: '2.0', id: 2, method: 'tools/list', params: {} },
    { jsonrpc: '2.0', id: 3, method: 'tools/call', params: { name: 'mpc_telegram_status', arguments: {} } },
    { jsonrpc: '2.0', id: 4, method: 'tools/call', params: { name: 'mpc_telegram_history', arguments: { page: 0 } } },
    { jsonrpc: '2.0', id: 5, method: 'tools/call', params: { name: 'mpc_save_telegram_config', arguments: {} } },
    { jsonrpc: '2.0', id: 6, method: 'tools/call', params: { name: 'mpc_test_telegram_connection', arguments: {} } },
  ]
  const session = await runMpd(
    profile,
    ['mcp', '--allow', 'telegram_status,telegram_history'],
    `${messages.map((message) => JSON.stringify(message)).join('\n')}\n`,
  )
  assert.equal(session.code, 0, session.stderr || session.stdout)
  const replies = new Map(
    session.stdout
      .trim()
      .split(/\r?\n/)
      .map((line) => JSON.parse(line))
      .map((reply) => [reply.id, reply]),
  )
  assert.equal(replies.size, 6)
  const tools = replies.get(2).result.tools
  assert.deepEqual(
    tools.map((tool) => tool.name),
    ['mpc_telegram_history', 'mpc_telegram_status'],
  )
  assert(tools.every((tool) => tool.annotations.readOnlyHint === true))
  for (const [id, expected] of [
    [3, expectedStatus],
    [4, expectedHistory],
  ]) {
    assert.equal(replies.get(id).result.isError, false, JSON.stringify(replies.get(id)))
    assert.deepEqual(replies.get(id).result.structuredContent.data, expected)
  }
  for (const id of [5, 6]) assert.equal(replies.get(id).error.code, -32602)
  for (const operation of ['save_telegram_config', 'test_telegram_connection']) {
    const denied = await runMpd(profile, ['mcp', '--allow', operation])
    assert.equal(denied.code, 2, denied.stderr || denied.stdout)
    assert.equal(denied.stdout, '')
    assert.match(denied.stderr, /^mcp_tool: /)
  }
  const retained = await daemonStatus(profile)
  assert.equal(retained.pid, daemon.pid)
  assert.equal(retained.instance, daemon.instance)
}

// The disabled channel has no credential, so even
// getMe must fail before HTTP. Successful Bot API contracts use Rust memory vaults.
// Never save, generate, clear or fabricate a token in the shared OS vault.
export async function smokeMessaging(page, waitForNative, profile) {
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
  const previousDownloads = await execute({ type: 'download_history' })
  const previous = await execute({ type: 'telegram_status' })
  const daemon = await daemonStatus(profile)
  assert.equal(daemon.state, 'running')
  assert.equal(previous.config.enabled, false)
  assert.equal(previous.ready, false)
  assert.equal(previous.polling, false)
  assert.equal(previous.config.channel_id, null)
  assert.deepEqual(previous.config.allowed_pairs, [])
  let requests = 0
  const server = createServer((_request, response) => {
    requests++
    response.writeHead(500, { 'Content-Type': 'application/json' }).end(JSON.stringify({ ok: false }))
  })
  await new Promise((resolve, reject) => {
    server.once('error', reject)
    server.listen(0, '127.0.0.1', resolve)
  })
  let channel, failure
  try {
    channel = await execute({
      type: 'save_notification_channel',
      args: {
        config: {
          id: '',
          name: 'Native Telegram 机器人',
          kind: 'telegram',
          endpoint: `http://127.0.0.1:${server.address().port}`,
          target: chatId,
          enabled: true,
          levels: ['info'],
          timeout_seconds: 3,
          feishu_recipient_type: 'chat_id',
        },
        credential: null,
      },
    })
    assert.equal(channel.credential_saved, false)
    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      const labels = english
        ? {
            notifications: 'Notifications',
            inbox: 'Inbox',
            title: 'Telegram commands',
            enable: 'Receive Telegram commands',
            channel: 'Saved Telegram channel',
            add: 'Add allowed participant',
            chat: 'Chat ID',
            user: 'User ID',
            save: 'Save receiver settings',
            saved: 'Receiver settings saved.',
            test: 'Test saved connection',
            credentialError: 'Check the saved Telegram bot token and bot permissions in Notifications.',
            channelError: 'Select an enabled Telegram notification channel with saved bot credentials.',
            disabled: 'Disabled',
            result: 'View saved result',
            review: 'Reply needs review',
          }
        : {
            notifications: '通知',
            inbox: '收件箱',
            title: 'Telegram 命令',
            enable: '接收 Telegram 命令',
            channel: '已保存的 Telegram 渠道',
            add: '添加允许的参与者',
            chat: '聊天 ID',
            user: '用户 ID',
            save: '保存接收设置',
            saved: '接收设置已保存。',
            test: '测试已保存的连接',
            credentialError: '请在「通知」中检查已保存的 Telegram 机器人令牌和访问权限。',
            channelError: '请选择已启用且保存了机器人凭据的 Telegram 通知渠道。',
            disabled: '已关闭',
            result: '查看已保存的结果',
            review: '回复需要核查',
          }
      const current = await callMpc(profile, 'telegram_status')
      await callMpc(profile, 'save_telegram_config', {
        config: { ...current.config, enabled: false, channel_id: null, allowed_pairs: [] },
      })
      await callMpc(profile, 'save_settings', {
        settings: { ...previousSettings, language, theme: english ? 'light' : 'dark' },
      })
      await page.reload()
      await navigate(page, labels.notifications)
      assert.equal(
        await page.getByRole('tab', { name: labels.inbox, exact: true }).getAttribute('aria-selected'),
        'true',
      )
      await page.getByRole('tab', { name: labels.title, exact: true }).click()
      const panel = page.getByRole('region', { name: labels.title, exact: true })
      const enabled = panel.getByRole('switch', { name: labels.enable, exact: true })
      await enabled.waitFor()
      assert.equal(await enabled.isChecked(), false)
      await panel.getByText(labels.disabled, { exact: true }).waitFor()
      assert.equal(await panel.locator('input[type="password"]').count(), 0)
      assert.equal(await page.locator('html').getAttribute('lang'), language)
      assert.equal(await page.locator('html').getAttribute('data-theme'), english ? 'light' : 'dark')
      await panel.getByRole('combobox', { name: labels.channel, exact: true }).selectOption(channel.config.id)
      await panel.getByRole('button', { name: labels.add, exact: true }).click()
      await panel.getByRole('textbox', { name: labels.chat, exact: true }).fill(chatId)
      await panel.getByRole('textbox', { name: labels.user, exact: true }).fill(userId)
      assert.deepEqual((await callMpc(profile, 'telegram_status')).config.allowed_pairs, [])
      await panel.getByRole('button', { name: labels.save, exact: true }).click()
      await panel.getByRole('status').filter({ hasText: labels.saved }).waitFor()
      const saved = await execute({ type: 'telegram_status' })
      assert.equal(saved.config.enabled, false)
      assert.equal(saved.config.channel_id, channel.config.id)
      assert.deepEqual(saved.config.allowed_pairs, [{ chat_id: chatId, user_id: userId }])
      assert.equal(saved.ready, false)
      assert.equal(saved.polling, false)
      const testButton = panel.getByRole('button', { name: labels.test, exact: true })
      assert.equal(await testButton.isEnabled(), true)
      await testButton.click()
      const testFailure = panel.getByRole('alert')
      await testFailure.waitFor()
      const testFailureText = await testFailure.textContent()
      assert(
        testFailureText?.includes(labels.credentialError) || testFailureText?.includes(labels.channelError ?? ''),
        testFailureText,
      )
      assert.equal(requests, 0, 'Connection prerequisites must fail before HTTP')
      assert.equal(
        (await execute({ type: 'notification_channels' })).find((item) => item.config.id === channel.config.id)
          .credential_saved,
        false,
      )
      await page.locator('.messaging-activity').getByText(labels.review, { exact: true }).waitFor()
      await page.locator('.messaging-activity').first().getByText(labels.result, { exact: true }).click()
      assert((await page.locator('.messaging-activity').first().textContent()).includes(`${prefix}-subscription`))
      const persisted = await execute({ type: 'telegram_history', args: { page: 0 } })
      for (const item of history)
        assert.deepEqual(
          persisted.items.find((entry) => entry.id === item.id),
          item,
        )
      await verifyInterfaces(profile, saved, persisted, daemon)
      await panel.screenshot({
        path: `test-results/native/messaging-${language}-${english ? 'light' : 'dark'}.png`,
        animations: 'disabled',
      })
      await page.reload()
      await navigate(page, labels.notifications)
      await page.getByRole('tab', { name: labels.title, exact: true }).click()
      await waitForNative(
        () =>
          page
            .getByRole('textbox', { name: labels.user, exact: true })
            .inputValue()
            .then((value) => value === userId),
        'The saved Telegram user ID did not survive reload',
      )
      assert.deepEqual((await callMpc(profile, 'telegram_status')).config, saved.config)
      assert.equal(await page.getByRole('switch', { name: labels.enable, exact: true }).isChecked(), false)
    }
    assert.equal(requests, 0)
    assert.deepEqual((await execute({ type: 'download_history' })).tasks, previousDownloads.tasks)
    console.log('PASS: Telegram settings, history and daemon continuity in Windows CEF.')
  } catch (error) {
    failure = error
  } finally {
    const cleanup = [
      async () => {
        const current = await callMpc(profile, 'telegram_status')
        await callMpc(profile, 'save_telegram_config', {
          config: { ...previous.config, revision: current.config.revision },
        })
      },
      () => callMpc(profile, 'save_settings', { settings: previousSettings }),
      async () => {
        if (channel) await execute({ type: 'delete_notification_channel', args: { id: channel.config.id } })
      },
      async () => {
        server.closeAllConnections()
        await new Promise((resolve) => server.close(resolve))
      },
    ]
    for (const action of cleanup) {
      try {
        await action()
      } catch (error) {
        console.error('Native Telegram cleanup failed:', error)
        failure ??= error
      }
    }
  }
  if (failure) throw failure
}

const prefix = 'native-telegram'
const chatId = '-1009007199254740993'
const userId = '9007199254740993'
const history = ['completed', 'review'].map((state, index) => ({
  id: `${prefix}-${state}`,
  update_id: String(100 + index),
  chat_id: chatId,
  user_id: userId,
  command: `Native Telegram ${state} · 本地记录`,
  state,
  received_at: '2026-10-30T00:00:00Z',
  finished_at: '2026-10-30T00:00:01Z',
  error_code: state === 'review' ? 'telegram_interrupted' : null,
  session_id: `${prefix}-conversation`,
  job_id: state === 'completed' ? `${prefix}-job` : null,
  subscription_id: state === 'review' ? `${prefix}-subscription` : null,
  reply_state: state === 'review' ? 'uncertain' : 'sent',
  reply_error_code: state === 'review' ? 'telegram_interrupted' : null,
}))

export function prepareMessaging(profile) {
  const revision = { receiver_revision: 'fixture-receiver', channel_revision: 'fixture-channel' }
  writeFixture(profile, [
    ...history.map((item) => ['telegram_actions', item.id, { history: item, event: null, ...revision }]),
    [
      'telegram_replies',
      `${prefix}-reply`,
      {
        id: `${prefix}-reply`,
        action_id: history[1].id,
        ...revision,
        chat_id: chatId,
        user_id: userId,
        session_id: null,
        view_id: null,
        message_id: null,
        callback_id: null,
        text: 'Seeded reply for review only',
        keyboard: [],
        state: 'uncertain',
        error_code: 'telegram_interrupted',
        created_at: '2026-10-30T00:00:01Z',
      },
    ],
  ])
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  await runNativeSmoke(smokeMessaging, { prefix: 'messaging', prepare: prepareMessaging })
