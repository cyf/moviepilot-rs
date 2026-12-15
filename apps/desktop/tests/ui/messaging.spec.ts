import { expect, type Page, test } from '@playwright/test'
import type {
  NotificationChannel,
  TelegramConfig,
  TelegramConnectionTest,
  TelegramHistoryEntry,
  TelegramHistoryPage,
  TelegramStatus,
} from '@/shared/api/generated'
import { en, zhHans } from '@/shared/i18n'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate } from './navigate'

type Operation = 'status' | 'history' | 'save' | 'test'
type Fixture = {
  status: TelegramStatus
  channels: NotificationChannel[]
  pages: TelegramHistoryPage[]
  calls: FixtureCommand[]
  held: Operation[]
  pending: Partial<Record<Operation, (() => void)[]>>
  failures: Partial<Record<Operation, string>>
  sequence: number
  emit: (topic: string) => void
}
declare global {
  interface Window {
    messagingFixture: Fixture
  }
}
const channelId = 'cc97fe0c-ed2f-4dc4-a393-58893ca4d879'
const chatId = '-1009007199254740993'
const userId = '9007199254740993'
const errors = new WeakMap<Page, string[]>()
test.beforeEach(({ page }) => {
  const messages: string[] = []
  errors.set(page, messages)
  page.on('pageerror', (error) => messages.push(error.message))
  page.on('console', (message) => {
    if (message.text().includes('[intlify]')) messages.push(message.text())
  })
})
test.afterEach(({ page }) => expect(errors.get(page)).toEqual([]))

function initialize(language: 'en' | 'zh-Hans') {
  const clone = <T>(value: T): T => structuredClone(value)
  const callbacks = new Map<number, (event: unknown) => void>()
  const listeners = new Set<number>()
  let callbackId = 0
  const telegram: NotificationChannel = {
    config: {
      id: 'cc97fe0c-ed2f-4dc4-a393-58893ca4d879',
      name: 'Library bot 机器人',
      kind: 'telegram',
      endpoint: 'https://telegram.invalid',
      target: '-1009007199254740993',
      enabled: true,
      levels: ['info'],
      timeout_seconds: 15,
      feishu_recipient_type: 'chat_id',
    },
    revision: 'channel-r1',
    credential_saved: true,
  }
  const state: Fixture = {
    status: {
      config: { revision: '', enabled: false, channel_id: null, allowed_pairs: [] },
      ready: false,
      channel_name: null,
      error_code: null,
      polling: false,
      last_poll_at: null,
      bot: null,
      pending: 0,
      uncertain_replies: 0,
    },
    channels: [
      telegram,
      {
        ...clone(telegram),
        config: { ...clone(telegram.config), id: 'slack-only', name: 'Slack only', kind: 'slack' },
      },
    ],
    pages: [{ items: [], page: 0, pages: 0, total: 0 }],
    calls: [],
    held: [],
    pending: {},
    failures: {},
    sequence: 0,
    emit: (topic) => {
      for (const listener of listeners)
        callbacks.get(listener)?.({
          event: 'engine-event',
          id: listener,
          payload: { generation: 1, topic, message: 'Fixture update' },
        })
    },
  }
  window.messagingFixture = state
  const response = async <T>(operation: Operation, value: T): Promise<T> => {
    const snapshot = clone(value),
      failure = state.failures[operation]
    if (state.held.includes(operation))
      await new Promise<void>((resolve) => {
        state.pending[operation] ??= []
        state.pending[operation].push(resolve)
      })
    if (failure) throw { code: failure, message: 'PRIVATE_FIXTURE_TOKEN in raw diagnostic', retryable: false }
    return snapshot
  }
  Object.defineProperty(window, 'isTauri', { value: true })
  Object.defineProperty(window, '__TAURI_EVENT_PLUGIN_INTERNALS__', {
    value: { unregisterListener: (_event: string, id: number) => listeners.delete(id) },
  })
  Object.defineProperty(window, '__TAURI_INTERNALS__', {
    value: {
      transformCallback: (callback: (event: unknown) => void) => {
        callbacks.set(++callbackId, callback)
        return callbackId
      },
      invoke: async (command: string, payload: CommandPayload & { event?: string; handler?: number }) => {
        if (command === 'server_selection') {
          const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
          const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
          return {
            target: 'local',
            endpoint: null,
            session: { target: 'local', endpoint: null, generation: 1, settings },
          }
        }
        if (command === 'plugin:event|listen') {
          if (payload.event === 'engine-event' && payload.handler !== undefined) listeners.add(payload.handler)
          return payload.handler
        }
        if (command === 'plugin:event|unlisten') return
        const request = payload.command
        state.calls.push(clone(request))
        switch (request.type) {
          case 'get_settings':
            return { language, theme: language === 'en' ? 'light' : 'dark', hue: 280, path_mappings: [] }
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'downloader_connections':
            return { instances: [], default_id: null }
          case 'notification_channels':
            return clone(state.channels)
          case 'notification_deliveries':
            return { items: [], page: 0, pages: 0, total: 0 }
          case 'telegram_status':
            return response('status', state.status)
          case 'telegram_history':
            return response('history', state.pages[request.args.page] ?? state.pages[0])
          case 'save_telegram_config': {
            const config = await response('save', request.args.config)
            if (config.revision !== state.status.config.revision)
              throw { code: 'telegram_changed', message: 'Receiver changed', retryable: false }
            state.status.config = { ...config, revision: `receiver-r${++state.sequence}` }
            state.status.channel_name =
              state.channels.find((channel) => channel.config.id === config.channel_id)?.config.name ?? null
            state.status.ready = config.enabled
            state.status.error_code = null
            state.emit('messaging')
            return clone(state.status)
          }
          case 'test_telegram_connection':
            return response<TelegramConnectionTest>('test', { bot_id: '9007199254740995', bot_username: 'library_bot' })
          default:
            return []
        }
      },
    },
  })
}

