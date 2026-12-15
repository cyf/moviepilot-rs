import { expect, test } from '@playwright/test'
import type { LibraryMatchPlan, LibraryMatchResult } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand, FixtureSettings } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`review ambiguous library identities, corrections and exact TV episodes in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeMatchingFixture, { language })
    await page.goto('/')
    await navigate(page, c.library)
    const panel = page.getByRole('region', { name: c.onlineMatchTitle, exact: true })
    await panel.locator('summary').first().click()
    await expect(panel.getByRole('list').getByRole('checkbox')).toHaveCount(4)
    await panel.getByRole('checkbox', { name: c.nfoImportOnlyUnidentified }).uncheck()
    await panel.getByRole('button', { name: c.batchScrapeSelectPage, exact: true }).click()
    await panel.getByText(c.onlineMatchOverrides, { exact: true }).click()
    await panel.getByRole('textbox', { name: /^.*C:\/Media\/movie\// }).fill('Arrival 2026')
    await panel.getByRole('combobox', { name: /^.*C:\/Media\/movie\// }).selectOption('movie')
    await panel.getByRole('button', { name: c.onlineMatchPreview.replace('{count}', '5'), exact: true }).click()
    const dialog = page.getByRole('dialog', { name: c.onlineMatchReview, exact: true })
    await expect(dialog).toBeVisible()
    await expect(dialog.getByRole('checkbox')).toHaveCount(5)
    await expect(dialog.getByRole('checkbox').nth(0)).toBeChecked()
    await expect(dialog.getByRole('checkbox').nth(2)).not.toBeChecked()
    await expect(dialog.getByRole('checkbox').nth(3)).toBeDisabled()
    await expect(dialog.getByText(c.onlineMatchTruncated, { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.errorLibraryMatchIdentity, { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.onlineMatchEmpty, { exact: true })).toBeVisible()
    const request = await page.evaluate(() =>
      window.matchingFixture.calls.find((c) => c.type === 'preview_library_matches'),
    )
    expect(request.args.requests.find((r) => r.file_id === 'movie')).toEqual({
      file_id: 'movie',
      query: 'Arrival 2026',
      kind: 'movie',
    })
    const tvChoice = dialog.getByRole('combobox', { name: /^.*C:\/Media\/tv\// })
    await tvChoice.selectOption('71')
    await dialog.getByRole('textbox', { name: /^.*C:\/Media\/tv\// }).fill('2,no')
    await expect(
      dialog.getByRole('button', { name: c.onlineMatchConfirm.replace('{count}', '2'), exact: true }),
    ).toBeDisabled()
    await dialog.getByRole('textbox', { name: /^.*C:\/Media\/tv\// }).fill('2,4')
    await expect(
      dialog.getByRole('button', { name: c.onlineMatchConfirm.replace('{count}', '2'), exact: true }),
    ).toBeInViewport()
    await dialog.screenshot({ path: `test-results/ui/library-matching-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: c.onlineMatchConfirm.replace('{count}', '2'), exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveText(c.errorLibraryMatchChanged)
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    await panel.getByRole('button', { name: c.onlineMatchReview, exact: true }).click()
    await tvChoice.selectOption('71')
    await dialog.getByRole('button', { name: c.onlineMatchConfirm.replace('{count}', '2'), exact: true }).click()
    await expect(dialog.getByRole('status')).toHaveText(c.onlineMatchDone.replace('{count}', '2'))
    const calls = await page.evaluate(() =>
      window.matchingFixture.calls.filter((c) => c.type === 'execute_library_matches'),
    )
    expect(calls[1].args.selections).toEqual([
      { file_id: 'movie', media_id: 42, season: null, episodes: [] },
      { file_id: 'tv', media_id: 71, season: 0, episodes: [2, 4] },
    ])
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    await expect(panel.getByText(c.onlineMatchHistory, { exact: true })).toBeVisible()
    await panel.getByRole('button', { name: c.batchScrapeSelectPage, exact: true }).click()
    await panel.getByRole('button', { name: c.onlineMatchPreview.replace('{count}', '5'), exact: true }).click()
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    page.once('dialog', (d) => void d.accept())
    await panel.getByRole('button', { name: c.onlineMatchDiscard, exact: true }).click()
    await expect(panel.getByText(c.onlineMatchSaved, { exact: true })).toHaveCount(0)
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    matchingFixture: ReturnType<typeof initializeMatchingFixture>
  }
}

function initializeMatchingFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const media = (id: number, kind = 'movie') => ({
    imdb_id: null,
    original_language: null,
    id,
    kind,
    title: kind === 'tv' ? '节目' : 'Arrival',
    original_title: kind === 'tv' ? 'Programme' : 'Arrival',
    year: '2026',
    overview: '',
    poster: null,
    backdrop: null,
    rating: 8,
    facts: {},
  })
  const files = ['movie', 'tv', 'existing', 'invalid', 'empty'].map((id) => ({
    id,
    path: `C:/Media/${id}/${'Long directory '.repeat(7)}video.mkv`,
    size: 100,
    recognition: {
      rule_priority: null,
      rule_facts: null,
      title: id,
      year: 2026,
      season: id === 'tv' ? 0 : null,
      episodes: id === 'tv' ? [2, 4] : [],
      resolution: 1080,
      source: 'webdl',
      proper: false,
    },
    availability: 'present',
    library_item_id: id === 'existing' ? 'existing-record' : null,
    checked_at: '2026-10-24',
    signature: id,
  }))
  const old = {
    location: null,
    classification: null,
    id: 'existing-record',
    media: media(99),
    path: files[2]?.path,
    added_at: '2020-01-01',
    recognition: null,
    availability: 'present',
    checked_at: null,
  }
  const fixture = {
    files,
    items: [old],
    plans: [] as LibraryMatchPlan[],
    history: [] as LibraryMatchResult[],
    calls: [] as FixtureCommand[],
    attempts: 0,
  }
  Object.assign(window, { matchingFixture: fixture })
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
            return { subscriptions: 0, library_items: fixture.items.length, active_jobs: 0, recent_jobs: [] }
          case 'library':
            return copy(fixture.items)
          case 'library_inventory':
            return { files: copy(files), last_scan: null }
          case 'library_match_plans':
            return copy(fixture.plans)
          case 'library_match_history':
            return copy(fixture.history)
          case 'preview_library_matches': {
            const plan = {
              id: crypto.randomUUID(),
              root: 'C:/Media',
              language,
              created_at: '2026-10-24T00:00:00Z',
              entries: request.args.requests.map((r) => {
                const file = files.find((file) => file.id === r.file_id)
                if (!file) throw new Error(`Missing library file ${r.file_id}`)
                const candidates = ['invalid', 'empty'].includes(file.id)
                  ? []
                  : file.id === 'tv'
                    ? [media(70, 'tv'), media(71, 'tv')]
                    : [media(42)]
                return {
                  file_id: file.id,
                  path: file.path,
                  query: r.query || file.recognition.title,
                  kind: r.kind || (file.id === 'tv' ? 'tv' : 'movie'),
                  year: 2026,
                  season: file.recognition.season,
                  episodes: file.recognition.episodes,
                  candidates,
                  recommended_id: ['movie', 'existing'].includes(file.id) ? 42 : null,
                  truncated: file.id === 'tv',
                  replaces: file.id === 'existing' ? old.media : null,
                  error:
                    file.id === 'invalid'
                      ? { code: 'library_match_identity', message: 'Conflicting IDs', retryable: false }
                      : null,
                }
              }),
            }
            fixture.plans.unshift(plan)
            return copy(plan)
          }
          case 'execute_library_matches': {
            if (++fixture.attempts === 1) throw { code: 'library_match_changed', message: 'Changed', retryable: false }
            const result = {
              plan_id: request.args.plan_id,
              selections: copy(request.args.selections),
              completed_at: '2026-10-24T00:05:00Z',
              items: request.args.selections.map((s) => {
                const file = files.find((file) => file.id === s.file_id)
                if (!file) throw new Error(`Missing selected library file ${s.file_id}`)
                file.library_item_id = `${file.id}-record`
                return {
                  location: null,
                  classification: null,
                  id: file.library_item_id,
                  path: file.path,
                  media: media(s.media_id, file.id === 'tv' ? 'tv' : 'movie'),
                  added_at: '2026-10-24',
                  availability: 'present',
                  checked_at: null,
                  recognition: { ...file.recognition, season: s.season, episodes: s.episodes },
                }
              }),
            }
            fixture.items.push(...result.items)
            fixture.plans = fixture.plans.filter((p) => p.id !== result.plan_id)
            fixture.history.unshift(result)
            return copy(result)
          }
          case 'discard_library_matches':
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
