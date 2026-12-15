import { expect, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type { ReleaseRuleCatalog, ReleaseRulePreviewRequest } from '../../src/shared/api/generated'
import type { CommandPayload } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`release rule catalog, previews and ordered subscriptions in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const warnings: string[] = []
    page.on('pageerror', (error) => warnings.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) warnings.push(message.text())
    })
    await page.addInitScript(initializeRulesFixture, { language })
    await page.goto('/')
    await navigate(page, c.settingsAutomation)
    const panel = page.getByRole('region', { name: c.releaseRules, exact: true })
    await panel.getByText(c.ruleBuiltins, { exact: true }).click()
    await expect(panel.locator('.rule-builtins')).toContainText(c.ruleBuiltin_FREE)
    await panel.getByText(c.ruleBuiltins, { exact: true }).click()
    await panel.getByRole('button', { name: c.ruleAdd, exact: true }).click()
    const rule = panel.locator('.rule-card').first()
    await rule.getByRole('textbox', { name: c.ruleId, exact: true }).fill('dual')
    await rule.getByRole('textbox', { name: c.ruleName, exact: true }).fill('Dual audio')
    await rule.getByRole('textbox', { name: c.required, exact: true }).fill('国语|中字')
    await rule.getByRole('checkbox', { name: c.ruleField_labels, exact: true }).check()
    await rule.getByRole('spinbutton', { name: c.ruleMinSize, exact: true }).fill('50')
    await rule.getByRole('spinbutton', { name: c.ruleMinAge, exact: true }).fill('60')
    await rule.getByRole('spinbutton', { name: c.ruleMaxAge, exact: true }).fill('120')
    await rule.getByRole('spinbutton', { name: c.ruleFactor, exact: true }).fill('0')
    await rule.getByRole('textbox', { name: c.ruleLanguages, exact: true }).fill('zh, cn')
    await rule.getByRole('textbox', { name: c.ruleCountries, exact: true }).fill('CN, HK')
    await panel.getByRole('button', { name: c.ruleAddGroup, exact: true }).click()
    const group = panel.locator('.rule-card').nth(1)
    await group.getByRole('textbox', { name: c.ruleId, exact: true }).fill('preferred')
    await group.getByRole('textbox', { name: c.ruleName, exact: true }).fill('Preferred')
    await group.getByRole('textbox', { name: c.ruleExpression, exact: true }).fill('dual & 1080P > 4K')
    await expect(group.getByRole('combobox', { name: c.ruleCategory, exact: true })).toBeDisabled()
    await group.getByRole('combobox', { name: c.workflowMediaType, exact: true }).selectOption('movie')
    await group.getByRole('combobox', { name: c.ruleCategory, exact: true }).selectOption('films')
    await group.getByRole('combobox', { name: c.workflowMediaType, exact: true }).selectOption('tv')
    await expect(group.getByRole('combobox', { name: c.ruleCategory, exact: true })).toHaveValue('films')
    await expect(
      group.getByRole('combobox', { name: c.ruleCategory, exact: true }).locator('option:checked'),
    ).toContainText(c.classificationUnavailable)
    await panel.getByRole('button', { name: c.ruleSave, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorRuleCategoryMissing)
    await group.getByRole('combobox', { name: c.workflowMediaType, exact: true }).selectOption('movie')
    await panel.getByRole('button', { name: c.ruleAddGroup, exact: true }).click()
    const second = panel.locator('.rule-card').nth(2)
    await second.getByRole('textbox', { name: c.ruleId, exact: true }).fill('fallback')
    await second.getByRole('textbox', { name: c.ruleName, exact: true }).fill('Fallback')
    await second.getByRole('combobox', { name: c.workflowMediaType, exact: true }).selectOption('tv')
    await second.getByRole('combobox', { name: c.ruleCategory, exact: true }).selectOption('series')
    await second
      .getByRole('combobox', { name: c.workflowMediaType, exact: true })
      .selectOption({ label: c.workflowAnyType })
    await expect(second.getByRole('combobox', { name: c.ruleCategory, exact: true })).toBeDisabled()
    await expect(second.getByRole('combobox', { name: c.ruleCategory, exact: true })).toHaveValue('')
    await panel.getByRole('button', { name: c.ruleSave, exact: true }).click()
    await expect(panel.getByRole('status')).toHaveText(c.ruleSaved)
    const saved = await page.evaluate(() => window.rulesFixture.catalog)
    expect(saved.rules[0]).toMatchObject({
      id: 'dual',
      fields: ['labels'],
      required: '国语|中字',
      min_size_mib: 50,
      max_size_mib: null,
      min_age_minutes: 60,
      max_age_minutes: 120,
      download_volume_factor: 0,
      original_languages: ['zh', 'cn'],
      origin_countries: ['CN', 'HK'],
    })
    expect(saved.groups[0]).toMatchObject({ media_kind: 'movie', category_id: 'films' })
    await panel.getByText(c.rulePreview, { exact: true }).click()
    const preview = panel.locator('.rule-preview')
    await preview.getByRole('checkbox', { name: 'Preferred', exact: true }).check()
    await preview.getByRole('textbox', { name: c.releaseTextSampleDescription, exact: true }).fill('国语')
    const details = preview.getByText(c.ruleAdvancedSample, { exact: true })
    await details.click()
    await preview.getByRole('textbox', { name: c.rulePublishedAt, exact: true }).fill('2026-10-22T15:00:00+08:00')
    await preview
      .getByRole('textbox', { name: c.rulePromotionExpiresAt, exact: true })
      .fill('2026-10-23T15:00:00+08:00')
    await preview.getByRole('spinbutton', { name: c.ruleFactor, exact: true }).fill('0.5')
    await preview.getByRole('textbox', { name: c.ruleOriginalLanguage, exact: true }).fill('zh')
    await preview.getByRole('textbox', { name: c.ruleOriginCountries, exact: true }).fill('CN')
    await preview.getByRole('combobox', { name: c.ruleSampleCategory, exact: true }).selectOption('films')
    await preview.getByRole('button', { name: c.ruleTest, exact: true }).click()
    await expect(preview.locator('output')).toContainText(c.ruleAccepted)
    expect(await page.evaluate(() => window.rulesFixture.preview)).toMatchObject({
      group_ids: ['preferred'],
      release: {
        description: '国语',
        size: 1073741824,
        attributes: {
          published_at: '2026-10-22T15:00:00+08:00',
          promotion_expires_at: '2026-10-23T15:00:00+08:00',
          download_volume_factor: 0.5,
        },
        original_language: 'zh',
        origin_countries: ['CN'],
        category_id: 'films',
      },
      media_kind: 'movie',
    })
    await preview.getByRole('combobox', { name: c.ruleSampleCategory, exact: true }).selectOption('')
    await expect(preview.locator('output')).toHaveCount(0)
    await preview.getByRole('button', { name: c.ruleTest, exact: true }).click()
    await expect(preview.locator('output')).toContainText(c.ruleSkipped)
    await preview.getByRole('combobox', { name: c.ruleSampleCategory, exact: true }).selectOption('films')
    await preview.getByRole('combobox', { name: c.workflowMediaType, exact: true }).selectOption('tv')
    await expect(preview.getByRole('combobox', { name: c.ruleSampleCategory, exact: true })).toHaveValue('')
    await preview.getByRole('combobox', { name: c.workflowMediaType, exact: true }).selectOption('movie')
    await preview.getByRole('combobox', { name: c.ruleSampleCategory, exact: true }).selectOption('films')
    await rule.getByRole('textbox', { name: c.required, exact: true }).fill('[')
    await preview.getByRole('button', { name: c.ruleTest, exact: true }).click()
    await expect(preview.getByRole('alert')).toHaveText(c.errorFilterRequiredRegex)
    await rule.getByRole('textbox', { name: c.required, exact: true }).fill('国语|中字')
    await preview.getByRole('textbox', { name: c.releaseTextSampleTitle, exact: true }).fill('slow')
    await preview.getByRole('button', { name: c.ruleTest, exact: true }).click()
    await preview.getByRole('textbox', { name: c.releaseTextSampleTitle, exact: true }).fill('Current')
    await preview.getByRole('button', { name: c.ruleTest, exact: true }).click()
    await expect(preview.locator('output')).toContainText(c.ruleAccepted)
    await page.waitForTimeout(600)
    await expect(preview.locator('output')).toContainText(c.ruleAccepted)
    await details.click()
    await expect(preview.getByRole('spinbutton', { name: c.ruleFactor, exact: true })).not.toBeVisible()
    await preview.getByRole('button', { name: c.ruleTest, exact: true }).click()
    await expect(preview.locator('output')).toContainText(c.ruleAccepted)
    expect(await page.evaluate(() => window.rulesFixture.preview?.release.attributes.download_volume_factor)).toBe(0.5)
    for (const entry of [rule, group, second]) await entry.locator('summary').click()
    await preview.screenshot({ path: `test-results/ui/release-rules-preview-${language}.png`, animations: 'disabled' })
    await preview.locator(':scope > summary').click()
    await panel.evaluate((element) => element.scrollIntoView({ block: 'start' }))
    await page.screenshot({ path: `test-results/ui/release-rules-${language}.png`, animations: 'disabled' })
    await page.evaluate(() => {
      window.rulesFixture.conflict = true
    })
    await panel.getByRole('button', { name: c.ruleSave, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorRuleCatalogChanged)
    await group.locator('summary').click()
    await expect(group.getByRole('textbox', { name: c.ruleExpression, exact: true })).toHaveValue('dual & 1080P > 4K')
    await panel.getByRole('button', { name: c.refresh, exact: true }).click()
    const reload = page.getByRole('alertdialog')
    await expect(reload).toContainText(c.ruleReloadConfirm)
    await reload.getByRole('button', { name: c.cancel, exact: true }).click()
    await expect(group.getByRole('textbox', { name: c.ruleExpression, exact: true })).toBeVisible()
    await navigate(page, c.discover)
    await page.getByRole('button', { name: /A Film/ }).click()
    await page.getByRole('dialog').getByRole('button', { name: c.subscribe, exact: true }).click()
    const dialog = page.getByRole('dialog'),
      selector = dialog.locator('.rule-group-selector')
    await selector.locator('summary').click()
    for (const id of ['preferred', 'fallback']) {
      await selector.getByRole('combobox', { name: c.ruleAvailableGroups, exact: true }).selectOption(id)
      await selector.getByRole('button', { name: c.ruleAddGroup, exact: true }).click()
    }
    await selector.getByRole('button', { name: `${c.ruleMoveUp} fallback`, exact: true }).click()
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    expect(await page.evaluate(() => window.rulesFixture.subscriptions[0].quality.rule_groups)).toEqual([
      'fallback',
      'preferred',
    ])
    await page.evaluate(() => {
      window.rulesFixture.catalog.groups = window.rulesFixture.catalog.groups.filter(
        (group) => group.id !== 'preferred',
      )
    })
    await page.getByRole('tabpanel').getByRole('button', { name: c.settings, exact: true }).click()
    await expect(selector).toContainText(c.ruleUnavailable)
    await expect(selector.getByRole('listitem')).toHaveCount(2)
    expect(warnings).toEqual([])
  })
}

declare global {
  interface Window {
    rulesFixture: ReturnType<typeof initializeRulesFixture>
  }
}

function initializeRulesFixture({ language }: { language: 'en' | 'zh-Hans' }) {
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
    catalog: { revision: '', rules: [], groups: [] },
    subscriptions: [],
    preview: null as ReleaseRulePreviewRequest | null,
    saves: [] as ReleaseRuleCatalog[],
    conflict: false,
    categories: [
      { id: 'films', name: 'Films', media_kind: 'movie', enabled: true, path: ['Films'], labels: [] },
      { id: 'series', name: 'Series', media_kind: 'tv', enabled: true, path: ['Series'], labels: [] },
    ],
  }
  Object.assign(window, { rulesFixture: state })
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
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'classification_library':
            return {
              fields: [],
              state: {
                history: [],
                policy: {
                  version: 1,
                  revision: 'categories',
                  enabled: true,
                  category_folders: true,
                  fetch_missing_metadata: false,
                  rules: [],
                  aliases: {},
                  fallbacks: {},
                  categories: structuredClone(state.categories),
                },
              },
            }
          case 'release_rule_library':
            return structuredClone({
              catalog: state.catalog,
              builtins: [
                { id: '1080P', name: '1080p', required: '\\b1080p\\b' },
                {
                  id: 'FREE',
                  name: 'Freeleech',
                  required: '',
                  download_volume_factor: 0,
                  original_languages: [],
                },
              ],
            })
          case 'save_release_rule_catalog':
            if (state.conflict) throw { code: 'rule_catalog_changed', message: 'Conflict' }
            if (
              args.catalog.groups.some(
                (group) =>
                  group.category_id &&
                  !state.categories.some(
                    (category) =>
                      category.id === group.category_id && category.media_kind === group.media_kind && category.enabled,
                  ),
              )
            )
              throw { code: 'rule_category_missing', message: 'Unavailable category' }
            state.saves.push(structuredClone(args.catalog))
            state.catalog = { ...structuredClone(args.catalog), revision: 'saved' }
            return structuredClone(state.catalog)
          case 'preview_release_rules':
            state.preview = structuredClone(args.request)
            if (args.request.catalog.rules[0].required === '[')
              throw { code: 'filter_required_regex', message: 'Invalid regex' }
            if (args.request.release.title === 'slow') {
              await new Promise((resolve) => setTimeout(resolve, 500))
              return { matches: false, priority: null, groups: [] }
            }
            return {
              matches: true,
              priority: { score: 99, fingerprint: 'preview', catalog_revision: '' },
              groups: args.request.group_ids.map((group_id: string) => {
                const group = args.request.catalog.groups.find((value) => value.id === group_id)
                const applied =
                  (!group.media_kind || group.media_kind === args.request.media_kind) &&
                  (!group.category_id || group.category_id === args.request.release.category_id)
                return { group_id, level: applied ? 2 : null, applied }
              }),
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
          case 'save_subscription':
            state.subscriptions = [
              JSON.parse(JSON.stringify({ ...args.subscription, id: 'movie:42', revision: 'saved' })),
            ]
            return
          case 'subscriptions':
            return structuredClone(state.subscriptions)
          default:
            return []
        }
      },
    },
  })

  return state
}
