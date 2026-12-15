import { expect, test } from '@playwright/test'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans']) {
  test(`search, page and remove organization records in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await page.addInitScript(initializeOrganizationFixture, { language, theme: 'system' })
    await page.goto('/')
    const day = '2026-12-01'
    const dayButton = language === 'en' ? `View organization history for ${day}` : `查看 ${day} 的整理记录`
    await page.getByRole('button', { name: dayButton, exact: true }).click()
    const table = page.getByRole('table', { name: c.organizationHistory, exact: true })
    await expect(table.getByText(`${day} 1`, { exact: true })).toBeVisible()
    await page
      .locator('.history-search')
      .getByRole('button', { name: new RegExp(day) })
      .click()
    await expect(table.getByText('A Film 1', { exact: true })).toBeVisible()
    const remove = page.getByRole('button', { name: c.organizationHistoryRemove, exact: true })
    await expect(remove).toBeDisabled()
    await table.getByRole('checkbox', { name: c.organizationHistorySelectPage, exact: true }).check()
    await expect(remove).toBeEnabled()
    await page.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(table.getByText('A Film 2', { exact: true })).toBeVisible()
    await expect(remove).toBeDisabled()
    const query = page.getByRole('searchbox', { name: c.organizationHistoryQuery, exact: true })
    await query.fill('New title')
    await query.press('Enter')
    await expect(table.getByText('New title 1', { exact: true })).toBeVisible()
    await expect(table.getByText('A Film 2', { exact: true })).toHaveCount(0)
    await page.screenshot({ path: `test-results/ui/organization-history-${language}.png`, animations: 'disabled' })
    const select = c.organizationHistorySelect.replace('{title}', 'New title 1')
    await table.getByRole('checkbox', { name: select, exact: true }).check()
    const colorScheme = language === 'en' ? 'light' : 'dark'
    await page.emulateMedia({ colorScheme })
    await page.locator('.organization-history').screenshot({
      path: `test-results/ui/organization-history-action-${language}.png`,
      animations: 'disabled',
    })
    const organize = page.getByRole('button', { name: c.organizationHistoryOrganizeAgain, exact: true })
    await organize.click()
    const transfer = page.getByRole('dialog', { name: c.storageTransfer, exact: true })
    await expect(transfer.getByText('Release.mkv', { exact: true })).toBeVisible()
    await expect(transfer.getByRole('checkbox', { name: c.storageOrganizeMedia })).toBeChecked()
    const savedMatches = transfer.getByRole('checkbox', { name: c.storageOrganizeUseHistory, exact: true })
    await expect(savedMatches).not.toBeChecked()
    await savedMatches.check()
    await expect(transfer.getByRole('checkbox', { name: c.storageOrganizeChooseTitle, exact: true })).toBeDisabled()
    await transfer.getByRole('button', { name: c.storageOrganizeReview }).click()
    await expect(transfer.getByRole('status')).toContainText('Release.mkv → Movies / A Film.mkv')
    await transfer.screenshot({
      path: `test-results/ui/organization-history-transfer-${language}.png`,
      animations: 'disabled',
    })
    await transfer.getByRole('button', { name: c.storageOrganizeCopy }).click()
    await expect(page.getByText(c.statusQueued, { exact: true })).toBeVisible()
    await expect(transfer).toBeHidden()
    await table.getByRole('checkbox', { name: select, exact: true }).check()
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      await page.screenshot({
        path: `test-results/ui/organization-history-remove-${language}-${colorScheme}.png`,
        animations: 'disabled',
      })
    }
    page.once('dialog', (dialog) => dialog.dismiss())
    await remove.click()
    await expect(table.getByText('New title 1', { exact: true })).toBeVisible()
    expect(await page.evaluate(() => window.organizationFixture.calls.map((call) => call.type))).toEqual([
      'organization_history_sources',
      'review_storage_organization',
      'execute_storage_organization',
    ])
    const calls = await page.evaluate(() => window.organizationFixture.calls)
    expect(calls.find((call) => call.type === 'review_storage_organization')).toMatchObject({
      request: { history_ids: ['record-1'] },
    })
    page.once('dialog', (dialog) => dialog.accept())
    await remove.click()
    await expect(page.getByText(c.organizationHistoryEmpty, { exact: true })).toBeVisible()
    expect(await page.evaluate(() => window.organizationFixture.calls.slice(-1))).toEqual([
      { type: 'remove_organization_history', ids: ['record-1'], confirmed: true },
    ])
  })

  test(`review matched subtitles and collisions before organization in ${language}`, async ({ page }) => {
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.addInitScript(initializeOrganizationFixture, { language, theme: 'system' })
    await page.goto('/')
    const zh = language === 'zh-Hans'
    await navigate(page, zh ? '下载' : 'Downloads')
    await page
      .locator('main')
      .getByRole('button', { name: zh ? '整理' : 'Organize', exact: true })
      .click()
    const dialog = page.getByRole('dialog')
    await dialog.getByRole('button', { name: zh ? '搜索' : 'Search', exact: true }).click()
    await dialog.getByRole('radio', { name: 'A Film 2026', exact: true }).check()
    const minimum = dialog.getByRole('spinbutton', {
      name: zh ? '视频最小大小（MiB）' : 'Minimum video size (MiB)',
      exact: true,
    })
    await expect(minimum).toHaveValue('')
    const previewFiles = dialog.getByRole('button', { name: zh ? '预览文件' : 'Preview files', exact: true })
    await minimum.fill('-1')
    await expect(previewFiles).toBeDisabled()
    await minimum.fill('100')
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      await expect(page.locator('html')).toHaveCSS('color-scheme', colorScheme)
      await dialog.screenshot({
        path: `test-results/ui/organization-minimum-size-${language}-${colorScheme}.png`,
        animations: 'disabled',
      })
    }
    await dialog.screenshot({
      path: `test-results/ui/organization-match-${language}.png`,
      animations: 'disabled',
    })
    await previewFiles.click()
    expect(await page.evaluate(() => window.organizationFixture.minimumSize)).toBe(100)
    const preview = dialog.getByRole('region', { name: zh ? '整理预览' : 'Organization preview', exact: true })
    await expect(
      preview.getByText(zh ? '视频：1 · 字幕：1' : 'Videos: 1 · Subtitles: 1', { exact: true }),
    ).toBeVisible()
    await expect(preview.getByRole('heading', { name: zh ? '字幕' : 'Subtitle', exact: true })).toBeVisible()
    await expect(
      preview.locator('[data-kind="subtitle"]').getByText('/Downloads/Release.mkv', { exact: true }),
    ).toBeVisible()
    await expect(preview.getByText('/Media/A Film.zh-Hans.srt', { exact: true })).toBeVisible()
    for (const reason of zh
      ? [
          '未找到匹配的视频',
          '多个视频可能与该字幕匹配',
          'VobSub 的 .idx/.sub 文件不完整',
          '字幕超过 256 MiB',
          '目标文件名无法跨平台使用',
        ]
      : [
          'No matching video was found',
          'More than one video could own this subtitle',
          'The VobSub .idx/.sub pair is incomplete',
          'The subtitle exceeds 256 MiB',
          'The destination filename is not portable',
        ]) {
      await expect(preview.getByText(reason, { exact: false })).toBeVisible()
    }
    const confirm = dialog.getByRole('button', { name: zh ? '确认整理' : 'Confirm organization', exact: true })
    await expect(confirm).toBeDisabled()
    expect(await page.evaluate(() => window.organizationFixture.calls)).toEqual([])
    await dialog.screenshot({ path: `test-results/ui/organization-preview-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: zh ? '取消' : 'Cancel', exact: true }).click()
    await page.evaluate(() => {
      window.organizationFixture.collision = false
    })
    await dialog.getByRole('button', { name: zh ? '预览文件' : 'Preview files', exact: true }).click()
    await expect(confirm).toBeEnabled()
    await confirm.click()
    await expect(dialog).not.toBeVisible()
    expect(await page.evaluate(() => window.organizationFixture.calls)).toEqual([
      { type: 'execute_organization', plan_id: 'subtitle-plan' },
    ])
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    organizationFixture: ReturnType<typeof initializeOrganizationFixture>
  }
}

