import { expect, test } from '@playwright/test'
import type { TorrentSettingsReview } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`rTorrent speed constraints, explicit zero and journal steps in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans,
      errors: string[] = []
    page.on('pageerror', (e) => errors.push(e.message))
    page.on('console', (m) => {
      if (m.text().includes('[intlify]')) errors.push(m.text())
    })
    await page.addInitScript(initializeRtSettings, language)
    await page.goto('/')
    await navigate(page, c.downloads)
    await page
      .getByRole('button', { name: c.torrentSettingsButton.replace('{name}', 'rTorrent 电影.mkv'), exact: true })
      .click()
    const dialog = page.getByRole('dialog', { name: c.torrentSettingsTitle, exact: true })
    const down = dialog.getByRole('spinbutton', {
      name: c.torrentSettingsDownload.replace('{unit}', 'KiB/s'),
      exact: true,
    })
    const up = dialog.getByRole('spinbutton', { name: c.torrentSettingsUpload.replace('{unit}', 'KiB/s'), exact: true })
    const preview = dialog.getByRole('button', { name: c.torrentSettingsPreview, exact: true })
    await expect(dialog.getByText(c.torrentWarning_pause_for_limits)).toBeVisible()
    await down.fill('500')
    await preview.click()
    await expect(dialog.getByRole('alert')).toHaveText(c.errorRtorrentPauseRequired)
    await page.evaluate(() => {
      const c = window.rtSettings.current
      c.download.state = 'pausedDL'
      c.download_limit = 0
      c.upload_limit = 0
      c.explicit_limits = ['download_limit', 'upload_limit']
      c.warnings = [
        'global_download_unlimited',
        'global_upload_unlimited',
        'download_limit_unobserved',
        'upload_limit_unobserved',
      ]
    })
    await dialog.getByRole('button', { name: c.torrentSettingsReload, exact: true }).click()
    await expect(down).toHaveValue('')
    await expect(up).toHaveValue('')
    await expect(up).toHaveAttribute('placeholder', c.torrentSettingsChooseLimit)
    await down.fill('500')
    await preview.click()
    await expect(dialog.getByRole('alert')).toHaveText(c.errorRtorrentLimitConfirmation)
    await up.fill('0')
    await dialog.getByRole('textbox', { name: c.torrentSettingsTags, exact: false }).fill('new 中文')
    await expect(dialog.getByRole('checkbox', { name: 'moviepilot-task', exact: true })).toHaveCount(0)
    await dialog.getByRole('checkbox', { name: 'Archive', exact: true }).check()
    await dialog.screenshot({ path: `test-results/ui/rtorrent-remove-tags-${language}.png`, animations: 'disabled' })
    await preview.click()
    await expect(dialog.getByText(c.torrentSettingsActivateHint, { exact: true })).toBeVisible()
    await expect(dialog.getByRole('checkbox')).toHaveCount(0)
    await expect(dialog.getByText('0 KiB/s', { exact: true })).toBeVisible()
    const sent = await page.evaluate(() =>
      window.rtSettings.calls.filter((c) => c.type === 'preview_torrent_settings').at(-1),
    )
    expect(sent.args.patch).toMatchObject({ download_limit: 500, upload_limit: 0, tags: ['new 中文'], save_path: null })
    expect(sent.args.patch.remove_tags).toEqual(['Archive'])
    await expect(dialog.getByText(c.torrentOperation_remove_tags, { exact: true })).toBeVisible()
    await dialog.screenshot({ path: `test-results/ui/rtorrent-settings-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: c.torrentSettingsApply, exact: true }).click()
    await expect(dialog.getByText(c.errorRtorrentLimitsUnprepared, { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: c.close, exact: true }).last().click()
    const history = page.getByRole('region', { name: c.torrentSettingsHistory, exact: true })
    await expect(history).toContainText(c.torrentOperation_activate_limits)
    await page.reload()
    await navigate(page, c.downloads)
    await expect(history.locator('article')).toHaveCount(1)
    expect(
      await page.evaluate(() => window.rtSettings.calls.filter((c) => c.type === 'confirm_torrent_settings')),
    ).toHaveLength(0)
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    rtSettings: ReturnType<typeof initializeRtSettings>
  }
}

function initializeRtSettings(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const download = {
    hash: 'c'.repeat(40),
    name: 'rTorrent 电影.mkv',
    progress: 0.5,
    state: 'downloading',
    size: 1024,
    speed: 0,
    content_path: '/downloads/film.mkv',
    category: 'moviepilot',
    tags: ['moviepilot', 'moviepilot-task', 'Archive'],
  }
  const current = {
    download,
    save_path: '',
    speed_unit: 'KiB/s',
    download_limit: 100,
    upload_limit: 42,
    ratio_limit: -1,
    seeding_time_limit: -1,
    seeding_time_kind: 'total',
    capabilities: ['tags', 'remove_tags', 'download_limit', 'upload_limit'],
    tracker_count: 0,
    revision: 'one',
    explicit_limits: [] as string[],
    warnings: ['pause_for_limits'],
  }
  const f = {
    current,
    calls: [] as FixtureCommand[],
    records: JSON.parse(sessionStorage.getItem('rt-history') ?? '[]'),
    review: null as TorrentSettingsReview | null,
  }
  Object.assign(window, { rtSettings: f })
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
            return [current.download]
          case 'download_history':
            return { tasks: [], monitor: null }
          case 'downloader_connections':
            return { instances: [], default_id: null }
          case 'torrent_settings':
            return structuredClone(current)
          case 'preview_torrent_settings': {
            if (current.download.state === 'downloading') throw { code: 'rtorrent_pause_required', message: 'Pause' }
            if (args.patch.upload_limit === null) throw { code: 'rtorrent_limit_confirmation', message: 'Hidden' }
            f.review = {
              id: 'rt-review',
              downloader_id: null,
              current: structuredClone(current),
              operations: ['prepare_download_limit', 'prepare_upload_limit', 'activate_limits', 'tags', 'remove_tags'],
              destination: null,
              rename_root: null,
              source: null,
              expires_at: '2099-01-01T00:00:00Z',
            }
            return structuredClone(f.review)
          }
          case 'discard_torrent_settings':
            return null
          case 'confirm_torrent_settings': {
            const item = {
              id: f.review.id,
              downloader_id: null,
              hash: download.hash,
              name: download.name,
              operations: f.review.operations.map((operation: string, index: number) => ({
                operation,
                state: index === 1 ? 'review' : index === 2 ? 'skipped' : 'accepted',
                error_code: index === 2 ? 'rtorrent_limits_unprepared' : null,
              })),
              destination: null,
              rename_root: null,
              source: null,
              move_pending: false,
              created_at: '2026-10-24T01:00:00Z',
              updated_at: '2026-10-24T01:00:00Z',
            }
            f.records = [item]
            sessionStorage.setItem('rt-history', JSON.stringify(f.records))
            return structuredClone(item)
          }
          case 'torrent_settings_history':
            return { items: f.records, page: 1, total: f.records.length }
          default:
            return []
        }
      },
    },
  })

  return f
}
