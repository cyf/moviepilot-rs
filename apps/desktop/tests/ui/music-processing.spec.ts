import { writeFile } from 'node:fs/promises'
import { expect, type Page, test } from '@playwright/test'
import type {
  MusicProcessingPolicy,
  MusicProcessingSettings,
  MusicProcessingTask,
} from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate, resolvedToken } from './navigate'

type Call = { type: string; args?: Record<string, unknown> }
const consoleMessages = new WeakMap<Page, string[]>()
test.beforeEach(({ page }) => {
  const messages: string[] = []
  consoleMessages.set(page, messages)
  page.on('console', (message) => {
    messages.push(message.text())
  })
  page.on('pageerror', (error) => {
    messages.push(error.message)
  })
})
declare global {
  interface Window {
    musicProcessingFixture: {
      calls: Call[]
      settings: MusicProcessingSettings
      tasks: MusicProcessingTask[]
      fail: Record<string, string>
      hold: Record<string, boolean>
      pending: Record<string, (() => void)[]>
      saveCount: number
    }
  }
}

async function install(page: Page, language: 'en' | 'zh-Hans', mode: 'disabled' | 'history' | 'running' = 'disabled') {
  await page.addInitScript(
    ({ language, mode }) => {
      const defaultTemplate =
        '{{ album_artist }}/{{ album }}{% if year %} ({{ year }}){% endif %}/{% if total_discs > 1 %}Disc {{ disc_number }}/{% endif %}{{ track }} - {{ title }}{{ fileExt }}'
      const policy: MusicProcessingPolicy = {
        enabled: mode !== 'disabled',
        source_roots: mode === 'disabled' ? [] : ['/Downloads/音乐'],
        destination_root: mode === 'disabled' ? '' : '/Library/音乐',
        template: defaultTemplate,
        include_companions: true,
        tag_policy: 'skip',
        refresh_media_servers: true,
      }
      const now = '2026-10-26T06:00:00Z'
      const task = (id: string, state: MusicProcessingTask['state']): MusicProcessingTask => ({
        task_id: id,
        revision: `${id}-r1`,
        title: `${id} · 夜曲`,
        target_id: 'reviewed-edition-target',
        state,
        phase: state === 'completed' ? 'complete' : state === 'running' ? 'tags' : 'recognition',
        policy: structuredClone(policy),
        policy_revision: 'policy-r1',
        source: {
          task_id: id,
          target_id: 'reviewed-edition-target',
          path: '/Downloads/音乐/Artist - Album/01 - Track 夜曲.flac',
          is_directory: false,
          scan_root: '/Downloads/音乐/Artist - Album',
        },
        scan_job_id: 'scan-job-one',
        recognition_run_id: 'recognition-run-one',
        organization_plan_id: state === 'review' ? null : 'organization-plan-one',
        tagging_plan_ids: state === 'review' ? [] : ['tagging-plan-one'],
        destination_ids: state === 'review' ? [] : ['destination-record-one'],
        job_id: state === 'running' ? 'processing-parent-job' : null,
        error_code: state === 'review' ? 'music_processing_identity' : null,
        created_at: now,
        updated_at: now,
      })
      const persisted = sessionStorage.getItem('music-processing-test')
      const initial = persisted ? JSON.parse(persisted) : null
      const fixture: Window['musicProcessingFixture'] = {
        calls: [],
        settings: initial?.settings ?? { revision: 'policy-r1', policy, updated_at: null },
        tasks:
          initial?.tasks ??
          (mode === 'history'
            ? [task('review-one', 'review'), task('completed-one', 'completed')]
            : mode === 'running'
              ? [task('running-one', 'running')]
              : []),
        fail: {},
        hold: {},
        pending: {},
        saveCount: initial?.saveCount ?? 0,
      }
      window.musicProcessingFixture = fixture
      const persist = () =>
        sessionStorage.setItem(
          'music-processing-test',
          JSON.stringify({ settings: fixture.settings, tasks: fixture.tasks, saveCount: fixture.saveCount }),
        )
      Object.defineProperty(window, 'isTauri', { value: true })
      Object.defineProperty(window, '__TAURI_INTERNALS__', {
        value: {
          transformCallback: () => 1,
          invoke: async (command: string, payload?: { command: Call }) => {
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
            if (!payload) throw new Error(`Expected a command payload for ${command}`)
            const call = payload.command
            fixture.calls.push(structuredClone(call))
            const args = call.args ?? {}
            const specific = `${call.type}:${args.task_id ?? args.page ?? ''}`
            const key = fixture.hold[specific] ? specific : call.type
            const read = () => {
              if (call.type === 'music_processing_policy') return structuredClone(fixture.settings)
              if (call.type === 'music_processing_task')
                return structuredClone(fixture.tasks.find((item) => item.task_id === args.task_id))
              if (call.type === 'music_processing_tasks') {
                const page = Number(args.page)
                return {
                  items: structuredClone(fixture.tasks.slice((page - 1) * 2, page * 2)),
                  page,
                  pages: Math.max(1, Math.ceil(fixture.tasks.length / 2)),
                  total: fixture.tasks.length,
                }
              }
              return null
            }
            const snapshot = read()
            if (fixture.hold[key])
              await new Promise<void>((resolve) => {
                fixture.pending[key] ??= []
                fixture.pending[key].push(resolve)
              })
            const code = fixture.fail[specific] ?? fixture.fail[call.type]
            if (code) throw { code, message: 'Provider detail', retryable: false }
            switch (call.type) {
              case 'get_settings':
                return {
                  language,
                  theme: language === 'en' ? 'light' : 'dark',
                  hue: 250,
                  tmdb_url: 'https://api.themoviedb.org/3',
                  prowlarr_url: '',
                  qbittorrent_url: '',
                  qbittorrent_username: '',
                  library_path: '',
                  path_mappings: [],
                  media_server_url: '',
                  media_server_kind: 'jellyfin',
                }
              case 'dashboard':
                return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
              case 'secret_status':
                return {}
              case 'downloader_connections':
                return { instances: [], default_id: null }
              case 'download_history':
                return { tasks: [], monitor: null }
              case 'torrent_settings_history':
              case 'download_removals':
                return { items: [], page: Number(args.page), total: 0 }
              case 'music_processing_policy':
              case 'music_processing_tasks':
                return snapshot
              case 'music_processing_task':
                if (!snapshot) throw { code: 'music_processing_not_found', message: 'Missing task', retryable: false }
                return snapshot
              case 'save_music_processing_policy':
                if (args.expected_revision !== fixture.settings.revision)
                  throw { code: 'music_processing_revision', message: 'Policy changed', retryable: false }
                fixture.settings = {
                  revision: `policy-r${++fixture.saveCount + 1}`,
                  policy: structuredClone(args.policy as MusicProcessingPolicy),
                  updated_at: now,
                }
                persist()
                return structuredClone(fixture.settings)
              case 'retry_music_processing': {
                const selected = fixture.tasks.find((item) => item.task_id === args.task_id)
                if (!selected) throw { code: 'music_processing_not_found', message: 'Missing task', retryable: false }
                if (args.expected_revision !== selected.revision)
                  throw { code: 'music_processing_changed', message: 'Attempt changed', retryable: false }
                selected.revision = `${selected.revision}-retry`
                selected.state = 'queued'
                selected.error_code = null
                if (args.rebuild) {
                  selected.policy = structuredClone(fixture.settings.policy)
                  selected.policy_revision = fixture.settings.revision
                  selected.phase = 'scan'
                  selected.scan_job_id = null
                  selected.recognition_run_id = null
                  selected.organization_plan_id = null
                }
                persist()
                return structuredClone(selected)
              }
              case 'skip_music_processing': {
                const selected = fixture.tasks.find((item) => item.task_id === args.task_id)
                if (!selected) throw { code: 'music_processing_not_found', message: 'Missing task', retryable: false }
                if (args.expected_revision !== selected.revision)
                  throw { code: 'music_processing_changed', message: 'Attempt changed', retryable: false }
                selected.state = 'skipped'
                selected.revision += '-skip'
                persist()
                return null
              }
              case 'cancel_job': {
                const selected = fixture.tasks.find((item) => item.job_id === args.id)
                if (selected) {
                  selected.state = 'review'
                  selected.revision += '-cancel'
                  selected.error_code = 'cancelled'
                }
                persist()
                return null
              }
              case 'run_music_processing':
                return null
              default:
                return []
            }
          },
        },
      })
    },
    { language, mode },
  )
}

