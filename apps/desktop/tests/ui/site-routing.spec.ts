import { expect, test } from '@playwright/test'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  const c = language === 'en' ? en : zhHans
  test(`site downloader routing, reviewed destinations and stale responses (${language})`, async ({ page }) => {
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.addInitScript(initializeRoutingFixture, language)
    await page.goto('/')
    await navigate(page, c.sites)
    await page.getByRole('button', { name: c.siteAdd, exact: true }).click()
    let modal = page.getByRole('dialog')
    await modal.getByRole('textbox', { name: c.siteName, exact: true }).fill('Tracker')
    if (language === 'zh-Hans') {
      await modal.getByRole('combobox', { name: c.siteType, exact: true }).selectOption('mtorrent')
    }
    await modal
      .getByRole('textbox', { name: language === 'zh-Hans' ? c.siteApiUrl : c.serviceUrl, exact: true })
      .fill('https://tracker.invalid')
    await modal.getByRole('combobox', { name: c.downloaderTarget, exact: true }).selectOption('second')
    await expect(modal.getByText(c.siteDownloaderHint, { exact: true })).toBeVisible()
    await page.evaluate(() => (window.routingFixture.failSite = true))
    await modal.getByRole('button', { name: c.save, exact: true }).click()
    await expect(modal.getByRole('alert')).toContainText(c.errorDownloaderMissing)
    await expect(modal.getByRole('combobox', { name: c.downloaderTarget, exact: true })).toHaveValue('second')
    await page.evaluate(() => (window.routingFixture.failSite = false))
    await modal.getByRole('button', { name: c.save, exact: true }).click()
    await expect(modal).not.toBeVisible()
    await page.reload()
    await navigate(page, c.sites)
    await page.getByRole('button', { name: c.siteEdit.replace('{name}', 'Tracker'), exact: true }).click()
    await expect(modal.getByRole('combobox', { name: c.downloaderTarget, exact: true })).toHaveValue('second')
    await modal.getByRole('button', { name: c.cancel, exact: true }).click()
    await navigate(page, c.search)
    await page.getByRole('textbox', { name: c.searchResources, exact: true }).fill('A Film')
    await page.getByRole('button', { name: c.searchAction, exact: true }).click()
    await page.getByRole('table').getByRole('button', { name: c.download, exact: true }).click()
    modal = page.getByRole('dialog')
    const target = modal.getByRole('combobox', { name: c.downloaderTarget, exact: true })
    await expect(target.locator('option:checked')).toHaveText(c.downloaderSiteInherit)
    await expect(modal.getByRole('heading')).toHaveText(c.confirmDownload.replace('{downloader}', 'NAS 远程'))
    await expect(
      modal.getByText(c.downloadDirectoryInherited.replace('{directory}', '/second/电影'), { exact: true }),
    ).toBeVisible()
    await page.evaluate(() => (window.routingFixture.slow = true))
    await target.selectOption('first')
    await target.selectOption('second')
    await page.waitForTimeout(300)
    await expect(modal.getByRole('heading')).toHaveText(c.confirmDownload.replace('{downloader}', 'NAS 远程'))
    await page.evaluate(() => (window.routingFixture.failPreview = true))
    await target.selectOption('legacy')
    await expect(modal.getByRole('alert')).toContainText(c.errorDownloaderDisabled)
    await expect(modal.getByRole('button', { name: c.sendDownload, exact: true })).toBeDisabled()
    await page.evaluate(() => (window.routingFixture.failPreview = false))
    await target.selectOption({ label: c.downloaderSiteInherit })
    await expect(modal.getByRole('heading')).toHaveText(c.confirmDownload.replace('{downloader}', 'NAS 远程'))
    await page.screenshot({ path: `test-results/ui/site-routing-${language}.png`, animations: 'disabled' })
    await modal.getByRole('button', { name: c.releaseSubtitles, exact: true }).click()
    const subtitle = modal.getByRole('button', {
      name: c.subtitleDownloadFile.replace('{name}', 'Film.en.srt'),
      exact: true,
    })
    const downloaded = page.waitForEvent('download')
    await subtitle.click()
    expect((await downloaded).suggestedFilename()).toBe('Film.en.srt')
    expect(
      await page.evaluate(() => window.routingFixture.calls.find((call) => call.type === 'release_subtitles')?.args),
    ).toMatchObject({ release_id: 'resource' })
    await page.evaluate(() => (window.routingFixture.failSubmit = true))
    await modal.getByRole('button', { name: c.sendDownload, exact: true }).click()
    await expect(modal.getByRole('alert')).toContainText(c.errorDownloadDestinationChanged)
    await expect(modal.getByRole('button', { name: c.sendDownload, exact: true })).toBeDisabled()
    await page.evaluate(() => (window.routingFixture.failSubmit = false))
    await modal.getByRole('button', { name: c.downloaderReviewDestination, exact: true }).click()
    await modal.getByRole('button', { name: c.sendDownload, exact: true }).click()
    await expect(modal).not.toBeVisible()
    const writes = await page.evaluate(() =>
      window.routingFixture.calls.filter((call) => call.type === 'submit_reviewed'),
    )
    expect(writes.at(-1).args).toMatchObject({
      downloader_id: null,
      destination_fingerprint: 'review-second',
      download_directory: null,
    })
    await page.evaluate(() => (window.routingFixture.aggregated = true))
    await navigate(page, c.search)
    await page.getByRole('textbox', { name: c.searchResources, exact: true }).fill('A Film')
    await page.getByRole('button', { name: c.searchAction, exact: true }).click()
    await page.getByRole('table').getByRole('button', { name: c.download, exact: true }).click()
    await expect(page.getByRole('dialog').getByRole('button', { name: c.releaseSubtitles, exact: true })).toHaveCount(0)
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    routingFixture: ReturnType<typeof initializeRoutingFixture>
  }
}

