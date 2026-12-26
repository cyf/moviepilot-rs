import { randomBytes } from 'node:crypto'
import { setTimeout as delay } from 'node:timers/promises'
import { chromium } from '@playwright/test'

export async function connectToCef(port, checkProcess) {
  const endpoint = `http://127.0.0.1:${port}`
  const deadline = Date.now() + 30000
  let lastError
  while (Date.now() < deadline) {
    checkProcess()
    try {
      // Attaching while CEF creates its first renderer can leave Playwright without a page.
      const response = await fetch(`${endpoint}/json/list`, { signal: AbortSignal.timeout(1000) })
      const targets = await response.json()
      if (targets.some((target) => target.type === 'page' && target.url && target.url !== 'about:blank')) {
        const browser = await chromium.connectOverCDP(endpoint, { timeout: 5000 })
        const page = browser.contexts().flatMap((context) => context.pages())[0]
        if (page) return { browser, page }
        await browser.close()
      }
    } catch (error) {
      lastError = error
    }
    await delay(250)
  }
  throw new Error('CEF did not expose the desktop page within 30 seconds', { cause: lastError })
}

export async function selectLocalServer(page) {
  const chooser = page.locator('.startup')
  await chooser.getByRole('radio', { name: /^(Local|本地)$/ }).check()
  await chooser
    .getByRole('button', { name: /^(Connect to server|连接到服务端|连接服务器|连接到服务器|连接服务端)$/ })
    .click()
  const setup = chooser.getByRole('button', { name: /^(Create super administrator|创建超级管理员)$/ })
  const app = page.locator('.app-shell')
  const alert = chooser.getByRole('alert')
  await setup.or(app).or(alert).first().waitFor()
  if (await setup.isVisible()) {
    const password = randomBytes(32).toString('base64url')
    await chooser
      .getByRole('textbox', { name: /^(Super administrator username|超级管理员用户名)$/ })
      .fill('fixture-owner')
    await chooser.getByLabel(/^(Password|密码)/).fill(password)
    await chooser.getByLabel(/^(Confirm password|确认密码)/).fill(password)
    await setup.click()
  }
}
