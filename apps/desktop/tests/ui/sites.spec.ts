import { expect, test } from '@playwright/test'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate } from './navigate'

test.beforeEach(async ({ page }) => {
  await page.addInitScript(initializeSitesFixture)
})

test('site credentials, connection revisions, tests and controls work in both languages', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', (e) => errors.push(e.message))
  await page.goto('/')
  await navigate(page, 'Sites')
  await page.getByRole('button', { name: 'Add site', exact: true }).click()
  let dialog = page.getByRole('dialog', { name: 'Add site', exact: true })
  await dialog.getByRole('textbox', { name: 'Site name', exact: true }).fill('My tracker')
  await dialog.getByRole('textbox', { name: 'Service URL', exact: true }).fill('https://tracker.example')
  await dialog.getByLabel('Cookie request header', { exact: true }).fill('uid=7; pass=PRIVATE_COOKIE')
  await dialog.getByRole('spinbutton', { name: 'Priority', exact: true }).fill('3')
  await dialog.getByRole('spinbutton', { name: 'Maximum search pages', exact: true }).fill('2')
  await dialog.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  await expect(page.getByRole('heading', { name: 'My tracker', exact: true })).toBeVisible()
  await expect(page.getByText('Credential saved', { exact: true })).toBeVisible()
  await expect(page.getByText('Search budget ready', { exact: true })).toBeVisible()
  await expect(page.getByText('Consecutive source-search failures: 1', { exact: true })).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/sites-en-light.png', animations: 'disabled' })
  expect(await page.evaluate(() => sessionStorage.getItem('fixture.sites'))).not.toContain('PRIVATE_COOKIE')
  await page.getByRole('button', { name: 'Test connection', exact: true }).click()
  await expect(page.getByText(/^Last check: 12 releases/)).toBeVisible()
  await page.getByRole('button', { name: 'Edit My tracker', exact: true }).click()
  dialog = page.getByRole('dialog', { name: 'Edit site', exact: true })
  await expect(dialog.getByLabel('Cookie request header', { exact: true })).toHaveValue('')
  await dialog.getByRole('combobox', { name: 'Site type', exact: true }).selectOption('mtorrent')
  await dialog.getByRole('textbox', { name: 'Site API base URL', exact: true }).fill('https://api.m-team.cc')
  await dialog.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(dialog.getByRole('alert')).toContainText('replace or clear')
  await dialog.getByLabel('API key', { exact: true }).fill('PRIVATE_API_KEY')
  await dialog.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  expect(
    await page.evaluate(() =>
      window.sitesFixture.requests.some((c) => c.type === 'save_site' && c.args.credential === 'PRIVATE_API_KEY'),
    ),
  ).toBe(true)
  await page.reload()
  await expect(
    page.locator('.overview-summary').getByRole('button', { name: 'Explore movies', exact: true }),
  ).toBeVisible()
  await navigate(page, 'Sites')
  await expect(page.getByText('https://api.m-team.cc', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Pause', exact: true }).click()
  await expect(page.locator('.site-card').getByText('Paused', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Resume', exact: true }).click()
  await navigate(page, 'Appearance')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '站点')
  await expect(page.getByText('搜索预算可用', { exact: true })).toBeVisible()
  await expect(page.getByText('连续 1 次来源搜索失败', { exact: true })).toBeVisible()
  await page.evaluate(() => (window.sitesFixture.failTest = true))
  await page.getByRole('button', { name: '测试连接', exact: true }).click()
  await expect(page.locator('.site-card .feed-error')).toContainText('服务拒绝了凭据')
  await page.getByRole('button', { name: '编辑 My tracker', exact: true }).click()
  dialog = page.getByRole('dialog', { name: '编辑站点', exact: true })
  await dialog.getByRole('checkbox', { name: '清除已保存的凭据', exact: true }).check()
  await expect(dialog.getByLabel('API 密钥', { exact: true })).toBeDisabled()
  await dialog.getByRole('button', { name: '保存设置', exact: true }).click()
  await expect(page.getByText('未保存凭据', { exact: true })).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/sites-zh-Hans-dark.png', animations: 'disabled' })
  await page.setViewportSize({ width: 360, height: 800 })
  await expect(page.getByRole('region', { name: '站点连接' })).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(360)
  await page.screenshot({ path: 'test-results/ui/sites-360-zh-Hans.png', animations: 'disabled', fullPage: true })
  await page.setViewportSize({ width: 1440, height: 1000 })
  const writes = await page.evaluate(() => window.sitesFixture.requests.filter((c) => c.type === 'save_site'))
  expect(writes.at(-1).args.credential).toBe('')
  await page.getByRole('button', { name: '删除 My tracker', exact: true }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: '删除', exact: true }).click()
  await expect(page.getByText('暂无站点', { exact: true })).toBeVisible()
  expect(errors).toEqual([])
})

test('SunnyPT setup uses MP API base URL controls in both languages', async ({ page }) => {
  await page.goto('/')
  await navigate(page, 'Sites')
  await page.getByRole('button', { name: 'Add site', exact: true }).click()
  let dialog = page.getByRole('dialog', { name: 'Add site', exact: true })
  await dialog.getByRole('combobox', { name: 'Site type', exact: true }).selectOption('sunnypt')
  await expect(dialog.getByText(/download-token/)).toBeVisible()
  await dialog.getByRole('textbox', { name: 'Site name', exact: true }).fill('Sunny')
  await dialog
    .getByRole('textbox', { name: 'Site API base URL', exact: true })
    .fill('https://api.sunnypt.top/api/v1/mp')
  await dialog.getByLabel('API key', { exact: true }).fill('SUNNY_PRIVATE')
  await dialog.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  await expect(page.locator('.site-card .helper').filter({ hasText: 'SunnyPT' })).toBeVisible()
  await navigate(page, 'Appearance')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '站点')
  await page.getByRole('button', { name: '编辑 Sunny', exact: true }).click()
  dialog = page.getByRole('dialog', { name: '编辑站点', exact: true })
  await expect(dialog.getByRole('combobox', { name: '站点类型', exact: true })).toHaveValue('sunnypt')
  await expect(dialog.getByText(/download-token/)).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/sunnypt-zh-Hans-dark.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: '保存设置', exact: true }).click()
  const write = await page.evaluate(() => window.sitesFixture.requests.filter((c) => c.type === 'save_site').at(-1))
  expect(write.args.config.kind).toBe('sunnypt')
})

