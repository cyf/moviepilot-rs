import { expect, type Locator, type Page, test } from '@playwright/test'
import type { Job, MusicFileBinding, MusicTaggingDestination, MusicTaggingPlan } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate, resolvedToken } from './navigate'

type Call = { type: string; args?: Record<string, unknown> }
type Copy = Record<keyof typeof en, string>
declare global {
  interface Window {
    musicTaggingFixture: {
      calls: Call[]
      plans: MusicTaggingPlan[]
      destinations: MusicTaggingDestination[]
      destinationPageSize: number
      blocked: boolean
      fail: Record<string, string>
      hold: Record<string, boolean>
      pending: Record<string, () => void>
      settled: string[]
      persist: () => void
      finish: (id: string, state: MusicTaggingPlan['state']) => void
    }
  }
}
async function installFixture(page: Page, language: 'en' | 'zh-Hans') {
  await page.addInitScript((language) => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const stored = sessionStorage.getItem('music-tagging-plans')
    const fixture: Window['musicTaggingFixture'] = {
      calls: [],
      plans: stored ? JSON.parse(stored) : [],
      destinations: [],
      destinationPageSize: 1,
      blocked: false,
      fail: {},
      hold: {},
      pending: {},
      settled: [],
      persist: () => {},
      finish: () => {},
    }
    fixture.persist = () => sessionStorage.setItem('music-tagging-plans', JSON.stringify(fixture.plans))
    const destination = (id: string): MusicTaggingDestination => ({
      id: `destination-${id}`,
      file_id: `source-${id}`,
      path: `/Library/夜曲/${id}.FLAC`,
      release_id: 'edition-cn',
      binding_revision: `binding-${id}`,
      generation: `generation-${id}`,
      organized_at: '2026-10-25T04:00:00Z',
      cover_url: `https://coverartarchive.org/release/edition-cn/front-500`,
    })
    fixture.destinations = ['1', '2'].map(destination)
    const binding = (destinationId: string): MusicFileBinding => {
      const id = destinationId.replace('destination-', '')
      return {
        id: `identity-${id}`,
        revision: `binding-${id}`,
        file_id: `source-${id}`,
        source_signature: `source-signature-${id}`,
        selected_at: '2026-10-25T04:00:00Z',
        diagnostics: [],
        correction: false,
        previous_binding_id: null,
        candidate: {
          album: {
            id: 'group-night',
            title: '夜曲',
            artist_id: 'group-artist',
            artist_name: 'Group Artist',
            release_date: '2001-01-01',
            release_type: 'Album',
            track_count: 8,
            cover: null,
          },
          release: {
            id: 'edition-cn',
            title: '夜曲 Deluxe',
            artist_name: 'Edition Artist',
            date: '2026-10-25',
            country: 'CN',
            status: 'Official',
            packaging: 'Jewel Case',
            formats: ['CD'],
            track_count: 8,
            disc_count: 2,
            cover: null,
          },
          track: {
            id: `release-track-${id}`,
            recording_id: `recording-${id}`,
            title: '夜曲',
            number: id,
            position: Number(id) || 1,
            disc_number: 2,
            artist_name: 'Track Artist',
            length_seconds: 180,
          },
          source: 'manual',
          reason: 'explicit_selection',
        },
      }
    }
    const job = (id: string, state = 'running'): Job => ({
      id: `job-${id}`,
      kind: 'music_tagging',
      title: 'Music tags',
      state,
      detail: '',
      localized_detail: null,
      created_at: '2026-10-25T04:00:00Z',
      subscription_search: null,
    })
    const makePlan = (
      id: string,
      ids: string[],
      text = 'missing_only',
      cover = 'missing_only',
      path: string | null = null,
      source: MusicTaggingPlan['cover_source'] = 'local',
    ): MusicTaggingPlan => ({
      id,
      revision: `revision-${id}`,
      created_at: '2026-10-25T04:00:00Z',
      updated_at: '2026-10-25T04:00:00Z',
      text_policy: text as MusicTaggingPlan['text_policy'],
      cover_policy: cover as MusicTaggingPlan['cover_policy'],
      cover_source: source,
      cover_path: cover === 'skip' ? null : path,
      cover_url:
        source === 'release' && cover !== 'skip' ? 'https://coverartarchive.org/release/edition-cn/front-500' : null,
      entries: ids.map((destinationId, index) => ({
        id: `${id}-entry-${index}`,
        destination_id: destinationId,
        path:
          fixture.destinations.find((item) => item.id === destinationId)?.path ??
          destination(destinationId.replace('destination-', '')).path,
        generation: fixture.destinations.find((item) => item.id === destinationId)?.generation ?? `generation-${index}`,
        binding: binding(destinationId),
        changes:
          text === 'skip' || index
            ? []
            : [
                { field: 'title', before: [], after: ['夜曲'] },
                { field: 'album_artists', before: [], after: ['Edition Artist'] },
              ],
        cover: {
          before_count: index ? 1 : (path || source === 'release') && cover === 'overwrite' ? 2 : 0,
          after_count: (path || source === 'release') && cover !== 'skip' ? 1 : index ? 1 : 0,
          digest: (path || source === 'release') && cover !== 'skip' ? 'validated-cover-digest' : null,
          replaces_all: !index && cover === 'overwrite' && !!(path || source === 'release'),
        },
        requires_write: index === 0 && (text !== 'skip' || (!!(path || source === 'release') && cover !== 'skip')),
        state: 'planned',
        error_code: null,
        warnings: [
          'selected_destinations_only',
          'unknown_recording_facts_preserved',
          ...(!(path || source === 'release') && cover !== 'skip' ? ['cover_not_provided'] : []),
        ],
      })),
      warnings: [
        'writer_limits',
        'verified_original_backups_retained',
        source === 'release' ? 'release_cover_archive' : 'local_cover_only',
      ],
      state: 'preview',
      can_execute: !fixture.blocked,
      job: null,
    })
    if (!stored) {
      const saved = makePlan('saved-plan', ['destination-1', 'destination-2'])
      saved.state = 'review_required'
      saved.job = job(saved.id, 'interrupted')
      saved.entries[0].state = 'completed'
      saved.entries[1] = {
        ...saved.entries[1],
        requires_write: true,
        state: 'failed',
        error_code: 'music_tagging_changed',
      }
      fixture.plans = [saved]
      fixture.persist()
    }
    fixture.finish = (id, state) => {
      const item = fixture.plans.find((item) => item.id === id)
      if (!item) throw new Error('Unknown plan')
      item.state = state
      item.revision += '-updated'
      item.can_execute = ['review_required', 'failed', 'cancelled'].includes(state)
      item.job = job(id, state)
      if (state === 'completed')
        item.entries = item.entries.map((entry) => ({
          ...entry,
          state: entry.requires_write ? 'completed' : 'noop',
          error_code: null,
        }))
      fixture.persist()
    }
    window.musicTaggingFixture = fixture
    const reply = async <T>(key: string, value: T): Promise<T> => {
      const frozen = JSON.parse(JSON.stringify(value)) as T
      if (fixture.hold[key])
        await new Promise<void>((resolve) => {
          fixture.pending[key] = resolve
        })
      fixture.settled.push(key)
      return frozen
    }
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {
        transformCallback: () => 1,
        invoke: async (command: string, payload: { command: Call }) => {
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
          const request = JSON.parse(JSON.stringify(payload.command)) as Call
          fixture.calls.push(request)
          const args = request.args ?? {}
          if (fixture.fail[request.type]) throw { code: fixture.fail[request.type], message: 'Private fixture detail' }
          switch (request.type) {
            case 'get_settings':
              return {
                tmdb_url: '',
                musicbrainz_url: '',
                coverart_url: 'https://coverartarchive.org',
                lrclib_url: '',
                amll_url: '',
                theaudiodb_url: '',
                prowlarr_url: '',
                qbittorrent_url: '',
                qbittorrent_username: '',
                library_path: '',
                path_mappings: [],
                language,
                theme: language === 'en' ? 'light' : 'dark',
                hue: language === 'en' ? 25 : 305,
                media_server_url: '',
                media_server_kind: 'jellyfin',
              }
            case 'secret_status':
              return {}
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'music_explore':
              return { artists: [], albums: [], page: 1, pages: 1 }
            case 'music_library':
              return {
                root: '/Music',
                watching: false,
                files: [],
                last_scan: null,
                scan: null,
                page: 1,
                pages: 1,
                total: 0,
              }
            case 'music_tagging_destinations':
              return reply(`destinations:${args.page}`, {
                items: fixture.destinations.slice(
                  (Number(args.page) - 1) * fixture.destinationPageSize,
                  Number(args.page) * fixture.destinationPageSize,
                ),
                page: args.page,
                pages: Math.max(1, Math.ceil(fixture.destinations.length / fixture.destinationPageSize)),
                total: fixture.destinations.length,
              })
            case 'music_tagging_plans':
              return reply(`history:${args.page}`, {
                items: args.page === 2 ? [] : fixture.plans,
                page: args.page,
                pages: 2,
                total: fixture.plans.length,
              })
            case 'music_tagging_plan':
              return reply(
                `plan:${args.plan_id}`,
                fixture.plans.find((item) => item.id === args.plan_id),
              )
            case 'preview_music_tagging': {
              const item = makePlan(
                `tag-plan-${fixture.plans.length}`,
                args.destination_ids as string[],
                String(args.text_policy),
                String(args.cover_policy),
                args.cover_path as string | null,
                args.cover_source as MusicTaggingPlan['cover_source'],
              )
              fixture.plans.unshift(item)
              fixture.persist()
              return reply(`preview:${args.cover_path ?? 'none'}`, item)
            }
            case 'execute_music_tagging': {
              const item = fixture.plans.find((item) => item.id === args.plan_id)
              if (!item || item.revision !== args.revision || args.confirmed !== true)
                throw new Error('Unreviewed execution')
              item.state = 'running'
              item.can_execute = false
              item.revision += '-running'
              item.job = job(item.id)
              fixture.persist()
              return reply('execute', item.job)
            }
            case 'cancel_job': {
              const item = fixture.plans.find((item) => item.job?.id === args.id)
              if (item) fixture.finish(item.id, 'cancelled')
              return null
            }
            case 'discard_music_tagging': {
              const item = fixture.plans.find((item) => item.id === args.plan_id)
              if (!item || args.revision !== item.revision || !args.confirmed) throw new Error('Unreviewed discard')
              item.state = 'discarded'
              item.can_execute = false
              fixture.persist()
              return null
            }
            default:
              return []
          }
        },
      },
    })
  }, language)
}
async function open(page: Page, c: Copy) {
  await navigate(page, c.music)
  await page.getByRole('tab', { name: c.musicLocalLibrary, exact: true }).click()
  await page.getByRole('button', { name: c.musicTagging, exact: true }).click()
  return page.getByRole('dialog', { name: c.musicTagging, exact: true })
}
async function select(dialog: Locator, c: Copy, id: string) {
  await dialog
    .getByRole('checkbox', { name: c.musicTaggingSelect.replace('{path}', `/Library/夜曲/${id}.FLAC`), exact: true })
    .check()
}
async function preview(dialog: Locator, c: Copy) {
  await dialog.getByRole('button', { name: c.musicTaggingPreview, exact: true }).click()
  const review = dialog.getByRole('region', { name: c.musicTaggingReview, exact: true })
  await expect(review).toBeVisible()
  return review
}
async function calls(page: Page, type: string) {
  return page.evaluate((type) => window.musicTaggingFixture.calls.filter((call) => call.type === type), type)
}
async function release(page: Page, key: string) {
  await page.evaluate((key) => {
    const f = window.musicTaggingFixture
    delete f.hold[key]
    f.pending[key]()
    delete f.pending[key]
  }, key)
  await page.waitForFunction((key) => window.musicTaggingFixture.settled.includes(key), key)
}
for (const language of ['en', 'zh-Hans'] as const) {
  test(`music tagging reviews explicit destinations, independent policies and no-op results in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await installFixture(page, language)
    await page.clock.install()
    await page.goto('/')
    const dialog = await open(page, c)
    await expect(dialog).toHaveCSS('color', await resolvedToken(page, '--text'))
    await expect(dialog.getByRole('combobox', { name: c.musicTaggingTextPolicy, exact: true })).toHaveValue(
      'missing_only',
    )
    await expect(dialog.getByRole('combobox', { name: c.musicTaggingCoverPolicy, exact: true })).toHaveValue(
      'missing_only',
    )
    await select(dialog, c, '1')
    const destinations = dialog.getByRole('navigation', { name: c.musicTaggingDestinations, exact: true })
    await destinations.getByRole('button', { name: c.nextPage, exact: true }).click()
    await select(dialog, c, '2')
    await destinations.getByRole('button', { name: c.previousPage, exact: true }).click()
    await expect(
      dialog.getByRole('checkbox', {
        name: c.musicTaggingSelect.replace('{path}', '/Library/夜曲/1.FLAC'),
        exact: true,
      }),
    ).toBeChecked()
    await dialog.getByRole('combobox', { name: c.musicTaggingTextPolicy, exact: true }).selectOption('missing_only')
    await dialog.getByRole('combobox', { name: c.musicTaggingCoverPolicy, exact: true }).selectOption('overwrite')
    const cover = dialog.getByRole('textbox', { name: c.musicTaggingCoverPath, exact: true })
    await cover.fill('relative-cover.jpg')
    await expect(dialog.getByRole('button', { name: c.musicTaggingPreview, exact: true })).toBeDisabled()
    await expect(cover).toHaveAttribute('aria-invalid', 'true')
    await dialog.getByRole('combobox', { name: c.musicTaggingCoverPolicy, exact: true }).selectOption('skip')
    await expect(cover).toHaveAttribute('aria-invalid', 'false')
    await expect(dialog.getByText(c.musicTaggingCoverAbsolute, { exact: true })).toHaveCount(0)
    const textOnly = await preview(dialog, c)
    expect((await calls(page, 'preview_music_tagging'))[0].args).toEqual({
      destination_ids: ['destination-1', 'destination-2'],
      text_policy: 'missing_only',
      cover_policy: 'skip',
      cover_source: 'local',
      cover_path: 'relative-cover.jpg',
    })
    await expect(textOnly.getByRole('rowheader', { name: c.musicTaggingField_title, exact: true })).toBeVisible()
    await expect(textOnly.getByText('validated-cover-digest', { exact: true })).toHaveCount(0)
    await textOnly.getByRole('checkbox', { name: c.musicTaggingConfirm, exact: true }).check()
    await dialog.getByRole('combobox', { name: c.musicTaggingCoverPolicy, exact: true }).selectOption('overwrite')
    await expect(dialog.getByRole('button', { name: c.musicTaggingPreview, exact: true })).toBeDisabled()
    await expect(textOnly.getByRole('checkbox', { name: c.musicTaggingConfirm, exact: true })).not.toBeChecked()
    await expect(textOnly.getByRole('button', { name: c.musicTaggingExecute, exact: true })).toBeDisabled()
    await cover.fill('/Covers/cover.jpg')
    const review = await preview(dialog, c)
    expect((await calls(page, 'preview_music_tagging'))[1].args).toEqual({
      destination_ids: ['destination-1', 'destination-2'],
      text_policy: 'missing_only',
      cover_policy: 'overwrite',
      cover_source: 'local',
      cover_path: '/Covers/cover.jpg',
    })
    await expect(review.locator('[data-entry-id]')).toHaveCount(2)
    await expect(review.getByText(c.musicTaggingWriteRequired, { exact: true })).toBeVisible()
    await expect(review.getByText(c.musicTaggingNoop, { exact: true })).toBeVisible()
    await expect(review.getByText(c.musicTaggingWarning_writer_limits, { exact: true })).toBeVisible()
    await expect(
      review.getByText(c.musicTaggingWarning_verified_original_backups_retained, { exact: true }),
    ).toBeVisible()
    await expect(review.getByText(c.musicTaggingWarning_local_cover_only, { exact: true })).toBeVisible()
    await expect(review.getByText(c.musicTaggingWarning_selected_destinations_only, { exact: true })).toHaveCount(2)
    await expect(
      review.getByText(c.musicTaggingWarning_unknown_recording_facts_preserved, { exact: true }),
    ).toHaveCount(2)
    await expect(review.getByRole('rowheader', { name: c.musicTaggingField_title, exact: true })).toBeVisible()
    await expect(review.getByRole('rowheader', { name: c.musicTaggingField_album_artists, exact: true })).toBeVisible()
    await expect(review.getByRole('cell', { name: '夜曲', exact: true })).toHaveCount(1)
    await expect(review.getByText(c.musicTaggingCoverReplace, { exact: true })).toBeVisible()
    await expect(review.getByText('validated-cover-digest', { exact: true })).toHaveCount(2)
    await expect(
      review.getByText(c.musicTaggingCoverCounts.replace('{before}', '2').replace('{after}', '1'), { exact: false }),
    ).toBeVisible()
    const execute = review.getByRole('button', { name: c.musicTaggingExecute, exact: true })
    await expect(execute).toBeDisabled()
    await review.getByRole('checkbox', { name: c.musicTaggingConfirm, exact: true }).check()
    await execute.click()
    expect((await calls(page, 'execute_music_tagging'))[0].args).toEqual({
      plan_id: 'tag-plan-2',
      revision: 'revision-tag-plan-2',
      confirmed: true,
    })
    await page.evaluate(() => window.musicTaggingFixture.finish('tag-plan-2', 'completed'))
    await page.clock.fastForward(1600)
    await expect(review.getByText(c.musicTaggingState_completed, { exact: true })).toBeVisible()
    await expect(review.getByText(c.musicTaggingOutcome_noop, { exact: true })).toBeVisible()
    const history = dialog.getByRole('region', { name: c.musicTaggingHistory, exact: true })
    await expect(
      history.getByRole('button', { name: c.musicTaggingOpenPlan.replace('{id}', 'tag-plan-2'), exact: true }),
    ).toContainText(c.musicTaggingState_completed)
    await expect(review.getByRole('button', { name: c.musicTaggingDiscard, exact: true })).toHaveCount(0)
    await page.keyboard.press('Escape')
    await page.reload()
    await page.evaluate(() => {
      const live = window.musicTaggingFixture.destinations[0]
      live.binding_revision = 'new-live-binding'
      live.release_id = 'different-live-edition'
      live.generation = 'new-live-generation'
    })
    const reopened = await open(page, c)
    await reopened
      .getByRole('button', { name: c.musicTaggingOpenPlan.replace('{id}', 'tag-plan-2'), exact: true })
      .click()
    await expect(reopened.getByText(c.musicTaggingNoop, { exact: true })).toBeVisible()
    const frozen = reopened.locator('[data-entry-id="tag-plan-2-entry-0"]')
    await frozen.locator('summary').click()
    await expect(frozen.getByText('binding-1', { exact: true })).toBeVisible()
    const identity = frozen.locator('.music-identity')
    await expect(identity.locator('strong')).toHaveText('夜曲')
    await expect(identity.getByText('夜曲 · 夜曲 Deluxe', { exact: true })).toBeVisible()
    for (const value of [
      'Group Artist',
      'Edition Artist',
      'Track Artist',
      'edition-cn',
      'release-track-1',
      'recording-1',
      'group-night',
    ]) {
      await expect(identity.getByText(value, { exact: true })).toBeVisible()
    }
    await expect(frozen.getByText('new-live-binding', { exact: true })).toHaveCount(0)
    expect(await calls(page, 'music_recognition')).toHaveLength(0)
    expect(await calls(page, 'music_album_edition')).toHaveLength(0)
    expect(await calls(page, 'execute_music_tagging')).toHaveLength(0)
    expect(errors).toEqual([])
  })

  test(`music tagging requires fresh consent for draft edits and failed replacement previews in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.goto('/')
    const dialog = await open(page, c)
    await select(dialog, c, '1')
    const review = await preview(dialog, c)
    const confirm = review.getByRole('checkbox', { name: c.musicTaggingConfirm, exact: true })
    const execute = review.getByRole('button', { name: c.musicTaggingExecute, exact: true })
    await confirm.check()
    await dialog.getByRole('combobox', { name: c.musicTaggingTextPolicy, exact: true }).selectOption('overwrite')
    await expect(confirm).not.toBeChecked()
    await expect(execute).toBeDisabled()
    await expect(review.getByText(c.musicTaggingDraftChanged, { exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.musicTaggingFixture.fail.preview_music_tagging = 'music_tagging_changed'
    })
    await dialog.getByRole('button', { name: c.musicTaggingPreview, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.musicTaggingStale)
    await expect(confirm).toBeDisabled()
    await dialog.getByRole('combobox', { name: c.musicTaggingTextPolicy, exact: true }).selectOption('missing_only')
    await expect(confirm).toBeDisabled()
    await page.evaluate(() => {
      delete window.musicTaggingFixture.fail.preview_music_tagging
    })
    await preview(dialog, c)
    await expect(review).toHaveAttribute('data-plan-id', 'tag-plan-2')
    await expect(confirm).not.toBeChecked()
    await confirm.check()
    await page.evaluate(() => {
      window.musicTaggingFixture.fail.execute_music_tagging = 'music_tagging_changed'
    })
    await execute.click()
    await expect(dialog.getByRole('alert')).toContainText(c.musicTaggingStale)
    await expect(confirm).toBeDisabled()
    await expect(execute).toBeDisabled()
    await page.setViewportSize({ width: 520, height: 850 })
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
  })

  test(`music tagging reviews exact-release Cover Art Archive artwork in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.goto('/')
    const dialog = await open(page, c)
    await select(dialog, c, '1')
    await dialog.getByRole('combobox', { name: c.musicTaggingCoverPolicy, exact: true }).selectOption('overwrite')
    await dialog.getByRole('combobox', { name: c.musicTaggingCoverSource, exact: true }).selectOption('release')
    const coverUrl = 'https://coverartarchive.org/release/edition-cn/front-500'
    await expect(dialog.getByText(c.musicTaggingCoverArchiveReady, { exact: true })).toBeVisible()
    await expect(dialog.getByText(coverUrl, { exact: true })).toBeVisible()
    await expect(dialog.getByRole('textbox', { name: c.musicTaggingCoverPath, exact: true })).toHaveCount(0)
    await dialog.screenshot({
      path: `test-results/ui/music-tagging-release-source-${language}.png`,
      animations: 'disabled',
    })
    const review = await preview(dialog, c)
    expect((await calls(page, 'preview_music_tagging'))[0].args).toEqual({
      destination_ids: ['destination-1'],
      text_policy: 'missing_only',
      cover_policy: 'overwrite',
      cover_source: 'release',
      cover_path: null,
    })
    await expect(review.getByText(c.musicTaggingWarning_release_cover_archive, { exact: true })).toBeVisible()
    await expect(review.getByText(c.musicTaggingCoverSource_release, { exact: true })).toBeVisible()
    await expect(review.getByText(coverUrl, { exact: true })).toBeVisible()
    await expect(review.getByText('validated-cover-digest', { exact: true })).toBeVisible()
    await review.screenshot({
      path: `test-results/ui/music-tagging-release-cover-${language}.png`,
      animations: 'disabled',
    })
  })

  test(`music tagging retains destination failures and invalidates changed receipts in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.goto('/')
    const dialog = await open(page, c)
    await select(dialog, c, '1')
    const review = await preview(dialog, c)
    const confirm = review.getByRole('checkbox', { name: c.musicTaggingConfirm, exact: true })
    await confirm.check()
    await page.evaluate(() => {
      window.musicTaggingFixture.fail.music_tagging_destinations = 'timeout'
    })
    await dialog.getByRole('button', { name: c.musicTaggingReloadDestinations, exact: true }).click()
    const destinations = dialog.getByRole('region', { name: c.musicTaggingDestinations, exact: true })
    await expect(destinations.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(
      dialog.getByRole('checkbox', {
        name: c.musicTaggingSelect.replace('{path}', '/Library/夜曲/1.FLAC'),
        exact: true,
      }),
    ).toBeChecked()
    await page.evaluate(() => {
      const fixture = window.musicTaggingFixture
      delete fixture.fail.music_tagging_destinations
      fixture.destinations[0].generation = 'changed-receipt-generation'
    })
    await destinations.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(confirm).not.toBeChecked()
    await expect(review.getByRole('button', { name: c.musicTaggingExecute, exact: true })).toBeDisabled()
    await expect(review.getByText(c.musicTaggingDraftChanged, { exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.musicTaggingFixture.fail.preview_music_tagging = 'music_tagging_limit'
    })
    await dialog.getByRole('button', { name: c.musicTaggingPreview, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.musicTaggingLimit)
    expect(await calls(page, 'execute_music_tagging')).toHaveLength(0)
  })

  test(`music tagging preserves skip policies, no-op files and read-only plans in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.goto('/')
    const dialog = await open(page, c)
    await select(dialog, c, '1')
    await dialog.getByRole('combobox', { name: c.musicTaggingTextPolicy, exact: true }).selectOption('skip')
    await dialog.getByRole('combobox', { name: c.musicTaggingCoverPolicy, exact: true }).selectOption('skip')
    const review = await preview(dialog, c)
    expect((await calls(page, 'preview_music_tagging'))[0].args).toEqual({
      destination_ids: ['destination-1'],
      text_policy: 'skip',
      cover_policy: 'skip',
      cover_source: 'local',
      cover_path: null,
    })
    await expect(review.getByText(c.musicTaggingNoop, { exact: true })).toBeVisible()
    await expect(review.getByText(c.musicTaggingNoFieldChanges, { exact: true })).toBeVisible()
    await expect(review.getByRole('region', { name: c.musicTaggingFields, exact: true })).toHaveCount(0)
    await page.evaluate(() => {
      window.musicTaggingFixture.blocked = true
    })
    await preview(dialog, c)
    await expect(review).toHaveAttribute('data-plan-id', 'tag-plan-2')
    await expect(review.getByRole('checkbox', { name: c.musicTaggingConfirm, exact: true })).toBeDisabled()
    await expect(review.getByRole('button', { name: c.musicTaggingExecute, exact: true })).toBeDisabled()
    await expect(review.getByText(c.musicTaggingReadOnly, { exact: true })).toBeVisible()
    expect(await calls(page, 'execute_music_tagging')).toHaveLength(0)
  })

  test(`music tagging bounds exact destination selection to twenty files in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.goto('/')
    await page.evaluate(() => {
      const fixture = window.musicTaggingFixture
      const original = fixture.destinations[0]
      fixture.destinations = Array.from({ length: 21 }, (_, index) => ({
        ...original,
        id: `receipt-${index}`,
        path: `/Library/selection-${index}.flac`,
      }))
      fixture.destinationPageSize = 21
    })
    const dialog = await open(page, c)
    const destinations = dialog.getByRole('region', { name: c.musicTaggingDestinations, exact: true })
    const checkboxes = destinations.getByRole('checkbox')
    await expect(checkboxes).toHaveCount(21)
    for (let index = 0; index < 20; index++) await checkboxes.nth(index).check()
    await expect(checkboxes.nth(20)).toBeDisabled()
    await expect(dialog.getByText(c.musicTaggingSelected.replace('{count}', '20'), { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: c.musicTaggingClear, exact: true }).click()
    await expect(checkboxes.nth(20)).toBeEnabled()
    await expect(dialog.getByRole('button', { name: c.musicTaggingPreview, exact: true })).toBeDisabled()
    await checkboxes.nth(20).check()
    await preview(dialog, c)
    expect((await calls(page, 'preview_music_tagging'))[0].args?.destination_ids).toEqual(['receipt-20'])
  })

  test(`music tagging resumes, retains polling failures and requires separate discard consent in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.clock.install()
    await page.goto('/')
    const dialog = await open(page, c)
    await dialog
      .getByRole('button', { name: c.musicTaggingOpenPlan.replace('{id}', 'saved-plan'), exact: true })
      .click()
    const review = dialog.getByRole('region', { name: c.musicTaggingReview, exact: true })
    await expect(review.getByText(c.musicTaggingResumeHint, { exact: true })).toBeVisible()
    const resume = review.getByRole('button', { name: c.musicTaggingResume, exact: true })
    await expect(resume).toBeDisabled()
    await review.getByRole('checkbox', { name: c.musicTaggingConfirm, exact: true }).check()
    await page.evaluate(() => {
      window.musicTaggingFixture.fail.execute_music_tagging = 'timeout'
    })
    await resume.click()
    await expect(dialog.getByRole('alert')).toContainText(c.errorTimeout)
    await page.evaluate(() => {
      delete window.musicTaggingFixture.fail.execute_music_tagging
    })
    await dialog.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    const attempts = await calls(page, 'execute_music_tagging')
    expect(attempts).toHaveLength(2)
    expect(attempts[0].args).toEqual(attempts[1].args)
    await page.evaluate(() => {
      window.musicTaggingFixture.fail.music_tagging_plan = 'timeout'
    })
    await page.clock.fastForward(1600)
    await expect(dialog.getByRole('alert')).toContainText(c.musicTaggingPollStopped)
    await expect(review.getByText(c.musicTaggingOutcome_completed, { exact: true })).toBeVisible()
    await page.evaluate(() => {
      delete window.musicTaggingFixture.fail.music_tagging_plan
    })
    await dialog.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await review.getByRole('button', { name: c.musicTaggingCancel, exact: true }).click()
    await expect(review.getByText(c.musicTaggingCancelling, { exact: true })).toBeVisible()
    await page.clock.fastForward(1600)
    await expect(resume).toBeVisible()
    await expect(resume).toBeDisabled()
    const discard = review.getByRole('button', { name: c.musicTaggingDiscard, exact: true })
    await expect(discard).toBeDisabled()
    await review.getByRole('checkbox', { name: c.musicTaggingDiscardConfirm, exact: true }).check()
    await discard.click()
    expect((await calls(page, 'discard_music_tagging'))[0].args).toMatchObject({
      plan_id: 'saved-plan',
      confirmed: true,
    })
    await expect(dialog.getByText(c.musicTaggingDiscarded, { exact: true })).toBeVisible()
  })

  test(`music tagging guards stale previews, plans, history and closed dialogs in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.clock.install()
    await page.goto('/')
    let dialog = await open(page, c)
    await select(dialog, c, '1')
    const cover = dialog.getByRole('textbox', { name: c.musicTaggingCoverPath, exact: true })
    await cover.fill('/Slow.jpg')
    await page.evaluate(() => {
      window.musicTaggingFixture.hold['preview:/Slow.jpg'] = true
    })
    await dialog.getByRole('button', { name: c.musicTaggingPreview, exact: true }).click()
    await page.waitForFunction(() => Boolean(window.musicTaggingFixture.pending['preview:/Slow.jpg']))
    await cover.fill('/New.jpg')
    const review = await preview(dialog, c)
    await expect(review).toHaveAttribute('data-plan-id', 'tag-plan-2')
    await release(page, 'preview:/Slow.jpg')
    await expect(review).toHaveAttribute('data-plan-id', 'tag-plan-2')
    await page.evaluate(() => {
      window.musicTaggingFixture.hold['history:1'] = true
    })
    await review.getByRole('checkbox', { name: c.musicTaggingConfirm, exact: true }).check()
    await review.getByRole('button', { name: c.musicTaggingExecute, exact: true }).click()
    await page.waitForFunction(() => Boolean(window.musicTaggingFixture.pending['history:1']))
    await page.evaluate(() => window.musicTaggingFixture.finish('tag-plan-2', 'completed'))
    await page.clock.fastForward(1600)
    await expect(review.getByText(c.musicTaggingState_completed, { exact: true })).toBeVisible()
    await release(page, 'history:1')
    const row = dialog.getByRole('button', { name: c.musicTaggingOpenPlan.replace('{id}', 'tag-plan-2'), exact: true })
    await expect(row).toContainText(c.musicTaggingState_completed)
    await page.evaluate(() => {
      window.musicTaggingFixture.hold['plan:saved-plan'] = true
    })
    await dialog
      .getByRole('button', { name: c.musicTaggingOpenPlan.replace('{id}', 'saved-plan'), exact: true })
      .click()
    await page.waitForFunction(() => Boolean(window.musicTaggingFixture.pending['plan:saved-plan']))
    await row.click()
    await release(page, 'plan:saved-plan')
    await expect(review).toHaveAttribute('data-plan-id', 'tag-plan-2')
    await page.evaluate(() => {
      window.musicTaggingFixture.hold['plan:saved-plan'] = true
    })
    await dialog
      .getByRole('button', { name: c.musicTaggingOpenPlan.replace('{id}', 'saved-plan'), exact: true })
      .click()
    await page.waitForFunction(() => Boolean(window.musicTaggingFixture.pending['plan:saved-plan']))
    await page.keyboard.press('Escape')
    await page.getByRole('button', { name: c.musicTagging, exact: true }).click()
    dialog = page.getByRole('dialog', { name: c.musicTagging, exact: true })
    await release(page, 'plan:saved-plan')
    await expect(dialog.getByRole('region', { name: c.musicTaggingReview, exact: true })).toHaveCount(0)
    expect(await calls(page, 'execute_music_tagging')).toHaveLength(1)
  })
}
