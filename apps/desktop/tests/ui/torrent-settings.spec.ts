import { expect, test } from '@playwright/test'
import type { TorrentSettingsReview } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`review per-torrent settings and moves with partial results in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeTorrentFixture, language)
    const confirmations = () =>
      page.evaluate(() => window.torrentFixture.calls.filter((r) => r.type === 'confirm_torrent_settings'))
    const settingsButton = page.getByRole('button', {
      name: c.torrentSettingsButton.replace('{name}', 'A Film 电影.mkv'),
      exact: true,
    })
    const open = () => settingsButton.click()
    await page.goto('/')
    await navigate(page, c.downloads)
    const dialog = page.getByRole('dialog', { name: c.torrentSettingsTitle, exact: true })
    await open()
    const review = dialog.getByRole('button', { name: c.torrentSettingsPreview, exact: true })
    await review.click()
    await expect(dialog.getByRole('alert')).toHaveText(c.torrentSettingsNothing)
    await dialog.getByRole('textbox', { name: c.torrentSettingsTags, exact: false }).fill('new 中文, another')
    await dialog
      .getByRole('textbox', { name: c.torrentSettingsTrackers, exact: false })
      .fill('https://tracker.example/PRIVATE/announce')
    await dialog
      .getByRole('spinbutton', { name: c.torrentSettingsDownload.replace('{unit}', 'KiB/s'), exact: true })
      .fill('500')
    await dialog
      .getByRole('spinbutton', { name: c.torrentSettingsUpload.replace('{unit}', 'KiB/s'), exact: true })
      .fill('600')
    await dialog.getByRole('textbox', { name: c.torrentSettingsPath, exact: false }).fill('/new 中文')
    await review.click()
    const apply = dialog.getByRole('button', { name: c.torrentSettingsApply, exact: true })
    await expect(apply).toBeDisabled()
    await expect(
      dialog.getByText(c.torrentSettingsMove.replace('{source}', '/downloads').replace('{destination}', '/new 中文'), {
        exact: true,
      }),
    ).toBeVisible()
    await dialog.getByRole('checkbox', { name: c.torrentSettingsMoveConsent, exact: true }).check()
    await dialog.getByRole('button', { name: c.torrentSettingsEdit, exact: true }).click()
    await review.click()
    await expect(dialog.getByRole('checkbox')).not.toBeChecked()
    await dialog.getByRole('checkbox').check()
    await dialog.screenshot({ path: `test-results/ui/torrent-settings-${language}.png`, animations: 'disabled' })
    await apply.click()
    await expect(dialog.getByText(c.torrentSettingsAcceptedHint, { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.torrentSettingsMovePending, { exact: true })).toBeVisible()
    expect(await confirmations()).toHaveLength(1)
    const sent = (await confirmations())[0]
    expect(sent.args.confirmed_move).toBe(true)
    const preview = await page.evaluate(() =>
      window.torrentFixture.calls.filter((r) => r.type === 'preview_torrent_settings').at(-1),
    )
    expect(preview.args).toMatchObject({
      downloader_id: 'legacy',
      revision: 'revision-one',
      patch: { ratio_limit: null, seeding_time_limit: null, category: null, download_limit: 500 },
    })
    await dialog.getByRole('button', { name: c.torrentSettingsReload, exact: true }).click()
    await expect(dialog.getByRole('textbox', { name: c.torrentSettingsTags, exact: false })).toHaveValue('')
    await expect(dialog.getByRole('textbox', { name: c.torrentSettingsTrackers, exact: false })).toHaveValue('')
    await dialog.getByRole('button', { name: c.close, exact: true }).last().click()
    await expect(settingsButton).toBeFocused()
    const history = page.getByRole('region', { name: c.torrentSettingsHistory, exact: true })
    await expect(history.getByText(c.torrentSettingsMovePending, { exact: true })).toBeVisible()
    await expect(history).not.toContainText('PRIVATE')
    await history.getByRole('button', { name: c.torrentSettingsCheck, exact: true }).click()
    await expect(history.getByText(c.torrentSettingsMovePending, { exact: true })).toHaveCount(0)
    expect(await confirmations()).toHaveLength(1)
    await page.reload()
    await navigate(page, c.downloads)
    await expect(history.locator('article')).toHaveCount(1)
    expect(await confirmations()).toHaveLength(0)
    await history.getByRole('button', { name: c.torrentSettingsReopen, exact: true }).click()
    await expect(dialog.getByRole('textbox', { name: c.torrentSettingsTags, exact: false })).toHaveValue('')
    await dialog.getByRole('button', { name: c.close, exact: true }).last().click()

    await open()
    await dialog
      .getByRole('spinbutton', { name: c.torrentSettingsDownload.replace('{unit}', 'KiB/s'), exact: true })
      .fill('900')
    await review.click()
    await page.evaluate(() => {
      window.torrentFixture.stale = true
    })
    await apply.click()
    await expect(dialog.getByRole('alert')).toHaveText(c.errorTorrentSettingsChanged)
    await dialog.getByRole('button', { name: c.torrentSettingsReload, exact: true }).click()
    await expect(dialog.getByRole('button', { name: c.torrentSettingsApply, exact: true })).toHaveCount(0)
    await dialog.getByRole('button', { name: c.close, exact: true }).last().click()
    const filesButton = page.getByRole('button', {
      name: c.torrentFilesButton.replace('{name}', 'A Film 电影.mkv'),
      exact: true,
    })
    await filesButton.click()
    const files = page.getByRole('dialog', { name: c.torrentFilesTitle, exact: true })
    await expect(files.getByRole('checkbox', { name: 'Keep.mkv' })).toBeChecked()
    await expect(files.getByText('50%', { exact: true })).toBeVisible()
    await expect(files.getByRole('checkbox', { name: 'Skip.mkv' })).not.toBeChecked()
    await files.getByRole('checkbox', { name: 'Skip.mkv' }).check()
    await page.evaluate(() => {
      window.torrentFixture.unconfirmedFiles = true
    })
    await files.getByRole('button', { name: c.torrentFilesApply, exact: true }).click()
    await expect(files.getByRole('alert')).toHaveText(c.errorTorrentFilesUnconfirmed)
    await expect(files.getByRole('button', { name: c.torrentFilesApply, exact: true })).toHaveCount(0)
    await files.screenshot({ path: `test-results/ui/torrent-files-reload-${language}.png`, animations: 'disabled' })
    await files.getByRole('button', { name: c.torrentFilesReload, exact: true }).click()
    await expect(files.getByRole('checkbox', { name: 'Skip.mkv' })).not.toBeChecked()
    await files.getByRole('checkbox', { name: 'Skip.mkv' }).check()
    await files.getByRole('button', { name: c.torrentFilesApply, exact: true }).click()
    await expect(files.getByRole('checkbox', { name: 'Skip.mkv' })).toBeChecked()
    await files.screenshot({ path: `test-results/ui/torrent-files-${language}.png`, animations: 'disabled' })
    const fileCall = await page.evaluate(() =>
      window.torrentFixture.calls.find((item) => item.type === 'set_torrent_content'),
    )
    expect(fileCall?.args).toMatchObject({ hash: 'a'.repeat(40), wanted: [0, 1], confirmed: true })
    await page.keyboard.press('Escape')
    await expect(filesButton).toBeFocused()
    await page.evaluate(() => {
      window.torrentFixture.unsupported = true
    })
    await open()
    await expect(dialog.getByRole('alert')).toHaveText(c.errorTorrentSettingsUnsupported)
    await expect(review).toHaveCount(0)
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    torrentFixture: ReturnType<typeof initializeTorrentFixture>
  }
}

function initializeTorrentFixture(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const download = {
    hash: 'a'.repeat(40),
    name: 'A Film 电影.mkv',
    progress: 0.5,
    state: 'downloading',
    size: 1024,
    speed: 0,
    content_path: '/downloads/A Film 电影.mkv',
    category: 'moviepilot',
    tags: ['moviepilot-task'],
  }
  const current = {
    download,
    save_path: '/downloads',
    speed_unit: 'KiB/s',
    download_limit: 100,
    upload_limit: 0,
    ratio_limit: 2.5,
    seeding_time_limit: 60,
    seeding_time_kind: 'total',
    capabilities: ['tags', 'trackers', 'download_limit', 'upload_limit', 'category', 'seeding_policy', 'save_path'],
    tracker_count: 1,
    revision: 'revision-one',
  }
  const f = {
    current,
    calls: [] as FixtureCommand[],
    records: JSON.parse(sessionStorage.getItem('torrent-settings') ?? '[]'),
    next: 0,
    stale: false,
    unsupported: false,
    unconfirmedFiles: false,
    review: null as TorrentSettingsReview | null,
  }
  Object.assign(window, { torrentFixture: f })
  const save = () => sessionStorage.setItem('torrent-settings', JSON.stringify(f.records))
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
          case 'downloader_connections':
            return { instances: [], default_id: null }
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'downloads':
            return [download]
          case 'download_history':
            return { tasks: [], monitor: null }
          case 'torrent_settings': {
            if (f.unsupported) throw { code: 'torrent_settings_unsupported', message: 'No settings support' }
            return structuredClone(f.current)
          }
          case 'preview_torrent_settings': {
            const operations: string[] = []
            const p = args.patch
            if (p.tags.length) operations.push('tags')
            if (p.trackers.length) operations.push('trackers')
            if (p.download_limit !== null) operations.push('download_limit')
            if (p.upload_limit !== null) operations.push('upload_limit')
            if (p.category !== null) operations.push('category')
            if (p.ratio_limit !== null || p.seeding_time_limit !== null) operations.push('seeding_policy')
            if (p.save_path !== null) operations.push('save_path')
            f.review = {
              id: `review-${++f.next}`,
              downloader_id: null,
              current,
              operations,
              destination: p.save_path,
              expires_at: '2099-01-01T00:00:00Z',
            }
            return structuredClone(f.review)
          }
          case 'discard_torrent_settings':
            return null
          case 'confirm_torrent_settings': {
            if (f.stale) throw { code: 'torrent_settings_changed', message: 'Private endpoint changed' }
            const record = {
              id: args.review_id,
              downloader_id: null,
              hash: download.hash,
              name: download.name,
              operations: f.review.operations.map((operation: string) => ({
                operation,
                state: operation === 'upload_limit' ? 'review' : 'accepted',
                error_code: operation === 'upload_limit' ? 'timeout' : null,
              })),
              destination: f.review.destination,
              move_pending: !!f.review.destination,
              created_at: '2026-10-24T01:00:00Z',
              updated_at: '2026-10-24T01:00:00Z',
            }
            f.records.unshift(record)
            save()
            return structuredClone(record)
          }
          case 'torrent_settings_history':
            return {
              items: f.records.slice((args.page - 1) * 20, args.page * 20),
              page: args.page,
              total: f.records.length,
            }
          case 'check_torrent_settings': {
            const item = f.records.find((r) => r.id === args.id)
            item.move_pending = false
            save()
            return item
          }
          case 'torrent_content':
            return {
              hash: args.hash,
              revision: 'a'.repeat(64),
              read_at: '2099-01-01T00:00:00Z',
              files: [
                { index: 0, name: 'Keep.mkv', size: 3, priority: 1, progress_percent: 50 },
                { index: 1, name: 'Skip.mkv', size: 5, priority: 0 },
              ],
            }
          case 'set_torrent_content':
            if (f.unconfirmedFiles) {
              f.unconfirmedFiles = false
              throw { code: 'torrent_files_unconfirmed' }
            }
            return {
              hash: args.hash,
              revision: 'b'.repeat(64),
              read_at: '2099-01-01T00:00:00Z',
              files: args.wanted.map((index: number) => ({
                index,
                name: index === 0 ? 'Keep.mkv' : 'Skip.mkv',
                size: 3,
                priority: 1,
                progress_percent: index === 0 ? 50 : 0,
              })),
            }
          default:
            return []
        }
      },
    },
  })

  return f
}
