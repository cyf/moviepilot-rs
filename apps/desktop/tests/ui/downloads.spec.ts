import { expect, test } from '@playwright/test'
import type { DownloadTask } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

test('review download history, match an exact torrent, and confirm a retry in both languages', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.addInitScript(initializeDownloadFixture)
  await page.goto('/')
  await navigate(page, '下载')
  let history = page.getByRole('region', { name: '下载记录', exact: true })
  await expect(history.getByText('未匹配到种子', { exact: true })).toBeVisible()
  await history.getByRole('button', { name: '核对下载器', exact: true }).click()
  await expect(history.getByText('最近一次核对失败，已保留上次成功获取的状态。', { exact: true })).toBeVisible()
  await expect(history.getByText('未匹配到种子', { exact: true })).toBeVisible()
  await navigate(page, '外观与语言')
  await page.getByRole('combobox', { name: '语言', exact: true }).selectOption('en')
  await page.getByRole('combobox', { name: 'Theme', exact: true }).selectOption('light')
  await navigate(page, 'Downloads')
  history = page.getByRole('region', { name: 'Download history', exact: true })
  await expect(
    history.getByText('The latest check failed. Last successful observations are preserved.', { exact: true }),
  ).toBeVisible()
  await history.getByRole('button', { name: 'Match a torrent', exact: true }).click()
  const dialog = page.getByRole('dialog', { name: 'Confirm the matching torrent', exact: true })
  await expect(dialog.getByRole('button', { name: 'Confirm torrent match', exact: true })).toBeDisabled()
  await dialog
    .getByRole('combobox', { name: 'Torrent', exact: true })
    .selectOption('1111111111111111111111111111111111111111')
  await dialog.getByRole('button', { name: 'Confirm torrent match', exact: true }).click()
  await expect(dialog).toHaveCount(0)
  await expect(history.getByText('Downloading', { exact: true })).toBeVisible()
  await history.getByRole('button', { name: 'Check downloader', exact: true }).click()
  await expect(history.getByText('Torrent missing', { exact: true })).toBeVisible()
  page.once('dialog', (dialog) => dialog.dismiss())
  await history.getByRole('button', { name: 'Allow retry', exact: true }).click()
  expect(
    await page.evaluate(
      () => window.downloadFixture.calls.filter((call) => call.type === 'allow_download_retry').length,
    ),
  ).toBe(0)
  page.once('dialog', (dialog) => dialog.accept())
  await history.getByRole('button', { name: 'Allow retry', exact: true }).click()
  await expect(history.getByRole('alert')).toContainText('The torrent is still present. No retry was permitted.')
  page.once('dialog', (dialog) => dialog.accept())
  await history.getByRole('button', { name: 'Allow retry', exact: true }).click()
  await expect(history.getByText('Retry allowed', { exact: true })).toBeVisible()
  await expect(history.getByRole('button', { name: 'Allow retry', exact: true })).toHaveCount(0)
  expect(await page.evaluate(() => window.downloadFixture.calls.some((call) => call.type === 'submit'))).toBe(false)
  await navigate(page, 'Appearance & language')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '下载')
  await expect(
    page.getByRole('region', { name: '下载记录', exact: true }).getByText('允许重试', { exact: true }),
  ).toBeVisible()
  await page.screenshot({
    path: 'test-results/ui/download-history-zh-Hans-dark.png',
    fullPage: true,
    animations: 'disabled',
  })
  expect(errors).toEqual([])
})

