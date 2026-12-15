import { expect, type Page, test } from '@playwright/test'
import type { CallbackReceipt, CallbackReceiptPage, CallbackStatus, MediaServerCallback } from '@/shared/api/generated'
import { en, zhHans } from '@/shared/i18n'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate, resolvedToken } from './navigate'

type HeldOperation = 'status' | 'receipts' | 'save' | 'rotate'
type CallbackFixture = {
  status: CallbackStatus
  receipts: CallbackReceiptPage[]
  calls: FixtureCommand[]
  failures: Partial<Record<HeldOperation, string>>
  held: HeldOperation[]
  pending: Partial<Record<HeldOperation, (() => void)[]>>
  sequence: number
}
declare global {
  interface Window {
    callbackFixture: CallbackFixture
  }
}
const errors = new WeakMap<Page, string[]>()
test.beforeEach(({ page }) => {
  const messages: string[] = []
  errors.set(page, messages)
  page.on('pageerror', (error) => messages.push(error.message))
  page.on('console', (message) => {
    if (message.text().includes('[intlify]')) messages.push(message.text())
  })
  page.on('dialog', (dialog) => {
    messages.push(`Unexpected browser dialog: ${dialog.type()}`)
    void dialog.dismiss()
  })
})
test.afterEach(({ page }) => expect(errors.get(page)).toEqual([]))

function initialize(language: 'en' | 'zh-Hans') {
  const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const event: MediaServerCallback = {
    event: 'library.add',
    channel: 'jellyfin',
    server_name: 'Living room',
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
    json_object: { PrivateFixtureField: 'RAW_CALLBACK_DETAILS' },
  }
  const receipt = (id: string, state: CallbackReceipt['state']): CallbackReceipt => ({
    id,
    state,
    received_at: '2026-10-29T08:00:00Z',
    finished_at: state === 'pending' ? null : '2026-10-29T08:00:01Z',
    source: state === 'rejected' ? null : 'Home 本地',
    events: state === 'processed' ? [event] : [],
    error_code: state === 'rejected' ? 'callback_source' : null,
  })
  const state: CallbackFixture = {
    status: {
      config: { revision: 'initial', enabled: false, bind_address: '127.0.0.1', port: 33262 },
      token_saved: false,
      running: false,
      endpoint: null,
      error_code: null,
    },
    receipts: [
      {
        items: [receipt('pending', 'pending'), receipt('processed', 'processed'), receipt('rejected', 'rejected')],
        page: 1,
        pages: 1,
        total: 3,
      },
    ],
    calls: [],
    failures: {},
    held: [],
    pending: {},
    sequence: 0,
  }
  window.callbackFixture = state
  const reply = async <T>(operation: HeldOperation, result: T): Promise<T> => {
    const snapshot = clone(result)
    if (state.held.includes(operation))
      await new Promise<void>((resolve) => {
        state.pending[operation] ??= []
        state.pending[operation].push(resolve)
      })
    return snapshot
  }
  const fail = (operation: HeldOperation) => {
    const code = state.failures[operation]
    if (code) throw { code, message: 'Raw callback fixture error', retryable: false }
  }
  const publish = () => {
    state.status.running = state.status.config.enabled && state.status.token_saved
    state.status.endpoint = state.status.running
      ? `http://${state.status.config.bind_address}:${state.status.config.port}/api/v1/webhook/`
      : null
    state.status.error_code = null
  }
  Object.defineProperty(window, 'isTauri', { value: true })
  Object.defineProperty(window, '__TAURI_INTERNALS__', {
    value: {
      transformCallback: () => 1,
      invoke: async (name: string, payload: CommandPayload) => {
        if (name === 'server_selection') {
          const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
          const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
          return {
            target: 'local',
            endpoint: null,
            session: { target: 'local', endpoint: null, generation: 1, settings },
          }
        }
        if (name === 'plugin:event|listen') return 1
        if (name === 'plugin:event|unlisten') return
        const command = payload.command
        state.calls.push(clone(command))
        switch (command.type) {
          case 'get_settings':
            return { language, theme: language === 'en' ? 'light' : 'dark', path_mappings: [], hue: 260 }
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'downloader_connections':
            return { instances: [], default_id: null }
          case 'media_server_callbacks':
            fail('status')
            return reply('status', state.status)
          case 'media_server_callback_receipts':
            fail('receipts')
            return reply(
              'receipts',
              state.receipts[command.args.page - 1] ?? { items: [], page: command.args.page, pages: 0, total: 0 },
            )
          case 'save_media_server_callbacks': {
            fail('save')
            const { config, token } = command.args
            if (config.revision !== state.status.config.revision) throw { code: 'callback_changed' }
            if (config.enabled && !state.status.token_saved && !token) throw { code: 'callback_credential' }
            state.status.config = clone({ ...config, revision: `saved-${++state.sequence}` })
            if (token) state.status.token_saved = true
            publish()
            return reply('save', state.status)
          }
          case 'rotate_media_server_callback_token':
            fail('rotate')
            if (command.args.revision !== state.status.config.revision) throw { code: 'callback_changed' }
            state.status.config.revision = `rotated-${++state.sequence}`
            state.status.token_saved = true
            publish()
            return reply('rotate', { status: state.status, token: `PRIVATE_CALLBACK_TOKEN_${state.sequence}` })
          default:
            return []
        }
      },
    },
  })
}

