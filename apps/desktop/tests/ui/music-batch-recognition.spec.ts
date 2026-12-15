import { expect, type Locator, type Page, test } from '@playwright/test'
import type {
  Job,
  MusicAlbum,
  MusicBatchRecognitionCandidate,
  MusicBatchRecognitionRun,
  MusicFileBinding,
  MusicLibraryFile,
  MusicRelease,
} from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate, resolvedToken } from './navigate'

type Copy = Record<keyof typeof en, string>
type Call = { type: string; args?: Record<string, unknown> }
declare global {
  interface Window {
    musicBatchFixture: {
      calls: Call[]
      runs: MusicBatchRecognitionRun[]
      files: MusicLibraryFile[]
      fail: Record<string, string>
      hold: Record<string, boolean>
      pending: Record<string, () => void>
      settled: string[]
      finish: (id: string, status: MusicBatchRecognitionRun['status']) => void
      persist: () => void
    }
  }
}

async function install(page: Page, language: 'en' | 'zh-Hans') {
  await page.addInitScript((language) => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const date = '2026-10-26T04:00:00Z'
    const album: MusicAlbum = {
      id: 'group-night',
      title: '夜曲',
      artist_id: 'artist-night',
      artist_name: 'Album Artist',
      release_date: '2026-10-01',
      release_type: 'Album',
      track_count: 3,
      cover: null,
    }
    const edition = (id: string): MusicRelease => ({
      id,
      title: '夜曲 Edition',
      artist_name: 'Edition Artist',
      date: '2026-10-01',
      country: 'CN',
      status: 'Official',
      packaging: 'Jewel Case',
      formats: ['CD'],
      track_count: 3,
      cover: null,
    })
    const candidates: MusicBatchRecognitionCandidate[] = ['edition-cn', 'edition-tw'].map((id, index) => ({
      album,
      release: edition(id),
      score: 125.5 - index,
    }))
    const file = (position: number): MusicLibraryFile => ({
      id: `file-${position}`,
      path: `/Music/夜曲/${position}.flac`,
      size: 2048,
      signature: `file-${position}-signature`,
      checked_at: date,
      availability: 'present',
      evidence: {
        parser_version: 'audio-v1',
        status: 'read',
        tags: [
          { key: 'title', values: [`Track ${position}`], source: 'tag', tag_type: 'Vorbis' },
          { key: 'album', values: ['夜曲'], source: 'tag', tag_type: 'Vorbis' },
          { key: 'artists', values: ['Track Artist'], source: 'tag', tag_type: 'Vorbis' },
        ],
        identity: { recording_ids: [], release_track_ids: [], release_ids: [], release_group_ids: [] },
        track: { numbers: [position], totals: [3] },
        disc: { numbers: [1], totals: [1] },
        properties: {
          source: 'stream',
          container: 'flac',
          codec: 'flac',
          duration_ms: 180000,
          sample_rate: 44100,
          bit_depth: 16,
          bitrate_bps: 1000000,
          channels: 2,
          lossless: true,
          quality: 'lossless',
        },
        warnings: [],
        filename: { name: `${position}.flac`, directory: '/Music/夜曲', source: 'filename' },
      },
    })
    const files = [
      file(1),
      file(2),
      file(3),
      {
        ...file(4),
        id: 'cue',
        evidence: {
          ...file(4).evidence,
          status: 'unsupported' as const,
          properties: null,
          warnings: [{ code: 'cue_not_supported' as const, field: null }],
        },
      },
    ]
    const job = (id: string, status: MusicBatchRecognitionRun['status']): Job => ({
      id: `job-${id}`,
      kind: 'music_recognition',
      title: 'Music album identification',
      state:
        status === 'running'
          ? 'running'
          : status === 'cancelled' || status === 'interrupted'
            ? status
            : status === 'failed' || status === 'conflict'
              ? 'failed'
              : 'completed',
      detail: '',
      localized_detail: null,
      created_at: date,
      subscription_search: null,
    })
    const binding = (id: string): MusicFileBinding => {
      const position = Number(id.replace('file-', ''))
      return {
        id: `binding-${id}`,
        revision: `binding-${id}-revision`,
        file_id: id,
        source_signature: `${id}-signature`,
        selected_at: date,
        correction: false,
        previous_binding_id: null,
        diagnostics: [],
        candidate: {
          album,
          release: candidates[0].release,
          source: 'automatic',
          reason: 'album_alignment',
          track: {
            id: `track-${position}`,
            recording_id: `recording-${position}`,
            title: `Track ${position}`,
            number: String(position),
            disc_number: 1,
            position,
            artist_name: 'Track Artist',
            length_seconds: 180,
          },
        },
      }
    }
    const run = (id: string, status: MusicBatchRecognitionRun['status']): MusicBatchRecognitionRun => ({
      id,
      status,
      job: job(id, status),
      files: [files[0], files[2]].map((file) => ({
        file_id: file.id,
        path: file.path,
        status: status === 'running' ? 'pending' : 'unresolved',
        binding: null,
      })),
      candidates: status === 'ambiguous' ? candidates : [],
      selected: null,
      finished_at: status === 'running' ? null : date,
      error_code: status === 'conflict' ? 'music_batch_correction' : null,
    })
    const saved = sessionStorage.getItem('music-batch-runs')
    const fixture: Window['musicBatchFixture'] = {
      calls: [],
      files,
      runs: saved
        ? JSON.parse(saved)
        : [run('ambiguous', 'ambiguous'), run('interrupted', 'interrupted'), run('conflict', 'conflict')],
      fail: {},
      hold: {},
      pending: {},
      settled: [],
      persist: () => {},
      finish: () => {},
    }
    fixture.persist = () => sessionStorage.setItem('music-batch-runs', JSON.stringify(fixture.runs))
    fixture.finish = (id, status) => {
      const item = fixture.runs.find((item) => item.id === id)
      if (!item) throw new Error('Unknown batch run')
      item.status = status
      item.job = job(id, status)
      item.finished_at = status === 'running' ? null : date
      item.candidates = status === 'matched' ? [candidates[0]] : status === 'ambiguous' ? candidates : []
      item.selected = status === 'matched' ? candidates[0] : null
      item.files = item.files.map((file, index) => ({
        ...file,
        status:
          status === 'running'
            ? 'pending'
            : status === 'matched'
              ? index === 0
                ? 'identified'
                : 'reused'
              : 'unresolved',
        binding: status === 'matched' ? binding(file.file_id) : null,
      }))
      fixture.persist()
    }
    window.musicBatchFixture = fixture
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
          if (fixture.fail[request.type])
            throw { code: fixture.fail[request.type], message: 'Private fixture response' }
          const args = request.args ?? {}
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
            case 'downloader_connections':
              return { instances: [], default_id: null }
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'music_explore':
              return { artists: [], albums: [], page: 1, pages: 1 }
            case 'music_library':
              return {
                root: '/Music/夜曲',
                last_scan: null,
                scan: null,
                files: args.page === 1 ? files.slice(0, 2) : files.slice(2),
                page: args.page,
                pages: 2,
                total: 4,
              }
            case 'recognize_music_batch': {
              const value = run(`new-${fixture.runs.length}`, 'running')
              value.files = (args.file_ids as string[]).map((id) => {
                const source = files.find((file) => file.id === id)
                if (!source) throw new Error('Unexpected selected ID')
                return { file_id: source.id, path: source.path, status: 'pending', binding: null }
              })
              fixture.runs.unshift(value)
              fixture.persist()
              return reply('start', value)
            }
            case 'music_batch_recognitions':
              return reply(`history:${args.page}`, {
                items: fixture.runs.slice((Number(args.page) - 1) * 2, Number(args.page) * 2),
                page: args.page,
                pages: Math.ceil(fixture.runs.length / 2),
                total: fixture.runs.length,
              })
            case 'music_batch_recognition':
              return reply(
                `run:${args.id}`,
                fixture.runs.find((run) => run.id === args.id),
              )
            case 'cancel_job': {
              const item = fixture.runs.find((run) => run.job.id === args.id)
              if (!item) throw new Error('Unexpected cancellation ID')
              fixture.finish(item.id, 'cancelled')
              return null
            }
            case 'music_recognition':
              return reply(`manual:${args.file_id}`, {
                file: files.find((file) => file.id === args.file_id),
                binding: null,
                binding_stale: false,
                revision: 'review-v1',
              })
            case 'music_recognition_candidates':
              return {
                file_id: args.file_id,
                artists: [],
                albums: [],
                editions: [],
                proposals: [],
                page: 1,
                pages: 1,
                total: 0,
                truncated: false,
              }
            default:
              return []
          }
        },
      },
    })
  }, language)
}