function initializeRoutingFixture(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const configs = ['first', 'second'].map((id) => ({
    id,
    revision: 'one',
    name: id === 'first' ? 'Home 本地' : 'NAS 远程',
    kind: 'transmission',
    url: 'http://fixture.invalid',
    username: '',
    enabled: true,
    download_directory: `/${id}/电影`,
    path_mappings: [],
  }))
  const f = {
    sites: JSON.parse(sessionStorage.getItem('routing.sites') ?? '[]'),
    calls: [] as FixtureCommand[],
    failSite: false,
    failPreview: false,
    failSubmit: false,
    slow: false,
    aggregated: false,
  }
  Object.assign(window, { routingFixture: f })
  const settings: FixtureSettings = {
    tmdb_url: 'https://api.themoviedb.org/3',
    prowlarr_url: '',
    qbittorrent_url: '',
    qbittorrent_username: '',
    library_path: '',
    path_mappings: [],
    language,
    theme: language === 'en' ? 'light' : 'dark',
    media_server_url: '',
    media_server_kind: 'jellyfin',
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
            return {
              instances: configs.map((config) => ({ config, credential_saved: false })),
              default_id: 'first',
            }
          case 'sites':
            return clone(f.sites)
          case 'save_site': {
            if (f.failSite) throw { code: 'downloader_missing', message: 'Private details' }
            const site = {
              config: { ...args.config, id: args.config.id || 'tracker' },
              revision: 'saved',
              credential_saved: false,
              last_checked: null,
              last_error: null,
              last_results: null,
              truncated: false,
            }
            f.sites = [site]
            sessionStorage.setItem('routing.sites', JSON.stringify(f.sites))
            return clone(site)
          }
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
                  indexer: 'Tracker',
                  protocol: 'torrent',
                  download_url: '',
                  seeders: 10,
                  size: 1024,
                  attributes: f.aggregated ? {} : { tracker_subtitles: true },
                  description: '',
                  info_hash: null,
                  labels: [],
                },
              ],
            }
          case 'download_destination': {
            if (f.failPreview) throw { code: 'downloader_disabled', message: 'Private details' }
            const id = args.downloader_id ?? f.sites[0]?.config.downloader_id ?? 'first'
            const config = configs.find((config) => config.id === id)
            const result = {
              downloader_id: id,
              name: config?.name ?? '',
              default_directory: config?.download_directory ?? null,
              requested_directory: args.download_directory ?? config?.download_directory ?? null,
              fingerprint: `review-${id}`,
            }
            if (f.slow && id === 'first') await new Promise((resolve) => setTimeout(resolve, 200))
            return result
          }
          case 'release_subtitles':
            return [{ file_id: 42, file_name: 'Film.en.srt', language: 'en', downloads: 0 }]
          case 'download_release_subtitle':
            return { file_name: 'Film.en.srt', content_base64: 'VGVzdA==' }
          case 'submit_reviewed':
            if (f.failSubmit) throw { code: 'download_destination_changed', message: 'Private details' }
            return {
              id: 'job',
              kind: 'download',
              title: 'A Film',
              state: 'completed',
              detail: '',
              created_at: '2026-10-24T01:00:00Z',
            }
          case 'downloads_on':
            return []
          case 'download_history':
            return { tasks: [], monitor: null }
          case 'download_removals':
            return { items: [], total: 0, page: 1 }
          default:
            return []
        }
      },
    },
  })

  return f
}