async function boot(page: Page, language: 'en' | 'zh-Hans') {
  await page.addInitScript(initialize, language)
  await page.goto('/')
  const c = language === 'en' ? en : zhHans
  await navigate(page, c.notifications)
  await expect(page.getByRole('tab', { name: c.messagingNotificationsTab, exact: true })).toHaveAttribute(
    'aria-selected',
    'true',
  )
  return c
}
async function openTelegram(page: Page, language: 'en' | 'zh-Hans') {
  const c = await boot(page, language)
  await page.getByRole('tab', { name: c.messagingTitle, exact: true }).click()
  await expect(page.getByRole('switch', { name: c.messagingEnable, exact: true })).not.toBeChecked()
  return c
}
async function draftParticipant(page: Page, c: Record<string, string>) {
  await page.getByRole('combobox', { name: c.messagingChannel, exact: true }).selectOption(channelId)
  await page.getByRole('button', { name: c.messagingAddPair, exact: true }).click()
  await page.getByRole('textbox', { name: c.messagingChatId, exact: true }).fill(chatId)
  await page.getByRole('textbox', { name: c.messagingUserId, exact: true }).fill(userId)
}
async function saveParticipant(page: Page, c: Record<string, string>) {
  await draftParticipant(page, c)
  await page.getByRole('switch', { name: c.messagingEnable, exact: true }).check()
  await page.getByRole('button', { name: c.messagingSave, exact: true }).click()
  await expect(page.getByRole('status').filter({ hasText: c.messagingSaved })).toBeVisible()
}
const savedConfig = (page: Page): Promise<TelegramConfig> => page.evaluate(() => window.messagingFixture.status.config)

