import { expect, type Locator, type Page, test } from '@playwright/test'
import type {
  Job,
  MusicFileBinding,
  MusicLibraryFile,
  MusicOrganizationPage,
  MusicOrganizationPlan,
} from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate, resolvedToken } from './navigate'

type Call = { type: string; args?: Record<string, unknown> }
type Copy = Record<keyof typeof en, string>
declare global {
  interface Window {
    musicOrganizationFixture: {
      calls: Call[]
      plans: MusicOrganizationPlan[]
      fail: Record<string, string>
      hold: Record<string, boolean>
      pending: Record<string, () => void>
      settled: string[]
      collision: boolean
      persist: () => void
      finish: (id: string, state: MusicOrganizationPlan['state']) => void
    }
  }
}
async function installFixture(page: Page, language: 'en' | 'zh-Hans') {
  await page.addInitScript((language) => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const stored = sessionStorage.getItem('music-organization-plans')
    const fixture: Window['musicOrganizationFixture'] = {
      calls: [],
      plans: stored ? (JSON.parse(stored) as MusicOrganizationPlan[]) : [],
      fail: {},
      hold: {},
      pending: {},
      settled: [],
      collision: false,
      persist: () => {},
      finish: () => {},
    }
    fixture.persist = () => sessionStorage.setItem('music-organization-plans', JSON.stringify(fixture.plans))
    const binding = (id: string): MusicFileBinding => ({
      id: `binding-${id}`,
      revision: `binding-revision-${id}`,
      file_id: id,
      source_signature: `signature-${id}`,
      selected_at: '2026-10-25T04:00:00Z',
      diagnostics: [],
      correction: false,
      previous_binding_id: null,
      candidate: {
        album: {
          id: 'album-night',
          title: '夜曲',
          artist_id: 'album-artist',
          artist_name: 'Album Artist',
          release_date: '2001-01-01',
          release_type: 'Album',
          track_count: 8,
          cover: null,
        },
        release: {
          id: 'edition-cn',
          title: '夜曲 Deluxe',
          date: '2026-10-25',
          country: 'CN',
          status: 'Official',
          packaging: 'Jewel Case',
          formats: ['CD'],
          track_count: 8,
          cover: null,
          artist_name: 'Edition Album Artist',
          disc_count: 2,
        },
        track: {
          id: `track-${id}`,
          recording_id: `recording-${id}`,
          title: `夜曲 ${id}`,
          number: id,
          disc_number: 2,
          position: Number(id) || 1,
          artist_name: 'Track Artist feat. 合作艺人',
          length_seconds: 180,
        },
        source: 'manual',
        reason: 'explicit_selection',
      },
    })
    const file = (id: string): MusicLibraryFile => ({
      id,
      path: `/Music/${id}.flac`,
      size: 7000000,
      signature: `signature-${id}`,
      availability: id === 'missing' ? 'missing' : 'present',
      checked_at: '2026-10-25T04:00:00Z',
      evidence: {
        parser_version: 'fixture-audio-v1',
        status: id === 'cue' ? 'partial' : 'read',
        tags: [{ key: 'title', values: [`夜曲 ${id}`], source: 'tag', tag_type: 'Vorbis' }],
        identity: {
          recording_ids: [`recording-${id}`],
          release_track_ids: [`track-${id}`],
          release_ids: ['edition-cn'],
          release_group_ids: ['album-night'],
        },
        track: { numbers: [Number(id) || 1], totals: [8] },
        disc: { numbers: [2], totals: [2] },
        properties: {
          source: 'stream',
          container: 'flac',
          codec: 'flac',
          duration_ms: 180000,
          sample_rate: 96000,
          bit_depth: 24,
          bitrate_bps: 2800000,
          channels: 2,
          lossless: true,
          quality: 'hires',
        },
        warnings: id === 'cue' ? [{ code: 'cue_not_supported', field: null }] : [],
        filename: { source: 'filename', name: `${id}.flac`, directory: '/Music' },
      },
    })
    const makeJob = (id: string, state = 'running'): Job => ({
      id: `job-${id}`,
      kind: 'music_organization',
      title: 'Music organization',
      state,
      detail: '',
      localized_detail: null,
      created_at: '2026-10-25T04:00:00Z',
      subscription_search: null,
    })
    const createPlan = (
      id: string,
      ids: string[],
      destination = '/Library',
      template = 'server-default/{{ title }}{{ fileExt }}',
      companions = false,
    ): MusicOrganizationPlan => {
      const entries: MusicOrganizationPlan['entries'] = ids.map((fileId) => ({
        id: `${id}-audio-${fileId}`,
        file_id: fileId,
        source: `/Music/${fileId}.flac`,
        destination: `${destination}/夜曲/Disc 2/${fileId}.flac`,
        relative_path: `夜曲/Disc 2/${fileId}.flac`,
        kind: 'audio',
        binding: binding(fileId),
        source_signature: `signature-${fileId}`,
        state: 'planned',
        method: null,
        error_code: null,
      }))
      if (companions)
        for (const kind of ['lyrics', 'artwork'] as const)
          entries.push({
            ...entries[0],
            id: `${id}-${kind}`,
            kind,
            source: kind === 'lyrics' ? '/Music/1.lrc' : '/Music/cover.jpg',
            destination: kind === 'lyrics' ? `${destination}/夜曲/Disc 2/1.lrc` : `${destination}/夜曲/cover.jpg`,
            relative_path: kind === 'lyrics' ? '夜曲/Disc 2/1.lrc' : '夜曲/cover.jpg',
          })
      return {
        id,
        revision: `revision-${id}`,
        created_at: '2026-10-25T04:00:00Z',
        updated_at: '2026-10-25T04:00:00Z',
        destination_root: destination,
        template,
        include_companions: companions,
        album_id: 'album-night',
        release_id: 'edition-cn',
        entries,
        warnings: [{ code: 'partial_selection', path: null, message: 'Implementation detail' }],
        state: 'preview',
        can_execute: true,
        job: null,
      }
    }
    if (!stored) {
      const interrupted = createPlan('history-plan', ['1', '2'], '/SavedLibrary')
      interrupted.state = 'review_required'
      interrupted.job = makeJob(interrupted.id, 'interrupted')
      interrupted.entries[0] = { ...interrupted.entries[0], state: 'completed', method: 'hardlink' }
      interrupted.entries[1] = { ...interrupted.entries[1], state: 'failed', error_code: 'music_organization_publish' }
      fixture.plans = [interrupted]
      fixture.persist()
    }
    fixture.finish = (id, state) => {
      const item = fixture.plans.find((item) => item.id === id)
      if (!item) throw new Error('No fixture plan')
      item.state = state
      item.revision += '-updated'
      item.can_execute = ['failed', 'cancelled', 'review_required'].includes(state)
      item.job = makeJob(id, state === 'review_required' ? 'interrupted' : state)
      if (state === 'completed')
        item.entries = item.entries.map((entry, index) => ({
          ...entry,
          state: 'completed',
          method: index === 0 ? 'hardlink' : 'copy',
          error_code: null,
        }))
      fixture.persist()
    }
    window.musicOrganizationFixture = fixture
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
          const args = request.args ?? {}
          fixture.calls.push(request)
          if (fixture.fail[request.type]) throw { code: fixture.fail[request.type], message: 'Private fixture detail' }
          switch (request.type) {
            case 'get_settings':
              return {
                tmdb_url: '',
                musicbrainz_url: '',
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
                files: (args.page === 2 ? ['3'] : ['1', '2', 'missing', 'cue']).map(file),
                last_scan: null,
                scan: null,
                page: Number(args.page),
                pages: 2,
                total: 5,
              }
            case 'music_organization_plans': {
              const response: MusicOrganizationPage = {
                items: args.page === 2 ? [] : fixture.plans,
                page: Number(args.page),
                pages: 2,
                total: fixture.plans.length,
                default_template: 'server-default/{{ title }}{{ fileExt }}',
              }
              return reply(`history:${args.page}`, response)
            }
            case 'music_organization_plan':
              return reply(
                `plan:${args.id}`,
                fixture.plans.find((item) => item.id === args.id),
              )
            case 'preview_music_organization': {
              const item = createPlan(
                `plan-${fixture.plans.length}`,
                args.file_ids as string[],
                String(args.destination),
                String(args.template),
                Boolean(args.include_companions),
              )
              if (fixture.collision) {
                item.can_execute = false
                item.warnings.push({
                  code: 'collision',
                  path: item.entries[0].destination,
                  message: 'Implementation detail',
                })
              }
              fixture.plans.unshift(item)
              fixture.persist()
              return reply(`preview:${args.destination}`, item)
            }
            case 'execute_music_organization': {
              const item = fixture.plans.find((item) => item.id === args.plan_id)
              if (!item) throw { code: 'music_organization_not_found' }
              item.state = 'running'
              item.can_execute = false
              item.job = makeJob(item.id)
              fixture.persist()
              return reply('execute', item.job)
            }
            case 'cancel_job': {
              const item = fixture.plans.find((item) => item.job?.id === args.id)
              if (item) fixture.finish(item.id, 'cancelled')
              return null
            }
            case 'discard_music_organization': {
              const item = fixture.plans.find((item) => item.id === args.plan_id)
              if (item) {
                item.state = 'discarded'
                item.can_execute = false
                fixture.persist()
              }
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
async function enterLibrary(page: Page, c: Copy) {
  await navigate(page, c.music)
  await page.getByRole('tab', { name: c.musicLocalLibrary, exact: true }).click()
  return page.getByRole('region', { name: c.musicLocalLibrary, exact: true })
}
const selectName = (c: Copy, id: string) => c.musicOrganizationSelect.replace('{name}', `${id}.flac`)
async function open(page: Page, c: Copy, selected = true) {
  await page
    .getByRole('button', { name: selected ? c.musicOrganizationOpen : c.musicOrganizationHistory, exact: true })
    .click()
  return page.getByRole('dialog', { name: c.musicOrganization, exact: true })
}
async function preview(dialog: Locator, c: Copy, destination = '/Library') {
  await dialog.getByRole('textbox', { name: c.musicOrganizationDestination, exact: true }).fill(destination)
  await dialog.getByRole('button', { name: c.musicOrganizationPreview, exact: true }).click()
  const review = dialog.getByRole('region', { name: c.musicOrganizationReview, exact: true })
  await expect(review).toBeVisible()
  return review
}
async function calls(page: Page, type: string) {
  return page.evaluate((type) => window.musicOrganizationFixture.calls.filter((call) => call.type === type), type)
}
async function release(page: Page, key: string) {
  await page.evaluate((key) => {
    const f = window.musicOrganizationFixture
    delete f.hold[key]
    f.pending[key]()
    delete f.pending[key]
  }, key)
  await page.waitForFunction((key) => window.musicOrganizationFixture.settled.includes(key), key)
}
for (const language of ['en', 'zh-Hans'] as const) {
  test(`music organization freezes explicit cross-page files and companion preview in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await installFixture(page, language)
    await page.goto('/')
    const library = await enterLibrary(page, c)
    await expect(library.getByRole('checkbox', { name: selectName(c, 'missing'), exact: true })).toBeDisabled()
    await expect(library.getByRole('checkbox', { name: selectName(c, 'cue'), exact: true })).toBeDisabled()
    await library.getByRole('checkbox', { name: selectName(c, '1'), exact: true }).check()
    await library.getByRole('button', { name: c.nextPage, exact: true }).click()
    await library.getByRole('checkbox', { name: selectName(c, '3'), exact: true }).check()
    await library.getByRole('button', { name: c.previousPage, exact: true }).click()
    await expect(library.getByRole('checkbox', { name: selectName(c, '1'), exact: true })).toBeChecked()
    await expect(library.getByRole('checkbox', { name: selectName(c, '2'), exact: true })).not.toBeChecked()
    const dialog = await open(page, c)
    await expect(dialog.getByRole('textbox', { name: c.musicOrganizationTemplate, exact: true })).toHaveValue(
      'server-default/{{ title }}{{ fileExt }}',
    )
    await expect(dialog).toHaveCSS('color', await resolvedToken(page, '--text'))
    await dialog.getByRole('checkbox', { name: c.musicOrganizationCompanions, exact: true }).check()
    const review = await preview(dialog, c)
    expect((await calls(page, 'preview_music_organization'))[0].args).toEqual({
      file_ids: ['1', '3'],
      destination: '/Library',
      template: 'server-default/{{ title }}{{ fileExt }}',
      include_companions: true,
    })
    await expect(review.locator('[data-entry-id]')).toHaveCount(4)
    await expect(review.getByText('/Music/1.lrc', { exact: true })).toBeVisible()
    await expect(review.getByText('/Music/cover.jpg', { exact: true })).toBeVisible()
    await expect(review.getByText('/Music/2.flac', { exact: true })).toHaveCount(0)
    await review.evaluate((element) => element.scrollIntoView({ block: 'start' }))
    await dialog.screenshot({
      path: `test-results/ui/music-organization-review-${language}.png`,
      animations: 'disabled',
    })
    const firstEntry = review.locator('[data-entry-id="plan-1-audio-1"]')
    await firstEntry.getByText(c.musicOrganizationIdentityDetails, { exact: true }).click()
    await expect(firstEntry.getByText('Edition Album Artist', { exact: true })).toBeVisible()
    await expect(firstEntry.getByText('Album Artist', { exact: true })).toBeVisible()
    await expect(firstEntry.getByText('Track Artist feat. 合作艺人', { exact: true })).toBeVisible()
    await expect(firstEntry.getByText('recording-1', { exact: true })).toBeVisible()
    await expect(firstEntry.getByText('track-1', { exact: true })).toBeVisible()
    const execute = review.getByRole('button', { name: c.musicOrganizationExecute, exact: true })
    await expect(execute).toBeDisabled()
    expect(await calls(page, 'execute_music_organization')).toHaveLength(0)
    await review.getByRole('checkbox', { name: c.musicOrganizationConfirm, exact: true }).check()
    await expect(execute).toBeEnabled()
    await dialog.getByRole('textbox', { name: c.musicOrganizationDestination, exact: true }).fill('/OtherLibrary')
    await expect(execute).toBeDisabled()
    await expect(review.getByText(c.musicOrganizationDraftChanged, { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: c.musicOrganizationPreview, exact: true }).click()
    await expect(review).toHaveAttribute('data-plan-id', 'plan-2')
    await expect(review.getByRole('checkbox', { name: c.musicOrganizationConfirm, exact: true })).not.toBeChecked()
    await review.getByRole('checkbox', { name: c.musicOrganizationConfirm, exact: true }).check()
    await execute.click()
    expect((await calls(page, 'execute_music_organization'))[0].args).toEqual({ plan_id: 'plan-2', confirmed: true })
    await expect(review.getByRole('button', { name: c.musicOrganizationCancel, exact: true })).toBeVisible()
    await page.evaluate(() => window.musicOrganizationFixture.finish('plan-2', 'completed'))
    await review.getByRole('button', { name: c.musicOrganizationRefreshPlan, exact: true }).click()
    await expect(review.getByText(c.musicOrganizationState_completed, { exact: true }).first()).toBeVisible()
    await expect(review.getByText(c.musicOrganizationMethod_hardlink, { exact: true })).toHaveCount(1)
    await expect(review.getByText(c.musicOrganizationMethod_copy, { exact: true })).toHaveCount(3)
    await expect(review.getByRole('button', { name: c.musicOrganizationDiscard, exact: true })).toHaveCount(0)
    await page.keyboard.press('Escape')
    await expect(library.getByRole('button', { name: c.musicOrganizationOpen, exact: true })).toBeFocused()
    await page.reload()
    await enterLibrary(page, c)
    const reopened = await open(page, c, false)
    await expect(reopened.getByRole('region', { name: c.musicOrganizationHistory, exact: true })).toBeVisible()
    await reopened.screenshot({
      path: `test-results/ui/music-organization-history-${language}.png`,
      animations: 'disabled',
    })
    await reopened
      .getByRole('button', { name: c.musicOrganizationOpenPlan.replace('{id}', 'plan-2'), exact: true })
      .click()
    await expect(reopened.getByText('/OtherLibrary/夜曲/Disc 2/3.flac', { exact: true })).toBeVisible()
    expect(await calls(page, 'execute_music_organization')).toHaveLength(0)
    expect(errors).toEqual([])
  })

  test(`music organization keeps polled history current despite a delayed running snapshot in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.clock.install()
    await page.goto('/')
    const library = await enterLibrary(page, c)
    await library.getByRole('checkbox', { name: selectName(c, '1'), exact: true }).check()
    const dialog = await open(page, c)
    const review = await preview(dialog, c)
    const history = dialog.getByRole('region', { name: c.musicOrganizationHistory, exact: true })
    const row = history.getByRole('button', {
      name: c.musicOrganizationOpenPlan.replace('{id}', 'plan-1'),
      exact: true,
    })
    await expect(row).toContainText(c.musicOrganizationState_preview)
    await page.evaluate(() => {
      window.musicOrganizationFixture.hold['history:1'] = true
    })
    await review.getByRole('checkbox', { name: c.musicOrganizationConfirm, exact: true }).check()
    await review.getByRole('button', { name: c.musicOrganizationExecute, exact: true }).click()
    await page.waitForFunction(() => Boolean(window.musicOrganizationFixture.pending['history:1']))
    await expect(row).toContainText(c.musicOrganizationState_running)
    const historyRequests = (await calls(page, 'music_organization_plans')).length
    await page.evaluate(() => window.musicOrganizationFixture.finish('plan-1', 'completed'))
    await page.clock.fastForward(1600)
    await expect(review.getByText(c.musicOrganizationState_completed, { exact: true }).first()).toBeVisible()
    await expect(review.locator('[data-entry-id] .entry-heading')).toContainText([c.musicOrganizationOutcome_completed])
    await expect(row).toContainText(c.musicOrganizationState_completed)
    expect(await calls(page, 'music_organization_plans')).toHaveLength(historyRequests)

    // The older list response must stay superseded even after another plan is selected.
    await history
      .getByRole('button', { name: c.musicOrganizationOpenPlan.replace('{id}', 'history-plan'), exact: true })
      .click()
    await expect(review).toHaveAttribute('data-plan-id', 'history-plan')
    await expect(review.getByText(c.musicOrganizationState_review_required, { exact: true })).toBeVisible()
    await release(page, 'history:1')
    const reload = history.getByRole('button', { name: c.musicOrganizationReload, exact: true })
    await expect(reload).toBeEnabled()
    await expect(row).toContainText(c.musicOrganizationState_completed)
    await expect(row).not.toContainText(c.musicOrganizationState_running)
    await expect(review).toHaveAttribute('data-plan-id', 'history-plan')

    // A later explicit reload still accepts a fresh page without restarting polling.
    await reload.click()
    await expect(reload).toBeEnabled()
    await expect(row).toContainText(c.musicOrganizationState_completed)
    expect(await calls(page, 'execute_music_organization')).toHaveLength(1)
  })

  test(`music organization resumes saved entries and cancels without replay in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.clock.install()
    await page.goto('/')
    await enterLibrary(page, c)
    let dialog = await open(page, c, false)
    await dialog
      .getByRole('button', { name: c.musicOrganizationOpenPlan.replace('{id}', 'history-plan'), exact: true })
      .click()
    const review = dialog.getByRole('region', { name: c.musicOrganizationReview, exact: true })
    await expect(review.getByText(c.musicOrganizationResumeHint, { exact: true })).toBeVisible()
    await expect(review.getByText(c.musicOrganizationMethod_hardlink, { exact: true })).toBeVisible()
    await expect(review.getByText(c.musicOrganizationErrorPublish, { exact: true })).toBeVisible()
    const resume = review.getByRole('button', { name: c.musicOrganizationResume, exact: true })
    await expect(resume).toBeDisabled()
    await review.getByRole('checkbox', { name: c.musicOrganizationConfirm, exact: true }).check()
    await page.evaluate(() => {
      window.musicOrganizationFixture.fail.execute_music_organization = 'timeout'
    })
    await resume.click()
    await expect(dialog.getByRole('alert')).toContainText(c.errorTimeout)
    await page.evaluate(() => {
      delete window.musicOrganizationFixture.fail.execute_music_organization
    })
    await dialog.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    const attempts = await calls(page, 'execute_music_organization')
    expect(attempts).toHaveLength(2)
    expect(attempts[0].args).toEqual(attempts[1].args)
    await page.evaluate(() => {
      window.musicOrganizationFixture.fail.music_organization_plan = 'timeout'
    })
    await page.clock.fastForward(1600)
    await expect(dialog.getByRole('alert')).toContainText(c.musicOrganizationPollStopped)
    await expect(review.getByText(c.musicOrganizationMethod_hardlink, { exact: true })).toBeVisible()
    await page.evaluate(() => {
      delete window.musicOrganizationFixture.fail.music_organization_plan
    })
    await dialog.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await review.getByRole('button', { name: c.musicOrganizationCancel, exact: true }).click()
    await expect(review.getByText(c.musicOrganizationCancelling, { exact: true })).toBeVisible()
    await page.clock.fastForward(1600)
    await expect(resume).toBeVisible()
    await expect(resume).toBeDisabled()
    await page.reload()
    await enterLibrary(page, c)
    dialog = await open(page, c, false)
    await dialog
      .getByRole('button', { name: c.musicOrganizationOpenPlan.replace('{id}', 'history-plan'), exact: true })
      .click()
    await expect(review.getByRole('button', { name: c.musicOrganizationResume, exact: true })).toBeDisabled()
    expect(await calls(page, 'execute_music_organization')).toHaveLength(0)
    await review.getByRole('checkbox', { name: c.musicOrganizationDiscardConfirm, exact: true }).check()
    await review.getByRole('button', { name: c.musicOrganizationDiscard, exact: true }).click()
    expect((await calls(page, 'discard_music_organization'))[0].args).toMatchObject({
      plan_id: 'history-plan',
      confirmed: true,
    })
    await expect(dialog.getByText(c.musicOrganizationDiscarded, { exact: true })).toBeVisible()
  })

  test(`music organization blocks collisions and retains safe state on failures in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.goto('/')
    const library = await enterLibrary(page, c)
    await library.getByRole('checkbox', { name: selectName(c, '1'), exact: true }).check()
    const dialog = await open(page, c)
    await page.evaluate(() => {
      window.musicOrganizationFixture.fail.preview_music_organization = 'music_organization_overlap'
    })
    await dialog.getByRole('textbox', { name: c.musicOrganizationDestination, exact: true }).fill('/Music/Library')
    await dialog.getByRole('button', { name: c.musicOrganizationPreview, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.musicOrganizationOverlap)
    await page.evaluate(() => {
      delete window.musicOrganizationFixture.fail.preview_music_organization
    })
    await page.evaluate(() => {
      window.musicOrganizationFixture.collision = true
    })
    const review = await preview(dialog, c)
    await expect(review.getByText(c.musicOrganizationCollision, { exact: false })).toBeVisible()
    await expect(review.getByRole('checkbox', { name: c.musicOrganizationConfirm, exact: true })).toBeDisabled()
    expect(await calls(page, 'execute_music_organization')).toHaveLength(0)
    await page.evaluate(() => {
      window.musicOrganizationFixture.collision = false
    })
    await dialog.getByRole('button', { name: c.musicOrganizationPreview, exact: true }).click()
    await expect(review.getByRole('checkbox', { name: c.musicOrganizationConfirm, exact: true })).toBeEnabled()
    await review.getByRole('checkbox', { name: c.musicOrganizationConfirm, exact: true }).check()
    await page.evaluate(() => {
      window.musicOrganizationFixture.fail.preview_music_organization = 'music_organization_unbound'
    })
    await dialog.getByRole('button', { name: c.musicOrganizationPreview, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.musicOrganizationIdentity)
    await expect(review.getByRole('checkbox', { name: c.musicOrganizationConfirm, exact: true })).toBeDisabled()
    await expect(review.getByRole('button', { name: c.musicOrganizationExecute, exact: true })).toBeDisabled()
    await dialog.getByRole('textbox', { name: c.musicOrganizationDestination, exact: true }).fill('/Temporary')
    await dialog.getByRole('textbox', { name: c.musicOrganizationDestination, exact: true }).fill('/Library')
    await expect(review.getByRole('checkbox', { name: c.musicOrganizationConfirm, exact: true })).toBeDisabled()
    await page.evaluate(() => {
      delete window.musicOrganizationFixture.fail.preview_music_organization
    })
    await dialog.getByRole('button', { name: c.musicOrganizationPreview, exact: true }).click()
    await review.getByRole('checkbox', { name: c.musicOrganizationConfirm, exact: true }).check()
    await page.evaluate(() => {
      window.musicOrganizationFixture.fail.execute_music_organization = 'music_organization_changed'
    })
    await review.getByRole('button', { name: c.musicOrganizationExecute, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.musicOrganizationStale)
    await expect(review.getByRole('checkbox', { name: c.musicOrganizationConfirm, exact: true })).toBeDisabled()
    const history = dialog.getByRole('region', { name: c.musicOrganizationHistory, exact: true })
    await page.evaluate(() => {
      window.musicOrganizationFixture.fail.music_organization_plans = 'timeout'
    })
    await history.getByRole('button', { name: c.musicOrganizationReload, exact: true }).click()
    await expect(history.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(
      history.getByRole('button', { name: c.musicOrganizationOpenPlan.replace('{id}', 'history-plan'), exact: true }),
    ).toBeVisible()
    await page.setViewportSize({ width: 520, height: 850 })
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
  })

  test(`music organization ignores changed drafts, late plans and closed dialogs in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installFixture(page, language)
    await page.goto('/')
    const library = await enterLibrary(page, c)
    await library.getByRole('checkbox', { name: selectName(c, '1'), exact: true }).check()
    let dialog = await open(page, c)
    await expect(dialog.getByRole('textbox', { name: c.musicOrganizationTemplate, exact: true })).not.toHaveValue('')
    await page.evaluate(() => {
      window.musicOrganizationFixture.hold['preview:/Slow'] = true
    })
    await dialog.getByRole('textbox', { name: c.musicOrganizationDestination, exact: true }).fill('/Slow')
    await dialog.getByRole('button', { name: c.musicOrganizationPreview, exact: true }).click()
    await page.waitForFunction(() => Boolean(window.musicOrganizationFixture.pending['preview:/Slow']))
    await preview(dialog, c, '/NewLibrary')
    const review = dialog.getByRole('region', { name: c.musicOrganizationReview, exact: true })
    await expect(review).toHaveAttribute('data-plan-id', 'plan-2')
    await release(page, 'preview:/Slow')
    await expect(review).toHaveAttribute('data-plan-id', 'plan-2')
    await page.evaluate(() => {
      window.musicOrganizationFixture.hold['plan:history-plan'] = true
    })
    await dialog
      .getByRole('button', { name: c.musicOrganizationOpenPlan.replace('{id}', 'history-plan'), exact: true })
      .click()
    await page.waitForFunction(() => Boolean(window.musicOrganizationFixture.pending['plan:history-plan']))
    await dialog
      .getByRole('button', { name: c.musicOrganizationOpenPlan.replace('{id}', 'plan-2'), exact: true })
      .click()
    await release(page, 'plan:history-plan')
    await expect(review).toHaveAttribute('data-plan-id', 'plan-2')
    await page.evaluate(() => {
      window.musicOrganizationFixture.hold['plan:history-plan'] = true
    })
    await dialog
      .getByRole('button', { name: c.musicOrganizationOpenPlan.replace('{id}', 'history-plan'), exact: true })
      .click()
    await page.waitForFunction(() => Boolean(window.musicOrganizationFixture.pending['plan:history-plan']))
    await page.keyboard.press('Escape')
    dialog = await open(page, c, false)
    await release(page, 'plan:history-plan')
    await expect(dialog.getByRole('region', { name: c.musicOrganizationReview, exact: true })).toHaveCount(0)
    expect(await calls(page, 'execute_music_organization')).toHaveLength(0)
  })
}
