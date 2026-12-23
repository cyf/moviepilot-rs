import { expect, test } from '@playwright/test'
import type { LibraryScanReport, RemoteLibraryFile } from '../../src/shared/api/generated'
import type { CommandPayload, FixtureLibraryFile, FixtureLibraryItem, FixtureSettings } from './fixtures'
import { navigate, resolvedToken } from './navigate'

test('scan, identify explicit episodes, and reconcile missing files in both languages and themes', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', (e) => errors.push(e.message))
  await page.emulateMedia({ colorScheme: 'dark' })
  await page.addInitScript(() => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const copy = <T>(v: T): T => JSON.parse(JSON.stringify(v))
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
    const settings: FixtureSettings = {
      tmdb_url: 'https://api.themoviedb.org/3',
      prowlarr_url: '',
      qbittorrent_url: '',
      qbittorrent_username: '',
      library_path: 'C:\\Media',
      path_mappings: [],
      language: 'en',
      theme: 'system',
      media_server_url: '',
      media_server_kind: 'jellyfin',
    }
    const movie = {
      ...media,
      id: 43,
      imdb_id: 'tt0000043',
      provider: 'tmdb' as const,
      kind: 'movie',
      title: 'A Movie',
      original_title: 'A Movie',
    }
    const file = {
      id: 'f1',
      path: 'C:\\Media\\A.Show.S01E02E04.1080p.WEB-DL.mkv',
      size: 123,
      recognition: {
        rule_priority: null,
        rule_facts: null,
        title: 'A Show',
        year: null,
        season: 1,
        episodes: [2, 4],
        resolution: 1080,
        source: 'webdl',
        proper: false,
      },
      availability: 'present',
      library_item_id: null as string | null,
      checked_at: '2026-10-21T00:00:00Z',
      signature: 'opaque-test-signature',
    }
    const remote: RemoteLibraryFile = {
      file: {
        root_id: 'remote-movies',
        root_revision: 'root-version',
        path: 'Unsorted/Film.mkv',
        revision: 'file-version',
      },
      recognition: {
        ...file.recognition,
        title: 'Film',
        year: 2026,
        season: null,
        episodes: [],
        source: 'webdl',
        part: null,
        effect: null,
        release_group: null,
        video_codec: null,
        audio_codec: null,
        web_source: null,
        fps: null,
      },
      availability: 'present',
      media: null,
    }
    let items: FixtureLibraryItem[] = [],
      files: FixtureLibraryFile[] = [],
      report: LibraryScanReport | null = null,
      scans = 0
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
              return copy(settings)
            case 'secret_status':
              return { tmdb_token: true, opensubtitles_key: true }
            case 'dashboard':
              return { subscriptions: 0, library_items: items.length, active_jobs: 0, recent_jobs: [] }
            case 'server_media_counts': {
              const counts = { movies: 0, shows: 0, episodes: null, music: 0 }
              return { totals: counts, monthly: counts, week: [] }
            }
            case 'system_activity':
              return { cpu_percent: 0, received_per_second: 0, sent_per_second: 0 }
            case 'library':
              return copy(items)
            case 'library_inventory':
              return copy({ files, last_scan: report })
            case 'scan_library': {
              scans++
              files = [copy({ ...file, availability: scans === 1 ? 'present' : 'missing' })]
              if (items.length) {
                files[0].library_item_id = items[0].id
                items[0].availability = files[0].availability
              }
              report = {
                root: 'C:\\Media',
                present: scans === 1 ? 1 : 0,
                missing: scans === 1 ? 0 : 1,
                unavailable: 0,
                unidentified: scans === 1 ? 1 : 0,
                skipped_links: 0,
                scanned_at: '2026-10-21T00:00:00Z',
              }
              return copy(report)
            }
            case 'discover':
              return [copy(request.args.kind === 'movie' ? movie : media)]
            case 'storage_roots':
              return [{ id: 'remote-movies', kind: 'remote', name: 'NAS Movies', available: true, read_only: false }]
            case 'remote_library_watch':
              return false
            case 'remote_library_inventory':
              return copy({
                root_id: remote.file.root_id,
                root_revision: remote.file.root_revision,
                scanned_at: '',
                files: [remote],
              })
            case 'identify_remote_library_file':
              if (request.args.file.revision !== remote.file.revision || request.args.file.path !== remote.file.path)
                throw { code: 'storage_changed', message: 'File changed', retryable: false }
              remote.media = copy(request.args.media)
              return copy(remote)
            case 'search_subtitles':
              ;(window as unknown as { lastSubtitleQuery: string }).lastSubtitleQuery = request.args.query
              return [{ file_id: 42, file_name: 'Film.en.srt', language: 'en', downloads: 4 }]
            case 'save_remote_library_subtitle':
              if (request.args.file.revision !== remote.file.revision || request.args.file.path !== remote.file.path)
                throw { code: 'storage_changed', message: 'File changed', retryable: false }
              return 'Unsorted/Film.en.srt'
            case 'identify_library_file': {
              ;(window as unknown as { __lastFileMatch: unknown }).__lastFileMatch = copy(request.args)
              items = [
                {
                  location: null,
                  classification: null,
                  id: 'l1',
                  media: copy(media),
                  path: file.path,
                  added_at: '2026-10-21T00:00:00Z',
                  recognition: {
                    ...copy(file.recognition),
                    season: request.args.season,
                    episodes: request.args.episodes,
                  },
                  availability: 'present',
                  checked_at: '2026-10-21T00:00:00Z',
                },
              ]
              files[0].library_item_id = 'l1'
              file.library_item_id = 'l1'
              return copy(items[0])
            }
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
  await navigate(page, 'Library')
  await page.getByRole('button', { name: 'Scan library', exact: true }).click()
  await expect(page.getByText('1 present · 0 missing · 0 unavailable · 1 unidentified', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Files needing identification', exact: true }).click()
  await page.getByRole('button', { name: 'Identify file', exact: true }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog).toBeVisible()
  await expect(dialog).toHaveCSS('background-color', await resolvedToken(page, '--surface'))
  await expect(dialog.getByRole('textbox', { name: 'Episode numbers in this file', exact: true })).toHaveValue('2,4')
  await dialog.getByRole('button', { name: 'Search', exact: true }).click()
  await dialog.getByRole('button', { name: 'A Show 2026', exact: true }).click()
  await dialog.getByRole('textbox', { name: 'Episode numbers in this file', exact: true }).fill('0')
  await dialog.getByRole('button', { name: 'Confirm title match', exact: true }).click()
  await expect(dialog.getByRole('alert')).toContainText('Choose a season')
  await dialog.getByRole('textbox', { name: 'Episode numbers in this file', exact: true }).fill('2,4')
  await dialog.getByRole('button', { name: 'Confirm title match', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  await expect(page.getByText('File matched to the selected title.', { exact: true })).toBeVisible()
  expect(await page.evaluate(() => (window as unknown as { __lastFileMatch: unknown }).__lastFileMatch)).toEqual({
    file_id: 'f1',
    media_id: 42,
    kind: 'tv',
    season: 1,
    episodes: [2, 4],
  })
  await page.getByRole('button', { name: 'Identified files', exact: true }).click()
  await expect(page.getByText('S01 E02 E04', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Scan library', exact: true }).click()
  await expect(page.getByText('0 present · 1 missing · 0 unavailable · 0 unidentified', { exact: true })).toBeVisible()
  await expect(page.getByRole('article').getByText('Missing', { exact: true })).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/library-en-dark.png', animations: 'disabled', fullPage: true })
  await page.setViewportSize({ width: 360, height: 780 })
  await expect(page.getByRole('region', { name: 'Library tools' })).toBeVisible()
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(360)
  await page.screenshot({ path: 'test-results/ui/library-360-en.png', animations: 'disabled', fullPage: true })
  await page.setViewportSize({ width: 1440, height: 1000 })
  await expect(page.getByRole('button', { name: 'Change title match', exact: true })).not.toBeVisible()
  const remotePanel = page.locator('details').filter({ has: page.locator('summary', { hasText: /^Remote library$/ }) })
  await remotePanel.getByText('Remote library', { exact: true }).click()
  await remotePanel.getByRole('button', { name: 'Identify file', exact: true }).click()
  await expect(dialog.getByRole('textbox', { name: 'Search movies or TV shows…', exact: true })).toHaveValue(
    'Film 2026',
  )
  await dialog.getByRole('button', { name: 'Search', exact: true }).click()
  await dialog.getByRole('button', { name: 'A Movie 2026', exact: true }).click()
  await dialog.screenshot({ path: 'test-results/ui/remote-library-match-en-dark.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: 'Confirm title match', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  await expect(remotePanel.getByText('A Movie', { exact: true })).toBeVisible()
  await expect(remotePanel.getByText(/Last successful scan/)).toHaveCount(0)
  await expect(remotePanel.getByRole('button', { name: 'Scrape metadata for A Movie', exact: true })).toBeVisible()
  await remotePanel.screenshot({
    path: 'test-results/ui/remote-library-before-scan-en-dark.png',
    animations: 'disabled',
  })
  await remotePanel.getByRole('button', { name: 'Subtitle search', exact: true }).click()
  const subtitleDialog = page.getByRole('dialog', { name: 'Subtitle search', exact: true })
  await expect(subtitleDialog.getByText('Unsorted/Film.mkv', { exact: true })).toBeVisible()
  await subtitleDialog.getByRole('button', { name: 'Search subtitles', exact: true }).click()
  await subtitleDialog.getByRole('button', { name: 'Save subtitle Film.en.srt to library', exact: true }).click()
  await expect(subtitleDialog.getByRole('status')).toContainText('Saved Film.en.srt.')
  const lastSubtitleQuery = () =>
    page.evaluate(() => (window as unknown as { lastSubtitleQuery: string }).lastSubtitleQuery)
  expect(await lastSubtitleQuery()).toBe('tt0000043')
  await subtitleDialog.screenshot({
    path: 'test-results/ui/remote-library-subtitle-en-dark.png',
    animations: 'disabled',
  })
  await subtitleDialog.getByRole('textbox', { name: 'Subtitle title or file query', exact: true }).fill('Edited title')
  await subtitleDialog.getByRole('button', { name: 'Search subtitles', exact: true }).click()
  await expect(subtitleDialog.getByText(/Results for “Edited title”/)).toBeVisible()
  expect(await lastSubtitleQuery()).toBe('Edited title')
  await subtitleDialog.getByRole('button', { name: 'Close', exact: true }).click()
  await navigate(page, 'Appearance')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('light')
  await navigate(page, '媒体库')
  await expect(page.getByText('0 个存在 · 1 个缺失 · 0 个无法访问 · 0 个待识别', { exact: true })).toBeVisible()
  await expect(page.getByRole('article').getByText('文件缺失', { exact: true })).toBeVisible()
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light')
  await page.getByRole('textbox', { name: '按片名或路径筛选', exact: true }).fill('no-match')
  await expect(page.getByRole('heading', { name: '没有符合筛选条件的文件', exact: true })).toBeVisible()
  await page.getByRole('textbox', { name: '按片名或路径筛选', exact: true }).fill('')
  await page.screenshot({ path: 'test-results/ui/library-zh-Hans-light.png', animations: 'disabled', fullPage: true })
  await page.getByText('远程媒体库', { exact: true }).click()
  const remoteChinese = page.locator('details').filter({ has: page.locator('summary', { hasText: /^远程媒体库$/ }) })
  const changeTitle = remoteChinese.getByRole('button', { name: '修改影片匹配', exact: true })
  await expect(changeTitle).toBeVisible()
  await expect(remoteChinese.getByText(/上次成功扫描/)).toHaveCount(0)
  await remoteChinese.screenshot({
    path: 'test-results/ui/remote-library-before-scan-zh-Hans-light.png',
    animations: 'disabled',
  })
  await remoteChinese.getByRole('button', { name: '搜索字幕', exact: true }).click()
  const chineseSubtitles = page.getByRole('dialog', { name: '搜索字幕', exact: true })
  await chineseSubtitles.getByRole('button', { name: '搜索字幕', exact: true }).click()
  await chineseSubtitles.getByRole('button', { name: '将字幕 Film.en.srt 保存到媒体库', exact: true }).click()
  await expect(chineseSubtitles.getByRole('status')).toContainText('已保存 Film.en.srt。')
  await chineseSubtitles.screenshot({
    path: 'test-results/ui/remote-library-subtitle-zh-Hans-light.png',
    animations: 'disabled',
  })
  await chineseSubtitles.getByRole('button', { name: '关闭', exact: true }).click()
  await changeTitle.click()
  await expect(dialog.getByText('Unsorted/Film.mkv', { exact: true })).toBeVisible()
  await dialog.getByRole('button', { name: '搜索', exact: true }).click()
  await dialog.getByRole('button', { name: 'A Movie 2026', exact: true }).click()
  await dialog.screenshot({ path: 'test-results/ui/remote-library-match-zh-Hans-light.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: '取消', exact: true }).click()
  expect(errors).toEqual([])
})
