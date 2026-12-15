import { expect, type Page, test } from '@playwright/test'
import { en as notificationEn, zhHans as notificationZhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate } from './navigate'

test.beforeEach(async ({ page }) => {
  await page.addInitScript(initializeNotificationFixture)
})

async function openChannels(page: Page, language: 'en' | 'zh-Hans') {
  const copy = language === 'en' ? notificationEn : notificationZhHans
  await navigate(page, language === 'en' ? 'Notifications' : '通知')
  await page.getByRole('button', { name: copy.notificationChannels, exact: true }).click()
}

test('inbox keeps delivery controls separate and fits a narrow window', async ({ page }) => {
  await page.setViewportSize({ width: 560, height: 780 })
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.addInitScript(() => {
    sessionStorage.setItem('uiLanguage', 'zh-Hans')
    sessionStorage.setItem('uiTheme', 'dark')
  })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: '总览' })).toBeVisible()
  await page.evaluate(() => {
    window.notificationFixture.notifications = [
      {
        id: 'one',
        message: '《海边的曼彻斯特》已整理到电影库',
        level: 'success',
        created_at: '2026-11-30T10:00:00Z',
      },
      {
        id: 'two',
        message: '无法连接下载器。请检查连接设置。',
        level: 'warning',
        created_at: '2026-11-30T09:10:00Z',
      },
      {
        id: 'three',
        message: '已为《熊家餐馆》找到第 3 季第 5 集',
        level: 'info',
        created_at: '2026-11-29T12:00:00Z',
      },
    ]
  })
  await page.locator('.topbar').getByRole('button', { name: '通知', exact: true }).click()
  await expect(page.locator('.inbox-row')).toHaveCount(3)
  await expect(page.locator('.notification-delivery-row')).toHaveCount(0)
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(560)
  await page.screenshot({ path: 'test-results/ui/notification-inbox-zh-Hans-narrow.png', animations: 'disabled' })
  await page.setViewportSize({ width: 1440, height: 1000 })
  await page.screenshot({ path: 'test-results/ui/notification-inbox-zh-Hans-dark.png', animations: 'disabled' })
  const history = page.getByRole('button', { name: notificationZhHans.notificationHistory, exact: true })
  await history.focus()
  await history.press('Enter')
  const drawer = page.getByRole('dialog', { name: notificationZhHans.notificationHistory, exact: true })
  await expect(drawer).toBeVisible()
  await drawer.getByRole('button', { name: '关闭', exact: true }).press('Escape')
  await expect(drawer).not.toBeVisible()
  await expect(history).toBeFocused()
})