async function release(page: Page, key: string) {
  await page.waitForFunction((key) => (window.musicProcessingFixture.pending[key]?.length ?? 0) > 0, key)
  await page.evaluate((key) => {
    window.musicProcessingFixture.hold[key] = false
    const resolve = window.musicProcessingFixture.pending[key]?.shift()
    if (!resolve) throw new Error(`Expected a pending music-processing request for ${key}`)
    resolve()
  }, key)
}
async function calls(page: Page, type: string) {
  return page.evaluate((type) => window.musicProcessingFixture.calls.filter((call) => call.type === type), type)
}

test.afterEach(async ({ page }, info) => {
  if (info.status === info.expectedStatus) return
  await writeFile(info.outputPath('browser-console.json'), JSON.stringify(consoleMessages.get(page), null, 2))
  const state = JSON.stringify(await page.evaluate(() => window.musicProcessingFixture), null, 2)
  await writeFile(info.outputPath('music-processing-state.json'), state)
  await info.attach('music-processing-state', {
    body: state,
    contentType: 'application/json',
  })
})

for (const language of ['en', 'zh-Hans'] as const) {
  const c = language === 'en' ? en : zhHans
  test(`music policy is disabled by default and enabling saves an explicit independent policy in ${language}`, async ({
    page,
  }) => {
    const warnings: string[] = []
    page.on('pageerror', (error) => warnings.push(error.message))
    page.on('console', (message) => {
      if (/intlify|compilation/i.test(message.text())) warnings.push(message.text())
    })
    await install(page, language)
    await page.goto('/')
    await navigate(page, c.downloads)
    const history = page.locator('.music-processing-panel')
    await expect(history.getByRole('button', { name: c.musicProcessingRun, exact: true })).toBeDisabled()
    await history.getByRole('button', { name: c.musicProcessingSettings, exact: true }).click()
    const settings = page.locator('.music-processing-settings')
    await expect(settings).toBeVisible()
    await expect(settings.locator('xpath=ancestor::*[@tabindex="-1"][1]')).toBeFocused()
    await expect(settings.locator('h2')).toBeInViewport()
    const save = settings.getByRole('button', { name: c.musicProcessingSave, exact: true })
    await expect(settings.getByRole('checkbox', { name: c.musicProcessingEnabled, exact: true })).not.toBeChecked()
    await expect(save).toBeDisabled()
    await settings.getByRole('checkbox', { name: c.musicProcessingEnabled, exact: true }).check()
    await settings
      .getByRole('textbox', { name: c.musicProcessingRoots, exact: true })
      .fill('/Downloads/Music\n/Downloads/音乐\n/Downloads/Music')
    await settings.getByRole('textbox', { name: c.musicProcessingDestination, exact: true }).fill('/Library/音乐')
    const template = '{{ album_artist }}/{{ album }}/{{ track }} - {{ title }}{{ fileExt }}'
    await settings.getByRole('textbox', { name: c.musicProcessingTemplate, exact: true }).fill(template)
    await settings
      .getByRole('combobox', { name: c.musicProcessingTagPolicy, exact: false })
      .selectOption('missing_only')
    await settings.getByRole('checkbox', { name: c.musicProcessingCompanions, exact: true }).uncheck()
    await settings.getByRole('checkbox', { name: c.musicProcessingRefreshServers, exact: true }).uncheck()
    await expect(save).toBeDisabled()
    await settings.getByRole('checkbox', { name: c.musicProcessingApproveEnable, exact: true }).check()
    await expect(save).toBeEnabled()
    await save.click()
    await expect(settings.getByRole('status')).toHaveText(c.musicProcessingSaved)
    const submitted = (await calls(page, 'save_music_processing_policy'))[0]
    if (!submitted) throw new Error('Expected a submitted music-processing policy')
    expect(submitted.args).toEqual({
      expected_revision: 'policy-r1',
      policy: {
        enabled: true,
        source_roots: ['/Downloads/Music', '/Downloads/音乐'],
        destination_root: '/Library/音乐',
        template,
        include_companions: false,
        tag_policy: 'missing_only',
        refresh_media_servers: false,
      },
    })
    expect(await calls(page, 'save_settings')).toHaveLength(0)
    await expect(settings.locator('.music-processing-revision')).toContainText('policy-r2')
    await expect(settings).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)')
    await expect(page.locator('html')).toHaveCSS('background-color', await resolvedToken(page, '--bg'))
    await page.reload()
    await navigate(page, c.settingsAutomation)
    await expect(settings.getByRole('checkbox', { name: c.musicProcessingEnabled, exact: true })).toBeChecked()
    await expect(settings.getByRole('textbox', { name: c.musicProcessingTemplate, exact: true })).toHaveValue(template)
    expect(warnings).toEqual([])
  })

  test(`music review exposes frozen paths and requires explicit resume and skip decisions in ${language}`, async ({
    page,
  }) => {
    await install(page, language, 'history')
    await page.goto('/')
    await navigate(page, c.downloads)
    const history = page.locator('.music-processing-panel')
    const review = history.locator('.music-processing-row').filter({ hasText: 'review-one' })
    await review.getByRole('button', { name: c.musicProcessingInspect, exact: true }).click()
    const dialog = page.getByRole('dialog', { name: c.musicProcessingDetail, exact: true })
    await expect(dialog).toContainText('/Downloads/音乐/Artist - Album/01 - Track 夜曲.flac')
    await expect(dialog).toContainText('/Library/音乐')
    await expect(dialog).toContainText('scan-job-one')
    await expect(dialog).toContainText('recognition-run-one')
    await expect(dialog).toContainText(c.musicProcessingIdentity)
    const resume = dialog.getByRole('button', { name: c.musicProcessingResume, exact: true })
    await expect(resume).toBeDisabled()
    await expect(dialog.getByRole('button', { name: c.musicProcessingSkip, exact: true })).toBeDisabled()
    await dialog.getByRole('checkbox', { name: c.musicProcessingApproveRetry, exact: true }).check()
    await page.evaluate(() => {
      window.musicProcessingFixture.hold.retry_music_processing = true
    })
    await resume.click()
    await expect(resume).toBeDisabled()
    await expect(dialog.getByRole('button', { name: c.musicProcessingReloadTask, exact: true })).toBeDisabled()
    await release(page, 'retry_music_processing')
    await expect(dialog).toContainText(c.musicProcessingState_queued)
    expect((await calls(page, 'retry_music_processing'))[0]?.args).toEqual({
      task_id: 'review-one',
      expected_revision: 'review-one-r1',
      confirmed: true,
      rebuild: false,
    })
    await dialog.getByRole('checkbox', { name: c.musicProcessingApproveSkip, exact: true }).check()
    await dialog.getByRole('button', { name: c.musicProcessingSkip, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    await expect(review).toContainText(c.musicProcessingState_skipped)
    expect((await calls(page, 'skip_music_processing'))[0]?.args).toEqual({
      task_id: 'review-one',
      expected_revision: 'review-one-r1-retry',
    })
  })

  test(`music history and review fit a 360px ${language} window without localization errors`, async ({ page }) => {
    const warnings: string[] = []
    page.on('pageerror', (error) => warnings.push(error.message))
    page.on('console', (message) => {
      if (/intlify|compilation/i.test(message.text())) warnings.push(message.text())
    })
    await install(page, language, 'history')
    await page.goto('/')
    await navigate(page, c.downloads)
    await page.setViewportSize({ width: 360, height: 640 })
    const history = page.locator('.music-processing-panel')
    await history
      .locator('.music-processing-row')
      .filter({ hasText: 'completed-one' })
      .getByRole('button', { name: c.musicProcessingInspect, exact: true })
      .click()
    const dialog = page.getByRole('dialog', { name: c.musicProcessingDetail, exact: true })
    await expect(dialog).toContainText('organization-plan-one')
    await expect(dialog).toContainText('tagging-plan-one')
    await expect(dialog).toContainText('destination-record-one')
    expect(await dialog.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
    const bounds = await dialog.boundingBox()
    if (!bounds) throw new Error('Expected the music-processing dialog to be visible')
    expect(bounds.x).toBeGreaterThanOrEqual(0)
    expect(bounds.x + bounds.width).toBeLessThanOrEqual(360)
    await page.screenshot({
      path: test.info().outputPath(`music-processing-review-${language}.png`),
      animations: 'disabled',
    })
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(360)
    await page.setViewportSize({ width: 1440, height: 1000 })
    await navigate(page, c.settingsAutomation)
    await page.setViewportSize({ width: 360, height: 640 })
    const settings = page.locator('.music-processing-settings')
    await settings.scrollIntoViewIfNeeded()
    expect(await settings.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true)
    const settingsBounds = await settings.boundingBox()
    if (!settingsBounds) throw new Error('Expected music-processing settings to be visible')
    expect(settingsBounds.x).toBeGreaterThanOrEqual(0)
    expect(settingsBounds.x + settingsBounds.width).toBeLessThanOrEqual(360)
    await page.screenshot({
      path: test.info().outputPath(`music-processing-settings-${language}.png`),
      animations: 'disabled',
    })
    expect(warnings).toEqual([])
  })
}

test('pending music policy saves retain newer edits and preserve the submitted revision snapshot', async ({ page }) => {
  await install(page, 'en', 'history')
  await page.goto('/')
  await navigate(page, en.settingsAutomation)
  const settings = page.locator('.music-processing-settings')
  const destination = settings.getByRole('textbox', { name: en.musicProcessingDestination, exact: true })
  await destination.fill('/Library/Submitted')
  await page.evaluate(() => {
    window.musicProcessingFixture.hold.save_music_processing_policy = true
  })
  const save = settings.getByRole('button', { name: en.musicProcessingSave, exact: true })
  await save.click()
  await expect(save).toBeDisabled()
  await destination.fill('/Library/Newer draft')
  await release(page, 'save_music_processing_policy')
  await expect(settings.getByRole('status')).toHaveText(en.musicProcessingNewerDraft)
  await expect(destination).toHaveValue('/Library/Newer draft')
  expect((await calls(page, 'save_music_processing_policy'))[0]?.args).toMatchObject({
    expected_revision: 'policy-r1',
    policy: { destination_root: '/Library/Submitted' },
  })
  await save.click()
  await expect(settings.getByRole('status')).toHaveText(en.musicProcessingSaved)
  expect((await calls(page, 'save_music_processing_policy'))[1]?.args).toMatchObject({
    expected_revision: 'policy-r2',
    policy: { destination_root: '/Library/Newer draft' },
  })
})

test('conflicting music policy revisions require reload and do not replace a newer pending draft', async ({ page }) => {
  await install(page, 'en', 'history')
  await page.goto('/')
  await navigate(page, en.settingsAutomation)
  const settings = page.locator('.music-processing-settings')
  const destination = settings.getByRole('textbox', { name: en.musicProcessingDestination, exact: true })
  await destination.fill('/Library/Draft')
  await page.evaluate(() => {
    window.musicProcessingFixture.settings.revision = 'policy-external'
    window.musicProcessingFixture.settings.policy.destination_root = '/Library/External'
  })
  const save = settings.getByRole('button', { name: en.musicProcessingSave, exact: true })
  await save.click()
  await expect(settings.getByRole('alert')).toHaveText(en.musicProcessingPolicyChanged)
  await expect(save).toBeDisabled()
  await page.evaluate(() => {
    window.musicProcessingFixture.hold.music_processing_policy = true
  })
  await settings.getByRole('button', { name: en.musicProcessingReloadPolicy, exact: true }).click()
  await destination.fill('/Library/Edited while loading')
  await release(page, 'music_processing_policy')
  await expect(destination).toHaveValue('/Library/Edited while loading')
  await expect(save).toBeDisabled()
  await settings.getByRole('button', { name: en.musicProcessingReloadPolicy, exact: true }).click()
  await expect(destination).toHaveValue('/Library/External')
  await destination.fill('/Library/Final')
  await expect(save).toBeEnabled()
})

test('changed processing attempts block stale retries until reload and rebuilding uses current saved policy', async ({
  page,
}) => {
  await install(page, 'en', 'history')
  await page.goto('/')
  await navigate(page, en.downloads)
  const history = page.locator('.music-processing-panel')
  await history
    .locator('.music-processing-row')
    .first()
    .getByRole('button', { name: en.musicProcessingInspect, exact: true })
    .click()
  const dialog = page.getByRole('dialog', { name: en.musicProcessingDetail, exact: true })
  const approval = dialog.getByRole('checkbox', { name: en.musicProcessingApproveRetry, exact: true })
  await approval.check()
  await page.evaluate(() => {
    const task = window.musicProcessingFixture.tasks[0]
    if (!task) throw new Error('Expected a music-processing task')
    task.revision = 'external-revision'
  })
  const resume = dialog.getByRole('button', { name: en.musicProcessingResume, exact: true })
  await resume.click()
  await expect(dialog.getByRole('alert')).toHaveText(en.musicProcessingStale)
  await expect(resume).toBeDisabled()
  await dialog.getByRole('button', { name: en.musicProcessingReloadTask, exact: true }).click()
  await expect(approval).not.toBeChecked()
  await dialog.getByRole('button', { name: en.close, exact: true }).click()
  await page.evaluate(() => {
    window.musicProcessingFixture.settings.revision = 'current-policy'
    window.musicProcessingFixture.settings.policy.destination_root = '/Library/Current'
  })
  await history.getByRole('button', { name: en.musicProcessingReload, exact: true }).click()
  await history
    .locator('.music-processing-row')
    .first()
    .getByRole('button', { name: en.musicProcessingInspect, exact: true })
    .click()
  await expect(dialog).toContainText(en.musicProcessingCurrent)
  await expect(dialog).toContainText('/Library/Current')
  await expect(dialog).toContainText('/Library/音乐')
  await approval.check()
  await expect(resume).toBeDisabled()
  await dialog.getByRole('button', { name: en.musicProcessingRebuild, exact: true }).click()
  await expect(dialog).toContainText(en.musicProcessingState_queued)
  expect((await calls(page, 'retry_music_processing'))[1]?.args).toEqual({
    task_id: 'review-one',
    expected_revision: 'external-revision',
    confirmed: true,
    rebuild: true,
  })
})

test('music processing cancels its parent job and late detail reads cannot reopen a closed review', async ({
  page,
}) => {
  await install(page, 'en', 'running')
  await page.goto('/')
  await navigate(page, en.downloads)
  const history = page.locator('.music-processing-panel')
  await history.getByRole('button', { name: en.musicProcessingInspect, exact: true }).click()
  const dialog = page.getByRole('dialog', { name: en.musicProcessingDetail, exact: true })
  await expect(dialog).toContainText('processing-parent-job')
  await dialog.getByRole('button', { name: en.cancelJob, exact: true }).click()
  await expect(dialog).toContainText(en.musicProcessingState_review)
  expect((await calls(page, 'cancel_job'))[0]?.args).toEqual({ id: 'processing-parent-job' })
  await page.evaluate(() => {
    window.musicProcessingFixture.hold.music_processing_task = true
  })
  await dialog.getByRole('button', { name: en.musicProcessingReloadTask, exact: true }).click()
  await dialog.getByRole('button', { name: en.close, exact: true }).click()
  await release(page, 'music_processing_task')
  await expect(dialog).not.toBeVisible()
  await expect(history.getByRole('button', { name: en.musicProcessingRun, exact: true })).toBeEnabled()
  await history.getByRole('button', { name: en.musicProcessingRun, exact: true }).click()
  await expect(history.getByRole('status')).toHaveText(en.musicProcessingRunAccepted)
  expect(await calls(page, 'run_music_processing')).toHaveLength(1)
})

test('restoring an identical saved policy allows resuming a frozen attempt with a different policy revision', async ({
  page,
}) => {
  await install(page, 'en', 'history')
  await page.goto('/')
  await page.evaluate(() => {
    const fixture = window.musicProcessingFixture
    const task = fixture.tasks[0]
    if (!task) throw new Error('Expected a music-processing task')
    task.policy.source_roots = ['/Downloads/音乐', '/Downloads/Other']
    fixture.settings.policy.source_roots = ['/Downloads/Other', '/Downloads/音乐']
    fixture.settings.revision = 'restored-policy-revision'
  })
  await navigate(page, en.downloads)
  const history = page.locator('.music-processing-panel')
  await history
    .locator('.music-processing-row')
    .first()
    .getByRole('button', { name: en.musicProcessingInspect, exact: true })
    .click()
  const dialog = page.getByRole('dialog', { name: en.musicProcessingDetail, exact: true })
  await expect(dialog).toContainText('restored-policy-revision')
  await dialog.getByRole('checkbox', { name: en.musicProcessingApproveRetry, exact: true }).check()
  const resume = dialog.getByRole('button', { name: en.musicProcessingResume, exact: true })
  await expect(resume).toBeEnabled()
  await resume.click()
  await expect(dialog).toContainText(en.musicProcessingState_queued)
  expect((await calls(page, 'retry_music_processing'))[0]?.args).toMatchObject({
    task_id: 'review-one',
    rebuild: false,
  })
})

test('late history snapshots retain newer detail evidence and history errors can be reloaded', async ({ page }) => {
  await install(page, 'en', 'history')
  await page.goto('/')
  await navigate(page, en.downloads)
  const history = page.locator('.music-processing-panel')
  await page.evaluate(() => {
    window.musicProcessingFixture.hold.music_processing_tasks = true
  })
  await history.getByRole('button', { name: en.musicProcessingReload, exact: true }).click()
  await page.waitForFunction(() => (window.musicProcessingFixture.pending.music_processing_tasks?.length ?? 0) > 0)
  await page.evaluate(() => {
    const task = window.musicProcessingFixture.tasks[0]
    if (!task) throw new Error('Expected a music-processing task')
    task.revision = 'newer-observation'
    task.error_code = 'music_processing_partial'
  })
  const row = history.locator('.music-processing-row').first()
  await row.getByRole('button', { name: en.musicProcessingInspect, exact: true }).click()
  const dialog = page.getByRole('dialog', { name: en.musicProcessingDetail, exact: true })
  await expect(dialog).toContainText(en.musicProcessingPartial)
  await release(page, 'music_processing_tasks')
  await expect(row).toContainText(en.musicProcessingPartial)
  await dialog.getByRole('button', { name: en.close, exact: true }).click()
  await page.evaluate(() => {
    window.musicProcessingFixture.fail.music_processing_tasks = 'network'
  })
  await history.getByRole('button', { name: en.musicProcessingReload, exact: true }).click()
  await expect(history.getByRole('alert')).toBeVisible()
  await expect(row).toContainText(en.musicProcessingPartial)
  await page.evaluate(() => {
    delete window.musicProcessingFixture.fail.music_processing_tasks
  })
  await history.getByRole('button', { name: en.musicProcessingReload, exact: true }).click()
  await expect(history.getByRole('alert')).toHaveCount(0)
  await expect(row).toContainText(en.musicProcessingPartial)
})
