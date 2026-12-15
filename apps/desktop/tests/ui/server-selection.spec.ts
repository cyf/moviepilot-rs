import { expect, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type { FixtureSettings } from './fixtures'
import { navigate } from './navigate'

type Target = 'local' | 'remote'
type Session = { target: Target; generation: number; endpoint: string | null; settings: FixtureSettings }
type Call = {
  target?: Target
  endpoint?: string
  token?: string
  generation?: number
  command?: { type: string }
  handler?: number
}
const endpoint = 'http://192.0.2.10:33261'

declare global {
  interface Window {
    serverFixture: {
      attempts: Target[]
      rejectRemote: boolean
      recoveryPending: boolean
      libraryCount: number
      emit: (generation: number) => void
    }
  }
}

function install({
  language,
  theme,
  endpoint,
}: {
  language: 'en' | 'zh-Hans'
  theme: 'light' | 'dark'
  endpoint: string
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
  window.serverFixture = {
    attempts: [],
    rejectRemote: !session,
    recoveryPending: false,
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
  Object.defineProperty(window, '__TAURI_INTERNALS__', {
    value: {
      transformCallback: (fn: (event: unknown) => void) => {
        callbacks.set(++callbackId, fn)
        return callbackId
      },
      invoke: async (name: string, payload: Call = {}) => {
        switch (name) {
          case 'server_selection':
            return { target: session?.target ?? 'remote', endpoint, session }
          case 'select_server': {
            const target = payload.target ?? 'local'
            window.serverFixture.attempts.push(target)
            if (target === 'remote' && window.serverFixture.rejectRemote) {
              throw { code: 'remote_version', message: 'Wrong version' }
            }
            if (target === 'local' && window.serverFixture.recoveryPending) {
              throw { code: 'restore_pending', message: 'Database recovery is incomplete.' }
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
            listeners.add(payload.handler ?? 0)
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
