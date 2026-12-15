import assert from 'node:assert/strict'
import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { updateFixture } from './fixture.mjs'
import { navigate } from './navigate.mjs'

// Both operations can run from saved facts: this fixture needs no credentials or HTTP.
export async function smokeClassificationAnalysis(page, root) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const previousSettings = await execute({ type: 'get_settings' })
  const previousPolicy = (await execute({ type: 'classification_library' })).state.policy
  const library = join(root, 'ClassificationMedia')
  await mkdir(library)
  const libraryDocument = (item) => ['library', item.id, item]
  const items = []
  const savedItem = async (id) => (await execute({ type: 'library' })).find((item) => item.id === id)
  const categoryFor = async (id) => (await savedItem(id))?.classification.effective.category_id
  try {
    await execute({
      type: 'save_settings',
      args: { settings: { ...previousSettings, library_path: library, language: 'zh-Hans', theme: 'dark' } },
    })
    const policy = {
      version: 1,
      revision: previousPolicy.revision,
      enabled: true,
      category_folders: true,
      fetch_missing_metadata: false,
      categories: ['old', 'new'].map((id) => ({
        id,
        name: id === 'old' ? '原分类' : '新分类',
        media_kind: 'movie',
        path: [id],
        enabled: true,
        labels: [id],
      })),
      rules: [],
      fallbacks: { movie: 'old' },
      aliases: {},
    }
    const active = (await execute({ type: 'save_classification_policy', args: { policy } })).policy
    for (const [index, name] of ['One', 'Two'].entries()) {
      const path = join(library, `${name}.mkv`)
      await writeFile(path, `preserved classification source ${name}`)
      const media = {
        id: 951000 + index,
        kind: 'movie',
        title: `分类影片 ${name}`,
        original_title: '',
        year: '2026',
        overview: '',
        poster: null,
        backdrop: null,
        rating: 8,
        facts: {},
      }
      const classification = (
        await execute({
          type: 'preview_classification',
          args: { request: { policy: active, media, category_id: null, fetch_metadata: false } },
        })
      ).snapshot
      const item = {
        id: `native-classification-${name}`,
        media,
        path,
        classification,
        added_at: new Date().toISOString(),
        recognition: null,
        availability: 'present',
        checked_at: null,
      }
      items.push(item)
    }
    await updateFixture(page, root, items.map(libraryDocument))
    const originalMedia = (await savedItem(items[0].id)).media
    const draft = { ...active, fallbacks: { movie: 'new' } }
    const impact = await execute({
      type: 'analyze_classification_impact',
      args: { request: { policy: draft, limit: 100, fetch_metadata: false } },
    })
    assert(
      items.every(
        (item) => impact.entries.find((entry) => entry.record_id === item.id)?.proposed.effective.category_id === 'new',
      ),
    )
    assert.equal((await execute({ type: 'classification_library' })).state.policy.fallbacks.movie, 'old')
    for (const item of items) assert.equal(await categoryFor(item.id), 'old')
    await execute({ type: 'save_classification_policy', args: { policy: draft } })
    const plan = await execute({
      type: 'preview_library_classification',
      args: {
        requests: items.map((item) => ({ item_id: item.id, choice: { mode: 'keep_manual' } })),
        fetch_metadata: false,
      },
    })
    assert(plan.entries.every((entry) => entry.proposed.effective.category_id === 'new'))
    await updateFixture(page, root, [
      libraryDocument({ ...items[1], media: { ...items[1].media, title: 'Concurrent correction' } }),
    ])
    await page.reload()
    await page.getByRole('heading', { name: '总览' }).waitFor()
    await navigate(page, '媒体库')
    let panel = page.getByRole('region', { name: '更新媒体库分类', exact: true })
    await panel.locator('summary').first().click()
    await panel.getByRole('button', { name: '审核媒体库分类', exact: true }).click()
    const dialog = page.getByRole('dialog', { name: '审核媒体库分类', exact: true })
    await dialog.getByRole('button', { name: '保存 2 个文件的分类', exact: true }).click()
    await dialog
      .getByRole('alert')
      .filter({ hasText: '策略、媒体库、元数据设置、文件或已保存媒体记录已更改' })
      .waitFor()
    assert.equal(await categoryFor(items[0].id), 'old')
    await dialog.screenshot({
      path: 'test-results/native/library-classification-review-zh-Hans-dark.png',
      animations: 'disabled',
    })
    await dialog.getByRole('button', { name: '关闭', exact: true }).click()
    await updateFixture(page, root, [libraryDocument(items[1])])
    await page.reload()
    await page.getByRole('heading', { name: '总览' }).waitFor()
    await navigate(page, '媒体库')
    panel = page.getByRole('region', { name: '更新媒体库分类', exact: true })
    await panel.locator('summary').first().click()
    await panel.getByRole('button', { name: '审核媒体库分类', exact: true }).click()
    await dialog.getByRole('checkbox').last().uncheck()
    await dialog.getByRole('button', { name: '保存 1 个文件的分类', exact: true }).click()
    await dialog.getByRole('status').filter({ hasText: '已保存 1 个媒体库分类。' }).waitFor()
    const result = await execute({
      type: 'execute_library_classification',
      args: { plan_id: plan.id, item_ids: [items[0].id] },
    })
    assert.equal(result.items[0].classification.effective.category_id, 'new')
    assert.equal(result.items[0].added_at, items[0].added_at)
    assert.deepEqual(result.items[0].media, originalMedia)
    assert.equal(await categoryFor(items[1].id), 'old')
    assert.equal((await execute({ type: 'library_classification_history' })).length, 1)
    await dialog.screenshot({
      path: 'test-results/native/library-classification-complete-zh-Hans-dark.png',
      animations: 'disabled',
    })
    await dialog.getByRole('button', { name: '关闭', exact: true }).click()
    for (const item of items)
      assert.equal(
        await readFile(item.path, 'utf8'),
        `preserved classification source ${item.id.endsWith('One') ? 'One' : 'Two'}`,
      )
    console.log(
      'PASS: native read-only draft impact, published policy comparison, real classification previews, stale-record atomic rollback, review reload, explicit subset execution/idempotency/history and preserved media identities/source videos without credentials or HTTP.',
    )
  } finally {
    const current = (await execute({ type: 'classification_library' })).state.policy
    await execute({
      type: 'save_classification_policy',
      args: { policy: { ...previousPolicy, revision: current.revision } },
    })
    await execute({ type: 'save_settings', args: { settings: previousSettings } })
  }
}
