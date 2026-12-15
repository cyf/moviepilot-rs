import { expect, type Page, test } from '@playwright/test'
import {
  DEFAULT_NAMING,
  DEFAULT_POSTPROCESSING,
  type IntakeEntry,
  type IntakeMatchRequest,
  type IntakeOrganizationRequest,
  type IntakeSource,
  type Job,
  type Media,
  type Settings,
} from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate, resolvedToken } from './navigate'

type Call = { type: string; args?: Record<string, unknown> }
type Fixture = {
  sources: IntakeSource[]
  entries: IntakeEntry[]
  scanJobs: Job[]
  calls: Call[]
  failures: Record<string, string>
  holds: Record<string, boolean>
  pending: Record<string, (() => void)[]>
  collision: boolean
  emit: () => void
}
declare global {
  interface Window {
    intakeFixture: Fixture
  }
}
const errors = new WeakMap<Page, string[]>()
test.beforeEach(({ page }) => {
  const list: string[] = []
  errors.set(page, list)
  page.on('pageerror', (error) => list.push(error.message))
  page.on('console', (message) => {
    if (/intlify|compilation/i.test(message.text())) list.push(message.text())
  })
})
test.afterEach(({ page }) => expect(errors.get(page)).toEqual([]))

async function install(page: Page, language: 'en' | 'zh-Hans', theme = language === 'en' ? 'light' : 'dark') {
  const settings: Settings = {
    memory_cache: true,
    recognition_words: [],
    download_directory: null,
    tmdb_url: 'https://api.themoviedb.org/3',
    metadata_provider: 'tmdb',
    bangumi_url: 'https://api.bgm.tv',
    anilist_url: 'https://graphql.anilist.co',
    douban_url: 'https://frodo.douban.com/api/v2',
    douban_music_url: 'https://music.douban.com',
    tvdb_url: 'https://api4.thetvdb.com/v4',
    imdb_suggestion_url: 'https://v2.sg.media-imdb.com/suggestion/x',
    imdb_graphql_url: 'https://caching.graphql.imdb.com/',
    musicbrainz_url: 'https://musicbrainz.org/ws/2',
    coverart_url: 'https://coverartarchive.org',
    listenbrainz_url: 'https://api.listenbrainz.org/1',
    lrclib_url: 'https://lrclib.net',
    amll_url: 'https://api.amll.dev',
    theaudiodb_url: 'https://www.theaudiodb.com/api/v1/json',
    music_catalog_sources: ['musicbrainz', 'theaudiodb', 'doubanmusic'],
    prowlarr_url: '',
    qbittorrent_url: '',
    qbittorrent_username: '',
    downloader_kind: 'qbittorrent',
    transmission_url: '',
    transmission_username: '',
    rtorrent_url: '',
    rtorrent_username: '',
    library_path: '/Library',
    library_watch_enabled: false,
    path_mappings: [],
    language,
    theme,
    hue: 280,
    subscription_search_interval_hours: 24,
    media_server_url: '',
    media_server_kind: 'jellyfin',
    media_server_sync_enabled: false,
    naming: DEFAULT_NAMING,
    postprocessing: DEFAULT_POSTPROCESSING,
    plugin_python_path: '',
    subtitle_default_language: '',
    fanart_enable: true,
    fanart_lang: 'zh,en',
    fanart_url: 'https://webservice.fanart.tv/v3',
  }
  await page.addInitScript((settings) => {
    const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value))
    const time = '2026-10-27T06:00:00Z'
    const source: IntakeSource = {
      id: 'source-one',
      revision: 'source-r1',
      name: 'Video inbox · 视频',
      source_path: '/Inbox/视频',
      destination_path: '/Library/视频',
      monitoring_enabled: false,
      auto_organize: false,
      import_existing: false,
      settle_seconds: 10,
      kind: null,
      scrape: false,
      artwork: false,
      refresh_media_servers: false,
    }
    const entry = (id: string, state: IntakeEntry['state']): IntakeEntry => ({
      id,
      revision: `${id}-r1`,
      source_id: source.id,
      source_revision: source.revision,
      path: `/Inbox/视频/${id}.S01E01.mkv`,
      version: `${id}-physical-one`,
      size: 123456,
      state,
      recognition: {
        title: 'The Test Show',
        year: 2026,
        season: 1,
        episodes: [1],
        resolution: 1080,
        source: 'unknown',
        proper: false,
        rule_priority: null,
        rule_facts: null,
      },
      media: null,
      match_review: null,
      organization: null,
      library_item_ids: state === 'completed' ? ['library-record-existing'] : [],
      job_id: null,
      error: null,
      first_seen: time,
      updated_at: time,
    })
    const saved = sessionStorage.getItem('intake-ui-test')
    const previous = saved ? JSON.parse(saved) : null
    const callbacks = new Map<number, (event: unknown) => void>()
    const listeners = new Set<number>()
    let callbackId = 0
    const fixture: Fixture = {
      sources: previous?.sources ?? [source],
      scanJobs: previous?.scanJobs ?? [],
      entries: previous?.entries ?? [
        entry('review-main', 'review'),
        entry('settling-main', 'settling'),
        entry('completed-main', 'completed'),
        entry('baseline-main', 'baseline'),
        ...Array.from({ length: 18 }, (_, i) => entry(`extra-${i}`, 'review')),
      ],
      calls: [] as Call[],
      failures: {},
      holds: {},
      pending: {},
      collision: false,
      emit: () => {
        for (const id of listeners)
          callbacks.get(id)?.({
            event: 'engine-event',
            id: 1,
            payload: { generation: 1, topic: 'intake', message: 'Intake changed' },
          })
      },
    }
    window.intakeFixture = fixture
    const persist = () =>
      sessionStorage.setItem(
        'intake-ui-test',
        JSON.stringify({ sources: fixture.sources, entries: fixture.entries, scanJobs: fixture.scanJobs }),
      )
    const media = (kind: string): Media => ({
      id: 44,
      kind,
      title: 'The Test Show · 测试',
      original_title: 'The Test Show',
      original_language: 'en',
      year: '2026',
      overview: 'Fixture only',
      poster: null,
      backdrop: null,
      imdb_id: null,
      rating: 8,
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
    })
    Object.defineProperty(window, 'isTauri', { value: true })
    Object.defineProperty(window, '__TAURI_EVENT_PLUGIN_INTERNALS__', {
      value: { unregisterListener: (_event: string, id: number) => listeners.delete(id) },
    })
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {
        transformCallback: (callback: (event: unknown) => void) => {
          callbacks.set(++callbackId, callback)
          return callbackId
        },
        invoke: async (command: string, payload?: { command: Call; handler?: number }) => {
          if (command === 'server_selection') {
            const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
            const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
            return {
              target: 'local',
              endpoint: null,
              session: { target: 'local', endpoint: null, generation: 1, settings },
            }
          }
          if (!payload) throw new Error('Expected an invocation payload')
          if (command === 'plugin:event|listen') {
            if (payload.handler === undefined) throw new Error('Expected an event handler')
            listeners.add(payload.handler)
            return payload.handler
          }
          if (command === 'plugin:event|unlisten') return
          const call = clone(payload.command)
          fixture.calls.push(call)
          const args = call.args ?? {}
          const request = args.request as Record<string, unknown> | undefined
          const found = fixture.entries.find((item) => item.id === (request?.id ?? args.id))
          let snapshot: unknown
          if (call.type === 'intake_sources') snapshot = clone(fixture.sources)
          if (call.type === 'intake_entry') snapshot = found ? clone(found) : null
          if (call.type === 'intake_entries') {
            const filtered = fixture.entries.filter(
              (item) =>
                (!request?.source_id || item.source_id === request.source_id) &&
                (!request?.state || item.state === request.state),
            )
            const page = Number(request?.page ?? 1)
            const size = Number(request?.page_size ?? 20)
            snapshot = {
              items: clone(filtered.slice((page - 1) * size, page * size)),
              page,
              total: filtered.length,
              pages: Math.max(1, Math.ceil(filtered.length / size)),
            }
          }
          if (fixture.holds[call.type])
            await new Promise<void>((resolve) => {
              fixture.pending[call.type] ??= []
              fixture.pending[call.type].push(resolve)
            })
          if (fixture.failures[call.type])
            throw { code: fixture.failures[call.type], message: 'Fixture provider failure', retryable: false }
          switch (call.type) {
            case 'get_settings':
              return clone(settings)
            case 'jobs':
              return clone(fixture.scanJobs)
            case 'secret_status':
              return {}
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'downloader_connections':
              return { instances: [], default_id: null }
            case 'media_server_connections':
              return []
            case 'download_history':
              return { tasks: [], monitor: null }
            case 'torrent_settings_history':
            case 'download_removals':
              return { items: [], page: 1, pages: 1, total: 0 }
            case 'intake_sources':
            case 'intake_entry':
            case 'intake_entries':
              return snapshot
            case 'save_intake_source': {
              const incoming = clone(args.source as IntakeSource)
              const old = fixture.sources.find((item) => item.id === incoming.id)
              if (old && old.revision !== incoming.revision) throw { code: 'intake_changed', message: 'Changed' }
              const result = {
                ...incoming,
                id: incoming.id || 'source-added',
                revision: `${incoming.revision || 'new'}-saved`,
              }
              fixture.sources = old
                ? fixture.sources.map((item) => (item.id === result.id ? result : item))
                : [...fixture.sources, result]
              persist()
              return clone(result)
            }
            case 'delete_intake_source':
              fixture.sources = fixture.sources.filter((item) => item.id !== args.id)
              persist()
              return null
            case 'start_intake_scan': {
              if (request?.import_existing)
                for (const item of fixture.entries)
                  if (item.state === 'baseline') {
                    item.state = 'settling'
                    item.revision += '-admitted'
                  }
              const job: Job = {
                id: 'scan-job',
                kind: 'intake_scan',
                title: 'Scan',
                state: 'running',
                detail: '',
                localized_detail: null,
                created_at: time,
                subscription_search: null,
              }
              fixture.scanJobs = [job]
              persist()
              return clone(job)
            }
            case 'preview_intake_match': {
              if (!found || found.revision !== request?.revision) throw { code: 'intake_changed', message: 'Changed' }
              const matchRequest = request as unknown as IntakeMatchRequest
              found.revision += '-match'
              found.state = 'review'
              found.organization = null
              found.media = null
              found.match_review = {
                entry_id: found.id,
                revision: found.revision,
                query: matchRequest.query || found.recognition.title,
                kind: matchRequest.kind || 'tv',
                year: 2026,
                season: found.recognition.season,
                episodes: [...found.recognition.episodes],
                candidates: [media(matchRequest.kind || 'tv')],
                recommended_id: 44,
                truncated: false,
              }
              persist()
              return clone(found.match_review)
            }
            case 'preview_intake_organization': {
              if (!found || found.revision !== request?.revision) throw { code: 'intake_changed', message: 'Changed' }
              const review = request as unknown as IntakeOrganizationRequest
              found.revision += '-preview'
              found.state = 'ready'
              if (!found.match_review) throw new Error('Expected a match review')
              found.media = media(found.match_review.kind)
              found.recognition.season = review.season
              found.recognition.episodes = [...review.episodes]
              found.organization = {
                id: 'organization-one',
                classification: null,
                warnings: [],
                localized_warnings: [],
                entries: [
                  {
                    kind: 'video',
                    video_source: null,
                    source: found.path,
                    destination: '/Library/视频/The Test Show/Season 02/S02E03.mkv',
                    size: 123456,
                    collision: fixture.collision,
                  },
                  {
                    kind: 'subtitle',
                    video_source: found.path,
                    source: found.path.replace('.mkv', '.zh-Hans.srt'),
                    destination: '/Library/视频/The Test Show/Season 02/S02E03.zh-Hans.srt',
                    size: 321,
                    collision: false,
                  },
                ],
              }
              persist()
              return clone(found)
            }
            case 'execute_intake_entry': {
              if (!found || found.revision !== request?.revision || !request.confirmed)
                throw { code: 'intake_changed', message: 'Changed' }
              found.revision += '-completed'
              found.state = 'completed'
              found.library_item_ids = ['organized-library-record']
              persist()
              return {
                id: 'organization-job',
                kind: 'intake',
                title: 'Organize',
                state: 'running',
                detail: '',
                localized_detail: null,
                created_at: time,
                subscription_search: null,
              }
            }
            case 'retry_intake_entry':
            case 'skip_intake_entry': {
              if (!found || found.revision !== request?.revision) throw { code: 'intake_changed', message: 'Changed' }
              found.revision += '-decision'
              found.state = call.type === 'skip_intake_entry' ? 'skipped' : 'review'
              const source = fixture.sources.find((item) => item.id === found.source_id)
              if (!source) throw new Error('Fixture intake source not found')
              found.source_revision = source.revision
              found.organization = null
              found.error = null
              persist()
              return clone(found)
            }
            case 'cancel_job':
              for (const job of fixture.scanJobs) if (job.id === args.id) job.state = 'interrupted'
              persist()
              return null
            default:
              return []
          }
        },
      },
    })
  }, settings)
}

