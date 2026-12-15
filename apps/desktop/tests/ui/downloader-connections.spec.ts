import { expect, test } from '@playwright/test'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`named downloader configuration and routed actions in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeConnectionsFixture, language)
    await page.goto('/')
    await navigate(page, c.settingsDownloaders)
    const panel = page.getByRole('region', { name: c.downloaderConnections, exact: true })
    const nas = panel.locator('article').filter({ has: page.getByRole('heading', { name: 'NAS 远程', exact: true }) })
    const nasActions = nas.getByRole('button', { name: c.downloaderActions.replace('{name}', 'NAS 远程') })
    await nasActions.click()
    await page.getByRole('menuitem', { name: c.downloaderMakeDefault, exact: true }).click()
    await expect(nas.getByText(c.downloaderDefault, { exact: true })).toBeVisible()
    await nasActions.click()
    await page.getByRole('menuitem', { name: c.test, exact: true }).click()
    await expect(nas.getByRole('status')).toHaveText(c.connectionSuccess)
    await panel.getByRole('button', { name: c.downloaderAdd, exact: true }).click()
    const editor = page.getByRole('dialog', { name: c.downloaderAdd, exact: true })
    const form = editor.locator('form')
    await form.getByRole('textbox', { name: c.downloaderConnectionName, exact: true }).fill('Archive 归档')
    await form.getByRole('combobox', { name: c.downloader, exact: true }).selectOption('transmission')
    await form.getByRole('textbox', { name: c.serviceUrl, exact: true }).fill('http://archive.invalid:9091')
    await form.getByRole('button', { name: c.addMapping, exact: true }).click()
    await form.getByRole('textbox', { name: c.remotePath, exact: true }).fill('/incoming')
    await form.getByRole('textbox', { name: c.localPath, exact: true }).fill('D:/Mounted/电影')
    await form.getByRole('textbox', { name: c.localPath, exact: true }).blur()
    await editor.screenshot({ path: `test-results/ui/downloader-editor-${language}.png`, animations: 'disabled' })
    await page.evaluate(() => (window.connectionsFixture.fail = true))
    await form.getByRole('button', { name: c.save, exact: true }).click()
    await expect(editor.getByRole('alert')).toContainText(c.errorDownloaderChanged)
    await expect(form.getByRole('textbox', { name: c.downloaderConnectionName, exact: true })).toHaveValue(
      'Archive 归档',
    )
    await page.evaluate(() => (window.connectionsFixture.fail = false))
    await form.getByRole('button', { name: c.save, exact: true }).click()
    await expect(form).toHaveCount(0)
    await expect(panel.getByRole('heading', { name: 'Archive 归档', exact: true })).toBeVisible()
    await page.screenshot({ path: `test-results/ui/downloaders-${language}.png`, animations: 'disabled' })
    const archive = panel
      .locator('article')
      .filter({ has: page.getByRole('heading', { name: 'Archive 归档', exact: true }) })
    await archive.getByRole('button', { name: c.downloaderActions.replace('{name}', 'Archive 归档') }).click()
    await page.getByRole('menuitem', { name: c.remove, exact: true }).click()
    await page
      .getByRole('alertdialog', { name: c.downloaderDeleteConfirm.replace('{name}', 'Archive 归档') })
      .getByRole('button', { name: c.remove, exact: true })
      .click()
    await expect(archive).toHaveCount(0)
    await page.reload()
    await navigate(page, c.downloads)
    const target = page.getByRole('combobox', { name: c.downloaderTarget, exact: true })
    await expect(page.getByText('second movie.mkv', { exact: true })).toBeVisible()
    await target.selectOption('legacy')
    await expect(page.getByText('legacy movie.mkv', { exact: true })).toBeVisible()
    await target.selectOption('first')
    await expect(page.getByText('first movie.mkv', { exact: true })).toBeVisible()
    await page.getByRole('button', { name: c.pause, exact: true }).click()
    const calls = () => page.evaluate(() => window.connectionsFixture.calls)
    expect((await calls()).find((v) => v.type === 'control_download_on').args.downloader_id).toBe('first')
    await page.getByRole('button', { name: c.removeDownload.replace('{name}', 'first movie.mkv'), exact: true }).click()
    const removal = page.getByRole('dialog', { name: c.downloadRemovalTitle, exact: true })
    await expect(removal.getByText('first movie.mkv', { exact: true })).toBeVisible()
    expect((await calls()).find((v) => v.type === 'preview_download_removal_on').args.downloader_id).toBe('first')
    await removal.getByRole('button', { name: c.cancel, exact: true }).click()
    await navigate(page, c.search)
    await page.getByRole('textbox', { name: c.searchResources, exact: true }).fill('A Film')
    await page.getByRole('button', { name: c.searchAction, exact: true }).click()
    await page.getByRole('table').getByRole('button', { name: c.download, exact: true }).click()
    const modal = page.getByRole('dialog')
    await expect(
      modal.getByRole('heading', { name: c.confirmDownload.replace('{downloader}', 'NAS 远程'), exact: true }),
    ).toBeVisible()
    await modal.getByRole('combobox', { name: c.downloaderTarget, exact: true }).selectOption('first')
    await expect(
      modal.getByRole('heading', { name: c.confirmDownload.replace('{downloader}', 'Home 本地'), exact: true }),
    ).toBeVisible()
    await expect(
      modal.getByText(c.downloadDirectoryInherited.replace('{directory}', '/first/电影'), { exact: true }),
    ).toBeVisible()
    await modal.getByRole('button', { name: c.sendDownload, exact: true }).click()
    expect((await calls()).find((v) => v.type === 'submit_reviewed').args).toMatchObject({
      downloader_id: 'first',
      download_directory: null,
    })
    await navigate(page, c.subscriptions)
    await page.locator('.subscription-card').getByRole('button', { name: c.settings, exact: true }).click()
    await expect(modal.getByRole('combobox', { name: c.downloaderTarget, exact: true })).toHaveValue('second')
    await modal.getByRole('combobox', { name: c.downloaderTarget, exact: true }).selectOption('first')
    await modal.getByRole('button', { name: c.addSubscription, exact: true }).click()
    expect((await calls()).find((v) => v.type === 'save_subscription').args.subscription.downloader_id).toBe('first')
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    connectionsFixture: ReturnType<typeof initializeConnectionsFixture>
  }
}

function initializeConnectionsFixture(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const clone = <T>(v: T): T => JSON.parse(JSON.stringify(v))
  const config = (id: string, name: string) => ({
    id,
    name,
    revision: 'revision',
    kind: 'transmission',
    url: `http://${id}.invalid:9091`,
    username: '',
    enabled: true,
    download_directory: `/${id}/电影`,
    path_mappings: [],
  })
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
  const settings: FixtureSettings = {
    tmdb_url: '',
    prowlarr_url: '',
    qbittorrent_url: 'http://legacy.invalid:8080',
    qbittorrent_username: '',
    library_path: '',
    path_mappings: [],
    language,
    theme: language === 'en' ? 'light' : 'dark',
    media_server_url: '',
    media_server_kind: 'jellyfin',
  }
  const f = {
    state: JSON.parse(sessionStorage.getItem('connections') ?? 'null') ?? {
      instances: [
        { config: config('first', 'Home 本地'), credential_saved: false },
        { config: config('second', 'NAS 远程'), credential_saved: false },
      ],
      default_id: 'first',
    },
    calls: [] as FixtureCommand[],
    fail: false,
  }
  Object.assign(window, { connectionsFixture: f })
  const download = (id: string) => ({
    hash: 'a'.repeat(40),
    name: `${id} movie.mkv`,
    progress: 0.5,
    state: 'downloading',
    size: 1024,
    speed: 0,
    content_path: '/remote/movie.mkv',
    category: 'moviepilot',
    tags: [],
  })
  const save = () => sessionStorage.setItem('connections', JSON.stringify(f.state))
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
        const request = clone(payload.command)
        f.calls.push(request)
        const { type, args } = request
        switch (type) {
          case 'get_settings':
            return settings
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'downloader_connections':
            return clone(f.state)
          case 'save_downloader_connection': {
            if (f.fail) throw { code: 'downloader_changed', message: 'Private details' }
            const item = {
              config: { ...args.config, id: args.config.id || 'third', revision: 'saved' },
              credential_saved: !!args.password,
            }
            f.state.instances = f.state.instances.filter((v) => v.config.id !== item.config.id).concat(item)
            save()
            return item
          }
          case 'set_default_downloader':
            f.state.default_id = args.id
            save()
            return
          case 'delete_downloader_connection':
            f.state.instances = f.state.instances.filter((v) => v.config.id !== args.id)
            save()
            return
          case 'test_downloader_connection':
            return 'Connection successful'
          case 'downloads_on':
            return [download(args.downloader_id)]
          case 'control_download_on':
            return
          case 'download_history':
            return { tasks: [], monitor: null }
          case 'download_removals':
            return { items: [], total: 0, page: 1 }
          case 'preview_download_removal_on':
            return {
              id: 'review',
              download: download(args.downloader_id),
              downloader_id: args.downloader_id,
              downloader_kind: 'transmission',
              delete_files_supported: true,
              expires_at: '2099-01-01T00:00:00Z',
            }
          case 'discard_download_removal':
            return
          case 'search_resources_progressively':
            return {
              searched: 1,
              failures: [],
              truncated: [],
              deferred: [],
              releases: [
                {
                  guid: 'resource',
                  title: 'A Film 2026 1080p',
                  indexer: 'Fixture',
                  protocol: 'torrent',
                  attributes: {},
                  description: '',
                  info_hash: null,
                  labels: [],
                  download_url: '',
                  seeders: 10,
                  size: 1024,
                },
              ],
            }
          case 'download_destination': {
            const id = args.downloader_id ?? f.state.default_id ?? 'legacy'
            const selected = f.state.instances.find((item) => item.config.id === id)?.config
            return {
              downloader_id: id,
              name: selected?.name ?? '',
              default_directory: selected?.download_directory ?? null,
              requested_directory: args.download_directory ?? selected?.download_directory ?? null,
              fingerprint: `destination-${id}`,
            }
          }
          case 'submit_reviewed':
            return {
              id: 'job',
              kind: 'download',
              title: 'A Film',
              state: 'completed',
              detail: '',
              created_at: '2026-10-24T01:00:00Z',
            }
          case 'subscriptions':
            return [
              {
                search_imdb: false,
                category_id: null,
                downloader_id: 'second',
                id: 'movie:42',
                revision: 'one',
                media,
                query: 'A Film 2026',
                min_seeders: 0,
                required: '',
                excluded: '',
                text_match_mode: 'terms',
                interval_minutes: null,
                download_directory: null,
                custom_words: [],
                enabled: false,
                last_run: null,
                source: 'search',
                season: null,
                start_episode: 1,
                end_episode: null,
                episode_policy: 'manual',
                completion_policy: 'keep_watching',
                source_policy: { site_ids: null, include_prowlarr: true, allow_partial: true, rss_feed_ids: null },
                quality: {
                  rule_groups: [],
                  min_resolution: 0,
                  max_resolution: 0,
                  sources: [],
                  allow_upgrades: false,
                  upgrade_until: 0,
                  full_season_upgrades: false,
                },
              },
            ]
          case 'save_subscription':
            return
          case 'release_rule_library':
            return { catalog: { revision: '', rules: [], groups: [] }, builtins: [] }
          default:
            return []
        }
      },
    },
  })

  return f
}
