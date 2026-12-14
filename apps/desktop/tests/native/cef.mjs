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