async function open(page: Page, language: 'en' | 'zh-Hans') {
  const c = language === 'en' ? en : zhHans
  await page.addInitScript(initialize, language)
  await page.goto('/')
  await navigate(page, c.settingsConnections)
  const panel = page.getByRole('region', { name: c.callbacksTitle, exact: true })
  await expect(panel.getByRole('textbox', { name: c.callbacksAddress, exact: true })).toHaveValue('127.0.0.1')
  return panel
}
async function release(page: Page, operation: HeldOperation) {
  await page.evaluate((operation) => {
    const pending = window.callbackFixture.pending[operation]?.shift()
    if (!pending) throw new Error(`No held callback ${operation} response`)
    pending()
  }, operation)
}

for (const language of ['en', 'zh-Hans'] as const) {
  const c = language === 'en' ? en : zhHans
  test(`${language}: callbacks require explicit enablement and preserve saved tokens`, async ({ page }) => {
    const panel = await open(page, language)
    const enabled = panel.getByRole('checkbox', { name: c.callbacksEnabled, exact: true })
    const token = panel.getByLabel(c.callbacksToken, { exact: true })
    const save = panel.getByRole('button', { name: c.callbacksSave, exact: true })
    await expect(enabled).not.toBeChecked()
    await expect(panel.getByText(c.callbacksDisabled, { exact: true })).toBeVisible()
    await expect(panel.getByText(c.callbacksTokenMissing, { exact: true })).toBeVisible()
    await expect(panel.getByText(c.callbacksReachability, { exact: true })).toBeVisible()
    await expect(save).toBeDisabled()
    await expect(panel).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)')
    await expect(page.locator('html')).toHaveCSS('background-color', await resolvedToken(page, '--bg'))
    await expect(page.locator('html')).toHaveAttribute('data-theme', language === 'en' ? 'light' : 'dark')
    await token.fill('PRIVATE_PASTED_CALLBACK_TOKEN')
    await save.click()
    await expect(panel.getByRole('status')).toHaveText(c.callbacksSaved)
    await expect(enabled).not.toBeChecked()
    await expect(token).toHaveValue('')
    await expect(token).toHaveAttribute('placeholder', '••••••••')
    await expect(panel.getByText(c.callbacksTokenSaved, { exact: true })).toBeVisible()
    await enabled.check()
    await save.click()
    await expect(panel.getByText(c.callbacksRunning, { exact: true })).toBeVisible()
    await expect(panel.getByLabel(c.callbacksEndpoint, { exact: true })).toHaveValue(
      'http://127.0.0.1:33262/api/v1/webhook/',
    )
    const saves = await page.evaluate(() =>
      window.callbackFixture.calls.filter((call) => call.type === 'save_media_server_callbacks'),
    )
    expect(saves).toHaveLength(2)
    expect(saves[0].args).toMatchObject({ config: { enabled: false }, token: 'PRIVATE_PASTED_CALLBACK_TOKEN' })
    expect(saves[1].args).toMatchObject({ config: { enabled: true, revision: 'saved-1' }, token: null })
    expect(await page.evaluate(() => JSON.stringify({ ...localStorage, ...sessionStorage }))).not.toContain('PRIVATE_')
    expect(await panel.textContent()).not.toContain('PRIVATE_PASTED_CALLBACK_TOKEN')
    await page.setViewportSize({ width: 1440, height: 1240 })
    await panel.screenshot({ path: `test-results/ui/callbacks-${language}.png`, animations: 'disabled' })
    await enabled.uncheck()
    await save.click()
    await expect(panel.getByText(c.callbacksDisabled, { exact: true })).toBeVisible()
    await expect(panel.getByLabel(c.callbacksEndpoint, { exact: true })).toHaveCount(0)
  })

  test(`${language}: token rotation uses inline consent, blocks duplicates and reveals the returned token once`, async ({
    page,
  }) => {
    const panel = await open(page, language)
    const rotate = panel.getByRole('button', { name: c.callbacksRotate, exact: true })
    await rotate.click()
    await expect(panel.getByText(c.callbacksRotatePrompt, { exact: true })).toBeVisible()
    expect(
      await page.evaluate(() =>
        window.callbackFixture.calls.filter((call) => call.type === 'rotate_media_server_callback_token'),
      ),
    ).toHaveLength(0)
    await page.evaluate(() => {
      window.callbackFixture.held = ['rotate']
    })
    await panel.getByRole('button', { name: c.callbacksRotateConfirm, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.callbackFixture.pending.rotate?.length)).toBe(1)
    await expect(rotate).toBeDisabled()
    await expect(panel.getByRole('button', { name: c.callbacksRotateConfirm, exact: true })).toBeDisabled()
    await release(page, 'rotate')
    await expect(panel.getByRole('status')).toHaveText(c.callbacksRotated)
    await expect(panel.getByLabel(c.callbacksReturnedToken, { exact: true })).toHaveValue('PRIVATE_CALLBACK_TOKEN_1')
    await expect(panel.getByRole('checkbox', { name: c.callbacksEnabled, exact: true })).not.toBeChecked()
    await expect(panel.getByLabel(c.callbacksToken, { exact: true })).toHaveValue('')
    await panel.getByRole('button', { name: c.callbacksDismissToken, exact: true }).click()
    await expect(panel.getByLabel(c.callbacksReturnedToken, { exact: true })).toHaveCount(0)
    await panel.getByRole('button', { name: c.callbacksRefresh, exact: true }).click()
    await expect(panel.getByLabel(c.callbacksReturnedToken, { exact: true })).toHaveCount(0)
    await page.evaluate(() => {
      window.callbackFixture.held = []
    })
    await rotate.click()
    await panel.getByRole('button', { name: c.callbacksRotateConfirm, exact: true }).click()
    await expect(panel.getByLabel(c.callbacksReturnedToken, { exact: true })).toHaveValue('PRIVATE_CALLBACK_TOKEN_2')
    await navigate(page, c.overview)
    await navigate(page, c.settingsConnections)
    await expect(panel.getByText(c.callbacksTokenSaved, { exact: true })).toBeVisible()
    await expect(panel.getByLabel(c.callbacksReturnedToken, { exact: true })).toHaveCount(0)
    expect(await page.evaluate(() => JSON.stringify({ ...localStorage, ...sessionStorage }))).not.toContain(
      'PRIVATE_CALLBACK_TOKEN',
    )
  })

  test(`${language}: receipts distinguish acknowledgement from processing and expose normalized events`, async ({
    page,
  }) => {
    const panel = await open(page, language)
    const receipts = panel.getByRole('region', { name: c.callbacksReceipts, exact: true })
    await expect(receipts.getByText(c.callbacksAcknowledgement, { exact: true })).toBeVisible()
    await expect(receipts.locator('[data-receipt-id="pending"]')).toContainText(c.callbacksState_pending)
    await expect(receipts.locator('[data-receipt-id="processed"]')).toContainText(c.callbacksState_processed)
    await expect(receipts.locator('[data-receipt-id="rejected"]')).toContainText(c.callbacksErrorSource)
    await receipts.locator('[data-receipt-id="processed"] summary').click()
    await expect(receipts.getByText('library.add', { exact: true })).toBeVisible()
    await expect(
      receipts.getByText(c.callbacksEventItem.replace('{item}', 'Native Movie 电影'), { exact: true }),
    ).toBeVisible()
    await expect(
      receipts.getByText(c.callbacksEventIdentity.replace('{source}', 'themoviedb').replace('{id}', '42'), {
        exact: true,
      }),
    ).toBeVisible()
    expect(await receipts.textContent()).not.toContain('RAW_CALLBACK_DETAILS')
    await page.evaluate(() => {
      const state = window.callbackFixture
      const sample = state.receipts[0].items[1]
      state.receipts[0].items.push(...Array.from({ length: 17 }, (_, index) => ({ ...sample, id: `filler-${index}` })))
      state.receipts[0].total = 21
      state.receipts[0].pages = 2
      state.receipts[1] = {
        items: [{ ...sample, id: 'page-two', source: 'Archive 归档' }],
        page: 2,
        pages: 2,
        total: 21,
      }
    })
    await panel.getByRole('button', { name: c.callbacksRefresh, exact: true }).click()
    await receipts.getByRole('button', { name: c.callbacksNext, exact: true }).click()
    await expect(receipts.locator('[data-receipt-id="page-two"]')).toBeVisible()
    await expect(receipts.locator('[data-receipt-id="pending"]')).toHaveCount(0)
    await expect(receipts.getByRole('button', { name: c.callbacksNext, exact: true })).toBeDisabled()
    await receipts.getByRole('button', { name: c.callbacksPrevious, exact: true }).click()
    await expect(receipts.locator('[data-receipt-id="pending"]')).toBeVisible()
  })

  test(`${language}: listener and save failures remain actionable without erasing drafts`, async ({ page }) => {
    const panel = await open(page, language)
    await page.evaluate(() => {
      const state = window.callbackFixture
      state.status.config.enabled = true
      state.status.error_code = 'callback_credential'
    })
    await panel.getByRole('button', { name: c.callbacksRefresh, exact: true }).click()
    await expect(panel.getByText(c.callbacksPaused, { exact: true })).toBeVisible()
    await expect(panel.getByRole('alert')).toHaveText(c.callbacksErrorCredential)
    const address = panel.getByRole('textbox', { name: c.callbacksAddress, exact: true })
    const token = panel.getByLabel(c.callbacksToken, { exact: true })
    await address.fill('192.168.10.9')
    await token.fill('PRIVATE_CALLBACK_DRAFT_TOKEN')
    await page.evaluate(() => {
      window.callbackFixture.failures.save = 'callback_bind'
    })
    await panel.getByRole('button', { name: c.callbacksSave, exact: true }).click()
    await expect(panel.getByRole('alert').filter({ hasText: c.callbacksErrorBind })).toBeVisible()
    await expect(address).toHaveValue('192.168.10.9')
    await expect(token).toHaveValue('PRIVATE_CALLBACK_DRAFT_TOKEN')
    await expect(panel.getByRole('button', { name: c.callbacksRotate, exact: true })).toBeDisabled()
    await page.evaluate(() => {
      window.callbackFixture.failures.save = 'callback_validation'
    })
    await panel.getByRole('button', { name: c.callbacksSave, exact: true }).click()
    await expect(panel.getByRole('alert').filter({ hasText: c.callbacksErrorValidation })).toBeVisible()
    expect(await page.evaluate(() => window.callbackFixture.status.config.bind_address)).toBe('127.0.0.1')
    expect(await panel.textContent()).not.toContain('Raw callback fixture error')
  })

  test(`${language}: refresh and revision conflicts preserve dirty fields until explicit discard`, async ({ page }) => {
    const panel = await open(page, language)
    const address = panel.getByRole('textbox', { name: c.callbacksAddress, exact: true })
    const token = panel.getByLabel(c.callbacksToken, { exact: true })
    await address.fill('192.168.10.5')
    await token.fill('PRIVATE_CONFLICT_TOKEN')
    await page.evaluate(() => {
      window.callbackFixture.status.config = {
        revision: 'external',
        enabled: false,
        bind_address: '127.0.0.2',
        port: 34000,
      }
    })
    await panel.getByRole('button', { name: c.callbacksRefresh, exact: true }).click()
    await expect(panel.getByText(c.callbacksStale, { exact: true })).toBeVisible()
    await expect(address).toHaveValue('192.168.10.5')
    await expect(token).toHaveValue('PRIVATE_CONFLICT_TOKEN')
    await panel.getByRole('button', { name: c.callbacksSave, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.callbacksErrorChanged)
    await expect(address).toHaveValue('192.168.10.5')
    await panel.getByRole('button', { name: c.callbacksReload, exact: true }).click()
    await expect(panel.getByText(c.callbacksDiscardPrompt, { exact: true })).toBeVisible()
    await panel.getByRole('button', { name: c.cancel, exact: true }).click()
    await expect(token).toHaveValue('PRIVATE_CONFLICT_TOKEN')
    await panel.getByRole('button', { name: c.callbacksReload, exact: true }).click()
    await panel.getByRole('button', { name: c.callbacksDiscard, exact: true }).click()
    await expect(address).toHaveValue('127.0.0.2')
    await expect(token).toHaveValue('')
    await expect(panel.getByRole('spinbutton', { name: c.callbacksPort, exact: true })).toHaveValue('34000')
    await expect(panel.getByText(c.callbacksStale, { exact: true })).toHaveCount(0)
  })

  test(`${language}: stale status replies cannot replace a successful save`, async ({ page }) => {
    const panel = await open(page, language)
    await page.evaluate(() => {
      window.callbackFixture.held = ['status']
    })
    await panel.getByRole('button', { name: c.callbacksRefresh, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.callbackFixture.pending.status?.length)).toBe(1)
    const address = panel.getByRole('textbox', { name: c.callbacksAddress, exact: true })
    await address.fill('192.168.10.7')
    await panel.getByRole('button', { name: c.callbacksSave, exact: true }).click()
    await expect(panel.getByRole('status')).toHaveText(c.callbacksSaved)
    await release(page, 'status')
    await expect(address).toHaveValue('192.168.10.7')
    await expect(panel.getByRole('button', { name: c.callbacksSave, exact: true })).toBeDisabled()
    expect(await page.evaluate(() => window.callbackFixture.status.config.revision)).toBe('saved-1')
  })

  test(`${language}: automatic polling updates receipt outcomes and saved status while preserving drafts`, async ({
    page,
  }) => {
    await page.clock.install()
    const panel = await open(page, language)
    const address = panel.getByRole('textbox', { name: c.callbacksAddress, exact: true })
    await address.fill('192.168.10.8')
    await page.evaluate(() => {
      const state = window.callbackFixture
      state.status = {
        config: { revision: 'external-poll', enabled: true, bind_address: '127.0.0.1', port: 33262 },
        token_saved: true,
        running: true,
        endpoint: 'http://127.0.0.1:33262/api/v1/webhook/',
        error_code: null,
      }
      state.receipts[0].items[0] = {
        ...state.receipts[0].items[0],
        state: 'processed',
        finished_at: '2026-10-29T08:00:02Z',
        events: state.receipts[0].items[1].events,
      }
    })
    await page.clock.runFor(5100)
    await expect(panel.getByText(c.callbacksRunning, { exact: true })).toBeVisible()
    await expect(panel.locator('[data-receipt-id="pending"]')).toContainText(c.callbacksState_processed)
    await expect(address).toHaveValue('192.168.10.8')
    await expect(panel.getByRole('checkbox', { name: c.callbacksEnabled, exact: true })).not.toBeChecked()
    await expect(panel.getByText(c.callbacksStale, { exact: true })).toBeVisible()
  })

  test(`${language}: late token and receipt replies cannot leak into a remounted panel`, async ({ page }) => {
    const panel = await open(page, language)
    await page.evaluate(() => {
      window.callbackFixture.held = ['rotate', 'receipts']
    })
    await panel.getByRole('button', { name: c.callbacksRefresh, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.callbackFixture.pending.receipts?.length)).toBe(1)
    await panel.getByRole('button', { name: c.callbacksRotate, exact: true }).click()
    await panel.getByRole('button', { name: c.callbacksRotateConfirm, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.callbackFixture.pending.rotate?.length)).toBe(1)
    await navigate(page, c.overview)
    await page.evaluate(() => {
      const state = window.callbackFixture
      state.held = []
      state.receipts[0].items = [{ ...state.receipts[0].items[1], id: 'new-receipt', source: 'New server' }]
      state.receipts[0].total = 1
    })
    await navigate(page, c.settingsConnections)
    await expect(panel.getByText(c.callbacksTokenSaved, { exact: true })).toBeVisible()
    await expect(panel.locator('[data-receipt-id="new-receipt"]')).toBeVisible()
    await release(page, 'rotate')
    await release(page, 'receipts')
    await expect(panel.getByLabel(c.callbacksReturnedToken, { exact: true })).toHaveCount(0)
    await expect(panel.locator('[data-receipt-id="pending"]')).toHaveCount(0)
    await expect(panel.locator('[data-receipt-id="new-receipt"]')).toBeVisible()
  })
}
