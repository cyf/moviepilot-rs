import { expect, test } from '@playwright/test'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate, resolvedToken } from './navigate'

function initialize(language: 'en' | 'zh-Hans') {
  const copy = <Value>(value: Value): Value => JSON.parse(JSON.stringify(value))
  const media = {
    provider: 'tmdb' as const,
    episode_group: null as string | null,
    imdb_id: null,
    facts: {},
    id: 42,
    kind: 'tv',
    title: 'Grouped Show 剧集',
    original_title: 'Grouped Show',
    original_language: 'en',
    year: '2026',
    overview: 'Episode order fixture',
    poster: null,
    backdrop: null,
    rating: 8,
  }
  const episode = (season: number, number: number) => ({
    id: 400 + number,
    season,
    episode: number,
    title: `Grouped episode ${season}-${number}`,
    overview: '',
    air_date: '2026-10-15',
    runtime_minutes: 45,
    rating: 8,
    still: null,
    directors: [],
    writers: [],
    cast: [],
  })
  const catalog = (id: string) => ({
    media_id: 42,
    id,
    name: id === 'dvd-order' ? 'DVD order 光盘' : 'Absolute order 绝对',
    description: 'Numbered releases must match this order.',
    group_type: 3,
    seasons: (id === 'dvd-order' ? [1, 2] : [0, 1]).map((season) => ({
      id: `${id}-${season}`,
      season,
      title: `Group ${season}`,
      episodes: Array.from({ length: season === 1 ? 2 : 1 }, (_, index) => ({
        source_season: 5,
        source_episode: season * 10 + index + 11,
        episode: { ...episode(season, index + 1), id: 5000 + season * 10 + index + 11 },
      })),
    })),
  })
  const state = {
    calls: [] as FixtureCommand[],
    subscriptions: [] as Extract<FixtureCommand, { type: 'save_subscription' }>['args']['subscription'][],
    failGroup: false,
    held: [] as string[],
    pending: {} as Record<string, (() => void)[]>,
    sequence: 0,
  }
  Object.assign(window, { episodeGroupFixture: state })
  Object.defineProperty(window, 'isTauri', { value: true })
  Object.defineProperty(window, '__TAURI_INTERNALS__', {
    value: {
      transformCallback: () => 1,
      invoke: async (name: string, payload: CommandPayload) => {
        if (name === 'server_selection') {
          const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
          const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
          return {
            target: 'local',
            endpoint: null,
            session: { target: 'local', endpoint: null, generation: 1, settings },
          }
        }
        if (name === 'plugin:event|listen') return 1
        if (name === 'plugin:event|unlisten') return
        const command = payload.command
        state.calls.push(copy(command))
        switch (command.type) {
          case 'get_settings':
            return {
              language,
              theme: language === 'en' ? 'light' : 'dark',
              hue: 250,
              path_mappings: [],
              tmdb_url: 'https://api.themoviedb.org/3',
              metadata_provider: 'tmdb',
            }
          case 'secret_status':
            return { tmdb_token: true }
          case 'dashboard':
            return { subscriptions: state.subscriptions.length, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'downloader_connections':
            return { instances: [], default_id: null }
          case 'release_rule_library':
            return { catalog: { revision: '', rules: [], groups: [] }, builtins: [] }
          case 'classification_library':
            return { state: { policy: { categories: [], rules: [] } } }
          case 'browse':
            return { items: [media], page: 1, total_pages: 1, total_results: 1 }
          case 'media_details':
            return {
              media,
              collection: null,
              release_date: '',
              tagline: '',
              runtime_minutes: 45,
              genres: [],
              studios: [],
              countries: [],
              imdb_id: null,
              tvdb_id: null,
              directors: [],
              writers: [],
              cast: [],
              status: 'returning',
              seasons: [1, 2].map((season) => ({
                id: season,
                season,
                title: `Aired ${season}`,
                overview: '',
                episode_count: 3,
                air_date: '',
                poster: null,
              })),
              episode_count: 6,
              next_episode: null,
            }
          case 'media_season':
            return {
              id: command.args.season,
              season: command.args.season,
              title: 'Aired season',
              overview: '',
              air_date: '',
              poster: null,
              episodes: [
                episode(command.args.season, 1),
                episode(command.args.season, 2),
                episode(command.args.season, 3),
              ],
            }
          case 'media_episode_groups':
            return ['dvd-order', 'absolute-order'].map((id) => ({
              id,
              name: catalog(id).name,
              description: '',
              group_type: 3,
              season_count: 2,
              episode_count: 3,
            }))
          case 'media_episode_group': {
            const id = command.args.group_id
            const result = copy(catalog(id))
            const failed = state.failGroup
            if (state.held.includes(id))
              await new Promise<void>((resolve) => {
                state.pending[id] ??= []
                state.pending[id].push(resolve)
              })
            if (failed)
              throw { code: 'episode_group_unavailable', message: 'Untranslated provider payload', retryable: true }
            return result
          }
          case 'subscriptions':
            return copy(state.subscriptions)
          case 'save_subscription': {
            const saved = copy(command.args.subscription)
            saved.id ||= `tv:42:${saved.season}:${saved.media.episode_group ?? 'aired'}`
            saved.revision = `saved-${++state.sequence}`
            state.subscriptions = [...state.subscriptions.filter((item) => item.id !== saved.id), saved]
            return null
          }
          case 'subscription_progress':
            return state.subscriptions.map((sub) => ({
              subscription_id: sub.id,
              state: 'searching',
              total: sub.end_episode,
              acquired: 0,
              available: 0,
              missing_episodes: [1],
              upcoming_episodes: [],
              upgrade_episodes: [],
              checked_at: new Date().toISOString(),
              metadata: null,
              error_code: null,
            }))
          case 'subscription_calendar':
            return {
              items: state.subscriptions.map((sub) => ({
                id: sub.id,
                subscription_id: sub.id,
                media: sub.media,
                enabled: true,
                date: command.args.request.start,
                season: sub.season,
                episodes: [
                  {
                    season: sub.season,
                    episode: 1,
                    title: 'Grouped calendar episode',
                    air_date: command.args.request.start,
                    runtime_minutes: 45,
                  },
                ],
                runtime_minutes: 45,
                acquired: 0,
                available: 0,
                upgrades: 0,
                availability: 'missing',
                needs_review: false,
                stale: false,
                snapshot_at: new Date().toISOString(),
              })),
              days: [],
              issues: [],
              undated: 0,
              total: state.subscriptions.length,
              page: 1,
              pages: 1,
              today: new Date().toISOString().slice(0, 10),
              refresh_needed: false,
            }
          case 'subscription_history':
            return {
              items: state.subscriptions.map((sub) => ({
                id: `history-${sub.id}`,
                subscription: copy(sub),
                basis: 'available',
                completed_at: '2026-10-29T08:00:00Z',
                restored_at: null,
                progress: {
                  subscription_id: sub.id,
                  state: 'complete',
                  total: sub.end_episode ?? 1,
                  acquired: sub.end_episode ?? 1,
                  available: sub.end_episode ?? 1,
                  missing_episodes: [],
                  upcoming_episodes: [],
                  upgrade_episodes: [],
                  checked_at: '2026-10-29T08:00:00Z',
                  metadata: null,
                  error_code: null,
                },
              })),
              total: state.subscriptions.length,
              page: 1,
              pages: 1,
            }
          case 'preview_subscription_import':
            return {
              entries: state.subscriptions.map((sub) => ({ subscription: copy(sub), duplicate: false })),
              new_count: state.subscriptions.length,
              duplicate_count: 0,
            }
          default:
            return []
        }
      },
    },
  })
  return state
}

declare global {
  interface Window {
    episodeGroupFixture: ReturnType<typeof initialize>
  }
}

async function open(page: import('@playwright/test').Page, language: 'en' | 'zh-Hans') {
  const labels = language === 'en' ? en : zhHans
  await page.addInitScript(initialize, language)
  await page.goto('/')
  await navigate(page, labels.discover)
  await page.getByRole('button', { name: /Grouped Show/ }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByRole('combobox', { name: labels.episodeOrder, exact: true })).toHaveValue('')
  return { dialog, labels }
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`${language}: revisiting a group fetches current details while season changes keep displayed state`, async ({
    page,
  }) => {
    const { dialog, labels: c } = await open(page, language)
    const order = dialog.getByRole('combobox', { name: c.episodeOrder, exact: true })
    await order.selectOption('dvd-order')
    await expect(dialog.getByText('DVD order 光盘', { exact: true })).toBeVisible()
    await order.selectOption('absolute-order')
    await expect(dialog.getByText('Absolute order 绝对', { exact: true })).toBeVisible()
    const before = await page.evaluate(
      () => window.episodeGroupFixture.calls.filter((call) => call.type === 'media_episode_group').length,
    )
    await order.selectOption('dvd-order')
    await expect(dialog.getByText('DVD order 光盘', { exact: true })).toBeVisible()
    expect(
      await page.evaluate(
        () => window.episodeGroupFixture.calls.filter((call) => call.type === 'media_episode_group').length,
      ),
    ).toBe(before + 1)
    await dialog.getByRole('combobox', { name: c.seasonChoice, exact: true }).selectOption('2')
    await expect(dialog.getByText('Grouped episode 2-1', { exact: false })).toBeVisible()
    expect(
      await page.evaluate(
        () => window.episodeGroupFixture.calls.filter((call) => call.type === 'media_episode_group').length,
      ),
    ).toBe(before + 1)
  })

  test(`${language}: grouped seasons flow into distinct subscriptions with matching bounds and labels`, async ({
    page,
  }) => {
    const { dialog, labels: c } = await open(page, language)
    await dialog.getByRole('combobox', { name: c.episodeOrder, exact: true }).selectOption('dvd-order')
    await expect(dialog.getByText(c.seasonEpisodeCount.replace('{count}', '2'), { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.episodeOrderNumbering, { exact: true })).toBeVisible()
    const before = await page.evaluate(
      () => window.episodeGroupFixture.calls.filter((call) => call.type === 'media_episode_group').length,
    )
    await dialog.getByRole('combobox', { name: c.seasonChoice, exact: true }).selectOption('2')
    await expect(dialog.getByText('Grouped episode 2-1', { exact: false })).toBeVisible()
    expect(
      await page.evaluate(
        () => window.episodeGroupFixture.calls.filter((call) => call.type === 'media_episode_group').length,
      ),
    ).toBe(before)
    await dialog.getByRole('region', { name: c.seasonsEpisodes }).screenshot({
      path: `test-results/ui/episode-group-details-${language}.png`,
      animations: 'disabled',
    })
    await dialog.getByRole('checkbox', { name: c.episodeLimit, exact: true }).check()
    await dialog.getByRole('button', { name: c.subscribeSeason, exact: true }).click()
    await expect(dialog.getByRole('combobox', { name: c.episodeOrder, exact: true })).toHaveValue('dvd-order')
    await expect(dialog.getByRole('spinbutton', { name: c.endEpisode, exact: true })).toHaveValue('1')
    await expect(dialog).toHaveCSS('background-color', await resolvedToken(page, '--colorNeutralBackground1', dialog))
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    const card = page.locator('.subscription-card')
    await expect(card).toContainText(c.episodeOrderGroup.replace('{group}', 'dvd-order'))
    await expect(card).toContainText(c.episodeOrderSeason.replace('{season}', '2'))
    expect(await page.evaluate(() => window.episodeGroupFixture.subscriptions[0])).toMatchObject({
      media: { episode_group: 'dvd-order' },
      season: 2,
      end_episode: 1,
    })
    await card.getByRole('button', { name: c.settings, exact: true }).click()
    const order = dialog.getByRole('combobox', { name: c.episodeOrder, exact: true })
    await expect(order).toHaveValue('dvd-order')
    await expect(order).toBeDisabled()
    await expect(dialog.getByRole('combobox', { name: /^Season|^季/ })).toBeDisabled()
    await expect(dialog.getByRole('button', { name: c.addSubscription, exact: true })).toBeEnabled()
    await dialog
      .locator('.subscription-episode-scope')
      .screenshot({ path: `test-results/ui/episode-groups-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: c.cancel, exact: true }).click()
    await page.getByRole('tab', { name: c.subscriptionCalendar, exact: true }).click()
    await expect(page.locator('.calendar-event')).toContainText(c.episodeOrderGroup.replace('{group}', 'dvd-order'))
    await expect(page.locator('.calendar-event')).toContainText(c.episodeOrderSeason.replace('{season}', '2'))
    await navigate(page, c.discover)
    await page.getByRole('button', { name: /Grouped Show/ }).click()
    await dialog.getByRole('combobox', { name: c.seasonChoice, exact: true }).selectOption('2')
    await dialog.getByRole('button', { name: c.subscribeSeason, exact: true }).click()
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    expect(
      await page.evaluate(() =>
        window.episodeGroupFixture.subscriptions.map((sub) => ({
          group: sub.media.episode_group ?? null,
          season: sub.season,
        })),
      ),
    ).toEqual([
      { group: 'dvd-order', season: 2 },
      { group: null, season: 2 },
    ])
    const transfer = page.locator('.subscription-transfer')
    await transfer.locator('summary').first().click()
    await transfer
      .getByRole('textbox', { name: c.subscriptionImportData, exact: true })
      .fill('{"version":1,"subscriptions":[]}')
    await transfer.getByRole('button', { name: c.subscriptionReviewImport, exact: true }).click()
    const entries = transfer.locator('.share-entry')
    await expect(entries.first()).toContainText(c.episodeOrderGroup.replace('{group}', 'dvd-order'))
    await entries.last().locator('summary').click()
    await expect(entries.last()).toContainText(c.episodeOrderAired)
    await page.getByRole('tab', { name: c.subscriptionCompletionHistory, exact: true }).click()
    const records = page
      .getByRole('region', { name: c.subscriptionCompletionHistory, exact: true })
      .getByRole('article')
    await expect(records.first()).toContainText(c.episodeOrderGroup.replace('{group}', 'dvd-order'))
    await expect(records.last()).toContainText(c.episodeOrderAired)
  })

  test(`${language}: late group responses cannot overwrite a newer order or aired selection`, async ({ page }) => {
    const { dialog, labels: c } = await open(page, language)
    await page.evaluate(() => {
      window.episodeGroupFixture.held = ['dvd-order']
    })
    const order = dialog.getByRole('combobox', { name: c.episodeOrder, exact: true })
    await order.selectOption('dvd-order')
    await expect.poll(() => page.evaluate(() => window.episodeGroupFixture.pending['dvd-order']?.length)).toBe(1)
    await expect(dialog.getByRole('button', { name: c.subscribe, exact: true })).toBeDisabled()
    await order.selectOption('absolute-order')
    await expect(dialog.getByText('Absolute order 绝对', { exact: true })).toBeVisible()
    await expect(dialog.getByRole('combobox', { name: c.seasonChoice, exact: true })).toHaveValue('0')
    await page.evaluate(() => window.episodeGroupFixture.pending['dvd-order'].shift()?.())
    await expect(order).toHaveValue('absolute-order')
    await expect(dialog.getByText('DVD order 光盘', { exact: true })).toHaveCount(0)
    await order.selectOption('dvd-order')
    await expect.poll(() => page.evaluate(() => window.episodeGroupFixture.pending['dvd-order']?.length)).toBe(1)
    await order.selectOption('')
    await page.evaluate(() => window.episodeGroupFixture.pending['dvd-order'].shift()?.())
    await expect(order).toHaveValue('')
    await expect(dialog.getByText(c.seasonEpisodeCount.replace('{count}', '3'), { exact: true })).toBeVisible()
    await expect(dialog.getByRole('button', { name: c.subscribeSeason, exact: true })).toBeEnabled()
  })

  test(`${language}: group replies cannot leak into a reopened title dialog`, async ({ page }) => {
    const { dialog, labels: c } = await open(page, language)
    await page.evaluate(() => {
      window.episodeGroupFixture.held = ['dvd-order']
    })
    await dialog.getByRole('combobox', { name: c.episodeOrder, exact: true }).selectOption('dvd-order')
    await expect.poll(() => page.evaluate(() => window.episodeGroupFixture.pending['dvd-order']?.length)).toBe(1)
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    await page.getByRole('button', { name: /Grouped Show/ }).click()
    await expect(dialog.getByRole('combobox', { name: c.episodeOrder, exact: true })).toHaveValue('')
    await page.evaluate(() => window.episodeGroupFixture.pending['dvd-order'].shift()?.())
    await expect(dialog.getByRole('combobox', { name: c.episodeOrder, exact: true })).toHaveValue('')
    await expect(dialog.getByText('DVD order 光盘', { exact: true })).toHaveCount(0)
    await expect(dialog.getByText(c.seasonEpisodeCount.replace('{count}', '3'), { exact: true })).toBeVisible()
  })

  test(`${language}: unavailable saved groups remain selected and block save until explicitly reloaded`, async ({
    page,
  }) => {
    const { dialog, labels: c } = await open(page, language)
    await dialog.getByRole('combobox', { name: c.episodeOrder, exact: true }).selectOption('dvd-order')
    await expect(dialog.getByText('DVD order 光盘', { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: c.subscribeSeason, exact: true }).click()
    await dialog.getByRole('button', { name: c.addSubscription, exact: true }).click()
    await page.evaluate(() => {
      window.episodeGroupFixture.failGroup = true
    })
    await page.locator('.subscription-card').getByRole('button', { name: c.settings, exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveText(c.errorEpisodeGroupUnavailable)
    await expect(dialog.getByRole('combobox', { name: c.episodeOrder, exact: true })).toHaveValue('dvd-order')
    const save = dialog.getByRole('button', { name: c.addSubscription, exact: true })
    await expect(save).toBeDisabled()
    const saves = await page.evaluate(
      () => window.episodeGroupFixture.calls.filter((call) => call.type === 'save_subscription').length,
    )
    await dialog.locator('form').dispatchEvent('submit')
    expect(
      await page.evaluate(
        () => window.episodeGroupFixture.calls.filter((call) => call.type === 'save_subscription').length,
      ),
    ).toBe(saves)
    await page.evaluate(() => {
      window.episodeGroupFixture.failGroup = false
    })
    await dialog.getByRole('button', { name: c.episodeOrderRetry, exact: true }).click()
    await expect(save).toBeEnabled()
    await save.click()
    expect(await page.evaluate(() => window.episodeGroupFixture.subscriptions[0].media.episode_group)).toBe('dvd-order')
  })
}