function initializeOrganizationFixture({ language, theme }: { language: string; theme?: string }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const media = {
    imdb_id: null,
    original_language: null,
    facts: {},
    id: 42,
    kind: 'movie',
    title: 'A Film',
    original_title: 'A Film',
    year: '2026',
    overview: '',
    poster: null,
    backdrop: null,
    rating: 8,
  }
  const state = {
    collision: true,
    calls: [] as FixtureCommand[],
    removed: new Set<string>(),
    minimumSize: null as number | null,
  }
  const libraryRoot = {
    id: 'library',
    kind: 'library',
    name: '',
    path: '/Media',
    available: true,
    revision: 'library-1',
    read_only: false,
  }
  const downloadsRoot = {
    ...libraryRoot,
    id: 'downloads',
    kind: 'downloads',
    path: '/Downloads',
    revision: 'downloads-1',
  }
  Object.assign(window, { organizationFixture: state })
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
        const { type, args } = payload.command
        switch (type) {
          case 'server_media_counts':
            return {
              totals: { movies: 1, shows: 0, episodes: null, music: 0 },
              monthly: { movies: 1, shows: 0, episodes: null, music: 0 },
              week: [{ date: '2026-12-01', count: 1 }],
            }
          case 'organization_history': {
            const id = `record-${args.page}`
            return {
              items: state.removed.has(id)
                ? []
                : [
                    {
                      id,
                      title: `${args.query ?? args.day ?? 'A Film'} ${args.page}`,
                      kind: 'movie',
                      organized_at: '2026-12-01T10:00:00Z',
                      source: '/Downloads/Release.mkv',
                      destination: '/Media/A Film.mkv',
                    },
                  ],
              page: args.page,
              pages: 2,
              total: 2,
            }
          }
          case 'organization_history_sources':
            state.calls.push({ type, ...args })
            return {
              root: downloadsRoot,
              entries: [{ kind: 'file', name: 'Release.mkv', path: 'Release.mkv', revision: 'release-1', size: 100 }],
            }
          case 'storage_roots':
            return [libraryRoot, downloadsRoot]
          case 'review_storage_organization':
            state.calls.push({ type, ...args })
            return {
              id: 'history-review',
              transfers: [
                {
                  revision: 'history-transfer',
                  request: { source: args.request.source, target: { directory: 'Movies', name: 'A Film.mkv' } },
                },
              ],
              skipped_paths: [],
            }
          case 'execute_storage_organization':
            state.calls.push({ type, ...args })
            return { id: 'history-job', kind: 'storage_transfer', state: 'queued' }
          case 'remove_organization_history':
            state.calls.push({ type, ...args })
            for (const id of args.ids) state.removed.add(id)
            return null
          case 'get_settings':
            return {
              tmdb_url: 'https://api.themoviedb.org/3',
              prowlarr_url: '',
              qbittorrent_url: 'http://localhost:8080',
              qbittorrent_username: 'admin',
              library_path: '/Media',
              path_mappings: [],
              language,
              theme: theme ?? (language === 'en' ? 'light' : 'dark'),
              media_server_url: '',
              media_server_kind: 'jellyfin',
            }
          case 'secret_status':
            return { qbittorrent_password: true }
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'library_inventory':
            return { files: [], last_scan: null }
          case 'downloads':
            return [
              {
                hash: '123',
                name: 'Release.mkv',
                progress: 1,
                state: 'uploading',
                size: 100,
                speed: 0,
                content_path: '/Downloads/Release.mkv',
                category: 'moviepilot',
              },
            ]
          case 'download_history':
            return { tasks: [], monitor: null }
          case 'discover':
            return [media]
          case 'preview_organization':
            state.minimumSize = args.minimum_size_mib
            return {
              id: 'subtitle-plan',
              entries: [
                // Existing saved reviews can omit kind; they remain video entries.
                {
                  source: '/Downloads/Release.mkv',
                  destination: '/Media/A Film.mkv',
                  size: 100,
                  collision: false,
                },
                {
                  kind: 'subtitle',
                  video_source: '/Downloads/Release.mkv',
                  source: '/Downloads/Release.简体.srt',
                  destination: '/Media/A Film.zh-Hans.srt',
                  size: 10,
                  collision: state.collision,
                },
              ],
              warnings: [
                'Unmatched English fallback',
                'Ambiguous English fallback',
                'Missing pair English fallback',
                'Oversized English fallback',
                'Unsafe English fallback',
              ],
              localized_warnings: ['unmatched', 'ambiguous', 'missing_pair', 'too_large', 'unsafe_name'].map(
                (reason, index) => ({
                  kind: 'subtitle_skipped',
                  filename: `/Downloads/skipped-${index}.srt`,
                  reason,
                }),
              ),
            }
          case 'execute_organization':
            state.calls.push({ type, ...args })
            return {
              id: 'job',
              kind: 'organize',
              title: 'A Film',
              state: 'completed',
              detail: 'Completed',
              created_at: '2026-10-24T00:00:00Z',
            }
          default:
            return []
        }
      },
    },
  })

  return state
}
