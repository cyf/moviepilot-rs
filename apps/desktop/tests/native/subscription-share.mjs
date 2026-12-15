import assert from 'node:assert/strict'
import { navigate } from './navigate.mjs'

export async function smokeSubscriptionShare(page, waitForNative) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const originalSettings = await execute({ type: 'get_settings' })
  const originalSecrets = await execute({ type: 'secret_status' })
  const sourceId = 'tv:900042:1',
    importedId = 'tv:900042:2'
  assert(!(await execute({ type: 'subscriptions' })).some((sub) => [sourceId, importedId].includes(sub.id)))
  const source = {
    id: '',
    media: {
      id: 900042,
      kind: 'tv',
      title: 'Native portable 影视',
      original_title: 'Native portable',
      year: '2026',
      overview: '',
      poster: null,
      backdrop: null,
      rating: 8,
    },
    query: 'Native portable 2026',
    min_seeders: 2,
    required: '1080p',
    excluded: 'CAM',
    interval_minutes: 65,
    enabled: false,
    last_run: null,
    season: 1,
    start_episode: 2,
    end_episode: 10,
    download_directory: '/private-source-directory',
    source: 'search',
    text_match_mode: 'terms',
    quality: { min_resolution: 1080, allow_upgrades: true, upgrade_until: 2160 },
  }
  try {
    await execute({ type: 'save_subscription', args: { subscription: source } })
    const saved = (await execute({ type: 'subscriptions' })).find((sub) => sub.id === sourceId)
    const exported = JSON.parse(await execute({ type: 'export_subscriptions' }))
    const portable = exported.subscriptions.find((sub) => sub.media.id === source.media.id)
    assert(portable)
    assert(!JSON.stringify(portable).includes('private-source-directory'))
    assert(!Object.hasOwn(portable, 'revision'))
    const second = structuredClone(portable)
    second.season = 2
    const payload = JSON.stringify({ version: 1, subscriptions: [portable, second] })
    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      if (language === 'zh-Hans') await execute({ type: 'delete_subscription', args: { id: importedId } })
      await execute({
        type: 'save_settings',
        args: { settings: { ...originalSettings, language, theme: english ? 'light' : 'dark' } },
      })
      await page.reload()
      await navigate(page, english ? 'Subscriptions' : '订阅')
      const panel = page.locator('.subscription-transfer')
      await panel.locator('summary').first().click()
      const input = panel.getByRole('textbox', { name: english ? 'Watch list JSON' : '订阅列表 JSON', exact: true })
      await input.fill(payload)
      await panel.getByRole('button', { name: english ? 'Review import' : '预览导入', exact: true }).click()
      const review = panel.getByRole('region', { name: english ? 'Review watch list' : '核对订阅列表', exact: true })
      await review
        .getByText(
          english ? '1 new subscriptions · 1 duplicates will be kept unchanged' : '1 个新订阅 · 1 个重复订阅保持原样',
          { exact: true },
        )
        .waitFor()
      await review.locator('.share-entry').last().locator('summary').click()
      await review.screenshot({
        path: `test-results/native/subscription-share-${language}.png`,
        animations: 'disabled',
      })
      await panel
        .getByRole('button', {
          name: english ? 'Import new subscriptions paused' : '将新订阅导入为暂停状态',
          exact: true,
        })
        .click()
      await panel
        .getByRole('status')
        .getByText(
          english
            ? 'Imported 1 paused subscriptions; skipped 1 duplicates.'
            : '已导入 1 个暂停订阅，跳过 1 个重复订阅。',
          { exact: true },
        )
        .waitFor()
      const subscriptions = await execute({ type: 'subscriptions' })
      assert.deepEqual(
        subscriptions.find((sub) => sub.id === sourceId),
        saved,
      )
      const imported = subscriptions.find((sub) => sub.id === importedId)
      assert(imported && !imported.enabled)
      assert.equal(imported.download_directory, null)
      assert.equal(imported.downloader_id, null)
      assert.equal(imported.category_id, null)
      assert.equal(imported.last_run, null)
      assert.equal(imported.interval_minutes, 65)
      assert.equal(imported.start_episode, 2)
      assert.equal(imported.end_episode, 10)
      assert.equal(imported.quality.min_resolution, 1080)
      await page.reload()
      await waitForNative(
        async () => (await execute({ type: 'subscriptions' })).some((sub) => sub.id === importedId && !sub.enabled),
        'Paused imported watch list did not persist',
      )
    }
    assert.deepEqual(await execute({ type: 'secret_status' }), originalSecrets)
    console.log(
      'PASS: native bilingual portable subscription preview/import, duplicate preservation, routing exclusion, paused policies and SQLite reload without credential writes.',
    )
  } finally {
    await execute({ type: 'delete_subscription', args: { id: sourceId } })
    await execute({ type: 'delete_subscription', args: { id: importedId } })
    await execute({ type: 'save_settings', args: { settings: originalSettings } })
  }
}
