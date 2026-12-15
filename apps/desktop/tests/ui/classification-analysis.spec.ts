import { expect, test } from '@playwright/test'
import type { LibraryClassificationPlan, LibraryClassificationResult } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`compare draft policy impact and review atomic library classification updates in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeClassificationAnalysisFixture, { language })
    await page.goto('/')
    await navigate(page, c.settingsOrganization)
    const policyPanel = page.getByRole('region', { name: c.classification, exact: true })
    await policyPanel.getByRole('textbox', { name: c.classificationPath, exact: true }).first().fill('Future')
    const impact = policyPanel.locator('.classification-impact')
    await impact.locator('summary').first().click()
    await impact.getByRole('spinbutton', { name: c.impactLimit, exact: true }).fill('10')
    await impact.getByRole('button', { name: c.impactRun, exact: true }).click()
    await expect(impact.getByRole('status')).toHaveText(
      c.impactSummary.replace('{compared}', '3').replace('{changed}', '1').replace('{failed}', '0'),
    )
    await expect(impact.getByText(c.impactTruncated, { exact: true })).toBeVisible()
    await expect(impact.getByRole('table')).toContainText('New')
    await impact.locator('.impact-entry summary').first().click()
    await expect(impact.locator('.impact-entry').first().getByText(c.impactBefore, { exact: true })).toBeVisible()
    await expect(impact.locator('.impact-entry').first().getByText(c.impactAfter, { exact: true })).toBeVisible()
    await impact.screenshot({ path: `test-results/ui/classification-impact-${language}.png`, animations: 'disabled' })
    const request = await page.evaluate(() =>
      window.classificationAnalysisFixture.calls.find((r) => r.type === 'analyze_classification_impact'),
    )
    expect(request.args.request.limit).toBe(10)
    expect(request.args.request.fetch_metadata).toBe(false)
    expect(request.args.request.policy.categories[0].path).toEqual(['Future'])
    await policyPanel.getByRole('textbox', { name: c.classificationName, exact: true }).first().fill('Changed')
    await expect(impact.getByRole('status')).toHaveCount(0)
    await impact.getByRole('checkbox', { name: c.impactFetch, exact: true }).check()
    await impact.getByRole('button', { name: c.impactRun, exact: true }).click()
    await expect(impact.getByRole('status')).toBeVisible()
    await navigate(page, c.library)
    const panel = page.getByRole('region', { name: c.reclassTitle, exact: true })
    await panel.locator('summary').first().click()
    await panel.getByRole('button', { name: c.batchScrapeSelectPage, exact: true }).click()
    await panel.getByRole('combobox', { name: /^.*C:\/Media\/manual\// }).selectOption('automatic')
    await panel.getByRole('button', { name: c.reclassPreview.replace('{count}', '3'), exact: true }).click()
    const dialog = page.getByRole('dialog', { name: c.reclassReview, exact: true })
    await expect(dialog.getByRole('checkbox')).toHaveCount(3)
    await expect(dialog.getByRole('checkbox').last()).toBeDisabled()
    await expect(dialog.getByText(c.errorClassificationCategory, { exact: true })).toBeVisible()
    const preview = await page.evaluate(() =>
      window.classificationAnalysisFixture.calls.find((r) => r.type === 'preview_library_classification'),
    )
    expect(preview.args.requests.find((r) => r.item_id === 'manual').choice).toEqual({ mode: 'automatic' })
    expect(preview.args.requests.find((r) => r.item_id === 'one').choice).toEqual({ mode: 'keep_manual' })
    await dialog.getByRole('checkbox').nth(1).uncheck()
    await expect(
      dialog.getByRole('button', { name: c.reclassConfirm.replace('{count}', '1'), exact: true }),
    ).toBeInViewport()
    await dialog.screenshot({ path: `test-results/ui/library-classification-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: c.reclassConfirm.replace('{count}', '1'), exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveText(c.errorReclassChanged)
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    await panel.getByRole('button', { name: c.reclassReview, exact: true }).click()
    await dialog.getByRole('checkbox').nth(1).uncheck()
    await dialog.getByRole('button', { name: c.reclassConfirm.replace('{count}', '1'), exact: true }).click()
    await expect(dialog.getByRole('status')).toHaveText(c.reclassDone.replace('{count}', '1'))
    const writes = await page.evaluate(() =>
      window.classificationAnalysisFixture.calls.filter((r) => r.type === 'execute_library_classification'),
    )
    expect(writes[1].args.item_ids).toEqual(['one'])
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    await expect(panel.getByText(c.reclassHistory, { exact: true })).toBeVisible()
    await panel.getByRole('button', { name: c.batchScrapeSelectPage, exact: true }).click()
    await panel.getByRole('button', { name: c.reclassPreview.replace('{count}', '3'), exact: true }).click()
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    page.once('dialog', (d) => void d.accept())
    await panel.getByRole('button', { name: c.reclassDiscard, exact: true }).click()
    await expect(panel.getByText(c.reclassSaved, { exact: true })).toHaveCount(0)
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    classificationAnalysisFixture: ReturnType<typeof initializeClassificationAnalysisFixture>
  }
}

function initializeClassificationAnalysisFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(v: T): T => JSON.parse(JSON.stringify(v))
  const policy = {
    version: 1,
    revision: 'published-1',
    enabled: true,
    category_folders: true,
    fetch_missing_metadata: false,
    categories: [
      { id: 'old', name: 'Old', media_kind: 'movie', path: ['Old'], enabled: true, labels: ['old'] },
      { id: 'new', name: 'New', media_kind: 'movie', path: ['New'], enabled: true, labels: ['new'] },
    ],
    rules: [],
    fallbacks: { movie: 'old' },
    aliases: {},
  }
  const snapshot = (category_id: string, manual = false) => ({
    version: 1,
    policy_revision: 'published-1',
    facts: { source: 'tmdb', media_id: 1, media_kind: 'movie', values: {} },
    recommended: { category_id: 'old', name: 'Old', path: ['Old'], rule_id: null, origin: 'fallback' },
    effective: {
      category_id,
      name: category_id === 'old' ? 'Old' : 'New',
      path: [category_id === 'old' ? 'Old' : 'New'],
      rule_id: null,
      origin: manual ? 'manual' : 'fallback',
    },
    labels: [category_id],
    missing_fields: [],
    category_folders: true,
  })
  const items = ['one', 'manual', 'invalid'].map((id, index) => ({
    location: null,
    id,
    media: {
      imdb_id: null,
      original_language: null,
      id: index + 1,
      kind: 'movie',
      title: `Film ${index + 1}`,
      original_title: '',
      year: '2026',
      overview: '',
      poster: null,
      backdrop: null,
      rating: 8,
      facts: {},
    },
    path: `C:/Media/${id}/${'Long directory '.repeat(6)}video.mkv`,
    added_at: '2026-10-24T00:00:00Z',
    recognition: null,
    classification: snapshot(index === 1 ? 'new' : 'old', index === 1),
    availability: 'present',
    checked_at: null,
  }))
  const fixture = {
    items,
    plans: [] as LibraryClassificationPlan[],
    history: [] as LibraryClassificationResult[],
    calls: [] as FixtureCommand[],
    attempts: 0,
  }
  Object.assign(window, { classificationAnalysisFixture: fixture })
  const settings: FixtureSettings = {
    tmdb_url: 'https://api.themoviedb.org/3',
    prowlarr_url: '',
    qbittorrent_url: '',
    qbittorrent_username: '',
    library_path: 'C:/Media',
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
        const request = copy(payload.command)
        fixture.calls.push(request)
        switch (request.type) {
          case 'get_settings':
            return copy(settings)
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: items.length, active_jobs: 0, recent_jobs: [] }
          case 'library':
            return copy(items)
          case 'library_inventory':
            return { files: [], last_scan: null }
          case 'classification_library':
            return { state: { policy: copy(policy), history: [] as LibraryClassificationResult[] }, fields: [] }
          case 'analyze_classification_impact':
            return {
              baseline_revision: policy.revision,
              sampled_at: '2026-10-24T00:00:00Z',
              scanned: 4,
              skipped: 1,
              truncated: true,
              compared: 3,
              changed: 1,
              partial: 1,
              degraded: 1,
              previous_categories: { old: 3 },
              proposed_categories: { old: 2, new: 1 },
              groups: [{ kind: 'movie', sampled: 3, changed: 1, degraded: 1 }],
              entries: items.map((item, index) => ({
                source: 'library',
                record_id: item.id,
                media: item.media,
                previous: snapshot('old'),
                proposed: snapshot(index === 0 ? 'new' : 'old'),
                changed_fields: index === 0 ? ['category', 'path', 'labels'] : [],
                error: null,
              })),
            }
          case 'library_classification_plans':
            return copy(fixture.plans)
          case 'library_classification_history':
            return copy(fixture.history)
          case 'preview_library_classification': {
            const plan = {
              id: crypto.randomUUID(),
              root: 'C:/Media',
              language,
              policy_revision: policy.revision,
              created_at: '2026-10-24T00:00:00Z',
              entries: request.args.requests.map((r) => {
                const item = items.find((i) => i.id === r.item_id)
                if (!item) throw new Error(`Missing classification item ${r.item_id}`)
                return {
                  item_id: item.id,
                  title: item.media.title,
                  path: item.path,
                  previous: item.classification,
                  proposed: item.id === 'invalid' ? null : snapshot(item.id === 'one' ? 'new' : 'old'),
                  changed_fields: ['category', 'path', 'labels'],
                  error:
                    item.id === 'invalid'
                      ? { code: 'classification_category', message: 'Invalid category', retryable: false }
                      : null,
                }
              }),
            }
            fixture.plans.unshift(plan)
            return copy(plan)
          }
          case 'execute_library_classification': {
            if (++fixture.attempts === 1)
              throw { code: 'library_classification_changed', message: 'Changed record', retryable: false }
            const plan = fixture.plans.find((p) => p.id === request.args.plan_id)
            const result = {
              plan_id: plan.id,
              item_ids: copy(request.args.item_ids),
              items: request.args.item_ids.map((id: string) => {
                const item = items.find((i) => i.id === id)
                const entry = plan.entries.find((e) => e.item_id === id)
                if (!item || !entry) throw new Error(`Missing classification result ${id}`)
                item.classification = copy(entry.proposed)
                return copy(item)
              }),
              completed_at: '2026-10-24T00:05:00Z',
            }
            fixture.history.unshift(result)
            fixture.plans = fixture.plans.filter((p) => p.id !== plan.id)
            return copy(result)
          }
          case 'discard_library_classification':
            fixture.plans = fixture.plans.filter((p) => p.id !== request.args.plan_id)
            return null
          default:
            return []
        }
      },
    },
  })

  return fixture
}
