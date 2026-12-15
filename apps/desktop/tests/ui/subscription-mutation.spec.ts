import { expect, type Page, test } from '@playwright/test'
import type {
  CommandRequest,
  Subscription,
  SubscriptionOrder,
  SubscriptionProgress,
} from '../../src/shared/api/generated'
import { navigate } from './navigate'

type Gate = { resolve: () => void; reject: (error: unknown) => void }
type MutationFixture = {
  subscriptions: Subscription[]
  progress: SubscriptionProgress[]
  order: SubscriptionOrder
  saves: Subscription[]
  deletes: number
  confirmations: number
  confirm: boolean
  batches: { revisions: Record<string, string>; enabled: boolean }[]
  batchDeletes: Record<string, string>[]
  holdSave: boolean
  holdRead: boolean
  saveGate: Gate | null
  readGates: Gate[]
  finishedReads: number
  emit: () => void
}
type FixtureWindow = Window & { subscriptionMutationFixture: MutationFixture }

const labels = {
  en: {
    subscriptions: 'Subscriptions',
    pause: 'Pause',
    resume: 'Resume',
    settings: 'Settings',
    remove: 'Remove',
    query: 'Search query',
    save: 'Create subscription',
    select: 'Select subscriptions',
    selectAll: 'Select all subscriptions',
  },
  'zh-Hans': {
    subscriptions: '订阅',
    pause: '暂停',
    resume: '继续',
    settings: '设置',
    remove: '删除',
    query: '搜索词',
    save: '创建订阅',
    select: '选择订阅',
    selectAll: '选择所有订阅',
  },
} as const

