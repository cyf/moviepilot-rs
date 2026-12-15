import { expect, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type { CommandPayload, FixtureCommand, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`batch download controls retain partial failures in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeBatchDownloadFixture, language)
    await page.goto('/')
    await navigate(page, c.downloads)

    const selectAll = page.getByRole('checkbox', { name: c.downloadSelectAll, exact: true })
    await expect(page.getByText(c.downloadSelectionCount.replace('{count}', '0'), { exact: true })).toBeVisible()
    await selectAll.check()
    await expect(page.getByText(c.downloadSelectionCount.replace('{count}', '3'), { exact: true })).toBeVisible()
    await page
      .getByRole('checkbox', { name: c.downloadSelectItem.replace('{name}', 'Third.mkv'), exact: true })
      .uncheck()
    await page.getByRole('button', { name: c.downloadBatchPause, exact: true }).click()

    await expect(
      page.getByRole('status').filter({
        hasText: c.downloadBatchResult.replace('{succeeded}', '1').replace('{failed}', '1'),
      }),
    ).toBeVisible()
    const failure = page.getByRole('alert')
    await expect(failure).toContainText(c.downloadBatchFailures)
    await expect(failure).toContainText('Second.mkv')
    await expect(failure).not.toContainText('Internal secret')
    await expect(page.getByText(c.downloadSelectionCount.replace('{count}', '1'), { exact: true })).toBeVisible()
    await expect(
      page.getByRole('checkbox', { name: c.downloadSelectItem.replace('{name}', 'Second.mkv'), exact: true }),
    ).toBeChecked()
    await expect(
      page.getByRole('checkbox', { name: c.downloadSelectItem.replace('{name}', 'First.mkv'), exact: true }),
    ).not.toBeChecked()

    const call = await page.evaluate(() =>
      window.batchDownloadFixture.calls.find((item) => item.type === 'batch_control_downloads'),
    )
    expect(call).toEqual({
      type: 'batch_control_downloads',
      args: {
        hashes: ['1'.repeat(40), '2'.repeat(40)],
        action: 'pause',
        downloader_id: null,
      },
    })
    await page
      .getByRole('combobox', { name: c.downloadQueueOrder.replace('{name}', 'First.mkv'), exact: true })
      .selectOption('top')
    await expect(page.getByText(c.downloadQueueUpdated, { exact: true })).toBeVisible()
    const queueCall = await page.evaluate(() =>
      window.batchDownloadFixture.calls.find((item) => item.type === 'control_download_queue'),
    )
    expect(queueCall).toEqual({
      type: 'control_download_queue',
      args: {
        hash: '1'.repeat(40),
        action: 'top',
        downloader_id: null,
      },
    })
    await page.getByRole('checkbox', { name: c.downloadSelectItem.replace('{name}', 'First.mkv'), exact: true }).check()
    await page.getByRole('button', { name: c.downloadBatchRemove, exact: true }).click()
    const removal = page.getByRole('dialog', { name: c.downloadBatchRemovalTitle, exact: true })
    await expect(removal).toBeVisible()
    await expect(removal).toContainText('First.mkv')
    await expect(removal).toContainText('Second.mkv')
    const mode = removal.getByRole('combobox', { name: c.downloadRemovalMode, exact: true })
    await mode.selectOption('delete')
    await expect(removal.getByText('D:/Media/Downloads/First.mkv', { exact: true })).toBeVisible()
    await expect(removal.getByText('D:/Media/Downloads/Second.mkv', { exact: true })).toBeVisible()
    const torrentConsent = removal.getByRole('checkbox', {
      name: c.downloadBatchRemovalConfirm.replace('{count}', '2'),
    })
    const fileConsent = removal.getByRole('checkbox', { name: c.downloadRemovalConfirmLocal, exact: true })
    await torrentConsent.check()
    await expect(removal.getByRole('button', { name: c.downloadRemovalSubmitFiles, exact: true })).toBeDisabled()
    await fileConsent.check()
    await removal.screenshot({
      path: `test-results/ui/rtorrent-remove-batch-mapped-${language}.png`,
      animations: 'disabled',
    })
    await mode.selectOption('keep')
    await expect(torrentConsent).not.toBeChecked()
    await mode.selectOption('delete')
    await expect(fileConsent).not.toBeChecked()
    await mode.selectOption('keep')
    await torrentConsent.check()
    await removal.getByRole('button', { name: c.downloadRemovalSubmit, exact: true }).click()
    await expect(removal).toBeHidden()
    const removalCall = await page.evaluate(() =>
      window.batchDownloadFixture.calls.find((item) => item.type === 'confirm_download_removal_batch'),
    )
    expect(removalCall?.args).toMatchObject({
      delete_files: false,
      confirmed: true,
      confirmed_files: false,
    })
    await page.screenshot({
      path: `test-results/ui/download-batch-${language}.png`,
      animations: 'disabled',
    })
    await page.screenshot({
      path: `test-results/ui/download-queue-${language}.png`,
      animations: 'disabled',
    })
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    batchDownloadFixture: ReturnType<typeof initializeBatchDownloadFixture>
  }
}

function initializeBatchDownloadFixture(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const settings: FixtureSettings = {
    tmdb_url: '',
    prowlarr_url: '',
    qbittorrent_url: 'http://downloads.invalid:8080',
    qbittorrent_username: 'fixture',
    library_path: '',
    path_mappings: [],
    language,
    theme: language === 'en' ? 'light' : 'dark',
    media_server_url: '',
    media_server_kind: 'jellyfin',
  }
  const downloads = ['First.mkv', 'Second.mkv', 'Third.mkv'].map((name, index) => ({
    hash: `${index + 1}`.repeat(40),
    name,
    progress: 0.5,
    state: index === 2 ? 'pausedDL' : 'downloading',
    size: 1024,
    speed: 0,
    content_path: `/downloads/${name}`,
    category: 'moviepilot',
    tags: [],
  }))
  const fixture = { calls: [] as FixtureCommand[] }
  Object.assign(window, { batchDownloadFixture: fixture })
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
        const request = structuredClone(payload.command)
        fixture.calls.push(request)
        switch (request.type) {
          case 'get_settings':
            return structuredClone(settings)
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'downloads':
            return structuredClone(downloads)
          case 'download_history':
            return { tasks: [], monitor: null }
          case 'download_removals':
            return { items: [], total: 0, page: 1 }
          case 'jobs':
            return []
          case 'batch_control_downloads':
            return {
              action: request.args.action,
              requested: 2,
              succeeded: ['1'.repeat(40)],
              failures: [
                {
                  hash: '2'.repeat(40),
                  error_code: 'timeout',
                  message: 'Internal secret',
                },
              ],
            }
          case 'preview_download_removal_batch':
            return {
              id: '11111111-1111-4111-8111-111111111111',
              downloader_id: null,
              downloads: downloads.filter((item) => request.args.hashes.includes(item.hash)),
              missing: [],
              downloader_kind: 'rtorrent',
              delete_files_supported: true,
              local_source_paths: downloads
                .filter((item) => request.args.hashes.includes(item.hash))
                .map((item) => `D:/Media/Downloads/${item.name}`),
              expires_at: '2099-01-01T00:00:00Z',
            }
          case 'confirm_download_removal_batch':
            return {
              id: request.args.preview_id,
              delete_files: request.args.delete_files,
              removals: [
                {
                  id: '22222222-2222-4222-8222-222222222222',
                  downloader_id: null,
                  download: downloads[0],
                  downloader_kind: 'qbittorrent',
                  delete_files: false,
                  state: 'removed',
                  error_code: null,
                  created_at: '2099-01-01T00:00:00Z',
                  updated_at: '2099-01-01T00:00:00Z',
                },
              ],
              failures: [{ hash: '2'.repeat(40), error_code: 'download_removal_changed' }],
            }
          case 'discard_download_removal':
            return
          case 'control_download_queue':
            return
          default:
            return []
        }
      },
    },
  })
  return fixture
}
