import { expect, test } from '@playwright/test'
import type { ScrapePlan, ScrapeResult } from '../../src/shared/api/generated'
import type { CommandPayload } from './fixtures'
import { navigate, resolvedToken } from './navigate'

test('preview sidecars, preserve existing metadata, and resume a failed scrape across language changes', async ({
  page,
}) => {
  const errors: string[] = []
  page.on('pageerror', (e) => errors.push(e.message))
  await page.addInitScript(() => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
    const media = {
      imdb_id: null,
      original_language: null,
      facts: {},
      id: 42,
      kind: 'tv',
      title: 'A Show',
      original_title: 'A Show',
      year: '2026',
      overview: '',
      poster: null,
      backdrop: null,
      rating: 8,
    }
    const source = 'C:\\Media\\A Show\\Season 01\\A.Show.S01E02E04.mkv'
    const item = {
      location: null,
      classification: null,
      id: 'item',
      media,
      path: source,
      added_at: '2026-10-21T00:00:00Z',
      recognition: {
        rule_priority: null,
        rule_facts: null,
        title: 'A Show',
        year: 2026,
        season: 1,
        episodes: [2, 4],
        resolution: 1080,
        source: 'webdl',
        proper: false,
      },
      availability: 'present',
      checked_at: null,
    }
    let plans: ScrapePlan[] = [],
      history: ScrapeResult[] = [],
      attempts = 0
    const plan = {
      id: 'plan',
      item_id: 'item',
      media,
      source,
      language: 'zh-Hans',
      created_at: '2026-10-21T00:00:00Z',
      entries: [
        {
          id: 'nfo',
          path: source.replace('.mkv', '.nfo'),
          kind: 'episode_nfo',
          disposition: 'create',
          nfo_text:
            '<?xml version="1.0"?><episodedetails><title>A &amp; B</title><episode>2</episode></episodedetails><episodedetails><episode>4</episode></episodedetails>',
          image_url: null,
        },
        {
          id: 'show',
          path: 'C:\\Media\\A Show\\tvshow.nfo',
          kind: 'show_nfo',
          disposition: 'preserve',
          nfo_text: '<tvshow><title>A Show</title></tvshow>',
          image_url: null,
        },
        {
          id: 'thumb',
          path: source.replace('.mkv', '-thumb.jpg'),
          kind: 'thumb',
          disposition: 'create',
          nfo_text: null,
          image_url: 'https://image.tmdb.org/t/p/w1280/test.jpg',
        },
      ],
    }
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {
        transformCallback: () => 1,
        invoke: async (cmd: string, payload: CommandPayload) => {
          if (cmd === 'server_selection') {
            const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
            const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
            return {
              target: 'local',
              endpoint: null,
              session: { target: 'local', endpoint: null, generation: 1, settings },
            }
          }
          if (cmd === 'plugin:event|listen') return 1
          if (cmd === 'plugin:event|unlisten') return
          const request = payload.command
          switch (request.type) {
            case 'get_settings':
              return {
                tmdb_url: 'https://api.themoviedb.org/3',
                prowlarr_url: '',
                qbittorrent_url: '',
                qbittorrent_username: '',
                library_path: 'C:\\Media',
                path_mappings: [],
                language: 'zh-Hans',
                theme: 'dark',
                media_server_url: '',
                media_server_kind: 'jellyfin',
              }
            case 'secret_status':
              return { tmdb_token: true }
            case 'dashboard':
              return { subscriptions: 0, library_items: 1, active_jobs: 0, recent_jobs: [] }
            case 'library':
              return [copy(item)]
            case 'library_inventory':
              return { files: [], last_scan: null }
            case 'scrape_plans':
              return copy(plans)
            case 'scrape_history':
              return copy(history)
            case 'preview_scrape':
              ;(window as unknown as { __scrapeOptions: unknown }).__scrapeOptions = copy(request.args)
              plans = [copy(plan)]
              return copy(plan)
            case 'execute_scrape': {
              attempts++
              if (attempts === 1) throw { code: 'artwork_invalid', message: 'Provider returned HTML', retryable: false }
              const result = {
                id: 'plan',
                job_id: 'j1',
                item_id: 'item',
                created: [plan.entries[0].path, plan.entries[2].path],
                preserved: [plan.entries[1].path],
                replaced: [],
                completed_at: '2026-10-21T00:00:00Z',
              }
              plans = []
              history = [result]
              return copy(result)
            }
            case 'discard_scrape_plan':
              plans = []
              return
            case 'jobs':
              return []
            default:
              return []
          }
        },
      },
    })
  })
  await page.goto('/')
  await navigate(page, '媒体库')
  await page.getByRole('button', { name: '刮削 A Show 的元数据', exact: true }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByRole('heading', { name: '刮削元数据', exact: true })).toBeVisible()
  await expect(dialog).toHaveCSS('background-color', await resolvedToken(page, '--surface'))
  await dialog.getByRole('checkbox', { name: '同时生成剧集与季的元数据', exact: true }).check()
  await dialog.getByRole('textbox', { name: '剧集根目录', exact: true }).fill('C:\\Media\\A Show')
  await dialog.getByRole('button', { name: '预览元数据文件', exact: true }).click()
  expect(await page.evaluate(() => (window as unknown as { __scrapeOptions: unknown }).__scrapeOptions)).toEqual({
    item_id: 'item',
    options: {
      all_season_artwork: false,
      nfo: true,
      artwork: true,
      series_root: 'C:\\Media\\A Show',
      replace_existing: false,
    },
  })
  await expect(dialog.getByText('保留已有文件', { exact: true })).toBeVisible()
  await dialog.getByText('查看 NFO 内容', { exact: true }).first().click()
  await expect(dialog.locator('pre').first()).toContainText('<episode>4</episode>')
  await expect(dialog.locator('episodedetails')).toHaveCount(0)
  await page.screenshot({ path: 'test-results/ui/scrape-preview-zh-Hans-dark.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: '保存元数据文件', exact: true }).click()
  await expect(dialog.getByRole('alert')).toContainText('来源图片不是有效的 JPEG/PNG')
  await dialog.getByRole('button', { name: '关闭', exact: true }).click()
  await expect(page.getByRole('heading', { name: '待处理的元数据预览', exact: true })).toBeVisible()
  await navigate(page, '外观与语言')
  await page.getByRole('combobox', { name: '语言', exact: true }).selectOption('en')
  await page.getByRole('combobox', { name: 'Theme', exact: true }).selectOption('light')
  await navigate(page, 'Library')
  await page.getByRole('button', { name: 'Review / resume', exact: true }).click()
  await expect(dialog).toHaveCSS('background-color', await resolvedToken(page, '--surface'))
  await expect(dialog.getByText('Metadata language: 简体中文', { exact: true })).toBeVisible()
  await expect(dialog.getByText('Preserve existing', { exact: true })).toBeVisible()
  await dialog.getByRole('button', { name: 'Save sidecars', exact: true }).click()
  await expect(dialog.getByRole('status')).toContainText('Metadata sidecars saved')
  await expect(
    dialog.getByText('2 sidecars saved · 0 replaced with backup · 1 existing sidecars preserved', {
      exact: true,
    }),
  ).toBeVisible()
  await dialog.getByRole('button', { name: 'Close', exact: true }).last().click()
  await expect(page.getByRole('heading', { name: 'Pending metadata previews', exact: true })).not.toBeVisible()
  await expect(page.getByRole('heading', { name: 'Metadata history', exact: true })).toBeVisible()
  expect(errors).toEqual([])
})
