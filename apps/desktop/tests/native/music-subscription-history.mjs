import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { navigate } from './navigate.mjs'

// Uses the actual acquired, recognized and published audio from the surrounding
// fixture. Native drivers execute directly under node without a TS build step.
export async function smokeMusicSubscriptionHistory(page, waitForNative, { acquisition, sources, organization }) {
  const execute = async (command) => {
    const result = await page.evaluate(async (command) => {
      try {
        return {
          value: await window.__TAURI_INTERNALS__.invoke('execute', {
            generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
            command,
          }),
        }
      } catch (error) {
        return { error }
      }
    }, command)
    if (result.error)
      throw Object.assign(new Error(`${command.type}: ${JSON.stringify(result.error)}`), { code: result.error.code })
    return result.value
  }
  const previous = await execute({ type: 'get_settings' })
  const secrets = await execute({ type: 'secret_status' })
  const destinationBytes = await Promise.all(
    organization.entries.map(async (entry) => [entry.destination, await readFile(entry.destination)]),
  )
  let subscription, record
  const records = () => execute({ type: 'music_subscription_history', args: { request: { page: 1, query: '' } } })
  const active = () => execute({ type: 'music_subscriptions' })
  const reconcile = async () => {
    let count
    await waitForNative(async () => {
      try {
        count = await execute({ type: 'reconcile_music_subscription_completions' })
        return true
      } catch (error) {
        if (error.code !== 'busy') throw error
        return false
      }
    }, 'Album completion reconciliation stayed busy')
    return count
  }
  const removeActive = async () => {
    const current = (await active()).find((item) => item.id === subscription.id)
    if (current)
      await execute({
        type: 'delete_music_subscription',
        args: { id: current.id, expected_revision: current.revision },
      })
  }
  try {
    subscription = await execute({
      type: 'save_music_subscription',
      args: {
        request: {
          id: null,
          expected_revision: null,
          target_id: acquisition.target.id,
          config: {
            enabled: false,
            query: 'Native completion 夜曲',
            source: 'rss',
            interval_minutes: 60,
            required: 'FLAC',
            audio_policy: { min_bit_depth: 24, min_sample_rate_hz: 96000 },
            allow_upgrades: false,
            server_policy: 'ignore',
          },
        },
      },
    })
    assert.equal(await reconcile(), 0)
    assert(
      (await active()).some((item) => item.id === subscription.id),
      'Paused subscription must stay active',
    )
    subscription = await execute({
      type: 'save_music_subscription',
      args: {
        request: {
          id: subscription.id,
          expected_revision: subscription.revision,
          target_id: acquisition.target.id,
          config: { ...subscription.config, enabled: true },
        },
      },
    })
    // The resource listing claimed 24-bit/96 kHz, while these real fixture
    // streams are CD quality. Completion must follow the measured files.
    assert.equal(await reconcile(), 0)
    const unmet = (await execute({ type: 'music_subscription_progress' })).find(
      (item) => item.subscription_id === subscription.id,
    )
    assert.equal(unmet.coverage.complete, true)
    assert.equal(unmet.quality.measured_tracks, 2)
    assert.equal(unmet.quality.policy_satisfied, false)
    assert.equal(
      (await records()).items.some((item) => item.subscription.id === subscription.id),
      false,
    )
    subscription = await execute({
      type: 'save_music_subscription',
      args: {
        request: {
          id: subscription.id,
          expected_revision: subscription.revision,
          target_id: acquisition.target.id,
          config: {
            ...subscription.config,
            audio_policy: { ...subscription.config.audio_policy, min_bit_depth: 16, min_sample_rate_hz: 44100 },
          },
        },
      },
    })
    await execute({
      type: 'save_settings',
      args: { settings: { ...previous, language: 'en', theme: 'light' } },
    })
    await page.reload()
    await navigate(page, 'Music')
    await page.getByRole('tab', { name: 'Album subscriptions', exact: true }).click()
    const history = page.getByRole('region', { name: 'Album completion history', exact: true })
    await history.getByRole('button', { name: 'Check completions', exact: true }).click()
    await waitForNative(async () => {
      record = (await records()).items.find((item) => item.subscription.id === subscription.id)
      if (!record) await reconcile()
      return !!record
    }, 'Verified native album did not enter completion history')
    assert.equal(record.basis, 'verified_local')
    assert.equal(record.progress.coverage.present_tracks, 2)
    assert.equal(record.progress.coverage.complete, true)
    assert.equal(record.progress.quality.measured_tracks, 2)
    assert.equal(record.progress.quality.policy_satisfied, true)
    assert.equal(record.progress.quality.lowest_score, 90)
    assert.equal(record.subscription.revision, subscription.revision)
    assert.deepEqual(record.subscription.config, subscription.config)
    assert.equal(
      (await active()).some((item) => item.id === subscription.id),
      false,
    )
    const runs = await execute({
      type: 'music_subscription_runs',
      args: { subscription_id: subscription.id, page: 1 },
    })
    const notificationId = `music-subscription-completed:${record.id}`
    assert.equal((await execute({ type: 'notifications' })).filter((item) => item.id === notificationId).length, 1)
    assert.equal(await reconcile(), 0)

    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      const settings = await execute({ type: 'get_settings' })
      await execute({
        type: 'save_settings',
        args: { settings: { ...settings, language, theme: english ? 'light' : 'dark' } },
      })
      await page.reload()
      await navigate(page, english ? 'Music' : '音乐')
      await page.getByRole('tab', { name: english ? 'Album subscriptions' : '专辑订阅', exact: true }).click()
      const panel = page.getByRole('region', {
        name: english ? 'Album completion history' : '专辑完成历史',
        exact: true,
      })
      const card = panel.locator(`[data-completion-id="${record.id}"]`)
      await card.getByRole('heading', { name: subscription.target.release.title, exact: true }).waitFor()
      await card.getByText(english ? 'Verified local files' : '已验证的本地文件', { exact: true }).waitFor()
      await card.locator('summary').click()
      await card.screenshot({
        path: `test-results/native/music-subscription-completion-${language}.png`,
        animations: 'disabled',
      })
      assert.deepEqual(
        (await records()).items.find((item) => item.id === record.id),
        record,
      )
    }

    let panel = page.getByRole('region', { name: '专辑完成历史', exact: true })
    let card = panel.locator(`[data-completion-id="${record.id}"]`)
    page.once('dialog', (dialog) => dialog.accept())
    await card.getByRole('button', { name: '恢复为暂停订阅', exact: true }).click()
    await panel.getByRole('status').filter({ hasText: '专辑订阅已恢复并暂停，启用前请检查设置。' }).waitFor()
    const restored = (await active()).find((item) => item.id === subscription.id)
    assert.equal(restored.config.enabled, false)
    assert.deepEqual(restored.config, { ...subscription.config, enabled: false })
    assert.notEqual(restored.revision, subscription.revision)
    assert.equal(restored.last_run, null)
    assert.equal(restored.last_error, null)
    const firstRestore = (await records()).items.find((item) => item.id === record.id)
    assert(firstRestore.restored_at)
    assert.notEqual(firstRestore.revision, record.revision)

    page.once('dialog', (dialog) => dialog.accept())
    await card.getByRole('button', { name: '恢复为暂停订阅', exact: true }).click()
    await panel.getByRole('alert').filter({ hasText: '此专辑版本已有订阅，请先检查现有订阅。' }).waitFor()
    assert.equal((await active()).filter((item) => item.id === subscription.id).length, 1)
    await removeActive()
    await page.reload()
    await navigate(page, '音乐')
    await page.getByRole('tab', { name: '专辑订阅', exact: true }).click()
    panel = page.getByRole('region', { name: '专辑完成历史', exact: true })
    card = panel.locator(`[data-completion-id="${record.id}"]`)
    page.once('dialog', (dialog) => dialog.accept())
    await card.getByRole('button', { name: '恢复为暂停订阅', exact: true }).click()
    await panel.getByRole('status').filter({ hasText: '专辑订阅已恢复并暂停，启用前请检查设置。' }).waitFor()
    const secondRestore = (await active()).find((item) => item.id === subscription.id)
    assert.equal(secondRestore.config.enabled, false)
    assert.notEqual(secondRestore.revision, restored.revision)
    const lastRestore = (await records()).items.find((item) => item.id === record.id)
    assert.notEqual(lastRestore.revision, firstRestore.revision)
    await removeActive()

    page.once('dialog', (dialog) => dialog.accept())
    await card.getByRole('button', { name: '删除完成记录', exact: true }).click()
    await card.waitFor({ state: 'detached' })
    assert.equal(
      (await records()).items.some((item) => item.id === record.id),
      false,
    )
    assert.deepEqual(
      await execute({ type: 'music_subscription_runs', args: { subscription_id: subscription.id, page: 1 } }),
      runs,
    )
    const download = (await execute({ type: 'music_acquisitions', args: { page: 1 } })).items.find(
      (item) => item.id === acquisition.task.id,
    )
    assert(download.task.organized_at)
    await acquisition.checkCoverage(2)
    for (const [path, bytes] of [...sources, ...destinationBytes]) assert.deepEqual(await readFile(path), bytes)
    assert.equal((await execute({ type: 'notifications' })).filter((item) => item.id === notificationId).length, 1)
    assert.deepEqual(await execute({ type: 'secret_status' }), secrets)
    console.log(
      'PASS: native verified album completion, durable bilingual history, paused/repeated restoration, duplicate prevention, safe deletion, retained audio/acquisition/run evidence and single completion notification.',
    )
  } finally {
    if (subscription) await removeActive()
    if (record) {
      const current = (await records()).items.find((item) => item.id === record.id)
      if (current)
        await execute({
          type: 'delete_music_subscription_history',
          args: { id: current.id, expected_revision: current.revision, confirmed: true },
        })
    }
    await execute({ type: 'save_settings', args: { settings: previous } })
  }
}
