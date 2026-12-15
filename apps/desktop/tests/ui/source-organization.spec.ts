import { expect, test } from '@playwright/test'
import type { TorrentSettingsReview } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`classify source directories and review root renaming in ${language}`, async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 1120 })
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeSourceFixture, language)
    await page.goto('/')
    const openDownloads = async () => {
      await navigate(page, c.downloads)
    }
    await openDownloads()
    const dialog = page.getByRole('dialog', { name: c.torrentSettingsTitle, exact: true })
    const open = async () => {
      await page
        .getByRole('button', { name: c.torrentSettingsButton.replace('{name}', 'Film.2026.1080p'), exact: true })
        .click()
      await dialog.getByRole('button', { name: c.sourceTitle, exact: true }).click()
      await expect(dialog.getByRole('button', { name: c.sourcePreview, exact: true })).toBeEnabled()
    }
    await open()
    const editor = dialog.getByRole('region', { name: c.sourceTitle, exact: true })
    await editor.getByRole('button', { name: c.sourceDirectories, exact: true }).click()
    await editor.getByRole('button', { name: c.sourceAdd, exact: true }).click()
    await editor.getByRole('textbox', { name: c.sourceDirectoryName, exact: true }).fill('Movies 电影')
    await editor.getByRole('textbox', { name: c.sourceDirectoryPath, exact: true }).fill('/classified')
    await editor.getByRole('spinbutton', { name: c.sourcePriority, exact: true }).fill('10')
    await editor.getByRole('checkbox', { name: c.sourceTypeFolder, exact: true }).check()
    await editor.getByRole('checkbox', { name: c.sourceCategoryFolder, exact: true }).check()
    await expect(editor.getByRole('button', { name: c.sourcePreview, exact: true })).toBeDisabled()
    await editor.getByRole('button', { name: c.sourceSave, exact: true }).click()
    await expect(editor.getByRole('status')).toHaveText(c.sourceSaved)
    await dialog.screenshot({ path: `test-results/ui/source-directories-${language}.png`, animations: 'disabled' })
    await editor.getByRole('button', { name: c.sourceDirectories, exact: true }).click()
    await editor.getByRole('checkbox', { name: c.sourceRename, exact: true }).check()
    await editor.getByRole('combobox', { name: c.sourceKind, exact: true }).selectOption('movie')
    await editor.getByRole('spinbutton', { name: c.sourceMediaId, exact: true }).fill('42')
    await editor.getByRole('combobox', { name: c.sourceCategory, exact: true }).selectOption('films')
    await editor.getByRole('button', { name: c.sourcePreview, exact: true }).click()
    const apply = dialog.getByRole('button', { name: c.torrentSettingsApply, exact: true })
    await expect(apply).toBeDisabled()
    await expect(dialog.getByText('Release.v1 → Film 电影 (2026)', { exact: true })).toBeVisible()
    await expect(dialog.getByText('/classified/movie/Films 电影', { exact: true })).toBeVisible()
    const calls = await page.evaluate(() => window.organizationSourceFixture.calls)
    expect(calls.findLast((r) => r.type === 'preview_source_organization').args.request).toMatchObject({
      media_id: 42,
      media_kind: 'movie',
      category_id: 'films',
      smart_rename: true,
      downloader_id: 'legacy',
      revision: 'torrent-revision',
    })
    expect(calls.filter((r) => r.type === 'confirm_torrent_settings')).toHaveLength(0)
    await dialog.getByRole('checkbox', { name: c.sourceConsent, exact: true }).check()
    await dialog.screenshot({ path: `test-results/ui/source-organization-${language}.png`, animations: 'disabled' })
    await page.evaluate(() => {
      window.organizationSourceFixture.stale = true
    })
    await apply.click()
    await expect(dialog.getByRole('alert')).toHaveText(c.errorSourcePolicyChanged)
    await dialog.getByRole('button', { name: c.torrentSettingsEdit, exact: true }).click()
    await editor.getByRole('button', { name: c.sourcePreview, exact: true }).click()
    await expect(dialog.getByRole('checkbox', { name: c.sourceConsent, exact: true })).not.toBeChecked()
    await page.evaluate(() => {
      window.organizationSourceFixture.stale = false
    })
    await dialog.getByRole('checkbox', { name: c.sourceConsent, exact: true }).check()
    await apply.click()
    await expect(dialog.getByText(c.errorAuthentication, { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: c.close, exact: true }).last().click()
    await page.reload()
    await openDownloads()
    const history = page.getByRole('region', { name: c.torrentSettingsHistory, exact: true })
    await expect(history.getByText('Film 电影 (2026) · TMDB 42', { exact: true })).toBeVisible()
    await history.screenshot({
      path: `test-results/ui/torrent-settings-history-${language}.png`,
      animations: 'disabled',
    })
    await history.getByRole('button', { name: c.torrentSettingsCheck, exact: true }).click()
    await expect(history.getByRole('button', { name: c.torrentSettingsCheck, exact: true })).toHaveCount(0)
    // A manual root-only preview still requires consent, even with no directory move.
    await open()
    await editor.getByRole('combobox', { name: c.sourceMode, exact: true }).selectOption('manual')
    await editor.getByRole('checkbox', { name: c.sourceRename, exact: true }).check()
    await editor.getByRole('button', { name: c.sourcePreview, exact: true }).click()
    await expect(apply).toBeDisabled()
    await dialog.getByRole('button', { name: c.torrentSettingsEdit, exact: true }).click()
    await editor.getByRole('checkbox', { name: c.sourceRename, exact: true }).uncheck()
    await page.evaluate(() => {
      window.organizationSourceFixture.noChange = true
    })
    await editor.getByRole('button', { name: c.sourcePreview, exact: true }).click()
    await expect(dialog.getByRole('status')).toHaveText(c.sourceNoChange)
    await expect(apply).toHaveCount(0)
    await dialog.getByRole('button', { name: c.close, exact: true }).last().click()
    await page.evaluate(() => {
      window.organizationSourceFixture.unsupported = true
    })
    await open()
    await expect(editor.getByRole('checkbox', { name: c.sourceRename, exact: true })).toBeDisabled()
    expect(errors).toEqual([])
  })
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`music acquisition source classification stays outside movie and TV in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await page.addInitScript(initializeSourceFixture, language)
    await page.goto('/')
    await navigate(page, c.downloads)
    const dialog = page.getByRole('dialog', { name: c.torrentSettingsTitle, exact: true })
    await page
      .getByRole('button', { name: c.torrentSettingsButton.replace('{name}', 'Film.2026.1080p'), exact: true })
      .click()
    await dialog.getByRole('button', { name: c.sourceTitle, exact: true }).click()
    const editor = dialog.getByRole('region', { name: c.sourceTitle, exact: true })
    await editor.getByRole('button', { name: c.sourceDirectories, exact: true }).click()
    await editor.getByRole('button', { name: c.sourceAdd, exact: true }).click()
    await editor.getByRole('textbox', { name: c.sourceDirectoryName, exact: true }).fill('Music 音乐')
    await editor.getByRole('textbox', { name: c.sourceDirectoryPath, exact: true }).fill('/classified')
    const musicDirectory = editor.locator('.source-directory').last()
    await musicDirectory.getByRole('combobox', { name: c.sourceKind, exact: true }).selectOption('music')
    await expect(musicDirectory.getByRole('combobox', { name: c.sourceCategory, exact: true })).toBeVisible()
    await musicDirectory.getByRole('combobox', { name: c.sourceCategory, exact: true }).selectOption('rock')
    await musicDirectory.getByRole('checkbox', { name: c.sourceTypeFolder, exact: true }).check()
    await musicDirectory.getByRole('checkbox', { name: c.sourceCategoryFolder, exact: true }).check()
    await editor.getByRole('button', { name: c.sourceSave, exact: true }).click()
    await editor.getByRole('combobox', { name: c.sourceMode, exact: true }).selectOption('music')
    await expect(editor.getByRole('checkbox', { name: c.sourceRename, exact: true })).toBeDisabled()
    await expect(editor.getByRole('textbox', { name: c.sourceMediaId, exact: true })).toHaveCount(0)
    await expect(editor.getByText(c.sourceMusicHint, { exact: true })).toBeVisible()
    await editor.getByRole('combobox', { name: c.sourceCategory, exact: true }).first().selectOption('rock')
    await editor.screenshot({
      path: `test-results/ui/source-organization-music-${language}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: c.sourcePreview, exact: true }).click()
    await expect(dialog.getByText('/classified/music/Rock 摇滚', { exact: true })).toBeVisible()
    const calls = await page.evaluate(() => window.organizationSourceFixture.calls)
    expect(calls.findLast((call) => call.type === 'preview_source_organization').args.request).toMatchObject({
      mode: 'music',
      target_path: null,
      media_id: null,
      media_kind: null,
      category_id: 'rock',
      smart_rename: false,
    })
  })
}

