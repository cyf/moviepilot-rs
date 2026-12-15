import assert from 'node:assert/strict'
import { navigate } from './navigate.mjs'

// The temporary desktop profile shares the real OS vault. This fixture saves
// only disabled, credential-free configuration; successful sync uses Rust vaults.
export async function smokeCookieCloud(page) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const originalSettings = await execute({ type: 'get_settings' })
  const original = await execute({ type: 'cookiecloud' })
  assert.equal(original.config.enabled, false)
  assert.equal(original.credentials_saved, false)
  assert.equal(original.config.interval_minutes, 20)
  assert.equal(original.last_result, null)
  const sites = await execute({ type: 'sites' })
  const tracker = sites.find((site) => site.config.kind !== 'mtorrent')
  assert(tracker, 'A native cookie-based tracker fixture is required')
  try {
    await execute({
      type: 'save_settings',
      args: { settings: { ...originalSettings, language: 'en', theme: 'light' } },
    })
    await page.reload()
    await navigate(page, 'Sites')
    const panel = page.getByRole('region', { name: 'CookieCloud', exact: true })
    const save = panel.getByRole('button', { name: 'Save CookieCloud settings', exact: true })
    await panel
      .getByRole('textbox', { name: 'CookieCloud server URL', exact: true })
      .fill('https://cloud.example.invalid/prefix')
    await panel.getByRole('checkbox', { name: tracker.config.name, exact: true }).check()
    await panel.getByRole('textbox', { name: 'Excluded domains', exact: true }).fill('excluded.example.com')
    await panel.getByRole('spinbutton', { name: 'Synchronization interval (minutes)', exact: true }).fill('30')
    await save.click()
    await panel.getByRole('status').filter({ hasText: 'CookieCloud settings saved.' }).waitFor()
    const saved = await execute({ type: 'cookiecloud' })
    assert.equal(saved.credentials_saved, false)
    assert.equal(saved.config.enabled, false)
    assert.deepEqual(saved.config.site_ids, [tracker.config.id])
    assert.deepEqual(saved.config.excluded_domains, ['excluded.example.com'])
    assert.equal(saved.config.interval_minutes, 30)
    assert.equal(await panel.getByLabel('CookieCloud user key', { exact: true }).inputValue(), '')
    assert.equal(await panel.getByLabel('CookieCloud encryption password', { exact: true }).inputValue(), '')
    assert(await panel.getByRole('button', { name: 'Test connection and preview cookies', exact: true }).isDisabled())
    await panel.screenshot({ path: 'test-results/native/cookiecloud-en-light.png', animations: 'disabled' })
    const failure = await page.evaluate(async () => {
      try {
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'start_cookiecloud_preview' },
        })
        return 'unexpected_success'
      } catch (error) {
        return error.code
      }
    })
    assert.equal(failure, 'cookiecloud_credentials')
    // Enabling unattended updates also fails before any credential or network access.
    await panel.getByRole('checkbox', { name: 'Automatically sync cookies for selected sites', exact: true }).check()
    await save.click()
    await panel
      .getByRole('alert')
      .filter({ hasText: 'Automatic sync requires saved credentials and selected sites.' })
      .waitFor()
    assert.equal((await execute({ type: 'cookiecloud' })).config.revision, saved.config.revision)
    await execute({
      type: 'save_settings',
      args: { settings: { ...originalSettings, language: 'zh-Hans', theme: 'dark' } },
    })
    await page.reload()
    await navigate(page, '站点')
    await panel.getByRole('textbox', { name: 'CookieCloud 服务地址', exact: true }).waitFor()
    assert.equal(
      await panel.getByRole('textbox', { name: 'CookieCloud 服务地址', exact: true }).inputValue(),
      saved.config.url,
    )
    assert.equal(await panel.getByRole('spinbutton', { name: '同步间隔（分钟）', exact: true }).inputValue(), '30')
    assert(!(await panel.getByRole('checkbox', { name: '自动同步所选站点的 Cookie', exact: true }).isChecked()))
    assert.equal(await page.locator('html').getAttribute('data-theme'), 'dark')
    await panel.screenshot({ path: 'test-results/native/cookiecloud-zh-Hans-dark.png', animations: 'disabled' })
    console.log(
      'PASS: native CookieCloud defaults, bilingual configuration, explicit site allowlist, excluded domains, persistence, credential and scheduling preflight with no fixture credentials written to the shared OS vault.',
    )
  } finally {
    const current = await execute({ type: 'cookiecloud' })
    await execute({
      type: 'save_cookiecloud',
      args: { config: { ...original.config, revision: current.config.revision }, credentials: null },
    })
    await execute({ type: 'save_settings', args: { settings: originalSettings } })
  }
}
