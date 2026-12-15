import { expect, test } from '@playwright/test'
import type {
  LibraryFile,
  LibraryItem,
  Media,
  NfoImportPlan,
  NfoImportResult,
  ReleaseRecognition,
} from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`review NFO batches, reject stale imports and preserve prior matches in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeNfoFixture, { language })
    await page.goto('/')
    await navigate(page, c.library)
    const panel = page.getByRole('region', { name: c.nfoImportTitle, exact: true })
    await panel.locator('summary').first().click()
    await panel.getByRole('button', { name: c.nfoImportSelectPage, exact: true }).click()
    await panel.getByRole('button', { name: c.nfoImportPreview.replace('{count}', '3'), exact: true }).click()
    const dialog = page.getByRole('dialog', { name: c.nfoImportReview, exact: true })
    await expect(dialog).toBeVisible()
    await expect(dialog.getByText(`${c.movies} · IMDb tt1234567`, { exact: true })).toBeVisible()
    await expect(
      dialog.getByText(c.nfoImportEpisodes.replace('{season}', '0').replace('{episodes}', '2, 4'), { exact: true }),
    ).toBeVisible()
    await expect(dialog.getByText(c.errorNfoMissing, { exact: true })).toBeVisible()
    await expect(dialog.getByRole('checkbox', { name: 'C:/Media/missing.mkv', exact: true })).toBeDisabled()
    expect(await page.evaluate(() => window.nfoFixture.items.length)).toBe(1)
    await dialog.getByRole('checkbox', { name: 'C:/Media/Show/episodes.mkv', exact: true }).uncheck()
    await page.evaluate(() => {
      window.nfoFixture.stale = true
    })
    await dialog.getByRole('button', { name: c.nfoImportConfirm.replace('{count}', '1'), exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveText(c.errorNfoChanged)
    await dialog.screenshot({ path: `test-results/ui/nfo-import-${language}.png` })
    await dialog.getByRole('button', { name: c.cancel, exact: true }).click()
    await panel.getByRole('button', { name: c.nfoImportReview, exact: true }).click()
    await page.evaluate(() => {
      window.nfoFixture.stale = false
    })
    await dialog.getByRole('button', { name: c.nfoImportConfirm.replace('{count}', '2'), exact: true }).click()
    await expect(dialog.getByRole('status')).toHaveText(c.nfoImportDone.replace('{count}', '2'))
    const saved = await page.evaluate(() => {
      const request = window.nfoFixture.requests.filter((request) => request.type === 'execute_nfo_import').at(-1)
      if (!request) throw new Error('Expected an NFO execution request')
      return request.args
    })
    expect(saved.file_ids.sort()).toEqual(['f0', 'f1'])
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    await expect(panel.getByText(c.nfoImportHistory, { exact: true })).toBeVisible()
    await panel.getByRole('checkbox', { name: c.nfoImportOnlyUnidentified, exact: true }).uncheck()
    await panel.getByRole('checkbox', { name: /C:\/Media\/known.mkv/ }).check()
    await panel.getByRole('button', { name: c.nfoImportPreview.replace('{count}', '1'), exact: true }).click()
    await expect(dialog.getByRole('checkbox', { name: 'C:/Media/known.mkv', exact: true })).not.toBeChecked()
    await expect(
      dialog.getByRole('button', { name: c.nfoImportConfirm.replace('{count}', '0'), exact: true }),
    ).toBeDisabled()
    await expect(
      dialog.getByText(c.nfoImportReplaces.replace('{title}', 'NFO 影片 10').replace('{id}', 'TMDB 10'), {
        exact: true,
      }),
    ).toBeVisible()
    await dialog.getByRole('button', { name: c.cancel, exact: true }).click()
    page.once('dialog', (dialog) => void dialog.accept())
    await panel.getByRole('button', { name: c.nfoImportDiscard, exact: true }).click()
    await expect(panel.getByRole('button', { name: c.nfoImportReview, exact: true })).toHaveCount(0)
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    nfoFixture: ReturnType<typeof initializeNfoFixture>
  }
}

function initializeNfoFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const media = (id: number, kind = 'movie'): Media => ({
    imdb_id: null,
    original_language: null,
    facts: {
      countries: null,
      genre_keys: null,
      genre_names: null,
      adult: null,
      runtime: null,
      content_rating: null,
      companies: null,
      networks: null,
    },
    id,
    kind,
    title: kind === 'movie' ? `NFO 影片 ${id}` : 'NFO 节目',
    original_title: '',
    year: '2026',
    overview: '本地剧情 & local overview',
    poster: null,
    backdrop: null,
    rating: 8,
  })
  const recognition: ReleaseRecognition = {
    rule_priority: null,
    rule_facts: null,
    title: 'Scanned file',
    year: null,
    season: null,
    episodes: [],
    resolution: 0,
    source: 'unknown',
    proper: false,
  }
  const files: LibraryFile[] = ['movie.mkv', 'Show/episodes.mkv', 'missing.mkv', 'known.mkv'].map((name, index) => ({
    id: `f${index}`,
    path: `C:/Media/${name}`,
    size: 100,
    recognition,
    availability: 'present',
    library_item_id: index === 3 ? 'known' : null,
    checked_at: '2026-10-22T00:00:00Z',
    signature: 'fixture',
  }))
  const state = {
    files,
    items: [
      {
        id: 'known',
        media: media(10),
        path: files[3].path,
        added_at: '2026-01-01',
        recognition,
        availability: 'present',
        checked_at: null,
        classification: null,
        location: null,
      },
    ] as LibraryItem[],
    plans: [] as NfoImportPlan[],
    history: [] as NfoImportResult[],
    requests: [] as FixtureCommand[],
    stale: false,
  }
  Object.assign(window, { nfoFixture: state })
  const settings = {
    language,
    theme: language === 'en' ? 'light' : 'dark',
    library_path: 'C:/Media',
    tmdb_url: 'https://api.themoviedb.org/3',
    prowlarr_url: '',
    qbittorrent_url: '',
    qbittorrent_username: '',
    media_server_url: '',
    media_server_kind: 'jellyfin',
    path_mappings: [],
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
        const { type, args } = copy(payload.command)
        state.requests.push(copy(payload.command))
        switch (type) {
          case 'get_settings':
            return copy(settings)
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: state.items.length, active_jobs: 0, recent_jobs: [] }
          case 'library':
            return copy(state.items)
          case 'library_inventory':
            return copy({
              files: state.files,
              last_scan: {
                root: 'C:/Media',
                present: 4,
                missing: 0,
                unavailable: 0,
                unidentified: 3,
                skipped_links: 0,
                scanned_at: '2026-10-22T00:00:00Z',
              },
            })
          case 'nfo_import_plans':
            return copy(state.plans)
          case 'nfo_import_history':
            return copy(state.history)
          case 'preview_nfo_import': {
            const plan: NfoImportPlan = {
              id: crypto.randomUUID(),
              root: 'C:/Media',
              created_at: '2026-10-22T00:00:00Z',
              entries: args.file_ids.map((file_id: string) => {
                const file = state.files.find((file) => file.id === file_id)
                if (!file) throw new Error('Fixture file not found')
                const missing = file_id === 'f2'
                const existing = state.items.find((item) => item.id === file.library_item_id)
                return {
                  file_id,
                  path: file.path,
                  media: missing
                    ? null
                    : file_id === 'f0'
                      ? { ...media(1234567), provider: 'imdb', imdb_id: 'tt1234567' }
                      : media(file_id === 'f1' ? 42 : 1, file_id === 'f1' ? 'tv' : 'movie'),
                  season: file_id === 'f1' ? 0 : null,
                  episodes: file_id === 'f1' ? [2, 4] : [],
                  sources: missing ? [] : [file.path.replace('.mkv', '.nfo')],
                  classification: null,
                  replaces: file.library_item_id ? copy(existing?.media ?? null) : null,
                  error_code: missing ? 'nfo_missing' : null,
                }
              }),
            }
            state.plans.unshift(plan)
            return copy(plan)
          }
          case 'execute_nfo_import': {
            if (state.stale) throw { code: 'nfo_changed', message: 'Server detail in English' }
            const plan = state.plans.find((plan) => plan.id === args.plan_id)
            if (!plan) throw new Error('Fixture NFO plan not found')
            const items = args.file_ids.map((file_id: string) => {
              const entry = plan.entries.find((entry) => entry.file_id === file_id),
                file = state.files.find((file) => file.id === file_id)
              if (!entry?.media || !file) throw new Error('Expected a recognized NFO entry and file')
              const item: LibraryItem = {
                classification: null,
                location: null,
                id: file.library_item_id || crypto.randomUUID(),
                media: copy(entry.media),
                path: file.path,
                added_at: '2026-10-22',
                availability: 'present',
                checked_at: '2026-10-22',
                recognition: { ...recognition, season: entry.season, episodes: entry.episodes },
              }
              file.library_item_id = item.id
              state.items = [...state.items.filter((old) => old.id !== item.id), item]
              return item
            })
            const result = {
              plan_id: plan.id,
              file_ids: args.file_ids,
              items,
              completed_at: '2026-10-22T00:00:00Z',
            }
            state.plans = state.plans.filter((plan) => plan.id !== args.plan_id)
            state.history.unshift(result)
            return copy(result)
          }
          case 'discard_nfo_import':
            state.plans = state.plans.filter((plan) => plan.id !== args.plan_id)
            return null
          default:
            return []
        }
      },
    },
  })

  return state
}