for (const language of ['en', 'zh-Hans'] as const) {
  test(`native messaging channel setup keeps complete credential sets private in ${language}`, async ({ page }) => {
    const c = language === 'en' ? notificationEn : notificationZhHans,
      chinese = language === 'zh-Hans',
      save = chinese ? '保存设置' : 'Save changes'
    await page.addInitScript((language) => {
      sessionStorage.setItem('uiLanguage', language)
      sessionStorage.setItem('uiTheme', language === 'en' ? 'light' : 'dark')
    }, language)
    await page.goto('/')
    await openChannels(page, language)
    for (const kind of ['ding_talk', 'feishu', 'synology_chat', 'voce_chat', 'qq', 'wechat', 'wechat_claw_bot']) {
      await page.getByRole('button', { name: c.notificationAdd, exact: true }).click()
      const dialog = page.getByRole('dialog', { name: c.notificationAdd, exact: true })
      await dialog.getByRole('textbox', { name: c.notificationName, exact: true }).fill(`My ${kind}`)
      await dialog.getByRole('combobox', { name: c.notificationKind, exact: true }).selectOption(kind)
      if (kind === 'ding_talk') {
        await expect(dialog.getByText(c.notificationDingTalkHint, { exact: true })).toBeVisible()
        await dialog.getByLabel(c.notificationSigningSecret, { exact: true }).fill('PRIVATE_SIGNING')
        await dialog.getByRole('button', { name: save, exact: true }).click()
        // A partial replacement cannot silently discard its required webhook.
        await expect(dialog).toBeVisible()
        expect(
          await dialog
            .getByLabel(c.notificationWebhookUrl, { exact: true })
            .evaluate((element: HTMLInputElement) => element.validity.valueMissing),
        ).toBe(true)
        await dialog
          .getByLabel(c.notificationWebhookUrl, { exact: true })
          .fill('https://oapi.dingtalk.com/robot/send?access_token=PRIVATE_HOOK')
      } else if (kind === 'feishu') {
        await expect(dialog.getByRole('textbox', { name: c.notificationApi, exact: true })).toHaveValue(
          'https://open.feishu.cn',
        )
        await dialog
          .getByRole('combobox', { name: c.notificationFeishuRecipientType, exact: true })
          .selectOption('user_id')
        await dialog.getByRole('textbox', { name: c.notificationFeishuTarget, exact: true }).fill('user42')
        await dialog.getByLabel(c.notificationAppId, { exact: true }).fill('PRIVATE_APP_ID')
        await dialog.getByRole('button', { name: save, exact: true }).click()
        await expect(dialog).toBeVisible()
        await expect(dialog.getByLabel(c.notificationAppSecret, { exact: true })).toHaveValue('')
        await dialog.getByLabel(c.notificationAppSecret, { exact: true }).fill('PRIVATE_APP_SECRET')
        await page.screenshot({ path: `test-results/ui/feishu-${language}.png`, animations: 'disabled' })
      } else if (kind === 'synology_chat') {
        await expect(dialog.getByText(c.notificationSynologyHint, { exact: true })).toBeVisible()
        await expect(dialog.getByRole('textbox', { name: c.notificationSynologyTarget, exact: true })).toHaveValue('')
        await dialog
          .getByLabel(c.notificationWebhookUrl, { exact: true })
          .fill('https://nas.test/webapi/entry.cgi?token=PRIVATE_HOOK')
        await dialog.getByLabel(c.notificationToken, { exact: true }).fill('PRIVATE_SYNOLOGY_TOKEN')
      } else if (kind === 'qq') {
        await expect(dialog.getByText(c.notificationQqHint, { exact: true })).toBeVisible()
        await expect(dialog.getByRole('textbox', { name: c.notificationApi, exact: true })).toHaveValue(
          'https://api.sgroup.qq.com',
        )
        await dialog.getByRole('textbox', { name: c.notificationQqTarget, exact: true }).fill('group:GROUP_42')
        await dialog.getByLabel(c.notificationAppId, { exact: true }).fill('PRIVATE_QQ_APP_ID')
        await dialog.getByRole('button', { name: save, exact: true }).click()
        await expect(dialog).toBeVisible()
        await expect(dialog.getByLabel(c.notificationAppSecret, { exact: true })).toHaveValue('')
        await dialog.getByLabel(c.notificationAppSecret, { exact: true }).fill('PRIVATE_QQ_APP_SECRET')
      } else if (kind === 'wechat') {
        await expect(dialog.getByText(c.notificationWechatHint, { exact: true })).toBeVisible()
        await expect(dialog.getByRole('textbox', { name: c.notificationApi, exact: true })).toHaveValue(
          'https://qyapi.weixin.qq.com',
        )
        await dialog.getByRole('textbox', { name: c.notificationWechatTarget, exact: true }).fill('')
        await dialog.getByLabel(c.notificationWechatCorpId, { exact: true }).fill('PRIVATE_CORP_ID')
        await dialog.getByLabel(c.notificationAppId, { exact: true }).fill('PRIVATE_AGENT_ID')
        await dialog.getByRole('button', { name: save, exact: true }).click()
        await expect(dialog).toBeVisible()
        await expect(dialog.getByLabel(c.notificationAppSecret, { exact: true })).toHaveValue('')
        await dialog.getByLabel(c.notificationAppSecret, { exact: true }).fill('PRIVATE_WECHAT_SECRET')
      } else if (kind === 'wechat_claw_bot') {
        await expect(dialog.getByText(c.notificationWechatClawBotHint, { exact: true })).toBeVisible()
        await expect(dialog.getByRole('textbox', { name: c.notificationApi, exact: true })).toHaveValue(
          'https://ilinkai.weixin.qq.com',
        )
        await dialog
          .getByRole('textbox', { name: c.notificationWechatClawBotTarget, exact: true })
          .fill('user:wx-user-42')
        await dialog.getByLabel(c.notificationWechatClawBotToken, { exact: true }).fill('PRIVATE_CLAWBOT_TOKEN')
        await dialog.getByLabel(c.notificationAppId, { exact: true }).fill('PRIVATE_ACCOUNT_ID')
      } else {
        await expect(dialog.getByText(c.notificationVoceHint, { exact: true })).toBeVisible()
        await dialog.getByRole('textbox', { name: c.notificationApi, exact: true }).fill('https://voce.test/prefix')
        await dialog.getByRole('textbox', { name: c.notificationVoceTarget, exact: true }).fill('UID#42')
        await dialog.getByLabel(c.notificationApiKey, { exact: true }).fill('PRIVATE_VOCE_KEY')
      }
      await dialog.getByRole('button', { name: save, exact: true }).click()
      await expect(dialog).not.toBeVisible()
    }
    expect(await page.evaluate(() => sessionStorage.getItem('channels'))).not.toContain('PRIVATE_')
    await page.reload()
    await openChannels(page, language)
    await expect(page.locator('.notification-channel')).toHaveCount(7)
    await page.getByRole('button', { name: `${c.notificationEdit} My feishu`, exact: true }).click()
    let dialog = page.getByRole('dialog', { name: c.notificationEdit, exact: true })
    await expect(dialog.getByRole('combobox', { name: c.notificationFeishuRecipientType, exact: true })).toHaveValue(
      'user_id',
    )
    await expect(dialog.getByLabel(c.notificationAppId, { exact: true })).toHaveValue('')
    await expect(dialog.getByLabel(c.notificationAppSecret, { exact: true })).toHaveValue('')
    await dialog.getByRole('combobox', { name: c.notificationFeishuRecipientType, exact: true }).selectOption('open_id')
    await dialog.getByRole('textbox', { name: c.notificationFeishuTarget, exact: true }).fill('ou_42')
    await dialog.getByRole('button', { name: save, exact: true }).click()
    const request = await page.evaluate(() =>
      window.notificationFixture.requests.filter((r) => r.type === 'save_notification_channel').at(-1),
    )
    expect(request.args.credential).toBeNull()
    expect(request.args.config.feishu_recipient_type).toBe('open_id')
    await page.getByRole('button', { name: `${c.notificationEdit} My ding_talk`, exact: true }).click()
    dialog = page.getByRole('dialog', { name: c.notificationEdit, exact: true })
    await expect(dialog.getByLabel(c.notificationSigningSecret, { exact: true })).toHaveValue('')
    await expect(dialog.getByLabel(c.notificationWebhookUrl, { exact: true })).toHaveValue('')
    await dialog.getByRole('combobox', { name: c.notificationKind, exact: true }).selectOption('voce_chat')
    await expect(dialog.getByLabel(c.notificationSigningSecret, { exact: true })).toHaveCount(0)
    await expect(dialog.getByRole('textbox', { name: c.notificationVoceTarget, exact: true })).toHaveValue('')
    await expect(dialog.getByLabel(c.notificationApiKey, { exact: true })).toHaveValue('')
  })
}