async function library(page: Page, c: Copy) {
  await navigate(page, c.music)
  await page.getByRole('tab', { name: c.musicLocalLibrary, exact: true }).click()
  return page.getByRole('region', { name: c.musicLocalLibrary, exact: true })
}
async function selected(page: Page, c: Copy) {
  const panel = await library(page, c)
  await panel
    .getByRole('checkbox', { name: c.musicOrganizationSelect.replace('{name}', '1.flac'), exact: true })
    .check()
  await panel
    .getByRole('navigation', { name: c.musicLibraryPages, exact: true })
    .getByRole('button', { name: c.nextPage, exact: true })
    .click()
  await panel
    .getByRole('checkbox', { name: c.musicOrganizationSelect.replace('{name}', '3.flac'), exact: true })
    .check()
  await panel.getByRole('button', { name: c.musicBatchRecognition, exact: true }).click()
  return page.getByRole('dialog', { name: c.musicBatchRecognition, exact: true })
}
async function history(page: Page, c: Copy) {
  const panel = await library(page, c)
  await panel.getByRole('button', { name: c.musicBatchHistory, exact: true }).click()
  return page.getByRole('dialog', { name: c.musicBatchRecognition, exact: true })
}
async function openRun(dialog: Locator, c: Copy, id: string) {
  await dialog.getByRole('button', { name: c.musicBatchOpenRun.replace('{id}', id), exact: true }).click()
  const result = dialog.getByRole('region', { name: c.musicBatchRun, exact: true })
  await expect(result).toHaveAttribute('data-run-id', id)
  return result
}
async function calls(page: Page, type: string) {
  return page.evaluate((type) => window.musicBatchFixture.calls.filter((call) => call.type === type), type)
}
async function release(page: Page, key: string) {
  await page.evaluate((key) => {
    const f = window.musicBatchFixture
    delete f.hold[key]
    f.pending[key]()
    delete f.pending[key]
  }, key)
  await page.waitForFunction((key) => window.musicBatchFixture.settled.includes(key), key)
  await page.evaluate(
    () => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))),
  )
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`batch album recognition freezes cross-page files and observes atomic identity outcomes in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await install(page, language)
    await page.goto('/')
    const dialog = await selected(page, c)
    await expect(dialog).toHaveCSS('color', await resolvedToken(page, '--text'))
    expect(await calls(page, 'recognize_music_batch')).toHaveLength(0)
    await expect(dialog.getByRole('checkbox')).toHaveCount(0)
    await dialog.getByRole('button', { name: c.musicBatchStart, exact: true }).click()
    expect((await calls(page, 'recognize_music_batch'))[0].args).toEqual({ file_ids: ['file-1', 'file-3'] })
    const run = dialog.getByRole('region', { name: c.musicBatchRun, exact: true })
    await expect(run).toHaveAttribute('data-run-id', 'new-3')
    await expect(run.getByRole('heading', { name: c.musicBatchState_running, exact: true })).toBeVisible()
    await page.evaluate(() => window.musicBatchFixture.finish('new-3', 'matched'))
    await expect(run.getByRole('heading', { name: c.musicBatchState_matched, exact: true })).toBeVisible()
    await expect(run.locator('[data-file-id="file-1"]')).toContainText(c.musicBatchFile_identified)
    const first = run.locator('[data-file-id="file-1"]')
    await first.locator('summary').click()
    await expect(first).toContainText(c.musicRecognitionSource_automatic)
    await expect(first).toContainText(c.musicRecognitionReason_album_alignment)
    await expect(first).toContainText('track-1')
    await expect(first).toContainText('recording-1')
    await expect(run.locator('[data-file-id="file-3"]')).toContainText(c.musicBatchFile_reused)
    await expect(run.getByRole('region', { name: c.musicBatchSelectedEdition, exact: true })).toContainText(
      'edition-cn',
    )
    await expect(run.getByText(c.musicBatchScore.replace('{score}', '125.5'), { exact: true })).toHaveCount(2)
    expect(await calls(page, 'confirm_music_recognition')).toHaveLength(0)
    expect(await calls(page, 'execute_music_tagging')).toHaveLength(0)
    expect(await calls(page, 'execute_music_organization')).toHaveLength(0)
    await page.setViewportSize({ width: 520, height: 850 })
    expect(await dialog.evaluate((element) => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true)
    await page.screenshot({ path: `test-results/ui/music-batch-recognition-${language}.png`, animations: 'disabled' })
    expect(errors).toEqual([])
  })

  test(`ambiguous album history retains candidates and opens cross-page manual review in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    const dialog = await history(page, c)
    const result = await openRun(dialog, c, 'ambiguous')
    await expect(result.locator('[data-release-id]')).toHaveCount(2)
    await expect(result.getByRole('heading', { name: c.musicBatchState_ambiguous, exact: true })).toBeVisible()
    await expect(result.locator('[data-file-id="file-3"]')).toContainText(c.musicBatchFile_unresolved)
    await page.evaluate(() => {
      window.musicBatchFixture.fail.music_recognition = 'music_batch_changed'
    })
    const file = result.locator('[data-file-id="file-3"]')
    await file
      .getByRole('button', { name: c.musicBatchReviewFile.replace('{path}', '/Music/夜曲/3.flac'), exact: true })
      .click()
    await expect(file.getByRole('alert')).toContainText(c.musicBatchErrorChanged)
    await page.evaluate(() => {
      delete window.musicBatchFixture.fail.music_recognition
    })
    await file.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(dialog).toHaveCount(0)
    const manual = page.getByRole('dialog', { name: c.musicRecognition, exact: true })
    await expect(manual.getByText('/Music/夜曲/3.flac', { exact: true })).toBeVisible()
    expect(await calls(page, 'recognize_music_batch')).toHaveLength(0)
    expect(await calls(page, 'confirm_music_recognition')).toHaveLength(0)
  })

  test(`batch cancellation retains read errors and retries with a new run in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    const dialog = await selected(page, c)
    await dialog.getByRole('button', { name: c.musicBatchStart, exact: true }).click()
    const result = dialog.getByRole('region', { name: c.musicBatchRun, exact: true })
    await expect(result).toHaveAttribute('data-run-id', 'new-3')
    await page.evaluate(() => {
      window.musicBatchFixture.fail.music_batch_recognition = 'timeout'
    })
    await result.getByRole('button', { name: c.musicBatchReload, exact: true }).click()
    await expect(dialog.getByRole('alert').filter({ hasText: c.musicBatchPollStopped })).toBeVisible()
    await expect(result).toHaveAttribute('data-run-id', 'new-3')
    await page.evaluate(() => {
      delete window.musicBatchFixture.fail.music_batch_recognition
      window.musicBatchFixture.fail.cancel_job = 'timeout'
    })
    await result.getByRole('button', { name: c.musicBatchCancel, exact: true }).click()
    await expect(result.getByRole('alert')).toContainText(c.errorTimeout)
    await page.evaluate(() => {
      delete window.musicBatchFixture.fail.cancel_job
    })
    await result.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(result.getByRole('heading', { name: c.musicBatchState_cancelled, exact: true })).toBeVisible()
    expect((await calls(page, 'cancel_job')).map((call) => call.args?.id)).toEqual(['job-new-3', 'job-new-3'])
    await result.getByRole('button', { name: c.musicBatchRetry, exact: true }).click()
    await expect(result).toHaveAttribute('data-run-id', 'new-4')
    expect((await calls(page, 'recognize_music_batch'))[1].args).toEqual({ file_ids: ['file-1', 'file-3'] })
    await page.keyboard.press('Escape')
    expect(await calls(page, 'confirm_music_recognition')).toHaveLength(0)
  })

  test(`saved batch history survives errors, pagination and restart without automatic retries in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    let dialog = await history(page, c)
    let result = await openRun(dialog, c, 'interrupted')
    await expect(result.getByRole('heading', { name: c.musicBatchState_interrupted, exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.musicBatchFixture.persist()
    })
    await page.reload()
    dialog = await history(page, c)
    result = await openRun(dialog, c, 'interrupted')
    await expect(result.getByRole('heading', { name: c.musicBatchState_interrupted, exact: true })).toBeVisible()
    expect(await calls(page, 'recognize_music_batch')).toHaveLength(0)
    await page.evaluate(() => {
      window.musicBatchFixture.fail.music_batch_recognitions = 'timeout'
    })
    const historyRegion = dialog.getByRole('region', { name: c.musicBatchHistory, exact: true })
    await historyRegion.getByRole('button', { name: c.musicBatchRefresh, exact: true }).click()
    await expect(historyRegion.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(historyRegion.locator('[data-history-id="interrupted"]')).toBeVisible()
    await page.evaluate(() => {
      delete window.musicBatchFixture.fail.music_batch_recognitions
    })
    await historyRegion.getByRole('alert').getByRole('button', { name: c.browseRetry, exact: true }).click()
    await historyRegion.getByRole('navigation').getByRole('button', { name: c.nextPage, exact: true }).click()
    result = await openRun(dialog, c, 'conflict')
    await expect(result).toContainText(c.musicBatchErrorCorrection)
    await expect(result.locator('[data-file-id] details')).toHaveCount(0)
    expect(await calls(page, 'recognize_music_batch')).toHaveLength(0)
  })

  test(`late batch detail and closed manual replies never replace the active selection in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    const dialog = await history(page, c)
    await page.evaluate(() => {
      window.musicBatchFixture.hold['run:ambiguous'] = true
    })
    await dialog.getByRole('button', { name: c.musicBatchOpenRun.replace('{id}', 'ambiguous'), exact: true }).click()
    await page.waitForFunction(() => !!window.musicBatchFixture.pending['run:ambiguous'])
    const result = await openRun(dialog, c, 'interrupted')
    await release(page, 'run:ambiguous')
    await expect(result).toHaveAttribute('data-run-id', 'interrupted')
    const saved = dialog.getByRole('region', { name: c.musicBatchHistory, exact: true })
    await page.evaluate(() => {
      window.musicBatchFixture.hold['history:1'] = true
    })
    await saved.getByRole('button', { name: c.musicBatchRefresh, exact: true }).click()
    await page.waitForFunction(() => !!window.musicBatchFixture.pending['history:1'])
    await page.evaluate(() => window.musicBatchFixture.finish('interrupted', 'matched'))
    await result.getByRole('button', { name: c.musicBatchReload, exact: true }).click()
    await expect(result.getByRole('heading', { name: c.musicBatchState_matched, exact: true })).toBeVisible()
    await release(page, 'history:1')
    await expect(saved.locator('[data-history-id="interrupted"]')).toContainText(c.musicBatchState_matched)
    await page.evaluate(() => {
      window.musicBatchFixture.hold['manual:file-1'] = true
    })
    await result.locator('[data-file-id="file-1"]').getByRole('button').click()
    await page.waitForFunction(() => !!window.musicBatchFixture.pending['manual:file-1'])
    await page.keyboard.press('Escape')
    await release(page, 'manual:file-1')
    await expect(page.getByRole('dialog', { name: c.musicRecognition, exact: true })).toHaveCount(0)
    expect(await calls(page, 'recognize_music_batch')).toHaveLength(0)
  })

  test(`batch selection and provider failures stay actionable without per-file confirmation in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await install(page, language)
    await page.goto('/')
    const panel = await library(page, c)
    const action = panel.getByRole('button', { name: c.musicBatchRecognition, exact: true })
    await expect(action).toBeDisabled()
    await panel
      .getByRole('checkbox', { name: c.musicOrganizationSelect.replace('{name}', '1.flac'), exact: true })
      .check()
    await action.click()
    const dialog = page.getByRole('dialog', { name: c.musicBatchRecognition, exact: true })
    const start = dialog.getByRole('button', { name: c.musicBatchStart, exact: true })
    for (const [code, text] of [
      ['music_batch_scope', c.musicBatchErrorScope],
      ['music_recognition_budget', c.musicRecognitionBudget],
    ] as const) {
      await page.evaluate((code) => {
        window.musicBatchFixture.fail.recognize_music_batch = code
      }, code)
      await start.click()
      await expect(dialog.getByRole('alert')).toContainText(text)
      await expect(dialog.getByText('Private fixture response', { exact: true })).toHaveCount(0)
      await expect(start).toBeEnabled()
    }
    expect((await calls(page, 'recognize_music_batch')).map((call) => call.args)).toEqual([
      { file_ids: ['file-1'] },
      { file_ids: ['file-1'] },
    ])
    await expect(dialog.getByRole('checkbox')).toHaveCount(0)
    expect(await calls(page, 'confirm_music_recognition')).toHaveLength(0)
  })
}
