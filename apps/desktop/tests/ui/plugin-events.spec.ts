import { expect, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type { CommandPayload } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`plugin event history preserves snapshots and confirms recovery decisions in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans,
      errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializePluginEventFixture, language)
    await page.goto('/')
    await navigate(page, c.plugins)
    const panel = page.getByRole('region', { name: c.pluginEventHistory, exact: true }),
      review = panel.locator('.plugin-event-row').filter({ hasText: 'Title 1' }),
      queued = panel.locator('.plugin-event-row').filter({ hasText: 'Title 2' })
    await expect(page.locator('.plugin-card')).toContainText(c.pluginEventHooks)
    await expect(review).toContainText(c.errorPluginEventInterrupted)
    await expect(panel.locator('.plugin-event-row').filter({ hasText: 'Title 3' })).toContainText(
      c.pluginEvent_site_refreshed,
    )
    await expect(review).toContainText(language === 'en' ? '1 attempt' : '1 次尝试')
    await review.getByText(c.pluginEventDetails, { exact: true }).click()
    await expect(review.locator('pre')).toContainText('影视.mkv')
    await expect(review).toContainText(c.pluginEventAttempt.replace('{number}', '1'))
    const confirmation = page.getByRole('alertdialog')
    await review.getByRole('button', { name: c.pluginEventRetry, exact: true }).click()
    await confirmation.getByRole('button', { name: c.cancel, exact: true }).click()
    expect(await page.evaluate(() => window.pluginEventFixture.decisions)).toEqual([])
    // Stale choices fail without changing the displayed snapshot; reloading makes the new revision reviewable.
    await page.evaluate(() => (window.pluginEventFixture.items[0].revision = 'external-change'))
    await review.getByRole('button', { name: c.pluginEventRetry, exact: true }).click()
    await confirmation.getByRole('button', { name: c.pluginEventRetry, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorPluginEventChanged)
    await panel.getByRole('button', { name: c.pluginEventReload, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveCount(0)
    await page.evaluate(() => (window.pluginEventFixture.hold = true))
    await review.getByRole('button', { name: c.pluginEventRetry, exact: true }).click()
    await expect(confirmation).toContainText(c.pluginEventRetryConfirm)
    await confirmation.getByRole('button', { name: c.pluginEventRetry, exact: true }).click()
    await expect(queued.getByRole('button', { name: c.pluginEventSkip, exact: true })).toBeDisabled()
    await page.evaluate(() => {
      const state = window.pluginEventFixture
      state.hold = false
      state.release?.()
    })
    await expect(review.locator('.badge')).toHaveText(c.pluginDelivery_queued)
    expect((await page.evaluate(() => window.pluginEventFixture.decisions)).at(-1)).toMatchObject({
      id: 'review',
      revision: 'external-change',
      resolution: 'retry',
      confirmed: true,
    })
    await queued.getByRole('button', { name: c.pluginEventSkip, exact: true }).click()
    await confirmation.getByRole('button', { name: c.pluginEventSkip, exact: true }).click()
    await expect(queued.locator('.badge')).toHaveText(c.pluginDelivery_skipped)
    await page.evaluate(() => {
      const item = window.pluginEventFixture.items[0]
      item.state = 'review'
      item.revision = 'review-again'
      item.error_code = 'plugin_failure'
    })
    await panel.getByRole('button', { name: c.pluginEventReload, exact: true }).click()
    await review.getByRole('button', { name: c.pluginEventAcknowledge, exact: true }).click()
    await expect(confirmation).toContainText(c.pluginEventAcknowledgeConfirm)
    await confirmation.getByRole('button', { name: c.pluginEventAcknowledge, exact: true }).click()
    await expect(review.locator('.badge')).toHaveText(c.pluginDelivery_acknowledged)
    await page.evaluate(() => (window.pluginEventFixture.failLoad = true))
    await panel.getByRole('button', { name: c.pluginEventReload, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorDatabase)
    await expect(review).toBeVisible()
    await page.evaluate(() => (window.pluginEventFixture.failLoad = false))
    await panel.getByRole('button', { name: c.pluginEventReload, exact: true }).click()
    await panel.getByRole('button', { name: c.pluginEventProcessQueued, exact: true }).click()
    await expect(panel.getByText(c.pluginEventProcessed, { exact: true })).toBeVisible()
    expect(await page.evaluate(() => window.pluginEventFixture.processed)).toBe(1)
    await panel
      .locator('.section-heading')
      .first()
      .screenshot({
        path: `test-results/ui/plugin-event-process-${language}.png`,
        animations: 'disabled',
      })
    await panel.getByRole('combobox', { name: c.pluginEventAll, exact: true }).selectOption('event-plugin')
    await expect
      .poll(() => page.evaluate(() => window.pluginEventFixture.requests.at(-1)))
      .toEqual({ plugin_id: 'event-plugin', page: 1 })
    await panel.screenshot({
      path: `test-results/ui/plugin-events-${language}.png`,
      animations: 'disabled',
      style: '.fluent-topbar { visibility: hidden }',
    })
    await panel.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(panel).toContainText('Removed plugin')
    await panel.getByRole('button', { name: c.previousPage, exact: true }).click()
    await expect(review).toBeVisible()
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    pluginEventFixture: ReturnType<typeof initializePluginEventFixture>
  }
}

function initializePluginEventFixture(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const timestamp = '2026-10-21T10:00:00Z'
  const base = {
    plugin_id: 'event-plugin',
    plugin_name: 'Event plugin',
    method: 'on.event',
    installation_revision: 'install-1',
    configuration_revision: 'config-1',
    attempts: [],
    error_code: null,
    result: null,
    created_at: timestamp,
    updated_at: timestamp,
    data: { filename: '影视.mkv' },
  }
  const delivery = (id: string, sequence: number, state: string) => ({
    ...base,
    id,
    revision: `revision-${id}`,
    state,
    event: {
      sequence,
      kind: sequence % 2 ? 'download_completed' : 'files_organized',
      subject_id: `subject-${sequence}`,
      title: `Title ${sequence}`,
      created_at: timestamp,
    },
  })
  const initial = [
    {
      ...delivery('review', 1, 'review'),
      error_code: 'plugin_event_interrupted',
      attempts: [
        {
          installation_revision: 'install-1',
          configuration_revision: 'config-1',
          started_at: timestamp,
          finished_at: timestamp,
          error_code: 'plugin_event_interrupted',
        },
      ],
    },
    delivery('queued', 2, 'queued'),
    {
      ...delivery('success', 3, 'succeeded'),
      event: { sequence: 3, kind: 'site_refreshed', subject_id: 'site-1', title: 'Title 3', created_at: timestamp },
    },
  ]
  const state = {
    items: initial,
    decisions: [],
    requests: [],
    hold: false,
    release: null as (() => void) | null,
    failLoad: false,
    processed: 0,
  }
  Object.assign(window, { pluginEventFixture: state })
  const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value))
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
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'plugin_catalog':
            return [
              {
                id: 'event-plugin',
                manifest: {
                  id: 'event-plugin',
                  name: 'Event plugin',
                  version: '1.0.0',
                  sdk_version: 1,
                  executable: 'event.exe',
                  capabilities: ['on.event'],
                  events: [
                    { event: 'download_completed', method: 'on.event' },
                    { event: 'files_organized', method: 'on.event' },
                  ],
                },
                enabled: true,
                revision: 'install-1',
                error_code: null,
              },
            ]
          case 'plugin_event_history': {
            state.requests.push(clone(args))
            if (state.failLoad) throw { code: 'database', message: 'raw database error' }
            return {
              items:
                args.page === 2
                  ? [{ ...delivery('older', 4, 'skipped'), plugin_id: 'removed', plugin_name: 'Removed plugin' }]
                  : clone(state.items),
              page: args.page,
              pages: 2,
              total: 21,
            }
          }
          case 'resolve_plugin_event': {
            state.decisions.push(clone(args))
            if (state.hold) await new Promise<void>((resolve) => (state.release = resolve))
            const item = state.items.find((item) => item.id === args.id)
            if (item.revision !== args.revision) throw { code: 'plugin_event_changed', message: 'raw revision error' }
            item.state = { retry: 'queued', acknowledge: 'acknowledged', skip: 'skipped' }[args.resolution]
            item.revision += '-resolved'
            item.error_code = null
            return clone(item)
          }
          case 'process_plugin_events':
            state.processed++
            return null
          default:
            return []
        }
      },
    },
  })

  return state
}