declare global {
  interface Window {
    organizationSourceFixture: ReturnType<typeof initializeSourceFixture>
  }
}

function initializeSourceFixture(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const download = {
    hash: 'c'.repeat(40),
    name: 'Film.2026.1080p',
    progress: 1,
    state: 'uploading',
    size: 4,
    speed: 0,
    content_path: '/downloads/Release.v1',
    category: 'moviepilot',
    tags: [],
  }
  const current = {
    download,
    save_path: '/downloads',
    speed_unit: 'KiB/s',
    download_limit: 0,
    upload_limit: 0,
    ratio_limit: -2,
    seeding_time_limit: -2,
    seeding_time_kind: 'total',
    capabilities: ['save_path', 'rename_root'],
    tracker_count: 0,
    revision: 'torrent-revision',
  }
  const f = {
    calls: [] as FixtureCommand[],
    policy: JSON.parse(sessionStorage.getItem('source-policy') ?? '{"revision":"","directories":[]}'),
    records: JSON.parse(sessionStorage.getItem('source-history') ?? '[]'),
    next: 0,
    review: null as TorrentSettingsReview | null,
    stale: false,
    noChange: false,
    unsupported: false,
  }
  Object.assign(window, { organizationSourceFixture: f })
  const persist = () => {
    sessionStorage.setItem('source-policy', JSON.stringify(f.policy))
    sessionStorage.setItem('source-history', JSON.stringify(f.records))
  }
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
              tmdb_url: 'http://metadata.example',
              prowlarr_url: '',
              qbittorrent_url: 'http://downloader.example',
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
          case 'torrent_settings':
            return { ...current, capabilities: f.unsupported ? ['save_path'] : current.capabilities }
          case 'source_directories':
            return structuredClone(f.policy)
          case 'classification_library':
            return {
              state: {
                policy: {
                  categories: [
                    { id: 'films', name: 'Films 电影', media_kind: 'movie', enabled: true },
                    { id: 'rock', name: 'Rock 摇滚', media_kind: 'music', enabled: true },
                  ],
                },
              },
            }
          case 'save_source_directories':
            f.policy = {
              ...args.policy,
              revision: 'policy-revision',
              directories: args.policy.directories.map((d, i: number) => ({ ...d, id: `directory-${i}` })),
            }
            persist()
            return structuredClone(f.policy)
          case 'preview_source_organization': {
            const r = args.request
            const music = r.mode === 'music'
            const category =
              music && r.category_id ? [r.category_id === 'rock' ? 'Rock 摇滚' : r.category_id] : ['Films 电影']
            const summary = {
              mode: r.mode,
              media_id: music ? null : 42,
              media_kind: music ? 'music' : 'movie',
              title: music ? 'Album 夜曲' : 'Film 电影',
              year: music ? null : '2026',
              category: music ? category : ['Films 电影'],
              directory: r.mode === 'recognize' ? 'Movies 电影' : music ? 'Music 音乐' : null,
              old_root: r.smart_rename ? 'Release.v1' : null,
              new_root: r.smart_rename ? 'Film 电影 (2026)' : null,
            }
            const target =
              r.mode === 'manual'
                ? r.target_path
                : music
                  ? `/classified/music${r.category_id ? '/Rock 摇滚' : ''}`
                  : '/classified/movie/Films 电影'
            f.review = {
              id: `source-${++f.next}`,
              downloader_id: null,
              current,
              operations: [
                ...(r.smart_rename ? ['rename_root'] : []),
                ...(target !== '/downloads' ? ['save_path'] : []),
              ],
              destination: target !== '/downloads' ? target : null,
              rename_root: r.smart_rename
                ? { old_name: 'Release.v1', new_name: 'Film 电影 (2026)', revision: 'manifest' }
                : null,
              source: summary,
              expires_at: '2099-01-01T00:00:00Z',
            }
            return {
              review: f.noChange ? null : structuredClone(f.review),
              summary,
              current_path: '/downloads',
              target_path: target,
              classification: null,
            }
          }
          case 'discard_torrent_settings':
            return null
          case 'confirm_torrent_settings': {
            if (f.stale) throw { code: 'source_policy_changed', message: 'private source policy' }
            const record = {
              id: args.review_id,
              downloader_id: null,
              hash: download.hash,
              name: download.name,
              operations: f.review.operations.map((operation: string) => ({
                operation,
                state: operation === 'save_path' ? 'review' : 'accepted',
                error_code: operation === 'save_path' ? 'authentication' : null,
              })),
              destination: f.review.destination,
              rename_root: f.review.rename_root,
              source: f.review.source,
              move_pending: true,
              created_at: '2026-10-24T01:00:00Z',
              updated_at: '2026-10-24T01:00:00Z',
            }
            f.records.unshift(record)
            persist()
            return structuredClone(record)
          }
          case 'torrent_settings_history':
            return { items: f.records, total: f.records.length, page: 1 }
          case 'check_torrent_settings': {
            const result = f.records.find((r) => r.id === args.id)
            result.move_pending = false
            persist()
            return result
          }
          default:
            return []
        }
      },
    },
  })

  return f
}
