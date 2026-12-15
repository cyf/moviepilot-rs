import assert from 'node:assert/strict'
import { readFile, stat } from 'node:fs/promises'
import { navigate } from './navigate.mjs'

function flacPayload(bytes) {
  assert.equal(bytes.subarray(0, 4).toString(), 'fLaC')
  let position = 4
  while (position + 4 <= bytes.length) {
    const last = (bytes[position] & 0x80) !== 0
    position += 4 + bytes.readUIntBE(position + 1, 3)
    assert(position <= bytes.length)
    if (last) return bytes.subarray(position)
  }
  throw new Error('Missing FLAC audio payload')
}

// Called before organization fixture cleanup so authoritative receipts, exact
// identity bindings and real hardlinked download sources are still available.
export async function smokeMusicTagging(page, waitForNative, organization, cover, language) {
  const english = language === 'en'
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const entry = organization.entries.find((entry) => entry.kind === 'audio')
  assert(entry)
  const original = await readFile(entry.source)
  const fileState = (path) => stat(path, { bigint: true })
  const sourceIdentity = await fileState(entry.source)
  const before = await fileState(entry.destination)
  const receipts = JSON.stringify(
    (await execute({ type: 'music_organization_plan', args: { id: organization.id } })).entries,
  )

  const noop = await execute({
    type: 'preview_music_tagging',
    args: { destination_ids: [entry.id], text_policy: 'skip', cover_policy: 'skip', cover_path: null },
  })
  assert.equal(noop.entries.length, 1)
  assert.equal(noop.entries[0].requires_write, false)
  const noopJob = await execute({
    type: 'execute_music_tagging',
    args: { plan_id: noop.id, revision: noop.revision, confirmed: true },
  })
  assert(noopJob.id)
  await waitForNative(
    async () => (await execute({ type: 'music_tagging_plan', args: { plan_id: noop.id } })).state === 'completed',
    'No-op tag plan did not complete',
  )
  assert.equal((await fileState(entry.destination)).ino, before.ino, 'No-op detached the hardlinked destination')
  assert.deepEqual(await readFile(entry.destination), original)

  await page.reload()
  await navigate(page, english ? 'Music' : '音乐')
  await page.getByRole('tab', { name: english ? 'Local library' : '本地音乐库', exact: true }).click()
  await page.getByRole('button', { name: english ? 'Music tags and covers' : '音乐标签与封面', exact: true }).click()
  let dialog = page.getByRole('dialog', { name: english ? 'Music tags and covers' : '音乐标签与封面', exact: true })
  await dialog
    .getByRole('checkbox', {
      name: english
        ? `Select organized destination: ${entry.destination}`
        : `选择已整理的目标文件：${entry.destination}`,
      exact: true,
    })
    .check()
  const textPolicy = dialog.getByRole('combobox', { name: english ? 'Audio tag policy' : '音频标签策略', exact: true })
  const coverPolicy = dialog.getByRole('combobox', {
    name: english ? 'Embedded cover policy' : '内嵌封面策略',
    exact: true,
  })
  assert.equal(await textPolicy.inputValue(), 'missing_only')
  assert.equal(await coverPolicy.inputValue(), 'missing_only')
  await dialog
    .getByRole('textbox', { name: english ? 'Local cover file (optional)' : '本地封面文件（可选）', exact: true })
    .fill(cover)
  await dialog
    .getByRole('button', { name: english ? 'Preview tags and covers' : '预览标签与封面', exact: true })
    .click()
  let review = dialog.getByRole('region', { name: english ? 'Tag and cover review' : '标签与封面审核', exact: true })
  await review.waitFor()
  const id = await review.getAttribute('data-plan-id')
  const preview = await execute({ type: 'music_tagging_plan', args: { plan_id: id } })
  assert.equal(preview.can_execute, true)
  assert.equal(preview.entries[0].requires_write, true)
  assert.equal(preview.entries[0].cover.before_count, 0)
  assert.equal(preview.entries[0].cover.after_count, 1)
  assert(preview.entries[0].changes.some((change) => change.field === 'date' && change.after[0] === '2026-01-01'))
  assert(
    !preview.entries[0].changes.some((change) => change.field === 'original_date'),
    'Invented recording date from group/edition',
  )

  // A saved preview survives reload but never executes without fresh consent.
  await page.reload()
  assert.deepEqual(await readFile(entry.destination), original)
  await navigate(page, english ? 'Music' : '音乐')
  await page.getByRole('tab', { name: english ? 'Local library' : '本地音乐库', exact: true }).click()
  await page.getByRole('button', { name: english ? 'Music tags and covers' : '音乐标签与封面', exact: true }).click()
  dialog = page.getByRole('dialog', { name: english ? 'Music tags and covers' : '音乐标签与封面', exact: true })
  await dialog
    .getByRole('button', { name: english ? `Open tag plan: ${id}` : `打开标签计划：${id}`, exact: true })
    .click()
  review = dialog.getByRole('region', { name: english ? 'Tag and cover review' : '标签与封面审核', exact: true })
  await review.waitFor()
  const write = review.getByRole('button', {
    name: english ? 'Write reviewed tags and covers' : '写入已审核的标签与封面',
    exact: true,
  })
  assert.equal(await write.isEnabled(), false)
  await review
    .getByRole('checkbox', {
      name: english
        ? 'I reviewed these exact destinations, tag changes and cover policy. Write only this saved plan.'
        : '我已核对这些确切的目标文件、标签更改与封面策略，同意仅写入此已保存计划。',
      exact: true,
    })
    .check()
  await write.click()
  let result
  await waitForNative(
    async () => {
      result = await execute({ type: 'music_tagging_plan', args: { plan_id: id } })
      if (['failed', 'review_required', 'cancelled'].includes(result.state)) throw new Error(JSON.stringify(result))
      return result.state === 'completed'
    },
    'Native reviewed tag write did not complete',
    30000,
  )
  const changed = await readFile(entry.destination)
  assert.notDeepEqual(changed, original)
  assert.deepEqual(flacPayload(changed), flacPayload(original), 'Tag writer changed encoded audio')
  assert.notEqual((await fileState(entry.destination)).ino, before.ino, 'Tag writer mutated the source inode')
  const sourceAfter = await fileState(entry.source)
  assert.equal(sourceAfter.ino, sourceIdentity.ino)
  assert.equal(sourceAfter.mode, sourceIdentity.mode)
  assert.deepEqual(await readFile(entry.source), original)
  assert.equal(
    JSON.stringify((await execute({ type: 'music_organization_plan', args: { id: organization.id } })).entries),
    receipts,
    'Tag write changed immutable organization history',
  )
  await waitForNative(
    async () => (await review.textContent()).includes(english ? 'Completed' : '已完成'),
    'Tag review did not observe completion',
  )
  await dialog.screenshot({ path: `test-results/native/music-tagging-${language}.png`, animations: 'disabled' })
  await page.keyboard.press('Escape')
  const repeated = await execute({
    type: 'preview_music_tagging',
    args: {
      destination_ids: [entry.id],
      text_policy: 'missing_only',
      cover_policy: 'missing_only',
      cover_path: cover,
    },
  })
  assert.equal(
    repeated.entries[0].requires_write,
    false,
    'Saved destination generation was not used for subsequent no-op preview',
  )
  console.log(
    `PASS: native ${language} reviewed music tags/covers, saved consent, no-op inode retention, independent replacement, exact audio payload and source/receipt preservation.`,
  )
}