test('Rousi setup uses Bearer API key controls in both languages', async ({ page }) => {
  await page.goto('/')
  await navigate(page, 'Sites')
  await page.getByRole('button', { name: 'Add site', exact: true }).click()
  let dialog = page.getByRole('dialog', { name: 'Add site', exact: true })
  await dialog.getByRole('combobox', { name: 'Site type', exact: true }).selectOption('rousi')
  await expect(dialog.getByText(/Authorization Bearer/)).toBeVisible()
  await dialog.getByRole('textbox', { name: 'Site name', exact: true }).fill('Rousi')
  await dialog.getByRole('textbox', { name: 'Service URL', exact: true }).fill('https://rousi.pro')
  await dialog.getByLabel('API key', { exact: true }).fill('ROUSI_PRIVATE')
  await dialog.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  await expect(page.locator('.site-card .helper').filter({ hasText: 'Rousi' })).toBeVisible()
  await navigate(page, 'Appearance')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '站点')
  await page.getByRole('button', { name: '编辑 Rousi', exact: true }).click()
  dialog = page.getByRole('dialog', { name: '编辑站点', exact: true })
  await expect(dialog.getByRole('combobox', { name: '站点类型', exact: true })).toHaveValue('rousi')
  await expect(dialog.getByText(/Authorization Bearer/)).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/rousi-zh-Hans-dark.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: '保存设置', exact: true }).click()
  const write = await page.evaluate(() => window.sitesFixture.requests.filter((c) => c.type === 'save_site').at(-1))
  expect(write.args.config.kind).toBe('rousi')
})

