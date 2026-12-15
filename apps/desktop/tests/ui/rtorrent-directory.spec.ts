import { expect, test } from '@playwright/test'
import type { TorrentSettingsReview } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`rTorrent directory-only review, consent and observed paths in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans,
      errors: string[] = []
    page.on('pageerror', (e) => errors.push(e.message))
    page.on('console', (m) => {
      if (m.text().includes('[intlify]')) errors.push(m.text())
    })
    await page.addInitScript(initializeRtDirectory, language)
    await page.goto('/')
    await navigate(page, c.downloads)
    await page
      .getByRole('button', { name: c.torrentSettingsButton.replace('{name}', 'Original.Season 电影'), exact: true })
      .click()
    const dialog = page.getByRole('dialog', { name: c.torrentSettingsTitle, exact: true })
    await expect(dialog.getByText(c.torrentWarning_directory_uses_torrent_folder, { exact: true })).toBeVisible()
    await expect(dialog.locator('code').filter({ hasText: '/downloads/Renamed.Root' })).toBeVisible()
    const directory = dialog.getByRole('textbox', { name: c.torrentSettingsRebindPath, exact: false })
    await expect(directory).toHaveValue('/downloads')
    await expect(dialog.getByRole('textbox', { name: c.torrentSettingsPath, exact: false })).toHaveCount(0)
    await directory.fill('/existing 中文')
    await dialog.getByRole('button', { name: c.torrentSettingsPreview, exact: true }).click()
    const apply = dialog.getByRole('button', { name: c.torrentSettingsApply, exact: true })
    await expect(apply).toBeDisabled()
    await expect(
      dialog.getByText(
        c.torrentSettingsRebindReview.replace('{source}', '/downloads').replace('{destination}', '/existing 中文'),
      ),
    ).toBeVisible()
    await expect(dialog.getByRole('checkbox', { name: c.torrentSettingsMoveConsent, exact: true })).toHaveCount(0)
    await dialog.getByRole('checkbox', { name: c.torrentSettingsRebindConsent, exact: true }).check()
    await dialog.getByRole('button', { name: c.torrentSettingsEdit, exact: true }).click()
    await dialog.getByRole('button', { name: c.torrentSettingsPreview, exact: true }).click()
    await expect(dialog.getByRole('checkbox')).not.toBeChecked()
    await dialog.getByRole('checkbox').check()
    await dialog.screenshot({ path: `test-results/ui/rtorrent-directory-${language}.png`, animations: 'disabled' })
    await apply.click()
    await expect(dialog.getByText(c.torrentSettingsRebindPending, { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: c.close, exact: true }).last().click()
    const history = page.getByRole('region', { name: c.torrentSettingsHistory, exact: true })
    await history.getByRole('button', { name: c.torrentSettingsRebindCheck, exact: true }).click()
    await expect(history.getByText(c.torrentSettingsRebindPending, { exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.rtDirectory.ready = true
    })
    await history.getByRole('button', { name: c.torrentSettingsRebindCheck, exact: true }).click()
    await expect(history.getByText(c.torrentSettingsRebindPending, { exact: true })).toHaveCount(0)
    const sent = await page.evaluate(() =>
      window.rtDirectory.calls.filter((c) => c.type === 'preview_torrent_settings').at(-1),
    )
    expect(sent.args.patch).toMatchObject({ rebind_directory: '/existing 中文', save_path: null })
    expect(
      await page.evaluate(() => window.rtDirectory.calls.filter((c) => c.type === 'confirm_torrent_settings')),
    ).toHaveLength(1)
    await page.reload()
    await navigate(page, c.downloads)
    await expect(history.locator('article')).toHaveCount(1)
    expect(
      await page.evaluate(() => window.rtDirectory.calls.filter((c) => c.type === 'confirm_torrent_settings')),
    ).toHaveLength(0)
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    rtDirectory: ReturnType<typeof initializeRtDirectory>
  }
}

function initializeRtDirectory(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const download = {
    hash: 'f'.repeat(40),
    name: 'Original.Season 电影',
    progress: 1,
    state: 'pausedUP',
    size: 1024,
    speed: 0,
    content_path: '/downloads/Renamed.Root',
    category: 'moviepilot',
    tags: ['moviepilot'],
  }
  const current = {
    download,
    save_path: '/downloads',
    directory_location: { directory: '/downloads/Renamed.Root', multi_file: true, confirmed: true },
    speed_unit: 'KiB/s',
    download_limit: 0,
    upload_limit: 0,
    ratio_limit: -1,
    seeding_time_limit: -1,
    seeding_time_kind: 'total',
    capabilities: ['tags', 'rebind_directory'],
    tracker_count: 0,
    revision: 'one',
    explicit_limits: [],
    warnings: ['directory_uses_torrent_folder'],
  }
  const f = {
    current,
    calls: [] as FixtureCommand[],
    records: JSON.parse(sessionStorage.getItem('rt-directory-history') ?? '[]'),
    review: null as TorrentSettingsReview | null,
    ready: false,
    stale: false,
  }
  Object.assign(window, { rtDirectory: f })
  const save = () => sessionStorage.setItem('rt-directory-history', JSON.stringify(f.records))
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
        if (command.startsWith('plugin:')) return 1
        const { type, args } = payload.command
        f.calls.push(structuredClone(payload.command))
        switch (type) {
          case 'get_settings':
            return {
              downloader_kind: 'rtorrent',
              rtorrent_url: 'http://127.0.0.1/RPC2',
              rtorrent_username: '',
              tmdb_url: '',
              prowlarr_url: '',
              library_path: '',
              path_mappings: [],
              language,
              theme: language === 'en' ? 'light' : 'dark',
              media_server_kind: 'jellyfin',
              media_server_url: '',
            }
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'downloads':
            return [download]
          case 'download_history':
            return { tasks: [], monitor: null }
          case 'downloader_connections':
            return { instances: [], default_id: null }
          case 'torrent_settings':
            return structuredClone(current)
          case 'preview_torrent_settings': {
            if (f.stale) throw { code: 'torrent_settings_changed', message: 'changed' }
            f.review = {
              id: 'directory-review',
              downloader_id: null,
              current: structuredClone(current),
              operations: ['rebind_directory'],
              destination: args.patch.rebind_directory,
              rename_root: null,
              source: null,
              expires_at: '2099-01-01T00:00:00Z',
            }
            return structuredClone(f.review)
          }
          case 'discard_torrent_settings':
            return null
          case 'confirm_torrent_settings': {
            if (!args.confirmed_move) throw { code: 'torrent_rebind_confirmation', message: 'confirm' }
            const record = {
              id: f.review.id,
              downloader_id: null,
              hash: download.hash,
              name: download.name,
              operations: [{ operation: 'rebind_directory', state: 'accepted', error_code: null }],
              destination: f.review.destination,
              rename_root: null,
              source: null,
              move_pending: true,
              created_at: '2026-10-24T10:00:00Z',
              updated_at: '2026-10-24T10:00:00Z',
            }
            f.records = [record]
            save()
            return structuredClone(record)
          }
          case 'torrent_settings_history':
            return { items: f.records, page: 1, total: f.records.length }
          case 'check_torrent_settings':
            f.records[0].move_pending = !f.ready
            save()
            return structuredClone(f.records[0])
          default:
            return []
        }
      },
    },
  })

  return f
}