for (const language of ['en', 'zh-Hans'] as const) {
  test(`remove a download record without removing the torrent in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await page.addInitScript(initializeDownloadFixture, { language, theme: 'system' })
    await page.goto('/')
    await navigate(page, c.downloads)
    const history = page.getByRole('region', { name: c.downloadHistory, exact: true })
    const remove = history.getByRole('button', { name: c.downloadHistoryRemove, exact: true })
    await expect(remove).toBeVisible()
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      await history.screenshot({
        path: `test-results/ui/download-history-remove-${language}-${colorScheme}.png`,
        animations: 'disabled',
      })
    }
    page.once('dialog', (dialog) => dialog.dismiss())
    await remove.click()
    await expect(remove).toBeVisible()
    page.once('dialog', (dialog) => dialog.accept())
    await remove.click()
    await expect(history.getByText(c.noDownloadHistory, { exact: true })).toBeVisible()
    await expect(page.getByText('Renamed torrent', { exact: true })).toBeVisible()
    expect(
      await page.evaluate(() => window.downloadFixture.calls.filter(({ type }) => type === 'remove_download_history')),
    ).toEqual([{ type: 'remove_download_history', args: { task_id: 'attempt-1', confirmed: true } }])
  })

  test(`manual link review masks the link and preserves a cancelled draft in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const address = 'magnet:?xt=urn:btih:1234567890123456789012345678901234567890'
    await page.addInitScript(initializeDownloadFixture, language)
    await page.goto('/')
    await navigate(page, c.downloads)
    const disclosure = page.getByRole('button', { name: c.downloadAddLink, exact: true })
    await disclosure.click()
    const link = page.getByLabel(c.downloadLink, { exact: true })
    const title = page.getByRole('textbox', { name: c.downloadLinkTitle, exact: true })
    const review = page.getByRole('button', { name: c.downloadReviewLink, exact: true })
    await expect(review).toBeDisabled()
    await expect(link).toHaveAttribute('type', 'password')
    await link.fill(address)
    await title.fill('Manual release 手动')
    await disclosure.click()
    await expect(link).toBeHidden()
    await disclosure.click()
    await expect(link).toHaveValue(address)
    await page.locator('.download-link').screenshot({
      path: `test-results/ui/download-link-${language}.png`,
      animations: 'disabled',
    })
    await review.click()
    const dialog = page.getByRole('dialog').filter({ hasText: 'Manual release 手动' })
    await expect(dialog).toBeVisible()
    await expect(dialog).not.toContainText(address)
    await dialog.screenshot({ path: `test-results/ui/download-review-manual-${language}.png`, animations: 'disabled' })
    expect(await page.evaluate(() => window.downloadFixture.calls.some(({ type }) => type === 'submit'))).toBe(false)
    await dialog.getByRole('button', { name: c.cancel, exact: true }).click()
    await expect(link).toHaveValue(address)
    await expect(title).toHaveValue('Manual release 手动')
    await review.click()
    await page.evaluate(() => {
      window.downloadFixture.failSubmit = true
    })
    await dialog.getByRole('button', { name: c.sendDownload, exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveText(c.errorAuthentication)
    await page.evaluate(() => {
      window.downloadFixture.failSubmit = false
    })
    await dialog.getByRole('button', { name: c.sendDownload, exact: true }).click()
    await expect(dialog).toBeHidden()
    await expect(link).toHaveValue('')
    await expect(title).toHaveValue('')
    const calls = await page.evaluate(() => window.downloadFixture.calls)
    expect(calls.filter(({ type }) => type === 'prepare_download_link').map(({ args }) => args)).toEqual([
      { link: address, title: 'Manual release 手动' },
      { link: address, title: 'Manual release 手动' },
    ])
    expect(calls.filter(({ type }) => type === 'submit')).toHaveLength(2)
    expect(calls.findLast(({ type }) => type === 'submit')?.args).toMatchObject({
      release_id: 'manual-fixture',
      media: null,
    })
  })
}

declare global {
  interface Window {
    downloadFixture: ReturnType<typeof initializeDownloadFixture>
  }
}

function initializeDownloadFixture(
  input: 'en' | 'zh-Hans' | { language: 'en' | 'zh-Hans'; theme: 'system' } = 'zh-Hans',
) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const language = typeof input === 'string' ? input : input.language
  const hash = '1111111111111111111111111111111111111111',
    created_at = '2026-10-21T02:00:00Z'
  const settings: FixtureSettings = {
    tmdb_url: 'https://api.themoviedb.org/3',
    prowlarr_url: '',
    qbittorrent_url: 'http://localhost:8080',
    qbittorrent_username: '',
    library_path: 'C:\\Media',
    path_mappings: [],
    language,
    theme: typeof input === 'string' ? (language === 'en' ? 'light' : 'dark') : input.theme,
    media_server_url: '',
    media_server_kind: 'jellyfin',
  }
  const task: DownloadTask = {
    id: 'attempt-1',
    release_id: 'opaque-release',
    release_title: 'Original release name',
    media: null,
    info_hash: null,
    torrent_hash: null,
    reference: 'moviepilot-attempt-1',
    connection_key: 'opaque-server',
    state: 'unmatched',
    progress: 0,
    downloader_state: null,
    error_code: 'download_unmatched',
    content_path: null,
    created_at,
    accepted_at: created_at,
    last_seen_at: null,
    checked_at: created_at,
    library_item_ids: [],
    organized_at: null,
  }
  const history = {
    tasks: [task],
    monitor: { attempted_at: created_at, successful_at: created_at, error_code: null as string | null },
  }
  let remote = [
      {
        hash,
        name: 'Renamed torrent',
        progress: 0.5,
        state: 'downloading',
        size: 1024,
        speed: 0,
        content_path: '',
        category: 'moviepilot',
        tags: [],
      },
    ],
    checks = 0,
    retries = 0
  const fixture = { calls: [] as FixtureCommand[], failSubmit: false }
  Object.assign(window, { downloadFixture: fixture })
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
        const request = payload.command
        fixture.calls.push(request)
        switch (request.type) {
          case 'get_settings':
            return structuredClone(settings)
          case 'save_settings':
            Object.assign(settings, request.args.settings)
            return null
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'downloads':
            return structuredClone(remote)
          case 'download_history':
            return structuredClone(history)
          case 'remove_download_history':
            history.tasks = history.tasks.filter(({ id }) => id !== request.args.task_id)
            return null
          case 'prepare_download_link':
            return { guid: 'manual-fixture', title: request.args.title }
          case 'submit':
            if (fixture.failSubmit) throw { code: 'authentication', message: 'Provider error' }
            return null
          case 'jobs':
            return []
          case 'reconcile_downloads':
            if (checks++ === 0) {
              history.monitor.error_code = 'authentication'
              throw { code: 'authentication', message: 'English error' }
            }
            history.monitor.error_code = null
            task.state = 'missing'
            task.error_code = 'download_missing'
            remote = []
            return { checked: 1, matched: 0, needs_review: 1, checked_at: created_at }
          case 'bind_download':
            if (request.args.task_id !== 'attempt-1' || request.args.hash !== hash)
              throw { code: 'download_identity', message: 'Wrong identity' }
            task.torrent_hash = hash
            task.state = 'downloading'
            task.progress = 0.5
            task.error_code = null
            task.last_seen_at = created_at
            return null
          case 'allow_download_retry':
            if (!request.args.confirmed_absent) throw { code: 'download_confirmation', message: 'Confirm absence' }
            if (retries++ === 0) throw { code: 'download_present', message: 'Torrent still present' }
            task.state = 'retired'
            task.error_code = null
            return null
          default:
            return []
        }
      },
    },
  })

  return fixture
}
