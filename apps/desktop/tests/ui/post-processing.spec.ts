import { expect, test } from '@playwright/test'
import type { CommandPayload, FixtureCommand, FixtureSettings } from './fixtures'
import { navigate, resolvedToken } from './navigate'

test('configure automatic processing and review saved plans in both languages and themes', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.addInitScript(initializeProcessingFixture)
  await page.goto('/')
  await navigate(page, 'Downloads')
  let panel = page.getByRole('region', { name: 'Completed-download processing', exact: true })
  await expect(panel.getByRole('button', { name: 'Process completed downloads', exact: true })).toBeDisabled()
  await panel.getByRole('button', { name: 'Open settings', exact: true }).click()
  const settings = page.getByRole('region', { name: 'Completed-download processing', exact: true })
  const interval = page.getByRole('spinbutton', { name: 'System subscription search interval (hours)', exact: true })
  await expect(interval).toHaveValue('24')
  await interval.fill('')
  await page.getByRole('button', { name: 'Save changes', exact: true }).click()
  expect(await interval.evaluate((input: HTMLInputElement) => input.validity.valueMissing)).toBe(true)
  await interval.fill('48')
  await settings
    .getByRole('switch', { name: 'Automatically organize completed MoviePilot downloads', exact: true })
    .check()
  await settings.getByRole('switch', { name: 'Save metadata after automatic organization', exact: true }).check()
  await settings.getByRole('switch', { name: 'Download tracker subtitles for movies', exact: true }).check()
  const tvSubtitles = settings.getByRole('switch', { name: 'Download tracker subtitles for TV episodes', exact: true })
  await expect(tvSubtitles).not.toBeChecked()
  await tvSubtitles.check()
  await settings.getByRole('switch', { name: 'Also download artwork', exact: true }).check()
  await settings.getByRole('switch', { name: 'Save metadata after automatic organization', exact: true }).uncheck()
  await expect(settings.getByRole('switch', { name: 'Also download artwork', exact: true })).not.toBeChecked()
  await settings.getByRole('switch', { name: 'Save metadata after automatic organization', exact: true }).check()
  await settings
    .getByRole('textbox', { name: 'TV series directory template', exact: true })
    .fill('TV/{{title}} ({{year}}) [tmdb-{{tmdbid}}]')
  await page.getByRole('button', { name: 'Save changes', exact: true }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Settings saved.' })).toBeVisible()
  await settings.screenshot({ path: 'test-results/ui/automation-controls-en.png', animations: 'disabled' })
  expect(await page.evaluate(() => window.processingFixture.settings.subscription_search_interval_hours)).toBe(48)
  expect(await page.evaluate(() => window.processingFixture.settings.postprocessing)).toMatchObject({
    enabled: true,
    scrape: true,
    artwork: false,
    site_subtitles: true,
    site_tv_subtitles: true,
  })
  await navigate(page, 'Downloads')
  panel = page.getByRole('region', { name: 'Completed-download processing', exact: true })
  await panel.getByRole('button', { name: 'Process completed downloads', exact: true }).click()
  await panel.getByRole('button', { name: 'Inspect processing', exact: true }).click()
  let dialog = page.getByRole('dialog', { name: 'Inspect processing', exact: true })
  await expect(dialog.locator('[data-kind="video"]').getByText('/Downloads/A.Film.mkv', { exact: true })).toBeVisible()
  await expect(dialog.getByText('/Media/Movies/A Film.mkv', { exact: true })).toBeVisible()
  await expect(dialog.getByText('Videos: 1 · Subtitles: 1', { exact: true })).toBeVisible()
  await expect(dialog.getByRole('heading', { name: 'Subtitle', exact: true })).toBeVisible()
  await expect(dialog.getByText('/Media/Movies/A Film.en.srt', { exact: true })).toBeVisible()
  await expect(
    dialog.getByText('Subtitle left at source: /Downloads/Unknown.srt. More than one video could own this subtitle.', {
      exact: true,
    }),
  ).toBeVisible()
  await dialog.getByRole('button', { name: 'New preview and retry', exact: true }).click()
  await expect(dialog.getByRole('button', { name: 'Cancel', exact: true })).toBeFocused()
  await expect(dialog.getByText(/Generate new previews with your saved settings/)).toBeVisible()
  await dialog.getByRole('button', { name: 'Cancel', exact: true }).press('Escape')
  await expect(dialog.getByRole('button', { name: 'New preview and retry', exact: true })).toBeFocused()
  expect(await page.evaluate(() => window.processingFixture.calls)).toEqual([{ type: 'run_postprocessing' }])
  await dialog.getByRole('button', { name: 'New preview and retry', exact: true }).click()
  await dialog.getByRole('button', { name: 'New preview and retry', exact: true }).click()
  await expect(dialog.getByRole('alert')).toContainText('Some files were already organized')
  await expect(page.locator('.toast')).toBeHidden()
  await page.screenshot({ path: 'test-results/ui/postprocess-en-light.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: 'Close', exact: true }).click()
  await navigate(page, 'Appearance & language')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '自动化规则')
  await expect(page.getByRole('switch', { name: '下载电影的站点字幕', exact: true })).toBeChecked()
  await expect(page.getByRole('switch', { name: '下载剧集的站点字幕', exact: true })).toBeChecked()
  await expect(page.getByRole('spinbutton', { name: '系统订阅搜索间隔（小时）', exact: true })).toHaveValue('48')
  await page.getByRole('region', { name: '下载完成后处理', exact: true }).screenshot({
    path: 'test-results/ui/automation-controls-zh-Hans.png',
    animations: 'disabled',
  })
  await navigate(page, '下载')
  panel = page.getByRole('region', { name: '下载完成后处理', exact: true })
  await expect(panel.getByText('部分文件已整理，请继续原方案或手动完成。', { exact: true })).toBeVisible()
  await panel.getByRole('button', { name: '查看处理详情', exact: true }).click()
  dialog = page.getByRole('dialog', { name: '查看处理详情', exact: true })
  await expect(dialog).toHaveCSS('background-color', await resolvedToken(page, '--surface'))
  await expect(dialog.getByText('视频：1 · 字幕：1', { exact: true })).toBeVisible()
  await expect(dialog.getByRole('heading', { name: '字幕', exact: true })).toBeVisible()
  await expect(
    dialog.getByText('字幕保留在源位置：/Downloads/Unknown.srt。多个视频可能与该字幕匹配。', { exact: true }),
  ).toBeVisible()
  await expect(page.locator('.toast')).toBeHidden()
  await page.screenshot({ path: 'test-results/ui/postprocess-zh-Hans-dark.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: '继续已保存的任务', exact: true }).click()
  await dialog.getByRole('button', { name: '继续已保存的任务', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  await expect(panel.getByText(/^处理完成 ·/)).toBeVisible()
  await panel.getByRole('button', { name: '查看处理详情', exact: true }).click()
  await expect(dialog.getByRole('heading', { name: '旧版本', exact: true })).toBeVisible()
  await dialog.getByRole('button', { name: '删除', exact: true }).click()
  await expect(dialog.getByText('保留 /Media/Movies/A Film - Remux.mkv', { exact: true })).toBeVisible()
  await expect(dialog.getByRole('button', { name: '取消', exact: true })).toBeFocused()
  await page.screenshot({ path: 'test-results/ui/older-versions-zh-Hans-dark.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: '取消', exact: true }).press('Escape')
  await expect(dialog.getByRole('button', { name: '删除', exact: true })).toBeFocused()
  await dialog.getByRole('button', { name: '关闭', exact: true }).click()
  await navigate(page, '外观与语言')
  await page.getByRole('combobox', { name: /^语言$/ }).selectOption('en')
  await page.getByRole('combobox', { name: 'Theme', exact: true }).selectOption('light')
  await navigate(page, 'Downloads')
  await page.getByRole('button', { name: 'Inspect processing', exact: true }).click()
  dialog = page.getByRole('dialog', { name: 'Inspect processing', exact: true })
  await dialog.getByRole('button', { name: 'Delete', exact: true }).click()
  await expect(dialog.getByText('Keep /Media/Movies/A Film - Remux.mkv', { exact: true })).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/older-versions-en-light.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: 'Delete permanently', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  expect(await page.evaluate(() => window.processingFixture.calls)).toEqual([
    { type: 'run_postprocessing' },
    { type: 'retry_postprocess', id: 'task', rebuild: true },
    { type: 'retry_postprocess', id: 'task', rebuild: false },
    {
      type: 'delete_storage_entry',
      root_id: 'library',
      root_revision: 'root',
      path: 'Movies/A Film.mkv',
      revision: 'review',
      confirmed: true,
    },
  ])
  expect(errors).toEqual([])
})

declare global {
  interface Window {
    processingFixture: ReturnType<typeof initializeProcessingFixture>
  }
}

function initializeProcessingFixture() {
  Object.defineProperty(window, 'isTauri', { value: true })
  const policy = { enabled: false, scrape: false, artwork: false, tv_series_directory: 'TV/{{title}}' }
  const state = {
    settings: {
      tmdb_url: 'https://api.themoviedb.org/3',
      prowlarr_url: '',
      qbittorrent_url: '',
      qbittorrent_username: '',
      library_path: '',
      path_mappings: [],
      language: 'en',
      theme: 'light',
      media_server_url: '',
      media_server_kind: 'jellyfin',
      media_server_sync_enabled: false,
      postprocessing: policy,
    } as FixtureSettings,
    record: {
      id: 'task',
      title: 'A Film',
      state: 'review',
      phase: 'organization',
      policy,
      context_key: 'opaque',
      organization_plan_id: 'plan',
      scrapes: [],
      job_id: 'job',
      error_code: 'collision',
      created_at: '2026-10-21T01:00:00Z',
      updated_at: '2026-10-21T01:00:00Z',
    },
    calls: [] as FixtureCommand[],
    deleted: false,
  }
  Object.assign(window, { processingFixture: state })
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
          case 'get_settings':
            return structuredClone(state.settings)
          case 'save_settings':
            state.settings = structuredClone(args.settings)
            return null
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'download_history':
            return { tasks: [], monitor: null }
          case 'postprocess_tasks':
            return [structuredClone(state.record)]
          case 'postprocess_detail':
            return {
              task: structuredClone(state.record),
              organization: {
                id: 'plan',
                entries: [
                  {
                    source: '/Downloads/A.Film.mkv',
                    destination:
                      state.record.state === 'completed'
                        ? '/Media/Movies/A Film - Remux.mkv'
                        : '/Media/Movies/A Film.mkv',
                    size: 10,
                    collision: state.record.state !== 'completed',
                  },
                  {
                    kind: 'subtitle',
                    video_source: '/Downloads/A.Film.mkv',
                    source: '/Downloads/A.Film.en.srt',
                    destination:
                      state.record.state === 'completed'
                        ? '/Media/Movies/A Film - Remux.en.srt'
                        : '/Media/Movies/A Film.en.srt',
                    size: 5,
                    collision: false,
                  },
                ],
                warnings: ['Subtitle skipped'],
                localized_warnings: [
                  { kind: 'subtitle_skipped', filename: '/Downloads/Unknown.srt', reason: 'ambiguous' },
                ],
              },
              scrapes: [],
              older_versions:
                state.record.state === 'completed' && !state.deleted
                  ? [
                      {
                        path: '/Media/Movies/A Film.mkv',
                        replacement: '/Media/Movies/A Film - Remux.mkv',
                        deletion: {
                          root_id: 'library',
                          root_revision: 'root',
                          path: 'Movies/A Film.mkv',
                          revision: 'review',
                        },
                      },
                    ]
                  : [],
            }
          case 'delete_storage_entry':
            state.calls.push({ type, ...args.request })
            state.deleted = true
            return { id: 'deletion', state: 'running' }
          case 'run_postprocessing':
            state.calls.push({ type })
            return null
          case 'retry_postprocess':
            state.calls.push({ type, ...args })
            if (args.rebuild) {
              state.record.error_code = 'postprocess_partial'
              throw { code: 'postprocess_partial', message: 'Partial files exist', retryable: false }
            }
            state.record.state = 'completed'
            state.record.phase = 'complete'
            state.record.error_code = null
            return null
          case 'skip_postprocess':
            state.record.state = 'skipped'
            return null
          default:
            return []
        }
      },
    },
  })

  return state
}