async function boot(page: Page, language: 'en' | 'zh-Hans', theme?: string) {
  await install(page, language, theme)
  await page.goto('/')
  await navigate(page, language === 'en' ? en.intake : zhHans.intake)
  await expect(page.locator('.intake-entry[data-entry-id="review-main"]')).toBeVisible()
}
async function calls(page: Page, type: string) {
  return page.evaluate((type) => window.intakeFixture.calls.filter((call) => call.type === type), type)
}
async function release(page: Page, type: string) {
  await page.waitForFunction((type) => (window.intakeFixture.pending[type]?.length ?? 0) > 0, type)
  await page.evaluate((type) => {
    const fixture = window.intakeFixture
    fixture.holds[type] = false
    const resolve = fixture.pending[type].shift()
    if (!resolve) throw new Error('Expected a pending fixture request')
    resolve()
  }, type)
}

for (const language of ['en', 'zh-Hans'] as const) {
  const c = language === 'en' ? en : zhHans
  const common = language === 'en' ? en : zhHans
  test(`intake monitoring and automatic organization require separate saved choices in ${language}`, async ({
    page,
  }) => {
    await boot(page, language)
    const panel = page.locator('.intake-panel')
    await expect(panel).toContainText(c.intakeMonitoringOff)
    await expect(panel).toContainText(c.intakeAutomaticOff)
    await panel.getByRole('button', { name: c.intakeEditSource, exact: true }).click()
    const form = page.locator('.intake-source-editor')
    await form.getByRole('checkbox', { name: c.intakeSourceEnabled, exact: true }).check()
    await form.getByRole('checkbox', { name: c.intakeAutomatic, exact: true }).check()
    const save = form.getByRole('button', { name: c.intakeSaveSource, exact: true })
    await expect(save).toBeDisabled()
    await form.getByRole('checkbox', { name: c.intakeAuthorizeAutomatic, exact: true }).check()
    await save.click()
    await expect(form).toContainText(c.intakeSourceSaved)
    const call = (await calls(page, 'save_intake_source'))[0]
    if (!call.args?.source) throw new Error('Expected a source save request')
    const source = call.args.source as IntakeSource
    expect(source.monitoring_enabled).toBe(true)
    expect(source.auto_organize).toBe(true)
    expect(source.import_existing).toBe(false)
    expect(source.destination_path).toBe('/Library/视频')
    expect(await calls(page, 'save_settings')).toHaveLength(0)
    await page.reload()
    await navigate(page, c.intake)
    await expect(panel).toContainText(c.intakeMonitoringOn)
    await expect(panel).toContainText(c.intakeAutomaticOn)
  })

  test(`intake manual scan imports existing files explicitly and preserves a stable-wait state in ${language}`, async ({
    page,
  }) => {
    await boot(page, language)
    const panel = page.locator('.intake-panel')
    await panel
      .locator('.intake-source-card')
      .getByRole('checkbox', { name: c.intakeIncludeExisting, exact: true })
      .check()
    await panel.getByRole('button', { name: c.intakeScan, exact: true }).click()
    await expect(panel).toContainText(c.intakeScanAccepted)
    expect((await calls(page, 'start_intake_scan'))[0].args).toEqual({
      request: { source_id: 'source-one', import_existing: true },
    })
    await panel
      .locator('[data-entry-id="settling-main"]')
      .getByRole('button', { name: c.intakeInspect, exact: true })
      .click()
    const dialog = page.getByRole('dialog', { name: c.intakeDetail, exact: true })
    await expect(dialog).toContainText(c.intakeStableWaiting)
    await expect(dialog.getByRole('button', { name: c.intakeRecognize, exact: true })).toHaveCount(0)
    await expect(dialog).toContainText(c.intakeStabilityHint)
    await page.evaluate(() => {
      const entry = window.intakeFixture.entries.find((item) => item.id === 'settling-main')
      if (!entry) throw new Error('Fixture intake entry not found')
      entry.state = 'review'
      entry.revision += '-stable'
    })
    await expect(dialog.getByRole('button', { name: c.intakeRecognize, exact: true })).toBeEnabled({ timeout: 8000 })
    expect(await calls(page, 'start_intake_scan')).toHaveLength(1)
    await dialog.getByRole('button', { name: c.intakeClose, exact: true }).click()
    await panel.getByRole('button', { name: common.nextPage, exact: true }).click()
    await expect(panel.locator('[data-entry-id="extra-17"]')).toBeVisible()
    const request = (await calls(page, 'intake_entries')).at(-1)?.args?.request
    expect(request).toMatchObject({ page: 2, page_size: 20 })
  })

  test(`intake reviews exact TV episodes, subtitle destinations and durable results in ${language}`, async ({
    page,
  }) => {
    await boot(page, language)
    await page
      .locator('[data-entry-id="review-main"]')
      .getByRole('button', { name: c.intakeInspect, exact: true })
      .click()
    const dialog = page.getByRole('dialog', { name: c.intakeDetail, exact: true })
    await dialog.getByRole('button', { name: c.intakeRecognize, exact: true }).click()
    await expect(dialog.getByRole('button', { name: c.intakePreview, exact: true })).toBeDisabled()
    await dialog.locator('.intake-candidate').click()
    await dialog.getByRole('spinbutton', { name: c.intakeSeason, exact: true }).fill('2')
    const episodeInput = dialog.getByRole('textbox', { name: c.intakeEpisodes, exact: true })
    await episodeInput.fill('3,3')
    await expect(dialog.getByRole('button', { name: c.intakePreview, exact: true })).toBeDisabled()
    await episodeInput.fill('3,4')
    await dialog.getByRole('button', { name: c.intakePreview, exact: true }).click()
    await expect(dialog).toContainText('S02E03.zh-Hans.srt')
    expect((await calls(page, 'preview_intake_organization'))[0].args).toEqual({
      request: { id: 'review-main', revision: 'review-main-r1-match', media_id: 44, season: 2, episodes: [3, 4] },
    })
    const execute = dialog.getByRole('button', { name: c.intakeExecute, exact: true })
    await expect(execute).toBeDisabled()
    await dialog.getByRole('checkbox', { name: c.intakeApproveExecution, exact: true }).check()
    await execute.click()
    await expect(dialog).toContainText('organized-library-record')
    expect((await calls(page, 'execute_intake_entry'))[0].args).toEqual({
      request: { id: 'review-main', revision: 'review-main-r1-match-preview', confirmed: true },
    })
    await page.reload()
    await navigate(page, c.intake)
    await page
      .locator('[data-entry-id="review-main"]')
      .getByRole('button', { name: c.intakeInspect, exact: true })
      .click()
    await expect(dialog).toContainText(c.intakeState_completed)
    await expect(dialog).toContainText('organized-library-record')
  })

  test(`intake collision previews cannot execute and skip requires explicit consent in ${language}`, async ({
    page,
  }) => {
    await boot(page, language)
    await page.evaluate(() => {
      window.intakeFixture.collision = true
    })
    await page
      .locator('[data-entry-id="review-main"]')
      .getByRole('button', { name: c.intakeInspect, exact: true })
      .click()
    const dialog = page.getByRole('dialog', { name: c.intakeDetail, exact: true })
    await dialog.getByRole('button', { name: c.intakeRecognize, exact: true }).click()
    await dialog.locator('.intake-candidate').click()
    await dialog.getByRole('button', { name: c.intakePreview, exact: true }).click()
    const preview = dialog.getByRole('region', { name: common.organizationPreview, exact: true })
    await expect(preview.getByText(common.collision, { exact: true })).toHaveCount(1)
    await preview.screenshot({ path: `test-results/ui/intake-collision-${language}.png`, animations: 'disabled' })
    await expect(dialog.getByRole('checkbox', { name: c.intakeApproveExecution, exact: true })).toBeDisabled()
    await expect(dialog.getByRole('button', { name: c.intakeExecute, exact: true })).toBeDisabled()
    const skip = dialog.getByRole('button', { name: c.intakeSkip, exact: true })
    await expect(skip).toBeDisabled()
    await dialog.getByRole('checkbox', { name: c.intakeApproveSkip, exact: true }).check()
    await skip.click()
    await expect(dialog).toContainText(c.intakeState_skipped)
    expect(await calls(page, 'execute_intake_entry')).toHaveLength(0)
    await expect(dialog.getByRole('button', { name: c.intakeRetry, exact: true })).toBeDisabled()
    await dialog.getByRole('checkbox', { name: c.intakeApproveRetry, exact: true }).check()
    await dialog.getByRole('button', { name: c.intakeRetry, exact: true }).click()
    await expect(dialog).toContainText(c.intakeRetryAccepted)
  })

  test(`intake keeps new source edits while saving and rejects stale candidate responses in ${language}`, async ({
    page,
  }) => {
    await boot(page, language)
    await page.locator('.intake-panel').getByRole('button', { name: c.intakeEditSource, exact: true }).click()
    const editor = page.locator('.intake-source-editor')
    const name = editor.getByRole('textbox', { name: c.intakeSourceName, exact: true })
    await name.fill('Submitted source name')
    await page.evaluate(() => {
      window.intakeFixture.holds.save_intake_source = true
    })
    await editor.getByRole('button', { name: c.intakeSaveSource, exact: true }).click()
    await name.fill('New unsaved source name')
    await release(page, 'save_intake_source')
    await expect(editor).toContainText(c.intakeNewerDraft)
    await expect(name).toHaveValue('New unsaved source name')
    await editor.getByRole('button', { name: c.intakeCancelEdit, exact: true }).click()
    await page
      .locator('[data-entry-id="review-main"]')
      .getByRole('button', { name: c.intakeInspect, exact: true })
      .click()
    const dialog = page.getByRole('dialog', { name: c.intakeDetail, exact: true })
    await dialog.getByRole('checkbox', { name: c.intakeApproveRetry, exact: true }).check()
    await dialog.getByRole('button', { name: c.intakeRetry, exact: true }).click()
    await page.evaluate(() => {
      window.intakeFixture.holds.preview_intake_match = true
    })
    await dialog.getByRole('button', { name: c.intakeRecognize, exact: true }).click()
    await dialog.getByRole('textbox', { name: c.intakeQuery, exact: true }).fill('A newer title draft')
    await release(page, 'preview_intake_match')
    await expect(dialog.getByRole('textbox', { name: c.intakeQuery, exact: true })).toHaveValue('A newer title draft')
    await expect(dialog.locator('.intake-candidate')).toHaveCount(0)
    await expect(dialog.getByRole('button', { name: c.intakePreview, exact: true })).toBeDisabled()
  })

  test(`intake preview loses execution authorization after edits or provider failures in ${language}`, async ({
    page,
  }) => {
    await boot(page, language)
    await page
      .locator('[data-entry-id="review-main"]')
      .getByRole('button', { name: c.intakeInspect, exact: true })
      .click()
    const dialog = page.getByRole('dialog', { name: c.intakeDetail, exact: true })
    await dialog.getByRole('button', { name: c.intakeRecognize, exact: true }).click()
    await dialog.locator('.intake-candidate').click()
    await dialog.getByRole('button', { name: c.intakePreview, exact: true }).click()
    await dialog.getByRole('checkbox', { name: c.intakeApproveExecution, exact: true }).check()
    await dialog.getByRole('textbox', { name: c.intakeEpisodes, exact: true }).fill('2')
    await expect(dialog.getByRole('button', { name: c.intakeExecute, exact: true })).toBeDisabled()
    await expect(dialog.getByRole('checkbox', { name: c.intakeApproveExecution, exact: true })).not.toBeChecked()
    await page.evaluate(() => {
      window.intakeFixture.failures.preview_intake_organization = 'intake_source_changed'
    })
    await dialog.getByRole('button', { name: c.intakePreview, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.intakeErrorFileChanged)
    await expect(dialog.getByRole('button', { name: c.intakeExecute, exact: true })).toBeDisabled()
    expect(await calls(page, 'execute_intake_entry')).toHaveLength(0)
  })

  test(`intake preserves newer episode drafts while a destination preview is pending in ${language}`, async ({
    page,
  }) => {
    await boot(page, language)
    await page
      .locator('[data-entry-id="review-main"]')
      .getByRole('button', { name: c.intakeInspect, exact: true })
      .click()
    const dialog = page.getByRole('dialog', { name: c.intakeDetail, exact: true })
    await dialog.getByRole('button', { name: c.intakeRecognize, exact: true }).click()
    await dialog.locator('.intake-candidate').click()
    await page.evaluate(() => {
      window.intakeFixture.holds.preview_intake_organization = true
    })
    await dialog.getByRole('button', { name: c.intakePreview, exact: true }).click()
    await dialog.getByRole('textbox', { name: c.intakeEpisodes, exact: true }).fill('9')
    await release(page, 'preview_intake_organization')
    await expect(dialog.getByRole('textbox', { name: c.intakeEpisodes, exact: true })).toHaveValue('9')
    await expect(dialog.getByRole('button', { name: c.intakeExecute, exact: true })).toBeDisabled()
    await expect(dialog).toContainText(c.intakePreviewStale)
    expect(await calls(page, 'execute_intake_entry')).toHaveLength(0)
  })

  test(`intake invalidates destination consent after an external source change in ${language}`, async ({ page }) => {
    await boot(page, language)
    await page
      .locator('[data-entry-id="review-main"]')
      .getByRole('button', { name: c.intakeInspect, exact: true })
      .click()
    const dialog = page.getByRole('dialog', { name: c.intakeDetail, exact: true })
    await dialog.getByRole('button', { name: c.intakeRecognize, exact: true }).click()
    await dialog.locator('.intake-candidate').click()
    await dialog.getByRole('button', { name: c.intakePreview, exact: true }).click()
    await dialog.getByRole('checkbox', { name: c.intakeApproveExecution, exact: true }).check()
    await page.evaluate(() => {
      const fixture = window.intakeFixture
      fixture.sources[0].revision += '-external'
      fixture.sources[0].destination_path = '/Library/External'
      fixture.emit()
    })
    await expect(dialog).toContainText('/Library/External')
    await expect(dialog.getByRole('button', { name: c.intakeExecute, exact: true })).toBeDisabled()
    await expect(dialog.getByRole('checkbox', { name: c.intakeApproveExecution, exact: true })).not.toBeChecked()
    await expect(dialog.getByRole('button', { name: c.intakeRecognize, exact: true })).toBeDisabled()
    expect(await calls(page, 'execute_intake_entry')).toHaveLength(0)
  })
}

for (const theme of ['light', 'dark', 'system']) {
  test(`intake uses theme tokens and fits a narrow ${theme} window`, async ({ page }) => {
    await boot(page, 'zh-Hans', theme)
    await page.setViewportSize({ width: 360, height: 640 })
    const panel = page.locator('.intake-panel')
    await expect(panel.locator('.intake-source-card')).toHaveCSS(
      'background-color',
      await resolvedToken(page, '--surface'),
    )
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
    await page
      .locator('[data-entry-id="review-main"]')
      .getByRole('button', { name: zhHans.intakeInspect, exact: true })
      .click()
    const dialog = page.getByRole('dialog', { name: zhHans.intakeDetail, exact: true })
    await expect(dialog).toBeVisible()
    await expect.poll(() => dialog.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
  })
}

test('the first manual scan keeps polling before its first observation and exposes cancellation', async ({ page }) => {
  await boot(page, 'en')
  const observed = await page.evaluate(() => {
    const fixture = window.intakeFixture
    const entry = fixture.entries[0]
    fixture.entries = []
    return entry
  })
  const panel = page.locator('.intake-panel')
  await panel.getByRole('button', { name: en.intakeRefresh, exact: true }).click()
  await expect(panel).toContainText(en.intakeEmpty)
  await panel.getByRole('button', { name: en.intakeScan, exact: true }).click()
  const scans = panel.getByRole('region', { name: en.intakeScanHistory, exact: true })
  await expect(scans.getByRole('button', { name: en.cancelJob, exact: true })).toBeEnabled()
  await page.evaluate((entry) => {
    window.intakeFixture.entries.push(entry)
  }, observed)
  await expect(panel.locator('[data-entry-id="review-main"]')).toBeVisible({ timeout: 8000 })
  expect(await calls(page, 'start_intake_scan')).toHaveLength(1)
  await scans.getByRole('button', { name: en.cancelJob, exact: true }).click()
  expect((await calls(page, 'cancel_job'))[0].args).toEqual({ id: 'scan-job' })
  await expect(scans.getByRole('button', { name: en.cancelJob, exact: true })).toHaveCount(0)
})

test('an externally removed intake source preserves the open folder draft and blocks stale saves', async ({ page }) => {
  await boot(page, 'en')
  const panel = page.locator('.intake-panel')
  await panel.getByRole('button', { name: en.intakeEditSource, exact: true }).click()
  const editor = panel.locator('.intake-source-editor')
  const name = editor.getByRole('textbox', { name: en.intakeSourceName, exact: true })
  await name.fill('Keep this unsaved draft')
  await page.evaluate(() => {
    const fixture = window.intakeFixture
    fixture.sources = []
    fixture.emit()
  })
  await expect(editor).toContainText(en.intakeDraftChanged)
  await expect(name).toHaveValue('Keep this unsaved draft')
  await expect(editor.getByRole('button', { name: en.intakeSaveSource, exact: true })).toBeDisabled()
  expect(await calls(page, 'save_intake_source')).toHaveLength(0)
})
