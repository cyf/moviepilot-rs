import assert from 'node:assert/strict'
import { realpathSync, statSync } from 'node:fs'
import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { navigate } from './navigate.mjs'

const realPath = (value) => {
  for (const resolve of [realpathSync.native, realpathSync]) {
    try {
      return resolve(value)
    } catch {}
  }
  return value
}
const pathKey = (value) =>
  realPath(value)
    .replaceAll('\\', '/')
    .replace(/^\/\/\?\//, '')
    .toLowerCase()
const fileKey = (value) => {
  try {
    const stats = statSync(value)
    return `${stats.dev}:${stats.ino}`
  } catch {
    return null
  }
}
const samePath = (left, right) => {
  if (pathKey(left) === pathKey(right)) return true
  const leftKey = fileKey(left)
  return leftKey !== null && leftKey === fileKey(right)
}

// All identification uses real local NFO files and IPC. No TMDB account or vault writes.
export async function smokeNfoImports(page, waitForNative, root) {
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
  const library = join(root, 'NfoMedia'),
    season = join(library, 'Show', 'Season 00')
  await mkdir(season, { recursive: true })
  const movie = (title) =>
    `<movie><title>${title}</title><uniqueid type="imdb">tt0876501</uniqueid><year>2026</year><plot>本地电影剧情</plot><genre>Drama</genre></movie>`
  const film = join(library, 'Native.NFO.Movie.mkv'),
    filmNfo = join(library, 'Native.NFO.Movie.nfo'),
    show = join(season, 'Native.NFO.Specials.mkv')
  await writeFile(film, 'preserved movie source')
  await writeFile(filmNfo, movie('Native NFO 影片'))
  await writeFile(show, 'preserved episode source')
  await writeFile(
    join(season, 'Native.NFO.Specials.nfo'),
    [2, 4]
      .map(
        (episode) =>
          `<episodedetails><title>Special ${episode}</title><season>0</season><episode>${episode}</episode><uniqueid type="tmdb">${976500 + episode}</uniqueid></episodedetails>`,
      )
      .join('\n'),
  )
  await writeFile(
    join(library, 'Show', 'tvshow.nfo'),
    '<tvshow><title>Native NFO 节目</title><uniqueid type="tmdb">876502</uniqueid><year>2025</year><plot>节目剧情</plot></tvshow>',
  )
  await writeFile(join(library, 'Missing.Sidecar.mkv'), 'video without sidecar')
  try {
    await execute({ type: 'save_settings', args: { settings: { ...settings, library_path: library } } })
    await page.reload()
    await page.getByRole('heading', { name: '总览' }).waitFor()
    await navigate(page, '媒体库')
    await page.getByRole('button', { name: '扫描媒体库', exact: true }).click()
    await page.getByText('3 个存在 · 0 个缺失 · 0 个无法访问 · 3 个待识别', { exact: true }).waitFor()
    let panel = page.getByRole('region', { name: '导入 NFO 匹配', exact: true })
    await panel.locator('summary').first().click()
    await panel.getByRole('button', { name: '选择本页', exact: true }).click()
    await panel.getByRole('button', { name: '读取 NFO 文件（3）', exact: true }).click()
    let dialog = page.getByRole('dialog', { name: '审核 NFO 匹配', exact: true })
    await dialog.getByText(/IMDb tt0876501/).waitFor()
    await dialog.getByText('第 0 季：第 2, 4 集', { exact: true }).waitFor()
    const first = (await execute({ type: 'nfo_import_plans' }))[0]
    assert.equal(first.entries.length, 3)
    assert.equal(first.entries.filter((entry) => entry.error_code === 'nfo_missing').length, 1)
    const candidate = first.entries.find((entry) => entry.media?.kind === 'tv')
    assert.equal(candidate.media.id, 876502)
    assert.deepEqual(candidate.episodes, [2, 4])
    assert.equal(candidate.sources.length, 2)
    assert(!(await execute({ type: 'library' })).some((item) => samePath(item.path, film) || samePath(item.path, show)))
    await dialog.screenshot({ path: 'test-results/native/nfo-import-preview-zh-Hans-dark.png', animations: 'disabled' })
    await dialog.getByRole('button', { name: '取消', exact: true }).click()
    // The preview survives UI reload before confirmation.
    await page.reload()
    await page.getByRole('heading', { name: '总览' }).waitFor()
    await navigate(page, '媒体库')
    panel = page.getByRole('region', { name: '导入 NFO 匹配', exact: true })
    await panel.locator('summary').first().click()
    await panel.getByRole('button', { name: '审核 NFO 匹配', exact: true }).click()
    dialog = page.getByRole('dialog', { name: '审核 NFO 匹配', exact: true })
    await writeFile(filmNfo, movie('Native NFO 修改后的影片'))
    await dialog.getByRole('button', { name: '确认 2 个匹配', exact: true }).click()
    await dialog.getByRole('alert').filter({ hasText: '所选匹配均未导入' }).waitFor()
    assert(!(await execute({ type: 'library' })).some((item) => samePath(item.path, film) || samePath(item.path, show)))
    await dialog.getByRole('button', { name: '取消', exact: true }).click()
    page.once('dialog', (dialog) => void dialog.accept())
    await panel.getByRole('button', { name: '丢弃预览', exact: true }).click()
    await panel.getByRole('button', { name: '选择本页', exact: true }).click()
    await panel.getByRole('button', { name: '读取 NFO 文件（3）', exact: true }).click()
    await dialog.getByRole('button', { name: '确认 2 个匹配', exact: true }).waitFor()
    const fresh = (await execute({ type: 'nfo_import_plans' }))[0]
    assert(fresh, 'Fresh NFO preview was not persisted before review')
    await dialog.getByRole('button', { name: '确认 2 个匹配', exact: true }).click()
    await dialog.getByRole('status').filter({ hasText: '已导入 2 个匹配。' }).waitFor()
    await dialog.getByRole('button', { name: '关闭', exact: true }).click()
    const imported = (await execute({ type: 'library' })).filter(
      (item) => samePath(item.path, film) || samePath(item.path, show),
    )
    assert.equal(imported.length, 2)
    const savedMovie = imported.find((item) => samePath(item.path, film)).media
    assert.equal(savedMovie.title, 'Native NFO 修改后的影片')
    assert.equal(savedMovie.provider, 'imdb')
    assert.equal(savedMovie.imdb_id, 'tt0876501')
    assert.equal(imported.find((item) => samePath(item.path, show)).media.id, 876502)
    assert.deepEqual(imported.find((item) => samePath(item.path, show)).recognition.episodes, [2, 4])
    const replay = await execute({
      type: 'execute_nfo_import',
      args: {
        plan_id: fresh.id,
        file_ids: fresh.entries.filter((entry) => !entry.error_code).map((entry) => entry.file_id),
      },
    })
    assert.deepEqual(replay.items.map((item) => item.id).sort(), imported.map((item) => item.id).sort())
    assert.equal(await readFile(film, 'utf8'), 'preserved movie source')
    assert.equal(await readFile(show, 'utf8'), 'preserved episode source')
    await page.reload()
    await page.getByRole('heading', { name: '总览' }).waitFor()
    await navigate(page, '媒体库')
    panel = page.getByRole('region', { name: '导入 NFO 匹配', exact: true })
    await panel.locator('summary').first().click()
    await panel.getByText('NFO 导入历史', { exact: true }).waitFor()
    await panel.locator('summary').filter({ hasText: '已导入 2 个匹配。' }).click()
    await panel.getByText(/Native NFO 修改后的影片 · IMDb tt0876501/).waitFor()
    await waitForNative(
      async () => (await execute({ type: 'nfo_import_plans' })).length === 0,
      'Consumed NFO preview remained pending',
    )
    assert.equal((await execute({ type: 'nfo_import_history' })).length, 1)
    await panel.screenshot({ path: 'test-results/native/nfo-import-history-zh-Hans-dark.png', animations: 'disabled' })
    console.log(
      'PASS: native offline NFO preview/review, movie and exact multi-episode show identities, missing-sidecar isolation, stale-batch rejection, saved review/reload, atomic confirmation/idempotency/history and unchanged video sources without TMDB or OS-vault fixture writes.',
    )
  } finally {
    await execute({ type: 'save_settings', args: { settings } })
  }
}
