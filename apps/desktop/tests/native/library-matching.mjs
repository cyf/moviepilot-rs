import assert from 'node:assert/strict'
import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { updateFixture } from './fixture.mjs'
import { navigate } from './navigate.mjs'

// Review/error handling uses real IPC and Fjall. Metadata success/authentication contracts
// use isolated Rust vaults; this native process shares the user's real credential store.
export async function smokeLibraryMatching(page, root) {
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
  const library = join(root, 'OnlineMatchingMedia')
  await mkdir(library)
  const video = join(library, '本地影片.2026.mkv')
  await writeFile(video, 'unchanged matching smoke video')
  try {
    await execute({
      type: 'save_settings',
      args: { settings: { ...previousSettings, library_path: library, language: 'zh-Hans', theme: 'dark' } },
    })
    const scan = await execute({ type: 'scan_library' })
    const file = (await execute({ type: 'library_inventory' })).files.find((file) =>
      file.path.endsWith('本地影片.2026.mkv'),
    )
    assert(file)
    const media = {
      id: 765432,
      kind: 'movie',
      title: '本地影片',
      original_title: 'Native Film',
      year: '2026',
      overview: '',
      poster: null,
      backdrop: null,
      rating: 8,
      facts: {},
    }
    const plan = {
      id: 'native-online-matches',
      root: scan.root,
      language: 'zh-Hans',
      created_at: new Date().toISOString(),
      entries: [
        {
          file_id: file.id,
          path: file.path,
          query: '本地影片',
          kind: 'movie',
          year: 2026,
          season: null,
          episodes: [],
          candidates: [media],
          recommended_id: media.id,
          truncated: false,
          replaces: null,
          error: null,
        },
      ],
    }
    const policy = (await execute({ type: 'classification_library' })).state.policy
    // A changed provider address rejects confirmation before reading the OS vault or HTTP.
    const saved = {
      plan,
      metadata_url: `${previousSettings.tmdb_url}/changed`,
      policy_revision: policy.revision,
      accepted: { [file.id]: { file, previous: null } },
    }
    await updateFixture(page, root, [['library_match_plans', plan.id, saved]])
    await page.reload()
    await page.getByRole('heading', { name: '总览' }).waitFor()
    await navigate(page, '媒体库')
    let panel = page.getByRole('region', { name: '识别已扫描文件', exact: true })
    await panel.locator('summary').first().click()
    await panel.getByRole('button', { name: '审核在线匹配', exact: true }).click()
    const dialog = page.getByRole('dialog', { name: '审核在线匹配', exact: true })
    await dialog.getByRole('button', { name: '保存 1 个媒体身份', exact: true }).click()
    await dialog
      .getByRole('alert')
      .filter({ hasText: '文件、身份、媒体库目录、元数据连接、语言或分类规则已更改' })
      .waitFor()
    assert.equal((await execute({ type: 'library_match_plans' })).length, 1)
    assert.equal((await execute({ type: 'library_match_history' })).length, 0)
    assert.equal(
      (await execute({ type: 'library_inventory' })).files.find((f) => f.id === file.id).library_item_id,
      null,
    )
    const rejected = await page.evaluate(
      async (args) => {
        try {
          await window.__TAURI_INTERNALS__.invoke('execute', {
            generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
            command: { type: 'execute_library_matches', args },
          })
          return null
        } catch (error) {
          return error
        }
      },
      { plan_id: plan.id, selections: [{ file_id: file.id, media_id: 1, season: null, episodes: [] }] },
    )
    assert.equal(rejected.code, 'library_match_selection')
    await dialog.screenshot({
      path: 'test-results/native/library-matching-review-zh-Hans-dark.png',
      animations: 'disabled',
    })
    await dialog.getByRole('button', { name: '关闭', exact: true }).click()
    await page.reload()
    await page.getByRole('heading', { name: '总览' }).waitFor()
    await navigate(page, '媒体库')
    panel = page.getByRole('region', { name: '识别已扫描文件', exact: true })
    await panel.locator('summary').first().click()
    await panel.getByRole('button', { name: '审核在线匹配', exact: true }).waitFor()
    page.once('dialog', (dialog) => void dialog.accept())
    await panel.getByRole('button', { name: '丢弃匹配审核', exact: true }).click()
    await panel.getByText('已保存的匹配审核', { exact: true }).waitFor({ state: 'detached' })
    assert.equal((await execute({ type: 'library_match_plans' })).length, 0)
    assert.equal(await readFile(video, 'utf8'), 'unchanged matching smoke video')
    console.log(
      'PASS: native online-match review persistence, stale connection rejection before credential/HTTP access, forged candidate rejection, explicit discard and preserved source video.',
    )
  } finally {
    await execute({ type: 'save_settings', args: { settings: previousSettings } })
  }
}