test('HDDolby setup uses website URL with API key controls in both languages', async ({ page }) => {
  await page.goto('/')
  await navigate(page, 'Sites')
  await page.getByRole('button', { name: 'Add site', exact: true }).click()
  let dialog = page.getByRole('dialog', { name: 'Add site', exact: true })
  await dialog.getByRole('combobox', { name: 'Site type', exact: true }).selectOption('hddolby')
  await expect(dialog.getByText(/api\.\[host\]\/api\/v1\/torrent\/search/)).toBeVisible()
  await dialog.getByRole('textbox', { name: 'Site name', exact: true }).fill('Dolby')
  await dialog.getByRole('textbox', { name: 'Service URL', exact: true }).fill('https://www.hddolby.com')
  await dialog.getByLabel('API key', { exact: true }).fill('HDDOLBY_PRIVATE')
  await dialog.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  await expect(page.locator('.site-card .helper').filter({ hasText: 'HDDolby' })).toBeVisible()
  expect(await page.evaluate(() => sessionStorage.getItem('fixture.sites'))).not.toContain('HDDOLBY_PRIVATE')
  await navigate(page, 'Appearance')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '站点')
  await page.getByRole('button', { name: '编辑 Dolby', exact: true }).click()
  dialog = page.getByRole('dialog', { name: '编辑站点', exact: true })
  await expect(dialog.getByRole('combobox', { name: '站点类型', exact: true })).toHaveValue('hddolby')
  await expect(dialog.getByText(/api\.\[主机\]\/api\/v1\/torrent\/search/)).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/hddolby-zh-Hans-dark.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: '保存设置', exact: true }).click()
  const write = await page.evaluate(() => window.sitesFixture.requests.filter((c) => c.type === 'save_site').at(-1))
  expect(write.args.config.kind).toBe('hddolby')
})

test('HaiDan setup disables paging and explains isapi search in both languages', async ({ page }) => {
  await page.goto('/')
  await navigate(page, 'Sites')
  await page.getByRole('button', { name: 'Add site', exact: true }).click()
  let dialog = page.getByRole('dialog', { name: 'Add site', exact: true })
  await dialog.getByRole('combobox', { name: 'Site type', exact: true }).selectOption('haidan')
  await expect(dialog.getByText(/torrents\.php\?isapi=1/)).toBeVisible()
  await expect(dialog.getByRole('spinbutton', { name: 'Maximum search pages', exact: true })).toBeDisabled()
  await dialog.getByRole('textbox', { name: 'Site name', exact: true }).fill('Hai')
  await dialog.getByRole('textbox', { name: 'Service URL', exact: true }).fill('https://www.haidan.video')
  await dialog.getByLabel('Cookie request header', { exact: true }).fill('uid=1; pass=HAIDAN_PRIVATE')
  await dialog.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  await expect(page.locator('.site-card .helper').filter({ hasText: 'HaiDan' })).toBeVisible()
  await navigate(page, 'Appearance')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '站点')
  await page.getByRole('button', { name: '编辑 Hai', exact: true }).click()
  dialog = page.getByRole('dialog', { name: '编辑站点', exact: true })
  await expect(dialog.getByRole('combobox', { name: '站点类型', exact: true })).toHaveValue('haidan')
  await expect(dialog.getByText(/torrents\.php\?isapi=1/)).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/haidan-zh-Hans-dark.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: '保存设置', exact: true }).click()
  const write = await page.evaluate(() => window.sitesFixture.requests.filter((c) => c.type === 'save_site').at(-1))
  expect(write.args.config.kind).toBe('haidan')
})

test('TNode setup uses cookie CSRF search hints in both languages', async ({ page }) => {
  await page.goto('/')
  await navigate(page, 'Sites')
  await page.getByRole('button', { name: 'Add site', exact: true }).click()
  let dialog = page.getByRole('dialog', { name: 'Add site', exact: true })
  await dialog.getByRole('combobox', { name: 'Site type', exact: true }).selectOption('tnode')
  await expect(dialog.getByText(/x-csrf-token meta tag/)).toBeVisible()
  await expect(
    dialog.getByRole('checkbox', { name: 'Collect unread messages during account refresh', exact: true }),
  ).toBeDisabled()
  await dialog.getByRole('textbox', { name: 'Site name', exact: true }).fill('Node')
  await dialog.getByRole('textbox', { name: 'Service URL', exact: true }).fill('https://pt.example')
  await dialog.getByLabel('Cookie request header', { exact: true }).fill('uid=1; pass=TNODE_PRIVATE')
  await dialog.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  await expect(page.locator('.site-card .helper').filter({ hasText: 'TNode' })).toBeVisible()
  expect(await page.evaluate(() => sessionStorage.getItem('fixture.sites'))).not.toContain('TNODE_PRIVATE')
  await navigate(page, 'Appearance')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '站点')
  await page.getByRole('button', { name: '编辑 Node', exact: true }).click()
  dialog = page.getByRole('dialog', { name: '编辑站点', exact: true })
  await expect(dialog.getByRole('combobox', { name: '站点类型', exact: true })).toHaveValue('tnode')
  await expect(dialog.getByText(/x-csrf-token meta/)).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/tnode-zh-Hans-dark.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: '保存设置', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  const write = await page.evaluate(() => window.sitesFixture.requests.filter((c) => c.type === 'save_site').at(-1))
  expect(write.args.config.kind).toBe('tnode')
})

