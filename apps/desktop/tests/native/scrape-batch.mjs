import assert from 'node:assert/strict'
import { mkdir, readFile, realpath, stat, writeFile } from 'node:fs/promises'
import { join, toNamespacedPath } from 'node:path'
import { updateFixture } from './fixture.mjs'
import { navigate } from './navigate.mjs'

// The saved preview is seeded offline. Confirmation runs the real Rust filesystem journal.
// Native tests share the OS vault, so metadata HTTP/vault acceptance stays in isolated Rust tests.
export async function smokeScrapeBatches(page, root) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const settings = await execute({ type: 'get_settings' })
  const library = join(root, 'BatchMedia')
  await mkdir(library)
  const canonicalRoot = toNamespacedPath(await realpath(library))
  const documents = []
  const put = (collection, id, value) => documents.push([collection, id, value])
  try {
    await execute({
      type: 'save_settings',
      args: { settings: { ...settings, library_path: library, media_server_url: '' } },
    })
    const batch = {
      id: 'native-scrape-batch',
      root: canonicalRoot,
      language: 'zh-Hans',
      created_at: new Date().toISOString(),
      entries: [],
      selected_item_ids: null,
      completed_at: null,
    }
    const items = []
    for (const [index, name] of ['A', 'B'].entries()) {
      const source = join(library, `Native.Batch.${name}.mkv`),
        destination = source.replace('.mkv', '.nfo')
      await writeFile(source, `preserved source ${name}`)
      if (index === 0) await writeFile(destination, 'preserved user sidecar')
      const media = {
        id: 987001 + index,
        kind: 'movie',
        title: `Native Batch 影片 ${name}`,
        original_title: '',
        year: '2026',
        overview: '本地预览',
        poster: null,
        backdrop: null,
        rating: 0,
        facts: {},
      }
      const item = {
        id: `native-batch-${name}`,
        media,
        path: source,
        added_at: batch.created_at,
        recognition: null,
        classification: null,
        availability: 'present',
        checked_at: null,
      }
      const plan = {
        id: `native-batch-plan-${name}`,
        item_id: item.id,
        media,
        source: toNamespacedPath(await realpath(source)),
        language: 'zh-Hans',
        created_at: batch.created_at,
        entries: [
          {
            id: `native-batch-nfo-${name}`,
            path: destination,
            kind: 'movie_nfo',
            disposition: index === 0 ? 'preserve' : 'create',
            nfo_text: `<movie><title>${media.title}</title><tmdbid>${media.id}</tmdbid></movie>`,
            image_url: null,
          },
        ],
      }
      const info = await stat(source, { bigint: true })
      put('library', item.id, item)
      put('scrape_plans', plan.id, {
        plan,
        item,
        root: canonicalRoot,
        signature: `${plan.source}:${info.size}:${info.mtimeNs}`,
        series_root: null,
        batch_id: batch.id,
      })
      batch.entries.push({ item_id: item.id, title: media.title, source, plan, error: null, result: null })
      items.push(item)
    }
    put('scrape_batches', batch.id, batch)
    put('library', items[1].id, { ...items[1], media: { ...items[1].media, id: 999999 } })
    await updateFixture(page, root, documents)
    await page.reload()
    await page.getByRole('heading', { name: '总览' }).waitFor()
    await navigate(page, '媒体库')
    let panel = page.getByRole('region', { name: '批量刮削元数据', exact: true })
    await panel.locator('summary').first().click()
    await panel.getByRole('button', { name: '审核元数据批次', exact: true }).click()
    const dialog = page.getByRole('dialog', { name: '审核元数据批次', exact: true })
    await dialog.getByRole('button', { name: '保存 2 个文件的元数据', exact: true }).click()
    await dialog.getByRole('status').filter({ hasText: '部分已确认文件仍需处理' }).waitFor()
    const partial = (await execute({ type: 'scrape_batches' }))[0]
    assert(partial.entries[0].result)
    assert.equal(partial.entries[1].error.code, 'source_changed')
    assert.equal(await readFile(items[0].path.replace('.mkv', '.nfo'), 'utf8'), 'preserved user sidecar')
    await dialog.screenshot({
      path: 'test-results/native/scrape-batch-review-zh-Hans-dark.png',
      animations: 'disabled',
    })
    await dialog.getByRole('button', { name: '关闭', exact: true }).click()
    await updateFixture(page, root, [['library', items[1].id, items[1]]])
    await page.reload()
    await page.getByRole('heading', { name: '总览' }).waitFor()
    await navigate(page, '媒体库')
    panel = page.getByRole('region', { name: '批量刮削元数据', exact: true })
    await panel.locator('summary').first().click()
    await panel.getByRole('button', { name: '审核元数据批次', exact: true }).click()
    await dialog.getByRole('button', { name: '继续已确认的文件', exact: true }).click()
    await dialog.getByRole('status').filter({ hasText: '已确认的批次已全部完成。' }).waitFor()
    assert.equal(
      await readFile(items[1].path.replace('.mkv', '.nfo'), 'utf8'),
      batch.entries[1].plan.entries[0].nfo_text,
    )
    for (const item of items)
      assert.equal(await readFile(item.path, 'utf8'), `preserved source ${item.id.endsWith('A') ? 'A' : 'B'}`)
    const itemIds = items.map((item) => item.id)
    const workflow = await execute({
      type: 'save_workflow',
      args: {
        workflow: {
          id: '',
          name: 'Publish reviewed library metadata',
          enabled: true,
          trigger: { kind: 'manual' },
          nodes: [
            {
              id: 'scrape',
              name: 'Publish metadata',
              action: { kind: 'scrape_library_files', batch_id: batch.id, item_ids: itemIds },
              join: 'all',
              max_attempts: 1,
              retry_delay_seconds: 0,
            },
          ],
        },
      },
    })
    await execute({ type: 'run_workflow', args: { id: workflow.id } })
    const runs = await execute({ type: 'workflow_runs', args: { workflow_id: workflow.id, page: 1 } })
    const result = runs.items[0]
    assert.deepEqual(result.nodes[0].output.value, { batch_id: batch.id, item_ids: itemIds, failed: [] })
    const replay = await execute({
      type: 'execute_scrape_batch',
      args: { batch_id: batch.id, item_ids: itemIds },
    })
    assert(replay.completed_at)
    assert.equal(replay.entries[0].result.id, partial.entries[0].result.id)
    await dialog.screenshot({
      path: 'test-results/native/scrape-batch-complete-zh-Hans-dark.png',
      animations: 'disabled',
    })
    await dialog.getByRole('button', { name: '关闭', exact: true }).click()
    await panel.getByText('元数据批次历史', { exact: true }).waitFor()
    assert.equal((await execute({ type: 'scrape_batches' })).length, 0)
    assert.equal((await execute({ type: 'scrape_batch_history' })).length, 1)
    console.log(
      'PASS: native saved metadata batch review, per-file identity error isolation, explicit resume after reload, preserved existing NFOs, actual journaled NFO publication, idempotency/history and unchanged videos without fixture vault writes.',
    )
  } finally {
    await execute({ type: 'save_settings', args: { settings } })
  }
}
