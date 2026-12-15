import { expect, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type {
  ClassificationCategory,
  ClassificationPolicy,
  ClassificationPreviewRequest,
  ClassificationRule,
} from '../../src/shared/api/generated'
import type { CommandPayload, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`classification editing, nested rules, previews, conflicts and overrides in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans,
      errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeClassificationFixture, { language })
    await page.goto('/')
    await navigate(page, c.settingsOrganization)
    const panel = page.getByRole('region', { name: c.classification, exact: true })
    await panel.getByRole('checkbox', { name: c.classificationEnabled, exact: true }).check()
    await panel.getByRole('button', { name: c.classificationAddCategory, exact: true }).click()
    const category = panel.locator('.classification-card').first()
    await category.getByRole('textbox', { name: c.classificationId, exact: true }).fill('animation')
    await category.getByRole('textbox', { name: c.classificationName, exact: true }).fill('动画 / Animation')
    await category.getByRole('textbox', { name: c.classificationPath, exact: true }).fill('Animation/Family')
    await category.getByRole('textbox', { name: c.classificationLabels, exact: true }).fill('family, animated')
    await panel.getByRole('button', { name: c.classificationAddRule, exact: true }).click()
    const rule = panel
      .locator('.classification-card')
      .filter({ has: page.getByRole('combobox', { name: c.classificationRuleKind, exact: true }) })
    const condition = rule.locator('.classification-condition').first()
    await condition.getByRole('combobox', { name: c.classificationCondition, exact: true }).selectOption('all')
    await condition.getByRole('button', { name: c.classificationAddCondition, exact: true }).click()
    expect(await condition.locator('.classification-child').count()).toBe(2)
    await panel.getByRole('button', { name: c.classificationAddRule, exact: true }).click()
    await rule.last().getByRole('textbox', { name: c.classificationName, exact: true }).fill('Second rule')
    await rule.last().getByRole('button', { name: c.classificationUp, exact: true }).click()
    await expect(rule.first().getByRole('textbox', { name: c.classificationName, exact: true })).toHaveValue(
      'Second rule',
    )
    await panel.getByRole('button', { name: c.classificationSave, exact: true }).click()
    await expect(panel.getByRole('status')).toHaveText(c.classificationSaved)
    expect(await page.evaluate(() => window.classificationFixture.state.policy.categories[0].path)).toEqual([
      'Animation',
      'Family',
    ])
    expect(await page.evaluate(() => window.classificationFixture.state.policy.rules[1].when)).toMatchObject({
      kind: 'all',
      conditions: [{ kind: 'compare' }, { kind: 'compare' }],
    })
    const preview = panel.locator('.classification-preview')
    await preview.locator('summary').click()
    const title = preview.getByRole('textbox', { name: c.classificationTitle, exact: true })
    await title.fill('slow')
    await preview.getByRole('button', { name: c.classificationPreview, exact: true }).click()
    await expect
      .poll(() => page.evaluate(() => window.classificationFixture.previews.at(-1)?.media?.title))
      .toBe('slow')
    await title.fill('Current preview')
    await expect(preview.locator('output')).toHaveCount(0)
    await preview.getByRole('button', { name: c.classificationPreview, exact: true }).click()
    await expect(preview.locator('output')).toContainText('Current preview')
    await page.waitForTimeout(600)
    await expect(preview.locator('output')).toContainText('Current preview')
    await panel.screenshot({ path: `test-results/ui/classification-${language}.png`, animations: 'disabled' })
    await category.getByRole('textbox', { name: c.classificationName, exact: true }).fill('Unsaved category')
    await expect(preview.locator('output')).toHaveCount(0)
    await page.evaluate(() => {
      window.classificationFixture.conflict = true
    })
    await panel.getByRole('button', { name: c.classificationSave, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorClassificationChanged)
    await expect(category.getByRole('textbox', { name: c.classificationName, exact: true })).toHaveValue(
      'Unsaved category',
    )
    expect(await page.evaluate(() => window.classificationFixture.state.policy.categories[0].name)).toBe(
      '动画 / Animation',
    )
    await panel.getByRole('button', { name: c.classificationReload, exact: true }).click()
    await expect(category.getByRole('textbox', { name: c.classificationName, exact: true })).toHaveValue(
      '动画 / Animation',
    )
    await navigate(page, c.subscriptions)
    await page.locator('.subscription-card').getByRole('button', { name: c.settings, exact: true }).click()
    const dialog = page.getByRole('dialog')
    await dialog.getByRole('combobox', { name: c.classificationOverride, exact: true }).selectOption('animation')
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    expect(await page.evaluate(() => window.classificationFixture.subscriptions[0].category_id)).toBe('animation')
    expect(errors).toEqual([])
  })
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`music categories and previews use MusicBrainz facts in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans,
      errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeClassificationFixture, { language })
    await page.goto('/')
    await navigate(page, c.settingsOrganization)
    const panel = page.getByRole('region', { name: c.classification, exact: true })
    await panel.getByRole('checkbox', { name: c.classificationEnabled, exact: true }).check()
    await panel.getByRole('button', { name: c.classificationAddCategory, exact: true }).click()
    const category = panel.locator('.classification-card').first()
    await category.getByRole('textbox', { name: c.classificationId, exact: true }).fill('rock')
    await category.getByRole('textbox', { name: c.classificationName, exact: true }).fill('Rock 摇滚')
    await category.getByRole('combobox', { name: c.classificationType, exact: true }).selectOption('music')
    await category.getByRole('textbox', { name: c.classificationPath, exact: true }).fill('Music/Rock')
    await panel.getByRole('button', { name: c.classificationAddRule, exact: true }).click()
    const rule = panel
      .locator('.classification-card')
      .filter({ has: page.getByRole('combobox', { name: c.classificationRuleKind, exact: true }) })
    await rule.getByRole('textbox', { name: c.classificationId, exact: true }).fill('rock-albums')
    await rule.getByRole('textbox', { name: c.classificationName, exact: true }).fill('Rock albums')
    await rule.getByRole('combobox', { name: c.classificationCategoryRule, exact: true }).selectOption('rock')
    await expect(rule.getByRole('checkbox', { name: c.sourceMusic, exact: true })).toBeChecked()
    const condition = rule.locator('.classification-condition').first()
    await condition
      .getByRole('combobox', { name: c.classificationField, exact: true })
      .selectOption('music.entity_type')
    await condition.getByRole('textbox', { name: c.classificationValue, exact: true }).fill('album')
    await panel.getByRole('button', { name: c.classificationSave, exact: true }).click()
    await expect(panel.getByRole('status')).toHaveText(c.classificationSaved)
    const saved = await page.evaluate(() => ({
      category: window.classificationFixture.state.policy.categories[0],
      rule: window.classificationFixture.state.policy.rules[0],
    }))
    expect(saved.category).toMatchObject({ id: 'rock', media_kind: 'music', path: ['Music', 'Rock'] })
    expect(saved.rule).toMatchObject({
      category_id: 'rock',
      media_kinds: ['music'],
      sources: ['musicbrainz'],
      when: { kind: 'compare', field: 'music.entity_type', operator: 'equals', value: 'album' },
    })

    const preview = panel.locator('.classification-preview')
    await preview.locator('summary').click()
    await preview.getByRole('combobox', { name: c.classificationType, exact: true }).selectOption('music')
    await preview.getByRole('textbox', { name: c.classificationTitle, exact: true }).fill('Night Drive')
    await preview.getByRole('textbox', { name: c.classificationMusicGenres, exact: true }).fill('rock, electronic')
    await preview.getByRole('textbox', { name: c.classificationMusicArtists, exact: true }).fill('Fixture Artist')
    await preview.getByRole('textbox', { name: c.classificationMusicReleaseStatus, exact: true }).fill('Official')
    await preview.getByRole('button', { name: c.classificationPreview, exact: true }).click()
    await expect(preview.locator('output')).toContainText('Rock 摇滚')
    const request = await page.evaluate(() => window.classificationFixture.previews.at(-1))
    expect(request).toMatchObject({
      media: null,
      music: {
        source: 'musicbrainz',
        entity_type: 'album',
        title: 'Night Drive',
        genres: ['rock', 'electronic'],
        artists: ['Fixture Artist'],
        release_status: 'Official',
      },
      fetch_metadata: false,
    })
    await panel.screenshot({
      path: `test-results/ui/classification-music-${language}.png`,
      animations: 'disabled',
    })
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    classificationFixture: ReturnType<typeof initializeClassificationFixture>
  }
}

function initializeClassificationFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const policy = {
    version: 1,
    revision: '',
    enabled: false,
    category_folders: true,
    fetch_missing_metadata: true,
    categories: [] as ClassificationCategory[],
    rules: [] as ClassificationRule[],
    fallbacks: {},
    aliases: {},
  }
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
  const fixture = {
    settings: {
      tmdb_url: '',
      prowlarr_url: '',
      qbittorrent_url: '',
      qbittorrent_username: '',
      library_path: '',
      path_mappings: [],
      language,
      theme: language === 'en' ? 'light' : 'dark',
      recognition_words: [],
      media_server_kind: 'jellyfin',
    } as FixtureSettings,
    state: { policy, history: [] as ClassificationPolicy[] },
    conflict: false,
    previews: [] as ClassificationPreviewRequest[],
    subscriptions: [
      {
        downloader_id: null,
        search_imdb: false,
        download_directory: null,
        text_match_mode: 'literal',
        interval_minutes: null,
        episode_policy: 'metadata',
        completion_policy: 'keep_watching',
        id: 'movie:42',
        revision: 'one',
        media,
        query: 'A Film',
        min_seeders: 0,
        required: '',
        excluded: '',
        enabled: false,
        last_run: null,
        source: 'search',
        season: null,
        start_episode: 1,
        end_episode: null,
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
        custom_words: [],
        category_id: null,
      },
    ],
  }
  Object.assign(window, { classificationFixture: fixture })
  const fields = [
    { id: 'media.year', value_type: 'number', operators: ['equals', 'gte', 'between', 'exists', 'not_exists'] },
    {
      id: 'media.genre_keys',
      value_type: 'string_list',
      operators: ['contains_any', 'contains_all', 'contains_none', 'exists', 'not_exists'],
    },
    { id: 'media.title', value_type: 'string', operators: ['equals', 'contains', 'starts_with'] },
    { id: 'music.entity_type', value_type: 'string', operators: ['equals', 'not_equals', 'in', 'not_in'] },
    {
      id: 'music.genres',
      value_type: 'string_list',
      operators: ['contains_any', 'contains_all', 'contains_none', 'exists', 'not_exists'],
    },
    { id: 'music.artists', value_type: 'string_list', operators: ['contains_any', 'contains_all', 'contains_none'] },
    {
      id: 'music.release_status',
      value_type: 'string',
      operators: ['equals', 'not_equals', 'in', 'not_in', 'exists', 'not_exists'],
    },
  ]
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
            return copy(fixture.settings)
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 1, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'subscriptions':
            return copy(fixture.subscriptions)
          case 'save_subscription':
            fixture.subscriptions = [copy(args.subscription)]
            return
          case 'release_rule_library':
            return { catalog: { revision: '', rules: [] as ClassificationRule[], groups: [] }, builtins: [] }
          case 'classification_library':
            return { state: copy(fixture.state), fields: copy(fields) }
          case 'save_classification_policy':
            if (fixture.conflict) throw { code: 'classification_changed', message: 'Fixture conflict' }
            if (fixture.state.policy.revision) fixture.state.history.unshift(copy(fixture.state.policy))
            fixture.state.policy = { ...copy(args.policy), revision: 'published-revision' }
            return copy(fixture.state)
          case 'preview_classification': {
            const request = copy(args.request)
            fixture.previews.push(request)
            if (request.media?.title === 'slow') await new Promise((resolve) => setTimeout(resolve, 500))
            const category =
              request.policy.categories.find(
                (category) =>
                  category.id === (request.category_id ?? request.policy.fallbacks.music) &&
                  category.media_kind === (request.music ? 'music' : request.media?.kind),
              ) ??
              request.policy.categories.find(
                (category) => category.media_kind === (request.music ? 'music' : request.media?.kind),
              )
            return {
              snapshot: {
                version: 1,
                policy_revision: request.policy.revision,
                facts: request.music
                  ? {
                      entity_id: request.music.id,
                      source: 'musicbrainz',
                      media_id: 0,
                      media_kind: 'music',
                      values: {},
                    }
                  : {
                      entity_id: String(request.media?.id),
                      source: 'tmdb',
                      media_id: request.media?.id,
                      media_kind: request.media?.kind,
                      values: {},
                    },
                recommended: null,
                effective: category
                  ? {
                      category_id: category.id,
                      name: category.name,
                      path: category.path,
                      rule_id: null,
                      origin: 'manual',
                    }
                  : null,
                labels: [request.music?.title ?? request.media?.title],
                missing_fields: [],
                category_folders: true,
              },
              trace: [],
            }
          }
          default:
            return []
        }
      },
    },
  })

  return fixture
}