test('notification channels keep secrets private and explain provider-specific setup in both languages', async ({
  page,
}) => {
  await page.goto('/')
  await openChannels(page, 'en')
  await page.getByRole('button', { name: 'Add channel', exact: true }).click()
  let dialog = page.getByRole('dialog', { name: 'Add channel', exact: true })
  await expect(dialog.getByText(/desktop API accepted/)).toBeVisible()
  await dialog.getByRole('textbox', { name: 'Channel name', exact: true }).fill('My Slack')
  await dialog.getByRole('combobox', { name: 'Channel type', exact: true }).selectOption('slack')
  await expect(dialog.getByRole('textbox', { name: 'API base URL', exact: true })).toHaveValue('https://slack.com/api')
  await dialog.getByRole('textbox', { name: 'Chat / channel ID', exact: true }).fill('C1234')
  await dialog.getByLabel('Bot token', { exact: true }).fill('PRIVATE_SLACK')
  await dialog.getByRole('checkbox', { name: 'Information', exact: true }).uncheck()
  await dialog.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  await expect(page.locator('.notification-channel').getByText('Credential saved', { exact: true })).toBeVisible()
  await page.reload()
  await openChannels(page, 'en')
  await page.getByRole('button', { name: 'Edit channel My Slack', exact: true }).click()
  dialog = page.getByRole('dialog', { name: 'Edit channel', exact: true })
  await expect(dialog.getByLabel('Bot token', { exact: true })).toHaveValue('')
  await expect(dialog.getByRole('checkbox', { name: 'Information', exact: true })).not.toBeChecked()
  await dialog.getByRole('combobox', { name: 'Channel type', exact: true }).selectOption('webhook')
  await dialog.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(dialog.getByRole('alert')).toContainText('Replace or clear')
  await dialog
    .getByLabel('Complete webhook URL', { exact: true })
    .fill('https://hook.example/incoming?token=PRIVATE_WEBHOOK')
  await dialog.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  expect(await page.evaluate(() => sessionStorage.getItem('channels'))).not.toContain('PRIVATE')
  await page.getByRole('dialog', { name: notificationEn.notificationChannels, exact: true }).press('Escape')
  await navigate(page, 'Appearance & language')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await openChannels(page, 'zh-Hans')
  await page.getByRole('button', { name: '编辑渠道 My Slack', exact: true }).click()
  dialog = page.getByRole('dialog', { name: '编辑渠道', exact: true })
  await expect(dialog.getByLabel('完整 Webhook 地址', { exact: true })).toHaveValue('')
  await expect(dialog.getByText(/固定通知 ID/)).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/notification-channel-zh-Hans-dark.png', animations: 'disabled' })
  await dialog.getByRole('checkbox', { name: '清除已保存的凭据', exact: true }).check()
  await expect(dialog.getByLabel('完整 Webhook 地址', { exact: true })).toBeDisabled()
  await dialog.getByRole('button', { name: '保存设置', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  const write = await page.evaluate(() =>
    window.notificationFixture.requests.filter((c) => c.type === 'save_notification_channel').at(-1),
  )
  expect(write.args.credential).toEqual({ token: '', webhook_url: '', signing_secret: '', app_id: '', app_secret: '' })
  expect(write.args.config.endpoint).toBe('')
  await page.getByRole('button', { name: '暂停', exact: true }).click()
  await expect(page.getByRole('button', { name: '发送测试通知', exact: true })).toBeDisabled()
  await page.getByRole('button', { name: '删除 My Slack', exact: true }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: '删除', exact: true }).click()
  await expect(page.getByText(notificationZhHans.notificationNoChannels, { exact: true })).toBeVisible()
})

test('delivery review confirms side effects, retains history on errors and survives reload', async ({ page }) => {
  await page.goto('/')
  await openChannels(page, 'en')
  await page.getByRole('button', { name: 'Add channel', exact: true }).click()
  const dialog = page.getByRole('dialog', { name: 'Add channel', exact: true })
  await dialog.getByRole('textbox', { name: 'Channel name', exact: true }).fill('Desktop')
  await dialog.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  await page.getByRole('button', { name: 'Send test', exact: true }).click()
  const confirm = page.getByRole('alertdialog')
  await confirm.getByRole('button', { name: 'Cancel', exact: true }).click()
  expect(await page.evaluate(() => window.notificationFixture.deliveries.length)).toBe(0)
  await page.getByRole('button', { name: 'Send test', exact: true }).click()
  await confirm.getByRole('button', { name: 'Send test', exact: true }).click()
  await expect(page.locator('.notification-delivery-row')).toHaveCount(1)
  await page.getByRole('button', { name: 'Process queue', exact: true }).click()
  await expect(page.locator('.notification-delivery-row .feed-error')).toContainText('Delivery could not be confirmed')
  await page.screenshot({ path: 'test-results/ui/notification-deliveries-en.png', animations: 'disabled' })
  await page.getByRole('button', { name: 'Retry delivery', exact: true }).click()
  await confirm.getByRole('button', { name: 'Cancel', exact: true }).click()
  expect(
    await page.evaluate(
      () => window.notificationFixture.requests.filter((c) => c.type === 'retry_notification_delivery').length,
    ),
  ).toBe(0)
  await page.getByRole('button', { name: 'Retry delivery', exact: true }).click()
  await confirm.getByRole('button', { name: 'Retry delivery', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Cancel delivery', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Cancel delivery', exact: true }).click()
  await confirm.getByRole('button', { name: 'Cancel delivery', exact: true }).click()
  await expect(page.locator('.notification-delivery-row .badge')).toHaveText('Cancelled')
  await page.evaluate(() => (window.notificationFixture.deliveries[0].error_code = 'authentication'))
  await page.getByRole('button', { name: 'Process queue', exact: true }).click()
  await expect(page.locator('.notification-delivery-row .feed-error')).toContainText(
    'Check the saved token or webhook URL',
  )
  await page.reload()
  await navigate(page, 'Notifications')
  await expect(page.locator('.inbox-row')).toHaveCount(1)
  await page.screenshot({ path: 'test-results/ui/notification-inbox-en.png', animations: 'disabled' })
  await page.getByRole('button', { name: notificationEn.notificationHistory, exact: true }).click()
  await expect(page.locator('.notification-delivery-row .badge')).toHaveText('Cancelled')
  await page.evaluate(() => (window.notificationFixture.failHistory = true))
  await page.getByRole('button', { name: 'Process queue', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('invalid response')
  await expect(page.locator('.notification-delivery-row')).toHaveCount(1)
  await page.evaluate(() => (window.notificationFixture.failHistory = false))
  await page.getByRole('dialog', { name: notificationEn.notificationHistory }).press('Escape')
  await navigate(page, 'Appearance & language')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '通知')
  await expect(page.locator('.inbox-row')).toHaveCount(1)
  await page.getByRole('button', { name: notificationZhHans.notificationHistory, exact: true }).click()
  await expect(page.locator('.notification-delivery-row .feed-error')).toContainText(
    '请检查已保存的令牌或 Webhook 地址',
  )
  await page.screenshot({ path: 'test-results/ui/notification-deliveries-zh-Hans-dark.png', animations: 'disabled' })
  await page.evaluate(() => (window.notificationFixture.failHistory = true))
  await page.getByRole('button', { name: '处理发送队列', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('服务返回无效响应')
  await expect(page.locator('.notification-delivery-row')).toHaveCount(1)
  await page.getByRole('dialog', { name: notificationZhHans.notificationHistory }).press('Escape')
  await page.getByRole('button', { name: notificationZhHans.notificationClearInbox, exact: true }).click()
  await confirm.getByRole('button', { name: notificationZhHans.notificationClearInbox, exact: true }).click()
  await expect(page.locator('.inbox-row')).toHaveCount(0)
  await page.getByRole('button', { name: notificationZhHans.notificationHistory, exact: true }).click()
  await expect(page.locator('.notification-delivery-row')).toHaveCount(1)
})

declare global {
  interface Window {
    notificationFixture: ReturnType<typeof initializeNotificationFixture>
  }
}

function initializeNotificationFixture() {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const fixture = {
    requests: [] as FixtureCommand[],
    channels: JSON.parse(sessionStorage.getItem('channels') ?? '[]'),
    deliveries: JSON.parse(sessionStorage.getItem('deliveries') ?? '[]'),
    notifications: JSON.parse(sessionStorage.getItem('notifications') ?? '[]'),
    failHistory: false,
  }
  Object.assign(window, { notificationFixture: fixture })
  const persist = () => {
    for (const key of ['channels', 'deliveries', 'notifications'])
      sessionStorage.setItem(key, JSON.stringify(fixture[key]))
  }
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
        const c = copy(payload.command)
        fixture.requests.push(c)
        switch (c.type) {
          case 'get_settings':
            return {
              tmdb_url: 'https://api.themoviedb.org/3',
              prowlarr_url: '',
              qbittorrent_url: '',
              qbittorrent_username: '',
              library_path: '',
              path_mappings: [],
              language: sessionStorage.getItem('uiLanguage') ?? 'en',
              theme: sessionStorage.getItem('uiTheme') ?? 'light',
              media_server_url: '',
              media_server_kind: 'jellyfin',
            }
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'notifications':
            return copy(fixture.notifications)
          case 'clear_notification_inbox':
            fixture.notifications = []
            persist()
            return null
          case 'notification_channels':
            return copy(fixture.channels)
          case 'notification_deliveries':
            if (fixture.failHistory) throw { code: 'notification_response', message: 'Untranslated details' }
            return {
              items: copy(fixture.deliveries.slice(c.args.page * 50, (c.args.page + 1) * 50)),
              total: fixture.deliveries.length,
            }
          case 'save_notification_channel': {
            const old = fixture.channels.find((channel) => channel.config.id === c.args.config.id)
            if (
              old?.credential_saved &&
              (old.config.kind !== c.args.config.kind || old.config.endpoint !== c.args.config.endpoint) &&
              c.args.credential === null
            )
              throw { code: 'notification_credentials', message: 'Untranslated details' }
            const channel = {
              config: { ...c.args.config, id: c.args.config.id || crypto.randomUUID() },
              revision: crypto.randomUUID(),
              credential_saved:
                c.args.credential === null
                  ? (old?.credential_saved ?? false)
                  : Object.values(c.args.credential).some(Boolean),
            }
            fixture.channels = fixture.channels.filter((old) => old.config.id !== channel.config.id).concat(channel)
            persist()
            return copy(channel)
          }
          case 'delete_notification_channel':
            fixture.channels = fixture.channels.filter((channel) => channel.config.id !== c.args.id)
            persist()
            return null
          case 'test_notification_channel': {
            const channel = fixture.channels.find((channel) => channel.config.id === c.args.id),
              nid = crypto.randomUUID()
            const delivery = {
              id: crypto.randomUUID(),
              notification_id: nid,
              channel_id: channel.config.id,
              channel_name: channel.config.name,
              channel_revision: channel.revision,
              state: 'pending',
              attempts: 0,
              error_code: null,
              next_attempt_at: '2026-10-21T03:00:00Z',
              created_at: '2026-10-21T03:00:00Z',
              updated_at: '2026-10-21T03:00:00Z',
            }
            fixture.deliveries.unshift(delivery)
            fixture.notifications.unshift({
              id: nid,
              message: 'MoviePilot Desktop test notification',
              level: 'info',
              created_at: delivery.created_at,
            })
            persist()
            return copy(delivery)
          }
          case 'process_notification_queue':
            for (const delivery of fixture.deliveries.filter((d) => d.state === 'pending')) {
              delivery.state = 'uncertain'
              delivery.error_code = 'notification_uncertain'
              delivery.attempts++
            }
            persist()
            return 1
          case 'retry_notification_delivery': {
            const delivery = fixture.deliveries.find((d) => d.id === c.args.id)
            delivery.state = 'pending'
            delivery.error_code = null
            persist()
            return null
          }
          case 'cancel_notification_delivery': {
            const delivery = fixture.deliveries.find((d) => d.id === c.args.id)
            delivery.state = 'cancelled'
            persist()
            return null
          }
          default:
            return []
        }
      },
    },
  })

  return fixture
}