test('YemaPT setup uses API key AuthKey controls and bilingual hints', async ({ page }) => {
  await page.goto('/')
  await navigate(page, 'Sites')
  await page.getByRole('button', { name: 'Add site', exact: true }).click()
  let dialog = page.getByRole('dialog', { name: 'Add site', exact: true })
  await dialog.getByRole('combobox', { name: 'Site type', exact: true }).selectOption('yema')
  await expect(dialog.getByText(/open-API AuthKey/)).toBeVisible()
  await expect(
    dialog.getByRole('checkbox', { name: 'Collect unread messages during account refresh', exact: true }),
  ).toBeDisabled()
  await dialog.getByRole('textbox', { name: 'Site name', exact: true }).fill('Yema')
  await dialog.getByRole('textbox', { name: 'Site API base URL', exact: true }).fill('https://www.yemapt.org')
  await dialog.getByLabel('API key', { exact: true }).fill('YEMA_PRIVATE_KEY')
  await dialog.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  await expect(page.locator('.site-card .helper').filter({ hasText: 'YemaPT' })).toBeVisible()
  expect(await page.evaluate(() => sessionStorage.getItem('fixture.sites'))).not.toContain('YEMA_PRIVATE_KEY')
  await navigate(page, 'Appearance')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '站点')
  await page.getByRole('button', { name: '编辑 Yema', exact: true }).click()
  dialog = page.getByRole('dialog', { name: '编辑站点', exact: true })
  await expect(dialog.getByRole('combobox', { name: '站点类型', exact: true })).toHaveValue('yema')
  await expect(dialog.getByText(/开放 API AuthKey/)).toBeVisible()
  await expect(dialog.getByLabel('API 密钥', { exact: true })).toHaveValue('')
  await page.screenshot({ path: 'test-results/ui/yema-zh-Hans-dark.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: '保存设置', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  const write = await page.evaluate(() => window.sitesFixture.requests.filter((c) => c.type === 'save_site').at(-1))
  expect(write.args.config.kind).toBe('yema')
})

test('TorrentLeech setup explains keyword limits and translates session and query failures', async ({ page }) => {
  await page.goto('/')
  await navigate(page, 'Sites')
  await page.getByRole('button', { name: 'Add site', exact: true }).click()
  let dialog = page.getByRole('dialog', { name: 'Add site', exact: true })
  await dialog.getByRole('combobox', { name: 'Site type', exact: true }).selectOption('torrent_leech')
  await expect(dialog.getByText(/Keyword searches use one response of up to 100 releases/)).toBeVisible()
  await expect(dialog.getByRole('spinbutton', { name: 'Maximum search pages', exact: true })).toBeDisabled()
  await dialog.getByRole('textbox', { name: 'Site name', exact: true }).fill('Leech')
  await dialog.getByRole('textbox', { name: 'Service URL', exact: true }).fill('https://www.torrentleech.org')
  await dialog.getByLabel('Cookie request header', { exact: true }).fill('uid=7; pass=LEECH_PRIVATE')
  await dialog.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  await expect(page.locator('.site-card .helper').filter({ hasText: 'TorrentLeech' })).toBeVisible()
  await page.reload()
  await navigate(page, 'Sites')
  await page.evaluate(() => {
    const fixture = window.sitesFixture
    fixture.failTest = true
    fixture.testCode = 'site_query'
  })
  await page.getByRole('button', { name: 'Test connection', exact: true }).click()
  await expect(page.locator('.site-card .feed-error')).toContainText('English or original-title keywords')
  await navigate(page, 'Appearance')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '站点')
  await expect(page.locator('.site-card .feed-error')).toContainText('需要英文或原片名关键词')
  await page.evaluate(() => (window.sitesFixture.testCode = 'authentication'))
  await page.getByRole('button', { name: '测试连接', exact: true }).click()
  await expect(page.locator('.site-card .feed-error')).toContainText('服务拒绝了凭据')
  await page.getByRole('button', { name: '编辑 Leech', exact: true }).click()
  dialog = page.getByRole('dialog', { name: '编辑站点', exact: true })
  await expect(dialog.getByRole('combobox', { name: '站点类型', exact: true })).toHaveValue('torrent_leech')
  await expect(dialog.getByLabel('Cookie 请求头', { exact: true })).toHaveValue('')
  await expect(dialog.getByText(/关键词搜索仅获取一次响应，最多 100 条/)).toBeVisible()
  await expect(dialog.getByRole('spinbutton', { name: '搜索页数上限', exact: true })).toBeDisabled()
  await page.screenshot({ path: 'test-results/ui/torrentleech-zh-Hans-dark.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: '保存设置', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  const write = await page.evaluate(() => window.sitesFixture.requests.filter((c) => c.type === 'save_site').at(-1))
  expect(write.args.config.kind).toBe('torrent_leech')
  expect(write.args.credential).toBeNull()
  expect(await page.evaluate(() => sessionStorage.getItem('fixture.sites'))).not.toContain('LEECH_PRIVATE')
})

test('partial and failed searches preserve applied results and explain source failures in both locales', async ({
  page,
}) => {
  await page.goto('/')
  await navigate(page, 'Resource search')
  const search = page.getByRole('textbox', { name: 'Search a release title…', exact: true })
  await search.fill('A Film')
  await page.getByRole('button', { name: 'Search', exact: true }).click()
  await expect(page.getByRole('cell', { name: 'A Film 2026 1080p WEB-DL', exact: true })).toBeVisible()
  await expect(page.getByRole('alert')).toContainText('Nexus: The service rejected your credentials.')
  await expect(page.getByText(/More results are available from: M-Team/)).toBeVisible()
  await search.fill('Changed')
  await page.getByRole('button', { name: 'Search', exact: true }).click()
  await expect(page.getByText('Searched 0 sources for “Changed”.', { exact: true })).toBeVisible()
  await expect(page.getByText('Results for “A Film”', { exact: true })).toBeVisible()
  await expect(page.getByRole('cell', { name: 'A Film 2026 1080p WEB-DL', exact: true })).toBeVisible()
  await search.fill('Network')
  await page.getByRole('button', { name: 'Search', exact: true }).click()
  await expect(page.getByRole('alert').filter({ hasText: 'The service timed out.' })).toBeVisible()
  await search.fill('Busy')
  await page.getByRole('button', { name: 'Search', exact: true }).click()
  await expect(page.getByText(/These sources are temporarily busy or cooling down/)).toContainText('Busy')
  await navigate(page, 'Appearance')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '资源搜索')
  await expect(page.getByText('“A Film”的搜索结果', { exact: true })).toBeVisible()
  await expect(page.getByRole('alert')).toContainText('Nexus: 服务拒绝了凭据')
  await page.getByRole('table').getByRole('button', { name: '下载', exact: true }).click()
  await page.getByRole('button', { name: '发送下载', exact: true }).click()
  await expect(page.getByRole('dialog').getByRole('alert')).toContainText('站点配置已更改')
  await page.screenshot({ path: 'test-results/ui/site-changed-zh-Hans-dark.png', animations: 'disabled' })
  const request = await page.evaluate(() => window.sitesFixture.requests.find((c) => c.type === 'submit'))
  expect(request.args).toEqual({ category_id: null, release_id: 'opaque-id', media: null, download_directory: null })
})

declare global {
  interface Window {
    sitesFixture: ReturnType<typeof initializeSitesFixture>
  }
}

function initializeSitesFixture() {
  Object.defineProperty(window, 'isTauri', { value: true })
  const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const fixture = {
    requests: [] as FixtureCommand[],
    failTest: false,
    sites: JSON.parse(sessionStorage.getItem('fixture.sites') ?? '[]'),
    budgets: [] as {
      site_id: string
      busy: boolean
      retry_at: string | null
      consecutive_failures: number
      success_streak: number
      last_outcome: string | null
      last_error: string | null
    }[],
  }
  Object.assign(window, { sitesFixture: fixture })
  const persist = () => sessionStorage.setItem('fixture.sites', JSON.stringify(fixture.sites))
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
        const c = clone(payload.command)
        fixture.requests.push(c)
        switch (c.type) {
          case 'get_settings':
            return {
              tmdb_url: 'https://api.themoviedb.org/3',
              prowlarr_url: '',
              qbittorrent_url: 'http://localhost:8080',
              qbittorrent_username: 'admin',
              library_path: 'C:\\Media',
              path_mappings: [],
              language: 'en',
              theme: 'light',
              media_server_url: '',
              media_server_kind: 'jellyfin',
            }
          case 'secret_status':
            return { tmdb_token: true, qbittorrent_password: true }
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'sites':
            return clone(fixture.sites)
          case 'site_search_budgets':
            return clone(fixture.budgets)
          case 'save_site': {
            const old = fixture.sites.find((s) => s.config.id === c.args.config.id)
            if (
              old?.credential_saved &&
              (old.config.url !== c.args.config.url || old.config.kind !== c.args.config.kind) &&
              c.args.credential === null
            )
              throw { code: 'site_credentials', message: 'English provider details' }
            const site = {
              config: { ...c.args.config, id: c.args.config.id || crypto.randomUUID() },
              revision: crypto.randomUUID(),
              credential_saved: c.args.credential === null ? (old?.credential_saved ?? false) : !!c.args.credential,
              last_checked: null,
              last_error: null,
              last_results: null,
              truncated: false,
            }
            fixture.sites = fixture.sites.filter((s) => s.config.id !== site.config.id).concat(site)
            fixture.budgets = [
              ...fixture.budgets.filter((value) => value.site_id !== site.config.id),
              {
                site_id: site.config.id,
                busy: false,
                retry_at: null,
                consecutive_failures: 1,
                success_streak: 1,
                last_outcome: 'success',
                last_error: null,
              },
            ]
            persist()
            return clone(site)
          }
          case 'test_site': {
            const site = fixture.sites.find((s) => s.config.id === c.args.id)
            site.last_checked = '2026-10-21T02:00:00Z'
            site.last_error = fixture.failTest ? (fixture.testCode ?? 'authentication') : null
            if (fixture.failTest) {
              persist()
              throw { code: site.last_error, message: 'English provider details' }
            }
            site.last_results = 12
            site.truncated = true
            persist()
            return clone(site)
          }
          case 'delete_site':
            fixture.sites = fixture.sites.filter((s) => s.config.id !== c.args.id)
            persist()
            return null
          case 'search_resources_progressively': {
            const query = 'query' in c.args.query ? c.args.query.query : ''
            if (query === 'Network') throw { code: 'timeout', message: 'English provider details' }
            return {
              releases:
                query === 'A Film'
                  ? [
                      {
                        guid: 'opaque-id',
                        title: 'A Film 2026 1080p WEB-DL',
                        indexer: 'M-Team',
                        download_url: '',
                        size: 1024,
                        seeders: 12,
                        protocol: 'torrent',
                        attributes: {},
                        description: '',
                        info_hash: null,
                        labels: [],
                      },
                    ]
                  : [],
              failures: [{ site_id: 'failed-site', name: 'Nexus', code: 'authentication', retryable: false }],
              truncated: query === 'A Film' ? ['M-Team'] : [],
              deferred:
                query === 'Busy'
                  ? [
                      {
                        site_id: 'busy-site',
                        name: 'Busy',
                        retry_at: '2026-11-01T01:00:00Z',
                        reason: 'busy',
                      },
                    ]
                  : [],
              searched: query === 'A Film' ? 1 : 0,
            }
          }
          case 'submit':
            throw { code: 'site_changed', message: 'English provider details' }
          default:
            return []
        }
      },
    },
  })

  return fixture
}