async function setup(page: Page, language: keyof typeof labels) {
  await page.addInitScript((language) => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const callbacks = new Map<number, (event: unknown) => void>()
    let callbackId = 0,
      eventHandler = 0,
      revision = 0
    const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
    const fixture: MutationFixture = {
      subscriptions: [
        {
          id: 'movie:42',
          revision: 'revision-0',
          media: {
            id: 42,
            kind: 'movie',
            title: 'Mutation movie',
            original_title: 'Mutation movie',
            original_language: null,
            imdb_id: null,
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
            year: '2026',
            overview: '',
            poster: null,
            backdrop: null,
            rating: 8,
          },
          query: 'Mutation movie 2026',
          enabled: true,
          min_seeders: 1,
          required: '',
          excluded: '',
          text_match_mode: 'terms',
          downloader_id: null,
          search_imdb: false,
          category_id: null,
          interval_minutes: null,
          download_directory: null,
          custom_words: [],
          last_run: null,
          source: 'search',
          source_policy: { site_ids: null, include_prowlarr: true, allow_partial: true, rss_feed_ids: null },
          season: null,
          start_episode: 1,
          end_episode: null,
          episode_policy: 'manual',
          completion_policy: 'keep_watching',
          quality: {
            rule_groups: [],
            min_resolution: 0,
            max_resolution: 0,
            sources: [],
            allow_upgrades: false,
            upgrade_until: 0,
            full_season_upgrades: false,
          },
        },
      ],
      progress: [],
      order: JSON.parse(sessionStorage.getItem('subscription-order-fixture') ?? '{"ids":[],"revision":""}'),
      saves: [],
      deletes: 0,
      confirmations: 0,
      confirm: true,
      batches: [],
      batchDeletes: [],
      holdSave: false,
      holdRead: false,
      saveGate: null,
      readGates: [],
      finishedReads: 0,
      emit: () =>
        callbacks.get(eventHandler)?.({
          event: 'engine-event',
          id: 1,
          payload: { generation: 1, topic: 'subscriptions' },
        }),
    }
    ;(window as FixtureWindow).subscriptionMutationFixture = fixture
    window.confirm = () => {
      fixture.confirmations++
      return fixture.confirm
    }
    Object.defineProperty(window, '__TAURI_EVENT_PLUGIN_INTERNALS__', {
      value: { unregisterListener: () => {} },
    })
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {
        transformCallback: (callback: (event: unknown) => void) => {
          callbacks.set(++callbackId, callback)
          return callbackId
        },
        invoke: async (command: string, payload: { command: CommandRequest; handler: number }) => {
          if (command === 'server_selection') {
            const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
            const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
            return {
              target: 'local',
              endpoint: null,
              session: { target: 'local', endpoint: null, generation: 1, settings },
            }
          }
          if (command === 'plugin:event|listen') {
            eventHandler = payload.handler
            return 1
          }
          if (command === 'plugin:event|unlisten') return
          const request = payload.command
          switch (request.type) {
            case 'get_settings':
              return { language, theme: 'system' }
            case 'secret_status':
              return {}
            case 'dashboard':
              return { subscriptions: fixture.subscriptions.length, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'subscriptions': {
              const snapshot = copy(fixture.subscriptions)
              if (fixture.holdRead)
                await new Promise<void>((resolve, reject) => fixture.readGates.push({ resolve, reject }))
              fixture.finishedReads++
              return snapshot
            }
            case 'subscription_progress':
              return copy(fixture.progress)
            case 'subscription_order':
              return copy(fixture.order)
            case 'save_subscription_order': {
              const { revision: expected, ids } = request.args
              if (expected !== fixture.order.revision) throw { code: 'source_changed', message: 'Order changed' }
              fixture.order = { revision: 'saved-order', ids }
              sessionStorage.setItem('subscription-order-fixture', JSON.stringify(fixture.order))
              return copy(fixture.order)
            }
            case 'save_subscription': {
              const submitted = copy(request.args.subscription)
              fixture.saves.push(submitted)
              if (fixture.holdSave)
                await new Promise<void>((resolve, reject) => {
                  fixture.saveGate = { resolve, reject }
                })
              fixture.subscriptions = [{ ...submitted, revision: `revision-${++revision}` }]
              return
            }
            case 'set_subscriptions_enabled': {
              const { revisions, enabled } = request.args
              fixture.batches.push(copy({ revisions, enabled }))
              fixture.subscriptions = fixture.subscriptions.map((item) =>
                Object.hasOwn(revisions, item.id) ? { ...item, enabled, revision: `revision-${++revision}` } : item,
              )
              return Object.keys(revisions).length
            }
            case 'delete_subscription':
              fixture.deletes++
              fixture.subscriptions = []
              return
            case 'delete_subscriptions': {
              const { revisions } = request.args
              fixture.batchDeletes.push(copy(revisions))
              fixture.subscriptions = fixture.subscriptions.filter((item) => !Object.hasOwn(revisions, item.id))
              return Object.keys(revisions).length
            }
            default:
              return []
          }
        },
      },
    })
  }, language)
  await page.goto('/')
  await navigate(page, labels[language].subscriptions)
  await expect(page.getByRole('heading', { name: 'Mutation movie', exact: true })).toBeVisible()
}

