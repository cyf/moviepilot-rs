import { expect, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type { RecognitionPreviewRequest } from '../../src/shared/api/generated'
import type { CommandPayload, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`recognition words preview, inheritance, failures and persistence in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans,
      errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeRecognitionFixture, { language })
    await page.goto('/')
    await navigate(page, c.settingsOrganization)
    const automaticTv = page.getByRole('checkbox', { name: c.libraryAutoMatchTv, exact: true })
    await automaticTv.check()
    const global = page.getByRole('group', { name: c.recognitionGlobalWords, exact: true })
    const words = global.getByRole('textbox', { name: c.recognitionWords, exact: true })
    await words.fill('Alias => Show')
    await global.locator('summary').click()
    await global.getByRole('textbox', { name: c.recognitionSampleDescription, exact: true }).fill('第02集')
    await global.getByRole('button', { name: c.recognitionPreview, exact: true }).click()
    await expect(global.locator('output')).toContainText('Show.S01E01.1080p.WEB-DL')
    expect(await page.evaluate(() => window.recognitionFixture.requests.at(-1))).toEqual({
      title: 'Alias.S01E01.1080p.WEB-DL',
      description: '第02集',
      words: ['Alias => Show'],
      inherit: false,
      release_groups: [],
    })
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect
      .poll(() => page.evaluate(() => window.recognitionFixture.settings.recognition_words))
      .toEqual(['Alias => Show'])
    expect(await page.evaluate(() => window.recognitionFixture.settings.library_auto_match_tv)).toBe(true)
    expect(await page.evaluate(() => window.recognitionFixture.settings.library_auto_match_movies)).toBe(false)
    await words.fill('[')
    await expect(global.locator('output')).toHaveCount(0)
    await global.getByRole('button', { name: c.recognitionPreview, exact: true }).click()
    await expect(global.getByRole('alert')).toHaveText(c.errorRecognitionWords)
    await page.evaluate(() => {
      window.recognitionFixture.failSave = true
    })
    await page.getByRole('button', { name: c.save, exact: true }).click()
    await expect(words).toHaveValue('[')
    expect(await page.evaluate(() => window.recognitionFixture.settings.recognition_words)).toEqual(['Alias => Show'])
    await page.evaluate(() => {
      window.recognitionFixture.failSave = false
    })

    await navigate(page, c.subscriptions)
    await page.locator('.subscription-card').getByRole('button', { name: c.settings, exact: true }).click()
    const dialog = page.getByRole('dialog'),
      local = dialog.getByRole('group', { name: c.recognitionOverride, exact: true })
    await expect(local.getByText(c.recognitionInherited, { exact: true })).toBeVisible()
    await local.locator('summary').click()
    await local.getByRole('button', { name: c.recognitionPreview, exact: true }).click()
    await expect(local.locator('output')).toContainText('Show.S01E01.1080p.WEB-DL')
    expect(await page.evaluate(() => window.recognitionFixture.requests.at(-1))).toMatchObject({
      words: [],
      inherit: true,
    })
    const override = local.getByRole('textbox', { name: c.recognitionWords, exact: true })
    await override.fill(['Alias => Show', 'S01E <> .1080p >> EP+1'].join('\n'))
    await local.getByRole('textbox', { name: c.recognitionSampleTitle, exact: true }).fill('slow')
    await local.getByRole('button', { name: c.recognitionPreview, exact: true }).click()
    await expect.poll(() => page.evaluate(() => window.recognitionFixture.requests.at(-1).title)).toBe('slow')
    await local.getByRole('textbox', { name: c.recognitionSampleTitle, exact: true }).fill('Alias.Current')
    await local.getByRole('button', { name: c.recognitionPreview, exact: true }).click()
    await expect(local.locator('output')).toContainText('Show.Current')
    await page.waitForTimeout(600)
    await expect(local.locator('output')).toContainText('Show.Current')
    await local.screenshot({ path: `test-results/ui/recognition-words-${language}.png`, animations: 'disabled' })
    await page.evaluate(() => {
      window.recognitionFixture.failSave = true
    })
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.errorRecognitionWords)
    await expect(override).toHaveValue('Alias => Show\nS01E <> .1080p >> EP+1')
    expect(await page.evaluate(() => window.recognitionFixture.subscriptions[0].custom_words)).toEqual([])
    await page.evaluate(() => {
      window.recognitionFixture.failSave = false
    })
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    await page.locator('.subscription-card').getByRole('button', { name: c.settings, exact: true }).click()
    await expect(override).toHaveValue('Alias => Show\nS01E <> .1080p >> EP+1')
    await override.fill('')
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    expect(await page.evaluate(() => window.recognitionFixture.subscriptions[0].custom_words)).toEqual([])
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    recognitionFixture: ReturnType<typeof initializeRecognitionFixture>
  }
}

function initializeRecognitionFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const media = {
    imdb_id: null,
    original_language: null,
    facts: {},
    id: 42,
    kind: 'tv',
    title: 'Show',
    original_title: 'Show',
    year: '2026',
    overview: '',
    poster: null,
    backdrop: null,
    rating: 8,
  }
  const state = {
    settings: {
      tmdb_url: '',
      prowlarr_url: '',
      qbittorrent_url: '',
      qbittorrent_username: '',
      library_path: '',
      path_mappings: [],
      language,
      theme: language === 'en' ? 'light' : 'dark',
      media_server_url: '',
      media_server_kind: 'jellyfin',
      recognition_words: [] as string[],
    } as FixtureSettings,
    subscriptions: [
      {
        downloader_id: null,
        search_imdb: false,
        category_id: null,
        download_directory: null,
        text_match_mode: 'literal',
        interval_minutes: null,
        id: 'tv:42:1',
        revision: 'one',
        media,
        query: 'Show',
        min_seeders: 0,
        required: '',
        excluded: '',
        custom_words: [] as string[],
        enabled: false,
        last_run: null,
        source: 'search',
        season: 1,
        start_episode: 1,
        end_episode: 12,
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
    ],
    requests: [] as RecognitionPreviewRequest[],
    failSave: false,
  }
  Object.assign(window, { recognitionFixture: state })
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
            return copy(state.settings)
          case 'save_settings':
            if (state.failSave) throw { code: 'recognition_words', message: 'Invalid rule' }
            state.settings = copy(args.settings)
            return
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 1, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'subscriptions':
            return copy(state.subscriptions)
          case 'save_subscription':
            if (state.failSave) throw { code: 'recognition_words', message: 'Invalid rule' }
            state.subscriptions = [copy(args.subscription)]
            return
          case 'release_rule_library':
            return { catalog: { revision: '', rules: [], groups: [] }, builtins: [] }
          case 'preview_recognition': {
            const request = copy(args.request)
            state.requests.push(request)
            if (request.words.includes('[')) throw { code: 'recognition_words', message: 'Invalid rule' }
            if (request.title === 'slow') await new Promise((resolve) => setTimeout(resolve, 500))
            const effective =
              request.inherit && !request.words.length ? state.settings.recognition_words : request.words
            const title = effective.length ? request.title.replace('Alias', 'Show') : request.title
            return {
              title,
              description: request.description,
              applied_lines: effective.length ? [1] : [],
              recognition: {
                rule_priority: null,
                rule_facts: null,
                year: null,
                title,
                season: 1,
                episodes: [2],
                resolution: 1080,
                source: 'webdl',
                proper: false,
              },
            }
          }
          default:
            return []
        }
      },
    },
  })

  return state
}
