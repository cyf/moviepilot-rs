import { expect, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type { FixtureSettings } from './fixtures'
import { fixturePassword } from './fixtures'
import { navigate } from './navigate'

type Target = 'local' | 'remote'
type Session = { target: Target; generation: number; endpoint: string | null; settings: FixtureSettings }
type Call = {
  value?: boolean
  target?: Target
  endpoint?: string
  token?: string
  generation?: number
  command?: { type: string }
  handler?: number
  event?: string
  request?: { type: string; username?: string; role?: string; enabled?: boolean; access?: unknown }
}
const endpoint = 'http://192.0.2.10:3032'

declare global {
  interface Window {
    serverFixture: {
      localAvailable: boolean
      windowCalls: string[]
      attempts: Target[]
      rejectRemote: boolean
      recoveryPending: boolean
      setupRequired: boolean
      initializedUsername: string | null
      libraryCount: number
      emit: (generation: number) => void
    }
  }
}

function install({
  language,
  theme,
  endpoint,
  rememberedEndpoint = true,
  localAvailable = true,
}: {
  language: 'en' | 'zh-Hans'
  theme: 'light' | 'dark'
  endpoint: string
  rememberedEndpoint?: boolean
  localAvailable?: boolean
}) {
  localStorage.setItem('moviepilot.appearance.v1', JSON.stringify({ language, theme, hue: 185 }))
  Object.defineProperty(window, 'isTauri', { value: true })
  const remembered = sessionStorage.getItem('fixture-target') as Target | null
  const settings = (target: Target): FixtureSettings => ({
    language,
    theme,
    path_mappings: [],
    download_directory: `/${target}`,
  })
  let session: Session | null = remembered
    ? {
        generation: Number(sessionStorage.getItem('fixture-generation')),
        endpoint: remembered === 'remote' ? endpoint : null,
        target: remembered,
        settings: settings(remembered),
      }
    : null
  let callbackId = 0
  const callbacks = new Map<number, (event: unknown) => void>()
  const listeners = new Set<number>()
  const accounts = [{ id: 'owner', username: 'owner', role: 'super_admin', enabled: true }]
  let tokens: Array<{ id: string; expires_at: string; access: unknown }> = []
  window.serverFixture = {
    localAvailable,
    windowCalls: [],
    attempts: [],
    rejectRemote: !session,
    recoveryPending: false,
    setupRequired: false,
    initializedUsername: null,
    libraryCount: session?.target === 'remote' ? 25 : 15,
    emit: (generation) => {
      for (const id of listeners) {
        callbacks.get(id)?.({
          event: 'engine-event',
          id,
          payload: { generation, topic: 'refresh', message: 'Fixture event' },
        })
      }
    },
  }
  let maximized = false
  let fullscreen = false
  Object.defineProperty(window, '__TAURI_EVENT_PLUGIN_INTERNALS__', {
    value: { unregisterListener: (_event: string, id: number) => listeners.delete(id) },
  })
  Object.defineProperty(window, '__TAURI_INTERNALS__', {
    value: {
      metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
      transformCallback: (fn: (event: unknown) => void) => {
        callbacks.set(++callbackId, fn)
        return callbackId
      },
      invoke: async (name: string, payload: Call & { username?: string } = {}) => {
        if (name.startsWith('plugin:window|')) {
          window.serverFixture.windowCalls.push(name)
          if (name === 'plugin:window|is_maximized') return maximized
          if (name === 'plugin:window|is_fullscreen') return fullscreen
          if (name === 'plugin:window|set_fullscreen') fullscreen = payload.value === true
          if (name === 'plugin:window|toggle_maximize') maximized = !maximized
          return
        }
        switch (name) {
          case 'server_selection':
            return {
              local_available: window.serverFixture.localAvailable,
              target: session?.target ?? (localAvailable ? 'remote' : 'local'),
              endpoint: rememberedEndpoint ? endpoint : null,
              session,
            }
          case 'initialize_local':
            window.serverFixture.initializedUsername = payload.username ?? null
            window.serverFixture.setupRequired = false
            return
          case 'active_account':
            return null
          case 'manage_accounts':
            switch (payload.request?.type) {
              case 'list':
                return accounts.map((account) => ({ ...account }))
              case 'create': {
                const account = {
                  id: 'guest',
                  username: payload.request.username ?? '',
                  role: payload.request.role ?? 'viewer',
                  enabled: true,
                }
                accounts.push(account)
                return account
              }
              case 'tokens':
                return tokens
              case 'issue_token':
                tokens = [{ id: 'test-token', expires_at: '2030-01-01T00:00:00Z', access: payload.request.access }]
                return { token: 'mp_fixture_scoped_token' }
              case 'revoke_token':
                tokens = []
                return null
            }
            return undefined
          case 'select_server': {
            const target = payload.target ?? 'local'
            window.serverFixture.attempts.push(target)
            if (target === 'remote' && window.serverFixture.rejectRemote) {
              throw { code: 'remote_version', message: 'Wrong version' }
            }
            if (target === 'local' && window.serverFixture.recoveryPending) {
              throw { code: 'restore_pending', message: 'Database recovery is incomplete.' }
            }
            if (target === 'local' && window.serverFixture.setupRequired) {
              throw { code: 'setup_required', message: 'Create the first administrator.' }
            }
            window.serverFixture.libraryCount = target === 'remote' ? 25 : 15
            session = {
              target,
              generation: (session?.generation ?? 0) + 1,
              endpoint: target === 'remote' ? endpoint : null,
              settings: settings(target),
            }
            sessionStorage.setItem('fixture-target', target)
            sessionStorage.setItem('fixture-generation', String(session.generation))
            return session
          }
          case 'plugin:event|listen':
            if (payload.event === 'engine-event') listeners.add(payload.handler ?? 0)
            return payload.handler
          case 'execute':
            if (!session || payload.generation !== session.generation) throw Error('Invalid session')
            switch (payload.command?.type) {
              case 'get_settings':
                return session.settings
              case 'dashboard':
                return {
                  library_items: window.serverFixture.libraryCount,
                  subscriptions: 0,
                  active_jobs: 0,
                  recent_jobs: [],
                }
              case 'secret_status':
                return {}
              case 'downloader_connections':
                return { instances: [], default_id: null }
              case 'media_server_connections':
              case 'notifications':
              case 'sites':
              case 'library':
              case 'jobs':
                return []
              default:
                return undefined
            }
          default:
            return undefined
        }
      },
    },
  })
}

for (const [language, theme] of [
  ['en', 'light'],
  ['zh-Hans', 'dark'],
] as const) {
  test(`login titlebar stays usable while scrolling in ${language}`, async ({ page }) => {
    const t = language === 'en' ? en : zhHans
    await page.setViewportSize({ width: 360, height: 420 })
    await page.addInitScript(install, { language, theme, endpoint })
    await page.goto('/')
    const bar = page.locator('.startup-titlebar')
    const controls = bar.getByRole('group', { name: t.windowControls })
    await expect(controls).toBeVisible()
    await page.getByRole('button', { name: t.remoteConnectionConnect }).scrollIntoViewIfNeeded()
    await expect(controls).toBeInViewport({ ratio: 1 })
    const bounds = await controls.boundingBox()
    expect(bounds?.y).toBe(0)
    expect((bounds?.x ?? 0) + (bounds?.width ?? 0)).toBeCloseTo(360, 0)
    await page.keyboard.press('F11')
    await expect(page.locator('.window-edges')).toHaveCount(0)
    await page.keyboard.press('F11')
    await expect(page.locator('.window-edges')).toHaveCount(1)
    await bar.dispatchEvent('mousedown', { button: 0, detail: 1 })
    await bar.dispatchEvent('mousedown', { button: 0, detail: 2 })
    await controls.getByRole('button', { name: t.restoreWindow }).click()
    await controls.getByRole('button', { name: t.maximizeWindow }).click()
    await controls.getByRole('button', { name: t.minimizeWindow }).click()
    const close = controls.getByRole('button', { name: t.closeWindow })
    await expect(close).toHaveAttribute('title', t.startupQuit)
    await close.click()
    expect(
      await page.evaluate(() => window.serverFixture.windowCalls.filter((call) => !call.includes('|is_'))),
    ).toEqual([
      'plugin:window|set_fullscreen',
      'plugin:window|set_fullscreen',
      'plugin:window|start_dragging',
      'plugin:window|toggle_maximize',
      'plugin:window|toggle_maximize',
      'plugin:window|toggle_maximize',
      'plugin:window|minimize',
      'plugin:window|close',
    ])
    expect(await page.evaluate(() => window.serverFixture.attempts)).toEqual([])
  })

  test(`client without a daemon goes straight to remote sign-in in ${language}`, async ({ page }) => {
    const t = language === 'en' ? en : zhHans
    await page.addInitScript(install, { language, theme, endpoint, localAvailable: false })
    await page.goto('/')
    const card = page.locator('.startup-card')
    await expect(card.getByRole('heading', { name: t.startupRemoteSignIn })).toBeVisible()
    await expect(card.getByRole('radio')).toHaveCount(0)
    await expect(card.getByText(t.chooseServer, { exact: true })).toHaveCount(0)
    await expect(card.getByLabel(t.remoteConnectionEndpoint)).toHaveValue(endpoint)
    await expect(card.getByText(t.remoteSavedSession)).toBeVisible()
    for (const width of [1280, 360]) {
      await page.setViewportSize({ width, height: 780 })
      await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)
      await page.screenshot({
        path: `test-results/ui/client-login-${language}-${theme}-${width}.png`,
        animations: 'disabled',
      })
    }
    await page.setViewportSize({ width: 1280, height: 780 })
    await page.evaluate(() => {
      window.serverFixture.rejectRemote = false
    })
    await card.getByRole('button', { name: t.remoteConnectionConnect }).click()
    const switcher = page.getByRole('button', { name: new RegExp(t.switchServer) })
    await expect(switcher).toContainText(t.serverRemote)
    await expect(page.locator('.window-controls')).toHaveCount(1)
    await expect(page.locator('.startup-titlebar')).toHaveCount(0)
    expect(await page.evaluate(() => window.serverFixture.attempts)).toEqual(['remote'])
    await switcher.click()
    const dialog = page.getByRole('dialog', { name: t.switchServer })
    await expect(dialog.getByLabel(t.remoteConnectionEndpoint)).toHaveValue(endpoint)
    await expect(dialog.getByRole('radio')).toHaveCount(0)
    await dialog.getByRole('button', { name: t.cancel }).click()
    await page.evaluate(() => {
      window.serverFixture.localAvailable = true
    })
    await switcher.click()
    await expect(dialog.getByRole('radio', { name: t.serverLocal, exact: true })).toBeVisible()
    await expect(dialog.getByRole('radio', { name: t.serverRemote, exact: true })).toBeChecked()
  })

  test(`remote login supports keyboard entry and password visibility in ${language}`, async ({ page }) => {
    const t = language === 'en' ? en : zhHans
    const passwordValue = fixturePassword()
    await page.addInitScript(install, { language, theme, endpoint, rememberedEndpoint: false })
    await page.goto('/')
    const card = page.locator('.startup-card')
    const remote = card.getByRole('radio', { name: t.serverRemote, exact: true })
    const local = card.getByRole('radio', { name: t.serverLocal, exact: true })
    await expect(remote).toBeChecked()
    await remote.focus()
    await page.keyboard.press('ArrowUp')
    await expect(local).toBeChecked()
    await expect(card.getByRole('heading', { name: t.startupLocalConnect })).toBeVisible()
    await page.keyboard.press('ArrowDown')
    await expect(remote).toBeChecked()
    const address = card.getByLabel(t.remoteConnectionEndpoint)
    const username = card.getByLabel(t.remoteAccountUsername)
    const password = card.getByLabel(new RegExp(`^${t.initialAdminPassword}`))
    for (const input of [address, username, password]) {
      await expect(input).toHaveAttribute('required', '')
    }
    await page.screenshot({ path: `test-results/ui/remote-login-${language}-${theme}.png`, animations: 'disabled' })
    await page.setViewportSize({ width: 360, height: 780 })
    await address.fill(endpoint)
    await username.fill('owner')
    await password.fill(passwordValue)
    await card.getByRole('button', { name: t.startupShowPassword }).click()
    await expect(password).toHaveAttribute('type', 'text')
    await expect(password).toHaveValue(passwordValue)
    await card.getByRole('button', { name: t.startupHidePassword }).click()
    await expect(password).toHaveAttribute('type', 'password')
    await expect
      .poll(() =>
        card.evaluate((element) => {
          const bounds = element.getBoundingClientRect()
          return (
            document.documentElement.scrollWidth <= window.innerWidth &&
            [...element.querySelectorAll('.fui-Input, .startup-actions button')].every((control) => {
              const rect = control.getBoundingClientRect()
              return rect.left >= bounds.left && rect.right <= bounds.right
            })
          )
        }),
      )
      .toBe(true)
    await page.screenshot({
      path: `test-results/ui/remote-login-narrow-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await page.evaluate(() => {
      window.serverFixture.rejectRemote = false
    })
    await password.press('Enter')
    await expect(page.locator('.app-shell')).toBeVisible()
  })

  test(`local owner manages accounts and revokes a scoped token in ${language}`, async ({ page }) => {
    const t = language === 'en' ? en : zhHans
    const passwordValue = fixturePassword()
    await page.addInitScript(install, { language, theme, endpoint })
    await page.goto('/')
    await page.getByRole('radio', { name: t.serverLocal, exact: true }).check()
    await page.getByRole('button', { name: t.remoteConnectionConnect, exact: true }).click()
    await navigate(page, t.settingsConnections)
    const panel = page.getByRole('region', { name: t.accountManagement, exact: true })
    await panel.getByRole('button', { name: t.accountManagement, exact: true }).click()
    await panel.getByRole('textbox', { name: t.remoteAccountUsername, exact: true }).fill('Guest')
    await panel.getByLabel(new RegExp(`^${t.initialAdminPassword}`)).fill(passwordValue)
    await panel.getByRole('button', { name: t.accountCreate, exact: true }).click()
    await expect(panel.getByText('Guest', { exact: true }).first()).toBeVisible()
    await panel.getByRole('combobox', { name: t.tokenAccount }).selectOption('guest')
    await panel.getByRole('textbox', { name: t.tokenOperations }).fill('dashboard')
    await panel.getByRole('button', { name: t.tokenIssue }).click()
    await expect(panel.getByLabel(t.mcpNewToken)).toHaveValue('mp_fixture_scoped_token')
    await panel.getByRole('button', { name: t.tokenRevoke }).click()
    await expect(panel.getByLabel(t.mcpNewToken)).toHaveCount(0)
    await expect(panel.getByRole('button', { name: t.tokenRevoke })).toHaveCount(0)
    await panel.screenshot({
      path: `test-results/ui/accounts-${language}-${theme}.png`,
      animations: 'disabled',
      style: '.fluent-topbar { visibility: hidden }',
    })
  })

  test(`local desktop creates the first administrator in ${language}`, async ({ page }) => {
    const t = language === 'en' ? en : zhHans
    const passwordValue = fixturePassword()
    const differentPassword = fixturePassword()
    await page.setViewportSize({ width: 360, height: 780 })
    await page.addInitScript(install, { language, theme, endpoint })
    await page.goto('/')
    await page.evaluate(() => {
      window.serverFixture.setupRequired = true
    })
    const card = page.locator('.startup-card')
    await card.getByRole('radio', { name: t.serverLocal, exact: true }).check()
    await card.getByRole('button', { name: t.remoteConnectionConnect, exact: true }).click()
    const username = card.getByRole('textbox', { name: t.initialAdminUsername, exact: true })
    await expect(username).toBeVisible()
    await page.screenshot({ path: `test-results/ui/initial-administrator-${language}-${theme}.png` })
    await username.fill('owner')
    await card.getByLabel(new RegExp(`^${t.initialAdminPassword}`)).fill(passwordValue)
    const confirmation = card.getByLabel(t.initialAdminConfirmPassword)
    await confirmation.fill(differentPassword)
    const create = card.getByRole('button', { name: t.createInitialAdmin, exact: true })
    await create.click()
    await expect(card.getByRole('alert')).toHaveText(t.initialPasswordMismatch)
    expect(await page.evaluate(() => window.serverFixture.initializedUsername)).toBeNull()
    await confirmation.fill(passwordValue)
    await create.click()
    await expect(page.locator('.app-shell')).toBeVisible()
    expect(await page.evaluate(() => window.serverFixture.initializedUsername)).toBe('owner')
  })

  test(`startup recovery alert and actions fit the card in ${language}`, async ({ page }) => {
    const t = language === 'en' ? en : zhHans
    await page.setViewportSize({ width: 360, height: 780 })
    await page.addInitScript(install, { language, theme, endpoint })
    await page.goto('/')
    const card = page.locator('.startup-card')
    await page.evaluate(() => {
      window.serverFixture.recoveryPending = true
    })
    await card.getByRole('radio', { name: t.serverLocal, exact: true }).check()
    await card.getByRole('button', { name: t.remoteConnectionConnect, exact: true }).click()
    const alert = card.getByRole('alert')
    await expect(alert).toHaveText(t.errorRestorePending)
    for (const width of [360, 806]) {
      await page.setViewportSize({ width, height: 780 })
      await expect
        .poll(() =>
          card.evaluate((card) => {
            const bounds = card.getBoundingClientRect()
            return (
              document.documentElement.scrollWidth <= window.innerWidth &&
              bounds.left >= 0 &&
              bounds.right <= window.innerWidth &&
              [...card.querySelectorAll('[role="alert"], .startup-actions button')].every((element) => {
                const rect = element.getBoundingClientRect()
                return rect.left >= bounds.left && rect.right <= bounds.right
              })
            )
          }),
        )
        .toBe(true)
      await page.screenshot({
        path: `test-results/ui/server-recovery-${language}-${theme}-${width}.png`,
        animations: 'disabled',
      })
    }
  })

  test(`server selection, switching and narrow navigation in ${language}`, async ({ page }) => {
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    const t = language === 'en' ? en : zhHans
    await page.addInitScript(install, { language, theme, endpoint })
    await page.goto('/')
    const startup = page.locator('.startup')
    await expect(startup.getByRole('radio', { name: t.serverRemote, exact: true })).toBeChecked()
    await expect(startup.getByLabel(t.remoteConnectionEndpoint)).toHaveValue(endpoint)
    await expect(page.locator('.app-shell')).toHaveCount(0)
    expect(await page.evaluate(() => window.serverFixture.attempts)).toEqual([])
    await startup.screenshot({ path: `test-results/ui/server-selection-${language}-${theme}.png` })
    await startup.getByRole('button', { name: t.remoteConnectionConnect }).click()
    await expect(startup.getByRole('alert')).toHaveText(t.errorRemoteVersion)
    expect(await page.evaluate(() => window.serverFixture.attempts)).toEqual(['remote'])
    await startup.getByRole('radio', { name: t.serverLocal, exact: true }).check()
    await startup.getByRole('button', { name: t.remoteConnectionConnect }).click()
    const button = page.getByRole('button', { name: new RegExp(t.switchServer) })
    await expect(button).toContainText(t.serverLocal)
    await expect(page.locator('.main-shell')).toContainText('15')
    await navigate(page, t.settingsAppearance)
    await button.click()
    const dialog = page.getByRole('dialog', { name: t.switchServer })
    await dialog.getByRole('radio', { name: t.serverRemote, exact: true }).check()
    await dialog.getByRole('button', { name: t.remoteConnectionConnect }).click()
    await expect(dialog.getByRole('alert')).toHaveText(t.errorRemoteVersion)
    await dialog.getByRole('button', { name: t.cancel }).click()
    await expect(page.getByRole('heading', { name: t.settingsAppearance, exact: true })).toBeVisible()
    await expect(button).toContainText(t.serverLocal)
    await button.click()
    await dialog.getByRole('radio', { name: t.serverRemote, exact: true }).check()
    await page.evaluate(() => {
      window.serverFixture.rejectRemote = false
    })
    await dialog.getByRole('button', { name: t.remoteConnectionConnect }).click()
    await expect(button).toContainText(t.serverRemote)
    await expect(page.locator('.main-shell')).toContainText('25')
    await expect(page.locator('.main-shell')).not.toContainText('15')
    await page.evaluate(() => {
      window.serverFixture.libraryCount = 35
      window.serverFixture.emit(1)
    })
    await expect(page.locator('.main-shell')).toContainText('25')
    await page.evaluate(() => window.serverFixture.emit(2))
    await expect(page.locator('.main-shell')).toContainText('35')
    await page.setViewportSize({ width: 740, height: 850 })
    await page.getByRole('button', { name: t.openNavigation, exact: true }).click()
    await expect(button).toBeVisible()
    await page.screenshot({ path: `test-results/ui/switch-server-${language}-${theme}.png`, animations: 'disabled' })
    await button.click()
    await dialog.screenshot({
      path: `test-results/ui/server-switch-dialog-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await dialog.getByRole('radio', { name: t.serverLocal, exact: true }).check()
    await dialog.getByRole('button', { name: t.remoteConnectionConnect }).click()
    await expect(page.locator('.main-shell')).toContainText('15')
    await expect(page.locator('.main-shell')).not.toContainText('25')
    expect(errors).toEqual([])
  })
}