for (const language of ['en', 'zh-Hans'] as const) {
  const text = labels[language]

  test(`a custom subscription order can be edited, cancelled and saved (${language})`, async ({ page }) => {
    await setup(page, language)
    const addTitles = () =>
      page.evaluate(() => {
        const fixture = (window as FixtureWindow).subscriptionMutationFixture
        const first = fixture.subscriptions[0]
        fixture.subscriptions.push(
          {
            ...first,
            id: 'tv:44:1',
            media: { ...first.media, kind: 'tv', id: 44, title: 'TV series' },
            season: 1,
          },
          {
            ...first,
            id: 'movie:43',
            media: { ...first.media, id: 43, title: 'Second movie' },
          },
        )
        fixture.emit()
      })
    await addTitles()
    const zh = language === 'zh-Hans'
    const titles = page.locator('.subscription-card h2')
    await expect(titles).toHaveText(['Mutation movie', 'TV series', 'Second movie'])
    const edit = page.getByRole('button', { name: zh ? '编辑顺序' : 'Edit order', exact: true })
    const up = page.getByRole('button', { name: zh ? '上移 Second movie' : 'Move Second movie up', exact: true })
    await edit.click()
    await up.click()
    await expect(titles).toHaveText(['Mutation movie', 'Second movie', 'TV series'])
    await page.getByRole('button', { name: zh ? '取消' : 'Cancel', exact: true }).click()
    await expect(titles).toHaveText(['Mutation movie', 'TV series', 'Second movie'])
    await page.locator('.subscription-filters select').first().selectOption('movie')
    await edit.click()
    const dragAreas = page.locator('.subscription-card .subscription-identity')
    await dragAreas.nth(1).dragTo(dragAreas.first())
    await expect(titles).toHaveText(['Second movie', 'Mutation movie'])
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      await page.screenshot({
        path: `test-results/ui/subscription-custom-order-${language}-${colorScheme}.png`,
        animations: 'disabled',
      })
    }
    await page.getByRole('button', { name: zh ? '保存顺序' : 'Save order', exact: true }).click()
    await expect(edit).toBeEnabled()
    expect(await page.evaluate(() => (window as FixtureWindow).subscriptionMutationFixture.order.ids)).toEqual([
      'movie:43',
      'tv:44:1',
      'movie:42',
    ])
    await page.reload()
    await navigate(page, text.subscriptions)
    await addTitles()
    await expect(titles).toHaveText(['Second movie', 'TV series', 'Mutation movie'])
  })

  test(`subscription sorting uses search times and known episode counts (${language})`, async ({ page }) => {
    await setup(page, language)
    await page.evaluate(() => {
      const fixture = (window as FixtureWindow).subscriptionMutationFixture
      const first = fixture.subscriptions[0]
      const addShow = (id: number, title: string, ran: string, missing: number[], total: number | null) => {
        fixture.subscriptions.push({
          ...first,
          id: `tv:${id}`,
          last_run: ran,
          media: { ...first.media, id, kind: 'tv', title },
        })
        fixture.progress.push({
          subscription_id: `tv:${id}`,
          state: 'searching',
          total,
          acquired: 0,
          available: 0,
          missing_episodes: missing,
          upgrade_episodes: [],
          upcoming_episodes: [],
          checked_at: ran,
          metadata: null,
          error_code: null,
        })
      }
      addShow(43, 'First show', '2026-01-02T00:00:00Z', [1], 1)
      addShow(44, 'Second show', '2026-01-01T00:00:00Z', [1, 2, 3], 3)
      addShow(45, 'Third show', '2026-01-03T00:00:00Z', [], null)
      fixture.emit()
    })
    const zh = language === 'zh-Hans'
    const order = page.getByRole('combobox', { name: zh ? '排序方式' : 'Sort by' })
    const titles = page.locator('.subscription-card h2')
    await expect(titles).toHaveCount(4)
    await order.selectOption('last_search')
    await expect(titles).toHaveText(['Third show', 'First show', 'Second show', 'Mutation movie'])
    await order.selectOption('missing_episodes')
    await expect(titles).toHaveText(['Second show', 'First show', 'Mutation movie', 'Third show'])
    await page.getByRole('combobox', { name: zh ? '媒体类型' : 'Media type' }).selectOption('tv')
    await expect(titles).toHaveText(['Second show', 'First show', 'Third show'])
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      await page.screenshot({
        path: `test-results/ui/subscription-order-${language}-${colorScheme}.png`,
        animations: 'disabled',
      })
    }
  })

  test(`subscription filters keep bulk actions within the visible results (${language})`, async ({ page }) => {
    await setup(page, language)
    await page.evaluate(() => {
      const fixture = (window as FixtureWindow).subscriptionMutationFixture
      const first = fixture.subscriptions[0]
      fixture.subscriptions.push({
        ...first,
        id: 'tv:43',
        enabled: false,
        media: { ...first.media, id: 43, kind: 'tv', title: 'Fixture show', original_title: 'Original name' },
      })
      fixture.emit()
    })
    const zh = language === 'zh-Hans'
    await expect(page.getByRole('heading', { name: 'Fixture show' })).toBeVisible()
    await page.getByRole('button', { name: text.select, exact: true }).click()
    const selectAll = page.getByRole('checkbox', { name: text.selectAll })
    await selectAll.check()
    const input = page.getByRole('textbox', { name: zh ? '搜索订阅' : 'Search subscriptions' })
    await input.fill('  ORIGINAL  ')
    await expect(page.locator('.subscription-card')).toHaveCount(1)
    await expect(selectAll).not.toBeChecked()
    const kind = page.getByRole('combobox', { name: zh ? '媒体类型' : 'Media type' })
    await kind.selectOption('movie')
    await expect(page.getByRole('heading', { name: zh ? '没有找到结果' : 'No results found' })).toBeVisible()
    await kind.selectOption('tv')
    const status = page.getByRole('combobox', { name: zh ? '订阅状态' : 'Subscription status' })
    await status.selectOption('watching')
    await expect(page.locator('.subscription-card')).toHaveCount(0)
    await status.selectOption('paused')
    await selectAll.check()
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      await page.screenshot({
        path: `test-results/ui/subscription-filters-${language}-${colorScheme}.png`,
        animations: 'disabled',
      })
    }
    await page.locator('.subscription-selection').getByRole('button', { name: text.remove, exact: true }).click()
    await expect(page.locator('.subscription-card')).toHaveCount(0)
    expect(await page.evaluate(() => (window as FixtureWindow).subscriptionMutationFixture.batchDeletes)).toEqual([
      { 'tv:43': 'revision-0' },
    ])
    await input.clear()
    await kind.selectOption('')
    await status.selectOption('')
    await expect(page.getByRole('heading', { name: 'Mutation movie' })).toBeVisible()
  })

  test(`selected subscriptions can pause, resume and be removed together (${language})`, async ({ page }) => {
    await setup(page, language)
    await page.evaluate(() => {
      const fixture = (window as FixtureWindow).subscriptionMutationFixture
      const first = fixture.subscriptions[0]
      fixture.subscriptions.push({ ...first, id: 'movie:43', media: { ...first.media, id: 43, title: 'Second movie' } })
      fixture.emit()
    })
    await expect(page.getByRole('heading', { name: 'Second movie' })).toBeVisible()
    await page.getByRole('button', { name: text.select, exact: true }).click()
    const selectAll = page.getByRole('checkbox', { name: text.selectAll })
    await selectAll.check()
    const selection = page.locator('.subscription-selection')
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme })
      await page.screenshot({
        path: `test-results/ui/subscription-selection-${language}-${colorScheme}.png`,
        animations: 'disabled',
      })
    }
    await selection.getByRole('button', { name: text.pause, exact: true }).click()
    await expect(
      page.locator('.subscription-card').getByRole('button', { name: text.resume, exact: true }),
    ).toHaveCount(2)
    await selectAll.check()
    await selection.getByRole('button', { name: text.resume, exact: true }).click()
    await expect(page.locator('.subscription-card').getByRole('button', { name: text.pause, exact: true })).toHaveCount(
      2,
    )
    const batches = await page.evaluate(() => (window as FixtureWindow).subscriptionMutationFixture.batches)
    expect(batches).toEqual([
      { revisions: { 'movie:42': 'revision-0', 'movie:43': 'revision-0' }, enabled: false },
      { revisions: { 'movie:42': 'revision-1', 'movie:43': 'revision-2' }, enabled: true },
    ])
    await selectAll.check()
    await page.evaluate(() => {
      ;(window as FixtureWindow).subscriptionMutationFixture.confirm = false
    })
    const remove = selection.getByRole('button', { name: text.remove, exact: true })
    await remove.click()
    await expect(page.locator('.subscription-card')).toHaveCount(2)
    expect(await page.evaluate(() => (window as FixtureWindow).subscriptionMutationFixture.batchDeletes)).toEqual([])
    await page.evaluate(() => {
      ;(window as FixtureWindow).subscriptionMutationFixture.confirm = true
    })
    await remove.click()
    await expect(page.locator('.subscription-card')).toHaveCount(0)
    expect(await page.evaluate(() => (window as FixtureWindow).subscriptionMutationFixture.batchDeletes)).toEqual([
      { 'movie:42': 'revision-3', 'movie:43': 'revision-4' },
    ])
  })

  test(`subscription settings cannot undo a pause while save and refresh are pending (${language})`, async ({
    page,
  }) => {
    await setup(page, language)
    const card = page.locator('.subscription-card')
    const settings = card.getByRole('button', { name: text.settings, exact: true })
    const remove = card.getByRole('button', { name: text.remove, exact: true })
    await page.evaluate(() => {
      const fixture = (window as FixtureWindow).subscriptionMutationFixture
      fixture.holdSave = true
      fixture.holdRead = true
    })
    await card.getByRole('button', { name: text.pause, exact: true }).click()
    await expect
      .poll(() => page.evaluate(() => !!(window as FixtureWindow).subscriptionMutationFixture.saveGate))
      .toBe(true)
    await expect(settings).toBeDisabled()
    await expect(remove).toBeDisabled()
    const pause = card.getByRole('button', { name: text.pause, exact: true })
    await expect(pause).toBeDisabled()
    // Synthetic events bypass the browser's disabled-button filter and exercise the parent guards.
    await settings.dispatchEvent('click')
    await pause.dispatchEvent('click')
    await remove.dispatchEvent('click')
    await expect(page.getByRole('dialog')).toHaveCount(0)
    await page.evaluate(() => {
      const fixture = (window as FixtureWindow).subscriptionMutationFixture
      fixture.holdSave = false
      fixture.saveGate?.resolve()
    })
    await expect
      .poll(() => page.evaluate(() => (window as FixtureWindow).subscriptionMutationFixture.readGates.length))
      .toBe(1)
    await expect(settings).toBeDisabled()
    await expect(remove).toBeDisabled()
    await expect(card.getByRole('button', { name: text.resume, exact: true })).toBeDisabled()
    await settings.dispatchEvent('click')
    await expect(page.getByRole('dialog')).toHaveCount(0)
    await page.evaluate(() => {
      const fixture = (window as FixtureWindow).subscriptionMutationFixture
      fixture.holdRead = false
      fixture.readGates[0]?.resolve()
    })
    await expect(settings).toBeEnabled()
    await settings.click()
    const dialog = page.getByRole('dialog')
    await dialog.getByRole('textbox', { name: text.query, exact: true }).fill('Updated paused movie')
    await dialog.getByRole('button', { name: text.save, exact: true }).click()
    await expect(dialog).toHaveCount(0)
    await expect(card.getByRole('button', { name: text.resume, exact: true })).toBeEnabled()
    expect(
      await page.evaluate(() => {
        const fixture = (window as FixtureWindow).subscriptionMutationFixture
        return {
          enabled: fixture.subscriptions[0]?.enabled,
          query: fixture.subscriptions[0]?.query,
          saves: fixture.saves.map((sub) => sub.enabled),
          deletes: fixture.deletes,
          confirmations: fixture.confirmations,
        }
      }),
    ).toEqual({ enabled: false, query: 'Updated paused movie', saves: [false, false], deletes: 0, confirmations: 0 })
  })

  test(`a failed subscription mutation releases controls and can be retried (${language})`, async ({ page }) => {
    await setup(page, language)
    const card = page.locator('.subscription-card')
    const pause = card.getByRole('button', { name: text.pause, exact: true })
    await page.evaluate(() => {
      ;(window as FixtureWindow).subscriptionMutationFixture.holdSave = true
    })
    await pause.click()
    await expect
      .poll(() => page.evaluate(() => !!(window as FixtureWindow).subscriptionMutationFixture.saveGate))
      .toBe(true)
    await page.evaluate(() => {
      const fixture = (window as FixtureWindow).subscriptionMutationFixture
      fixture.holdSave = false
      fixture.saveGate?.reject({
        code: 'fixture_write_failure',
        message: 'Subscription update failed',
        retryable: true,
      })
    })
    await expect(page.getByRole('alert')).toContainText('Subscription update failed')
    await expect(pause).toBeEnabled()
    await expect(card.getByRole('button', { name: text.settings, exact: true })).toBeEnabled()
    await expect(card.getByRole('button', { name: text.remove, exact: true })).toBeEnabled()
    await pause.click()
    await expect(card.getByRole('button', { name: text.resume, exact: true })).toBeEnabled()
    expect(
      await page.evaluate(() => (window as FixtureWindow).subscriptionMutationFixture.subscriptions[0]?.enabled),
    ).toBe(false)
  })

  test(`an older event refresh cannot replace a committed subscription mutation (${language})`, async ({ page }) => {
    await setup(page, language)
    await page.evaluate(() => {
      const fixture = (window as FixtureWindow).subscriptionMutationFixture
      fixture.holdRead = true
      fixture.emit()
    })
    await expect
      .poll(() => page.evaluate(() => (window as FixtureWindow).subscriptionMutationFixture.readGates.length))
      .toBe(1)
    const card = page.locator('.subscription-card')
    await card.getByRole('button', { name: text.pause, exact: true }).click()
    await expect
      .poll(() => page.evaluate(() => (window as FixtureWindow).subscriptionMutationFixture.readGates.length))
      .toBe(2)
    await page.evaluate(() => {
      const fixture = (window as FixtureWindow).subscriptionMutationFixture
      fixture.holdRead = false
      fixture.readGates[1]?.resolve()
    })
    await expect(card.getByRole('button', { name: text.resume, exact: true })).toBeEnabled()
    const reads = await page.evaluate(() => {
      const fixture = (window as FixtureWindow).subscriptionMutationFixture
      fixture.readGates[0]?.resolve()
      return fixture.finishedReads
    })
    await expect
      .poll(() => page.evaluate(() => (window as FixtureWindow).subscriptionMutationFixture.finishedReads))
      .toBe(reads + 1)
    await expect(card.getByRole('button', { name: text.resume, exact: true })).toBeEnabled()
    await card.getByRole('button', { name: text.settings, exact: true }).click()
    await page.getByRole('dialog').getByRole('button', { name: text.save, exact: true }).click()
    await expect(page.getByRole('dialog')).toHaveCount(0)
    expect(
      await page.evaluate(() => (window as FixtureWindow).subscriptionMutationFixture.saves.map((sub) => sub.enabled)),
    ).toEqual([false, false])
  })

  test(`a failed refresh preserves a successful pause and releases settings (${language})`, async ({ page }) => {
    await setup(page, language)
    await page.evaluate(() => {
      ;(window as FixtureWindow).subscriptionMutationFixture.holdRead = true
    })
    const card = page.locator('.subscription-card')
    await card.getByRole('button', { name: text.pause, exact: true }).click()
    await expect
      .poll(() => page.evaluate(() => (window as FixtureWindow).subscriptionMutationFixture.readGates.length))
      .toBe(1)
    await page.evaluate(() => {
      const fixture = (window as FixtureWindow).subscriptionMutationFixture
      fixture.holdRead = false
      fixture.readGates[0]?.reject({
        code: 'fixture_read_failure',
        message: 'Subscription refresh failed',
        retryable: true,
      })
    })
    await expect(page.getByRole('alert')).toContainText('Subscription refresh failed')
    await expect(card.getByRole('button', { name: text.resume, exact: true })).toBeEnabled()
    await card.getByRole('button', { name: text.settings, exact: true }).click()
    await page.getByRole('dialog').getByRole('button', { name: text.save, exact: true }).click()
    await expect(page.getByRole('dialog')).toHaveCount(0)
    expect(
      await page.evaluate(() => (window as FixtureWindow).subscriptionMutationFixture.saves.map((sub) => sub.enabled)),
    ).toEqual([false, false])
  })
}
