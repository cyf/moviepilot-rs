import assert from 'node:assert/strict'
import { navigate } from './navigate.mjs'

// Reuse the organization fixture's scanned tagged FLACs and loopback catalog.
// Start through the real UI; inspect authoritative SQLite results through IPC.
export async function smokeMusicBatchRecognition(page, waitForNative, fixture) {
  const { settings, endpoint, groupId, releaseId, files, tracks, metadataReads } = fixture
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const bindings = new Map()
  let previousRunId
  for (const language of ['en', 'zh-Hans']) {
    const english = language === 'en'
    const title = english ? 'Identify selected audio' : '识别所选音频'
    const localLibrary = english ? 'Local library' : '本地音乐库'
    const historyTitle = english ? 'Album identification history' : '专辑识别历史'
    const matched = english ? 'Identities saved' : '已保存身份'
    const outcome = english ? 'Identity saved automatically' : '已保留现有匹配身份'
    await execute({
      type: 'save_settings',
      args: { settings: { ...settings, musicbrainz_url: endpoint, language, theme: english ? 'light' : 'dark' } },
    })
    await page.reload()
    await navigate(page, english ? 'Music' : '音乐')
    assert.equal(await page.locator('html').getAttribute('lang'), language)
    assert.equal(await page.locator('html').getAttribute('data-theme'), english ? 'light' : 'dark')
    await page.getByRole('tab', { name: localLibrary, exact: true }).click()
    const library = page.getByRole('region', { name: localLibrary, exact: true })
    for (const track of tracks)
      await library
        .getByRole('checkbox', {
          name: english
            ? `Select audio for organization: ${track.title}.flac`
            : `选择要整理的音频：${track.title}.flac`,
          exact: true,
        })
        .check()
    await library.getByRole('button', { name: title, exact: true }).click()
    let dialog = page.getByRole('dialog', { name: title, exact: true })
    const before = metadataReads()
    await dialog
      .getByRole('button', { name: english ? 'Start automatic identification' : '开始自动识别', exact: true })
      .click()
    let result = dialog.getByRole('region', {
      name: english ? 'Album identification result' : '专辑识别结果',
      exact: true,
    })
    await result.waitFor()
    const runId = await result.getAttribute('data-run-id')
    assert(runId)
    assert.notEqual(runId, previousRunId, 'Identifying again must create a distinct saved run')
    previousRunId = runId
    let run
    await waitForNative(
      async () => {
        run = await execute({ type: 'music_batch_recognition', args: { id: runId } })
        if (run.status !== 'running' && run.status !== 'matched') throw new Error(JSON.stringify(run))
        return run.status === 'matched'
      },
      'Native automatic album identification did not finish',
      15000,
    )
    assert.equal(run.job.id, runId)
    assert.equal(run.job.kind, 'music_recognition')
    assert.equal(run.job.state, 'completed')
    assert.equal(run.error_code, null)
    assert(run.finished_at)
    assert.equal(run.selected.album.id, groupId)
    assert.equal(run.selected.release.id, releaseId)
    assert.equal(run.selected.release.artist_name, 'Edition artist')
    assert.equal(run.selected.release.disc_count, 2)
    assert.deepEqual(
      run.candidates.map((candidate) => candidate.release.id),
      [releaseId],
    )
    assert.deepEqual(run.files.map((file) => file.file_id).sort(), tracks.map((track) => track.fileId).sort())
    await result.getByRole('heading', { name: matched, exact: true }).waitFor()
    for (const track of tracks) {
      const file = run.files.find((file) => file.file_id === track.fileId)
      const scanned = files.find((file) => file.id === track.fileId)
      assert(scanned)
      assert.equal(file.path, scanned.path)
      assert.equal(file.status, english ? 'identified' : 'reused')
      const binding = file.binding
      assert(binding?.id)
      assert(binding.revision)
      assert.equal(binding.file_id, track.fileId)
      assert.equal(binding.source_signature, scanned.signature)
      assert.equal(binding.correction, false)
      assert.equal(binding.previous_binding_id, null)
      assert.equal(binding.candidate.album.id, groupId)
      assert.equal(binding.candidate.release.id, releaseId)
      assert.equal(binding.candidate.release.artist_name, 'Edition artist')
      assert.equal(binding.candidate.release.disc_count, 2)
      assert.equal(binding.candidate.track.id, track.id)
      assert.equal(binding.candidate.track.recording_id, track.recording)
      assert.equal(binding.candidate.track.disc_number, track.disc)
      assert.equal(binding.candidate.track.position, 1)
      assert.equal(binding.candidate.source, 'automatic')
      assert.equal(binding.candidate.reason, 'album_alignment')
      if (english) bindings.set(track.fileId, binding)
      else assert.deepEqual(binding, bindings.get(track.fileId), 'Reidentification changed a saved identity')
      const current = await execute({ type: 'music_recognition', args: { file_id: track.fileId } })
      assert.equal(current.binding_stale, false)
      assert.deepEqual(current.binding, binding)
      const card = result.locator(`[data-file-id="${track.fileId}"]`)
      await card.getByText(outcome, { exact: true }).waitFor()
      await card.locator('summary').click()
      for (const id of [groupId, releaseId, track.id, track.recording])
        await card.getByText(id, { exact: true }).waitFor()
    }
    assert.equal(metadataReads() - before, 2, 'Exact album identification must use only two catalog detail reads')
    await dialog.evaluate((element) => {
      element.scrollTop = 0
    })
    await dialog.screenshot({
      path: `test-results/native/music-batch-recognition-${language}.png`,
      animations: 'disabled',
    })

    await page.reload()
    await navigate(page, english ? 'Music' : '音乐')
    const libraryTab = page.getByRole('tab', { name: localLibrary, exact: true })
    await libraryTab.evaluate((tab) => tab.scrollIntoView({ block: 'center' }))
    await libraryTab.click()
    await page.getByRole('button', { name: historyTitle, exact: true }).click()
    dialog = page.getByRole('dialog', { name: title, exact: true })
    await dialog
      .getByRole('button', {
        name: english ? `Open identification: ${runId}` : `打开识别记录：${runId}`,
        exact: true,
      })
      .click()
    result = dialog.locator(`[data-run-id="${runId}"]`)
    await result.getByRole('heading', { name: matched, exact: true }).waitFor()
    assert.deepEqual(await execute({ type: 'music_batch_recognition', args: { id: runId } }), run)
    for (const track of tracks) {
      const current = await execute({ type: 'music_recognition', args: { file_id: track.fileId } })
      assert.equal(current.binding_stale, false)
      assert.deepEqual(current.binding, bindings.get(track.fileId))
    }
    assert.equal(metadataReads() - before, 2, 'Reloading persisted identification unexpectedly requested metadata')
    await page.keyboard.press('Escape')
    await dialog.waitFor({ state: 'hidden' })
  }
  console.log(
    'PASS: native English/light and zh-Hans/dark automatic album identification, exact multi-disc track/recording bindings, SQLite history/reload and reused binding IDs/revisions.',
  )
}
