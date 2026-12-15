import { expect, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type { CommandPayload, FixtureCommand, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`subtitle search, provider failure and downloaded file in ${language}`, async ({ page }) => {
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.addInitScript(initializeSubtitles, { language, configured: true, pageSize: 2 })
    await page.goto('/')
    const c = language === 'en' ? en : zhHans
    await navigate(page, c.library)
    const panel = page.locator('details.subtitle-search')
    await panel.locator('summary').click()
    const query = panel.getByRole('textbox', { name: c.subtitleSearchQuery, exact: true })
    const code = panel.getByRole('textbox', { name: c.subtitleSearchLanguage, exact: true })
    await expect(code).toHaveValue(language)
    await query.fill('A Film 2026')
    await panel.getByRole('button', { name: c.subtitleSearchAction, exact: true }).click()
    await expect(panel.getByText('A.Film.2026.en.srt', { exact: true })).toBeVisible()
    await expect(panel).toContainText(c.subtitleDownloadCount.replace('{count}', '120'))
    const download = page.waitForEvent('download')
    await panel
      .getByRole('button', { name: c.subtitleDownloadFile.replace('{name}', 'A.Film.2026.en.srt'), exact: true })
      .click()
    expect((await download).suggestedFilename()).toBe('A.Film.2026.en.srt')
    await expect(panel.getByRole('status')).toContainText(c.subtitleDownloaded.replace('{name}', 'A.Film.2026.en.srt'))
    expect(await page.evaluate(() => window.subtitleFixture.calls.at(-1)?.args)).toEqual({
      file_id: 42,
    })
    await query.fill('missing')
    await panel.getByRole('button', { name: c.subtitleSearchAction, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorSubtitleArchive)
    await panel.screenshot({
      path: `test-results/ui/subtitles-${language}.png`,
      animations: 'disabled',
    })
    expect(errors).toEqual([])
  })
}

test('subtitle search explains missing credentials and paginates bounded results', async ({ page }) => {
  await page.addInitScript(initializeSubtitles, { language: 'en' as const, configured: false, pageSize: 50 })
  await page.goto('/')
  await navigate(page, en.library)
  const panel = page.locator('details.subtitle-search')
  await panel.locator('summary').click()
  await expect(panel).toContainText(en.subtitleSearchNeedsKey)
  await expect(panel.getByRole('button', { name: en.subtitleSearchAction, exact: true })).toBeDisabled()
  await page.evaluate(() => window.subtitleFixture.setConfigured(true))
  await page.reload()
  await navigate(page, en.library)
  await panel.locator('summary').click()
  await panel.getByRole('textbox', { name: en.subtitleSearchQuery, exact: true }).fill('Paged subtitle')
  await panel.getByRole('button', { name: en.subtitleSearchAction, exact: true }).click()
  await expect(panel.locator('.subtitle-results article')).toHaveCount(50)
  await panel.getByRole('button', { name: en.nextPage, exact: true }).click()
  await expect(panel.locator('.subtitle-results article')).toHaveCount(1)
  await expect(panel).toContainText(en.subtitleSearchPageNumber.replace('{page}', '2'))
  expect(await page.evaluate(() => window.subtitleFixture.pages)).toEqual([1, 2])
})

declare global {
  interface Window {
    subtitleFixture: {
      calls: FixtureCommand[]
      pages: number[]
      setConfigured(value: boolean): void
    }
  }
}

function initializeSubtitles({
  language,
  configured,
  pageSize,
}: {
  language: 'en' | 'zh-Hans'
  configured: boolean
  pageSize: number
}) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const settings: FixtureSettings = {
    tmdb_url: 'https://api.themoviedb.org/3',
    prowlarr_url: '',
    qbittorrent_url: '',
    qbittorrent_username: '',
    library_path: 'C:\\Media',
    path_mappings: [],
    language,
    theme: language === 'en' ? 'light' : 'dark',
    subtitle_default_language: language,
    media_server_url: '',
    media_server_kind: 'jellyfin',
  }
  const state = {
    configured,
    calls: [] as FixtureCommand[],
    pages: [] as number[],
    setConfigured(value: boolean) {
      this.configured = value
      sessionStorage.setItem('subtitle-configured', String(value))
    },
  }
  state.configured = sessionStorage.getItem('subtitle-configured') === 'true' || configured
  Object.assign(window, { subtitleFixture: state })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const result = (index: number) => ({
    file_id: index === 1 ? 42 : 1000 + index,
    file_name: index === 1 ? 'A.Film.2026.en.srt' : `subtitle-page-${index}.srt`,
    language: language === 'en' ? 'en' : 'zh-Hans',
    downloads: index === 1 ? 120 : index,
  })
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
        const request = payload.command
        state.calls.push(copy(request))
        switch (request.type) {
          case 'get_settings':
            return copy(settings)
          case 'secret_status':
            return state.configured ? { opensubtitles_key: true } : {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'library':
            return []
          case 'library_inventory':
            return { files: [], last_scan: null }
          case 'jobs':
            return []
          case 'search_subtitles':
            state.pages.push(request.args.page)
            if (request.args.query === 'missing')
              throw { code: 'subtitle_provider', message: 'Private provider detail' }
            return Array.from({ length: request.args.page === 1 ? pageSize : 1 }, (_, index) =>
              result(request.args.page === 1 ? index + 1 : 51),
            )
          case 'download_subtitle':
            return {
              file_name: 'A.Film.2026.en.srt',
              content_base64: btoa('1\n00:00:01,000 --> 00:00:02,000\nHello\n'),
            }
          default:
            return []
        }
      },
    },
  })
}