for (const language of ['en', 'zh-Hans'] as const) {
  test(`Telegram receiver is lazy, default off and uses existing channel credentials (${language})`, async ({
    page,
  }) => {
    const c = await boot(page, language)
    expect(
      await page.evaluate(() => window.messagingFixture.calls.some((call) => call.type === 'telegram_status')),
    ).toBe(false)
    const tab = page.getByRole('tab', { name: c.messagingNotificationsTab, exact: true })
    await tab.focus()
    await tab.press('ArrowRight')
    await expect(page.getByRole('tab', { name: c.messagingTitle, exact: true })).toBeFocused()
    await expect(page.getByRole('switch', { name: c.messagingEnable, exact: true })).not.toBeChecked()
    await expect(page.locator('.messaging-panel input[type="password"]')).toHaveCount(0)
    await expect(page.getByRole('combobox', { name: c.messagingChannel, exact: true }).getByRole('option')).toHaveCount(
      2,
    )
    await expect(page.getByRole('button', { name: c.messagingTest, exact: true })).toBeDisabled()
    await saveParticipant(page, c)
    expect(await savedConfig(page)).toMatchObject({
      enabled: true,
      channel_id: channelId,
      allowed_pairs: [{ chat_id: chatId, user_id: userId }],
    })
    await page.getByRole('button', { name: c.messagingTest, exact: true }).click()
    await expect(page.getByRole('status').filter({ hasText: c.messagingTestSuccess })).toBeVisible()
    await expect(page.locator('.messaging-panel')).toContainText('library_bot')
    const calls = await page.evaluate(() => window.messagingFixture.calls)
    expect(calls.filter((call) => call.type === 'test_telegram_connection')).toEqual([
      { type: 'test_telegram_connection' },
    ])
    expect(calls.filter((call) => /send|poll|set_secret|test_notification/.test(call.type))).toEqual([])
    await page.screenshot({ path: `test-results/ui/messaging-${language}.png`, animations: 'disabled' })
  })

  test(`Telegram pairs reject invalid, duplicate and out-of-range IDs without losing precision (${language})`, async ({
    page,
  }) => {
    const c = await openTelegram(page, language)
    await draftParticipant(page, c)
    await page.getByRole('switch', { name: c.messagingEnable, exact: true }).check()
    const user = page.getByRole('textbox', { name: c.messagingUserId, exact: true })
    const save = page.getByRole('button', { name: c.messagingSave, exact: true })
    for (const invalid of ['0', '-1', '+1', '01', '1.5', '1 2', '9223372036854775808']) {
      await user.fill(invalid)
      await expect(save).toBeDisabled()
      await page.locator('.messaging-panel form').dispatchEvent('submit')
    }
    expect(
      await page.evaluate(() => window.messagingFixture.calls.some((call) => call.type === 'save_telegram_config')),
    ).toBe(false)
    await user.fill(userId)
    await page.getByRole('button', { name: c.messagingAddPair, exact: true }).click()
    await page.getByRole('textbox', { name: c.messagingChatId, exact: true }).last().fill(chatId)
    await page.getByRole('textbox', { name: c.messagingUserId, exact: true }).last().fill(userId)
    await expect(page.getByText(c.messagingPairDuplicate, { exact: true })).toBeVisible()
    await expect(save).toBeDisabled()
    await page.getByRole('button', { name: c.messagingRemovePair.replace('{number}', '2'), exact: true }).click()
    await expect(save).toBeEnabled()
    await save.click()
    expect((await savedConfig(page)).allowed_pairs).toEqual([{ chat_id: chatId, user_id: userId }])
  })

  test(`Telegram drafts survive events and sibling tabs with explicit stale-config discard (${language})`, async ({
    page,
  }) => {
    await page.clock.install()
    const c = await openTelegram(page, language)
    await draftParticipant(page, c)
    await page.getByRole('tab', { name: c.messagingNotificationsTab, exact: true }).click()
    const reads = await page.evaluate(
      () => window.messagingFixture.calls.filter((call) => call.type === 'telegram_status').length,
    )
    await page.clock.runFor(15000)
    expect(
      await page.evaluate(() => window.messagingFixture.calls.filter((call) => call.type === 'telegram_status').length),
    ).toBe(reads)
    await page.getByRole('tab', { name: c.messagingTitle, exact: true }).click()
    await expect(page.getByRole('textbox', { name: c.messagingUserId, exact: true })).toHaveValue(userId)
    await page.evaluate(() => {
      const fixture = window.messagingFixture
      fixture.status.config.revision = 'external-r2'
      fixture.status.channel_name = 'Saved remote bot'
      fixture.emit('messaging')
    })
    await page.clock.runFor(300)
    await expect(page.getByText(c.messagingStale, { exact: true })).toBeVisible()
    await expect(page.getByRole('textbox', { name: c.messagingUserId, exact: true })).toHaveValue(userId)
    await expect(page.getByRole('button', { name: c.messagingSave, exact: true })).toBeDisabled()
    await page.locator('.messaging-panel form').dispatchEvent('submit')
    expect(
      await page.evaluate(() => window.messagingFixture.calls.some((call) => call.type === 'save_telegram_config')),
    ).toBe(false)
    await page.getByRole('button', { name: c.messagingReload, exact: true }).click()
    await expect(page.getByText(c.messagingDiscardPrompt, { exact: true })).toBeVisible()
    await page.getByRole('button', { name: c.messagingKeepDraft, exact: true }).click()
    await expect(page.getByRole('textbox', { name: c.messagingUserId, exact: true })).toHaveValue(userId)
    await page.getByRole('button', { name: c.messagingReload, exact: true }).click()
    await page.getByRole('button', { name: c.messagingDiscard, exact: true }).click()
    await expect(page.getByRole('textbox', { name: c.messagingUserId, exact: true })).toHaveCount(0)
    await expect(page.getByText(c.messagingStale, { exact: true })).toHaveCount(0)
  })

  test(`Telegram channel changes require an explicit receiver resave (${language})`, async ({ page }) => {
    const c = await openTelegram(page, language)
    await saveParticipant(page, c)
    const before = (await savedConfig(page)).revision
    await page.evaluate(() => {
      const fixture = window.messagingFixture
      fixture.status.ready = true
      fixture.status.error_code = 'telegram_conflict'
      fixture.emit('messaging')
    })
    await expect(page.locator('.messaging-saved-state')).toContainText(c.messagingNeedsSetup)
    await expect(page.getByText(c.messagingErrorConflict, { exact: true })).toBeVisible()
    await page.evaluate(() => {
      const fixture = window.messagingFixture
      fixture.channels[0].revision = 'channel-r2'
      fixture.status.ready = false
      fixture.status.error_code = 'telegram_changed'
      fixture.emit('notification_channels')
    })
    await expect(page.getByText(c.messagingErrorChanged, { exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: c.messagingSave, exact: true })).toBeEnabled()
    expect((await savedConfig(page)).revision).toBe(before)
    await page.getByRole('button', { name: c.messagingSave, exact: true }).click()
    await expect.poll(async () => (await savedConfig(page)).revision).not.toBe(before)
    await expect(page.getByText(c.messagingErrorChanged, { exact: true })).toHaveCount(0)
  })

  test(`Telegram activity and uncertain restart results are read-only and paginated (${language})`, async ({
    page,
  }) => {
    const c = await openTelegram(page, language)
    await page.evaluate(() => {
      const entry = (
        id: string,
        state: TelegramHistoryEntry['state'],
        reply: TelegramHistoryEntry['reply_state'],
      ): TelegramHistoryEntry => ({
        id,
        update_id: id,
        chat_id: '-1009007199254740993',
        user_id: '9007199254740993',
        command: `Command ${id} · 选择资源`,
        state,
        received_at: '2026-10-29T08:00:00Z',
        finished_at: '2026-10-29T08:00:01Z',
        error_code: null,
        session_id: 'conversation-fixture',
        job_id: id === 'download' ? 'job-fixture' : null,
        subscription_id: id === 'subscription' ? 'subscription-fixture' : null,
        reply_state: reply,
        reply_error_code: reply === 'uncertain' ? 'telegram_uncertain' : null,
      })
      const fixture = window.messagingFixture
      fixture.pages = [
        {
          items: [entry('download', 'completed', 'sent'), entry('subscription', 'review', 'uncertain')],
          page: 0,
          pages: 2,
          total: 6,
        },
        {
          items: [
            entry('rejected', 'rejected', 'cancelled'),
            entry('failed', 'failed', 'failed'),
            entry('pending', 'pending', 'pending'),
            entry('running', 'running', 'sending'),
          ],
          page: 1,
          pages: 2,
          total: 6,
        },
      ]
      fixture.status.uncertain_replies = 1
      fixture.emit('messaging')
    })
    await expect(page.locator('.messaging-activity')).toHaveCount(2)
    await expect(page.getByText(c.messagingReplyUncertain, { exact: true })).toBeVisible()
    await expect(page.getByText(c.messagingReviewHint, { exact: true })).toBeVisible()
    const before = await page.evaluate(() => window.messagingFixture.calls.length)
    await page.locator('.messaging-activity').first().locator('summary').click()
    await expect(page.locator('.messaging-activity').first()).toContainText('job-fixture')
    expect(await page.evaluate(() => window.messagingFixture.calls.length)).toBe(before)
    await page.locator('.messaging-activity').last().locator('summary').click()
    await expect(page.locator('.messaging-activity').last()).toContainText('subscription-fixture')
    await page.getByRole('button', { name: c.messagingNext, exact: true }).click()
    await expect(page.locator('.messaging-activity')).toHaveCount(4)
    await expect(page.getByText(c.messagingReplyCancelled, { exact: true })).toBeVisible()
    await expect(page.getByText(c.messagingActivityRunning, { exact: true })).toBeVisible()
    expect(
      await page.evaluate(() =>
        window.messagingFixture.calls.filter((call) => /save_telegram|test_telegram/.test(call.type)),
      ),
    ).toEqual([])
    await page.screenshot({ path: `test-results/ui/messaging-history-${language}.png`, animations: 'disabled' })
  })

  test(`Telegram save failures preserve drafts and suppress raw credentials (${language})`, async ({ page }) => {
    const c = await openTelegram(page, language)
    await draftParticipant(page, c)
    await page.evaluate(() => {
      window.messagingFixture.failures.save = 'unknown_fixture_error'
    })
    await page.getByRole('button', { name: c.messagingSave, exact: true }).click()
    await expect(page.getByRole('alert').filter({ hasText: c.messagingFailure })).toBeVisible()
    await expect(page.getByRole('textbox', { name: c.messagingUserId, exact: true })).toHaveValue(userId)
    await expect(page.locator('body')).not.toContainText('PRIVATE_FIXTURE_TOKEN')
    await page.evaluate(() => {
      delete window.messagingFixture.failures.save
    })
    await page.getByRole('button', { name: c.messagingSave, exact: true }).click()
    await expect(page.getByRole('status').filter({ hasText: c.messagingSaved })).toBeVisible()
  })

  test(`Telegram stale status reads cannot replace the newest receiver revision (${language})`, async ({ page }) => {
    const c = await openTelegram(page, language)
    await page.evaluate(() => {
      const fixture = window.messagingFixture
      fixture.held = ['status']
      fixture.emit('messaging')
    })
    await expect.poll(() => page.evaluate(() => window.messagingFixture.pending.status?.length)).toBe(1)
    await page.evaluate(() => {
      const fixture = window.messagingFixture
      fixture.status.channel_name = 'Newest bot 最新'
      fixture.status.config.revision = 'newest'
      fixture.emit('messaging')
    })
    await expect.poll(() => page.evaluate(() => window.messagingFixture.pending.status?.length)).toBe(2)
    await page.evaluate(() => window.messagingFixture.pending.status?.[1]?.())
    await expect(page.locator('.messaging-saved-state')).toContainText('Newest bot 最新')
    await page.evaluate(() => window.messagingFixture.pending.status?.[0]?.())
    await expect(page.locator('.messaging-saved-state')).toContainText('Newest bot 最新')
    await expect(page.getByText(c.messagingStale, { exact: true })).toHaveCount(0)
  })
}
