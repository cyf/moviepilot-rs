import { expect, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type { ReleaseFilterPreviewRequest } from '../../src/shared/api/generated'
import type { CommandPayload, FixtureSubscription } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`release text rules preview, errors, stale replies and persistence in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans,
      warnings: string[] = []
    page.on('pageerror', (error) => warnings.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) warnings.push(message.text())
    })
    await page.addInitScript(initializeFilterFixture, { language })
    await page.goto('/')
    await navigate(page, c.discover)
    await page.getByRole('button', { name: /A Film/ }).click()
    await page.getByRole('dialog').getByRole('button', { name: c.subscribe, exact: true }).click()
    const dialog = page.getByRole('dialog'),
      rules = dialog.getByRole('group', { name: c.releaseTextRules, exact: true })
    await expect(rules.getByRole('combobox', { name: c.releaseTextMode, exact: true })).toHaveValue('terms')
    await rules.getByRole('combobox', { name: c.releaseTextMode, exact: true }).selectOption('regex')
    await expect(
      rules.getByText(language === 'en' ? /Look-around and backreferences are supported/ : /支持环视和反向引用/),
    ).toBeVisible()
    const required = '(?=.*1080p)(?=.*国语)',
      excluded = String.raw`\b(CAM|TS)\b`
    await rules.getByRole('textbox', { name: c.required, exact: true }).fill(required)
    await rules.getByRole('textbox', { name: c.excluded, exact: true }).fill(excluded)
    await rules.getByText(c.releaseTextPreview, { exact: true }).click()
    await rules.getByRole('textbox', { name: c.releaseTextSampleTitle, exact: true }).fill('Example.1080p.WEB-DL')
    await rules.getByRole('textbox', { name: c.releaseTextSampleDescription, exact: true }).fill('国语')
    await rules
      .getByRole('textbox', { name: c.releaseTextSampleLabels, exact: true })
      .fill(['中字', 'Free'].join(String.fromCharCode(10)))
    await rules.getByRole('button', { name: c.releaseTextTest, exact: true }).click()
    await expect(rules.locator('output')).toContainText(c.releaseTextAccepted)
    expect(await page.evaluate(() => window.filterFixture.preview)).toEqual({
      text_match_mode: 'regex',
      required,
      excluded,
      title: 'Example.1080p.WEB-DL',
      description: '国语',
      labels: ['中字', 'Free'],
    })
    await page.screenshot({ path: `test-results/ui/release-filters-${language}.png`, animations: 'disabled' })
    await rules.getByRole('textbox', { name: c.excluded, exact: true }).fill('[')
    await expect(rules.locator('output')).toHaveCount(0)
    await rules.getByRole('button', { name: c.releaseTextTest, exact: true }).click()
    await expect(rules.getByRole('alert')).toHaveText(c.errorFilterExcludedRegex)
    await rules.getByRole('textbox', { name: c.excluded, exact: true }).fill(excluded)
    await expect(rules.getByRole('alert')).toHaveCount(0)
    await rules.getByRole('textbox', { name: c.releaseTextSampleTitle, exact: true }).fill('slow')
    await rules.getByRole('button', { name: c.releaseTextTest, exact: true }).click()
    await rules.getByRole('textbox', { name: c.releaseTextSampleTitle, exact: true }).fill('Current')
    await rules.getByRole('button', { name: c.releaseTextTest, exact: true }).click()
    await expect(rules.locator('output')).toContainText(c.releaseTextAccepted)
    await page.waitForTimeout(600)
    await expect(rules.locator('output')).toContainText(c.releaseTextAccepted)
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    await page.getByRole('tabpanel').getByRole('button', { name: c.settings, exact: true }).click()
    await expect(rules.getByRole('combobox', { name: c.releaseTextMode, exact: true })).toHaveValue('regex')
    await expect(rules.getByRole('textbox', { name: c.required, exact: true })).toHaveValue(required)
    await expect(rules.getByRole('textbox', { name: c.excluded, exact: true })).toHaveValue(excluded)
    expect(warnings).toEqual([])
  })
}

declare global {
  interface Window {
    filterFixture: ReturnType<typeof initializeFilterFixture>
  }
}

function initializeFilterFixture({ language }: { language: 'en' | 'zh-Hans' }) {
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
  const state = { subscriptions: [] as FixtureSubscription[], preview: null as ReleaseFilterPreviewRequest | null }
  Object.assign(window, { filterFixture: state })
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
            return {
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
          case 'secret_status':
            return { tmdb_token: true }
          case 'dashboard':
            return {
              subscriptions: state.subscriptions.length,
              library_items: 0,
              active_jobs: 0,
              recent_jobs: [],
            }
          case 'browse':
            return { items: [media], page: 1, total_pages: 1, total_results: 1 }
          case 'media_details':
            return {
              media,
              status: 'released',
              release_date: '2026-01-01',
              genres: [],
              studios: [],
              countries: [],
              directors: [],
              writers: [],
              cast: [],
              seasons: [],
            }
          case 'subscriptions':
            return structuredClone(state.subscriptions)
          case 'save_subscription':
            state.subscriptions = [
              JSON.parse(JSON.stringify({ ...args.subscription, id: 'movie:42', revision: 'saved' })),
            ]
            return
          case 'preview_release_filter':
            state.preview = structuredClone(args.request)
            if (args.request.excluded === '[') throw { code: 'filter_excluded_regex', message: 'Invalid expression' }
            if (args.request.title === 'slow') {
              await new Promise((resolve) => setTimeout(resolve, 500))
              return { required_match: false, excluded_match: false, matches: false }
            }
            return { required_match: true, excluded_match: false, matches: true }
          default:
            return []
        }
      },
    },
  })

  return state
}
