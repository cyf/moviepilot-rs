import { expect, test } from '@playwright/test'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`review torrent removal, separate file consent, and observe outcomes in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeRemovalFixture, language)
    const confirmations = () =>
      page.evaluate(() => window.removalFixture.calls.filter((call) => call.type === 'confirm_download_removal'))
    const trigger = page.getByRole('button', {
      name: c.removeDownload.replace('{name}', 'A Film 电影.mkv'),
      exact: true,
    })
    const open = () => trigger.click()
    await page.goto('/')
    await navigate(page, c.downloads)
    const dialog = page.getByRole('dialog', { name: c.downloadRemovalTitle, exact: true })
    await open()
    const mode = dialog.getByRole('combobox', { name: c.downloadRemovalMode, exact: true })
    await expect(mode).toHaveValue('keep')
    await expect(dialog.getByRole('button', { name: c.downloadRemovalSubmit, exact: true })).toBeDisabled()
    await expect(dialog.getByText('/remote/A Film 电影.mkv', { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: c.cancel, exact: true }).press('Escape')
    await expect(dialog).toBeHidden()
    await expect(trigger).toBeFocused()
    expect(await confirmations()).toHaveLength(0)
    await open()
    await mode.selectOption('delete')
    await dialog.getByRole('checkbox').first().check()
    await dialog.getByRole('checkbox', { name: c.downloadRemovalConfirmFiles, exact: true }).check()
    await mode.selectOption('keep')
    await expect(dialog.getByRole('checkbox')).not.toBeChecked()
    await dialog.getByRole('checkbox').check()
    await dialog.getByRole('button', { name: c.downloadRemovalSubmit, exact: true }).click()
    await expect(dialog).toHaveCount(0)
    expect((await confirmations())[0].args).toMatchObject({
      delete_files: false,
      confirmed: true,
      confirmed_files: false,
    })
    const history = page.getByRole('region', { name: c.downloadRemovalHistory, exact: true })
    await expect(history.getByText(c.downloadRemovalState_review, { exact: true })).toBeVisible()
    await history.getByRole('button', { name: c.downloadRemovalCheck, exact: true }).click()
    await expect(history.getByText(c.downloadRemovalState_removed, { exact: true })).toBeVisible()
    await history.screenshot({
      path: `test-results/ui/download-removal-history-${language}.png`,
      animations: 'disabled',
    })
    expect(await confirmations()).toHaveLength(1)
    await page.reload()
    await navigate(page, c.downloads)
    await expect(history.getByText(c.downloadRemovalState_removed, { exact: true })).toBeVisible()
    expect(await confirmations()).toHaveLength(0)

    await open()
    await mode.selectOption('delete')
    const submit = dialog.getByRole('button', { name: c.downloadRemovalSubmitFiles, exact: true })
    await dialog.getByRole('checkbox').first().check()
    await expect(submit).toBeDisabled()
    await dialog.getByRole('checkbox', { name: c.downloadRemovalConfirmFiles, exact: true }).check()
    await expect(submit).toBeEnabled()
    await page.evaluate(() => {
      window.removalFixture.fail = true
    })
    await submit.click()
    await expect(dialog.getByRole('alert')).toHaveText(c.errorDownloadRemovalChanged)
    await page.evaluate(() => {
      window.removalFixture.fail = false
    })
    await dialog.getByRole('button', { name: c.downloadRemovalReload, exact: true }).click()
    await expect(mode).toHaveValue('keep')
    await expect(dialog.getByRole('checkbox')).not.toBeChecked()
    await mode.selectOption('delete')
    await dialog.getByRole('checkbox').first().check()
    await dialog.getByRole('checkbox', { name: c.downloadRemovalConfirmFiles, exact: true }).check()
    const warning = dialog.getByText(c.downloadRemovalFilesWarning, { exact: true })
    await expect(warning).toBeVisible()
    expect(await dialog.locator('.removal-content').evaluate((content) => content.scrollWidth)).toBe(
      await dialog.locator('.removal-content').evaluate((content) => content.clientWidth),
    )
    await dialog.screenshot({ path: `test-results/ui/download-removal-${language}.png`, animations: 'disabled' })
    await submit.click()
    await expect(dialog).toHaveCount(0)
    const last = (await confirmations()).at(-1)
    expect(last.args).toMatchObject({ delete_files: true, confirmed: true, confirmed_files: true })
    await expect(history.getByText(c.downloadRemovalDeleteRequested, { exact: false })).toHaveCount(1)

    await page.evaluate(() => {
      window.removalFixture.supported = false
    })
    await open()
    await expect(mode.locator('option[value="delete"]')).toHaveJSProperty('disabled', true)
    await expect(dialog.getByText(c.downloadRemovalRtorrent, { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: c.cancel, exact: true }).click()
    await page.evaluate(() => {
      window.removalFixture.localPath = 'D:/Media/Downloads/A Film 电影.mkv'
    })
    await open()
    await mode.selectOption('delete')
    await expect(dialog.getByText('D:/Media/Downloads/A Film 电影.mkv', { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.downloadRemovalLocalWarning, { exact: true })).toBeVisible()
    await dialog.getByRole('checkbox').first().check()
    await expect(submit).toBeDisabled()
    await dialog.getByRole('checkbox', { name: c.downloadRemovalConfirmLocal, exact: true }).check()
    await expect(submit).toBeEnabled()
    await dialog.screenshot({ path: `test-results/ui/rtorrent-remove-mapped-${language}.png`, animations: 'disabled' })
    await submit.click()
    await expect(dialog).toHaveCount(0)
    expect((await confirmations()).at(-1).args).toMatchObject({ delete_files: true, confirmed_files: true })
    await page.evaluate(() => {
      const f = window.removalFixture
      const original = f.records[0]
      f.records = Array.from({ length: 21 }, (_, index) => ({
        ...original,
        id: `history-${index}`,
        download: { ...original.download, name: `History ${index}` },
      }))
    })
    await history.getByRole('button', { name: c.refresh, exact: true }).click()
    await expect(history.getByText('History 0', { exact: true })).toBeVisible()
    await history.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(history.getByText('History 20', { exact: true })).toBeVisible()
    await expect(history.getByText('History 0', { exact: true })).toHaveCount(0)
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    removalFixture: ReturnType<typeof initializeRemovalFixture>
  }
}

function initializeRemovalFixture(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const hash = 'abcdefabcdefabcdefabcdefabcdefabcdefabcd'
  const download = {
    hash,
    name: 'A Film 电影.mkv',
    progress: 0.5,
    state: 'downloading',
    size: 1024,
    speed: 0,
    content_path: '/remote/A Film 电影.mkv',
    category: 'moviepilot',
    tags: [],
  }
  const f = {
    calls: [] as FixtureCommand[],
    records: JSON.parse(sessionStorage.getItem('removals') ?? '[]'),
    fail: false,
    supported: true,
    localPath: '',
    next: Number(sessionStorage.getItem('removal-preview-sequence') ?? '0'),
    remote: true,
  }
  Object.assign(window, { removalFixture: f })
  const save = () => sessionStorage.setItem('removals', JSON.stringify(f.records))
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
        f.calls.push(request)
        const { type, args } = request
        switch (type) {
          case 'get_settings':
            return {
              tmdb_url: '',
              prowlarr_url: '',
              qbittorrent_url: 'http://127.0.0.1:8080',
              qbittorrent_username: '',
              library_path: '',
              path_mappings: [],
              language,
              theme: language === 'en' ? 'light' : 'dark',
              media_server_url: '',
              media_server_kind: 'jellyfin',
            }
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'downloads':
            return f.remote ? [download] : []
          case 'download_history':
            return { tasks: [], monitor: null }
          case 'download_removals':
            return {
              items: structuredClone(f.records.slice((args.page - 1) * 20, args.page * 20)),
              page: args.page,
              total: f.records.length,
            }
          case 'preview_download_removal': {
            const id = `preview-${++f.next}`
            sessionStorage.setItem('removal-preview-sequence', String(f.next))
            return {
              id,
              download,
              downloader_kind: f.supported ? 'qbittorrent' : 'rtorrent',
              delete_files_supported: f.supported || !!f.localPath,
              local_source_path: f.localPath || undefined,
              expires_at: '2099-01-01T00:00:00Z',
            }
          }
          case 'discard_download_removal':
            return null
          case 'confirm_download_removal': {
            if (!args.confirmed || (args.delete_files && !args.confirmed_files))
              throw { code: 'download_removal_confirmation', message: 'Consent missing' }
            if (f.fail) throw { code: 'download_removal_changed', message: 'Private stale path' }
            const record = {
              id: args.preview_id,
              download,
              downloader_kind: 'qbittorrent',
              delete_files: args.delete_files,
              state: args.delete_files ? 'removed' : 'review',
              error_code: args.delete_files ? null : 'download_removal_present',
              created_at: '2026-10-24T01:00:00Z',
              updated_at: '2026-10-24T01:00:00Z',
            }
            f.records.unshift(record)
            save()
            return record
          }
          case 'check_download_removal': {
            const record = f.records.find((r) => r.id === args.id)
            record.state = 'removed'
            record.error_code = null
            save()
            return record
          }
          default:
            return []
        }
      },
    },
  })

  return f
}
