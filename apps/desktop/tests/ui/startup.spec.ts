import { expect, test } from '@playwright/test'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`startup shows progress and recovers after a retry in ${language}`, async ({ page }) => {
    const english = language === 'en'
    const theme = english ? 'light' : 'dark'
    await page.addInitScript(
      ({ language, theme }) => {
        localStorage.setItem('moviepilot.appearance.v1', JSON.stringify({ language, theme }))
        let attempts = 0
        Object.defineProperty(window, 'isTauri', { value: true })
        Object.defineProperty(window, '__TAURI_INTERNALS__', {
          value: {
            transformCallback: () => 1,
            invoke: async (operation: string, payload?: { command?: { type: string } }) => {
              if (operation === 'server_selection') {
                const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
                const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
                return {
                  target: 'local',
                  endpoint: null,
                  session: { target: 'local', endpoint: null, generation: 1, settings },
                }
              }
              if (operation === 'plugin:event|listen') return 1
              switch (payload?.command?.type) {
                case 'get_settings':
                  if (++attempts === 1) {
                    await new Promise((resolve) => window.addEventListener('fail-startup', resolve, { once: true }))
                    throw { code: 'fixture_startup', message: 'mpc daemon status', retryable: true }
                  }
                  return { language, theme }
                case 'dashboard':
                  return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
                case 'secret_status':
                  return {}
                default:
                  return []
              }
            },
          },
        })
      },
      { language, theme },
    )

    await page.goto('/')
    await expect(page.getByRole('progressbar')).toHaveAccessibleName(english ? 'Loading…' : '加载中…')
    await expect(page.locator('html')).toHaveAttribute('data-theme', theme)
    await expect(page.locator('.app-shell')).toHaveCount(0)
    await page.screenshot({
      path: `test-results/ui/startup-connecting-${language}-${theme}.png`,
      animations: 'disabled',
    })

    await page.evaluate(() => window.dispatchEvent(new Event('fail-startup')))
    await expect(page.getByRole('alert')).toContainText('mpc daemon status')
    await expect(page.getByRole('button', { name: english ? 'Quit desktop' : '退出桌面客户端' })).toBeVisible()
    await page.screenshot({ path: `test-results/ui/startup-failed-${language}-${theme}.png`, animations: 'disabled' })
    await page.getByRole('button', { name: english ? 'Try again' : '重试' }).click()
    await expect(page.locator('.app-shell')).toBeVisible()
    await expect(page.getByRole('heading', { name: 'MoviePilot Desktop', exact: true })).toHaveCount(0)
  })
}
