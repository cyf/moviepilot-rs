import assert from 'node:assert/strict'
import { mkdtemp, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { workspaceRoot } from '../../../../tools/workspace/paths.mjs'
import { navigate } from './navigate.mjs'

// Real Rust identification, SQLite decisions and unchanged synthetic audio.
// Metadata stays on loopback; artwork and OS-vault writes are excluded.
export async function smokeMusicRecognition(page, waitForNative) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const reject = async (command, expected = 'music_recognition_changed') => {
    const code = await page.evaluate(async (command) => {
      try {
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        })
        return null
      } catch (error) {
        return error.code
      }
    }, command)
    assert.equal(code, expected, `${command.type} did not report the expected rejection`)
  }
  const settings = await execute({ type: 'get_settings' })
  const secrets = await execute({ type: 'secret_status' })
  const root = await mkdtemp(join(tmpdir(), 'moviepilot-music-identity-夜曲-'))
  const source = join(root, 'Silence 夜曲.flac')
  const audio = await readFile(join(workspaceRoot, 'packages/core/tests/fixtures/audio/flac-16-44100.flac'))
  await writeFile(source, audio)
  const groupId = '33333333-3333-4333-8333-333333333333'
  const releaseId = '22222222-2222-4222-8222-222222222222'
  const recordingId = '11111111-1111-4111-8111-111111111111'
  const trackId = '44444444-4444-4444-8444-444444444444'
  const alternateTrack = '55555555-5555-4555-8555-555555555555'
  const longTrack = '66666666-6666-4666-8666-666666666666'
  const artist = { id: '77777777-7777-4777-8777-777777777777', name: 'Fixture Album Artist' }
  const credits = [{ name: artist.name, artist }]
  const album = {
    id: groupId,
    title: 'Fixture Album 夜曲',
    'first-release-date': '2026-01-01',
    'primary-type': 'Album',
    'artist-credit': credits,
  }
  const edition = {
    id: releaseId,
    title: album.title,
    status: 'Official',
    date: '2026-01-01',
    country: 'CN',
    packaging: 'Jewel Case',
    'release-group': { id: groupId },
    'artist-credit': credits,
    media: [
      {
        position: 2,
        format: 'CD',
        'track-count': 3,
        tracks: [
          {
            id: alternateTrack,
            title: 'Alternate silence',
            position: 1,
            number: '1',
            length: 1500,
            recording: { id: '88888888-8888-4888-8888-888888888888' },
            'artist-credit': credits,
          },
          {
            id: longTrack,
            title: 'Duration conflict',
            position: 2,
            number: '2',
            length: 180000,
            recording: { id: '99999999-9999-4999-8999-999999999999' },
            'artist-credit': credits,
          },
          {
            id: trackId,
            title: 'Silence 夜曲',
            position: 3,
            number: '3',
            length: 1500,
            recording: { id: recordingId },
            'artist-credit': [
              { name: 'Fixture Artist', artist: { ...artist, name: 'Fixture Artist' }, joinphrase: ' feat. ' },
              { name: '合作艺人', artist: { id: 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa', name: '合作艺人' } },
            ],
          },
        ],
      },
    ],
  }
  const calls = []
  const server = createServer((request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1')
    calls.push({ path: url.pathname, headers: request.headers })
    response.setHeader('Content-Type', 'application/json')
    let body
    if (url.pathname === `/ws/2/release-group/${groupId}`) body = { ...album, releases: [edition] }
    else if (url.pathname === `/ws/2/release/${releaseId}`) body = edition
    else if (url.pathname === '/ws/2/release') body = { releases: [edition], 'release-count': 1, 'release-offset': 0 }
    else if (url.pathname === '/ws/2/release-group') body = { 'release-groups': [album], count: 1, offset: 0 }
    else if (url.pathname === '/ws/2/artist') body = { artists: [], count: 0, offset: 0 }
    else {
      response.statusCode = 404
      body = { error: 'No such fixture entity' }
    }
    response.end(JSON.stringify(body))
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const endpoint = `http://127.0.0.1:${server.address().port}/ws/2`
  const coverRoute = (route) => route.abort()
  await page.route('https://coverartarchive.org/**', coverRoute)
  let fileId
  const state = () => execute({ type: 'music_recognition', args: { file_id: fileId } })
  const preview = (selectedTrack = trackId) =>
    execute({
      type: 'preview_music_recognition',
      args: { file_id: fileId, album_id: groupId, release_id: releaseId, track_id: selectedTrack },
    })
  const confirm = (review, correction = false) =>
    execute({ type: 'confirm_music_recognition', args: { review_id: review.id, confirmed: true, correction } })
  const scan = async () => {
    const job = await execute({ type: 'scan_music_library', args: { root } })
    await waitForNative(async () => {
      const inventory = await execute({ type: 'music_library', args: { page: 1 } })
      if (inventory.scan?.id !== job.id || inventory.scan.state !== 'completed') return false
      assert.equal(inventory.files.length, 1)
      fileId = inventory.files[0].id
      return true
    }, 'Native recognition fixture scan did not finish')
  }
  try {
    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      await execute({
        type: 'save_settings',
        args: { settings: { ...settings, musicbrainz_url: endpoint, language, theme: english ? 'light' : 'dark' } },
      })
      await scan()
      const candidates = await execute({
        type: 'music_recognition_candidates',
        args: { file_id: fileId, query: null, page: 1 },
      })
      assert.equal(candidates.proposals.length, 1)
      assert.equal(candidates.proposals[0].track.id, trackId)
      assert.equal(candidates.proposals[0].track.recording_id, recordingId)
      const review = await preview()
      assert.equal(review.can_confirm, true)
      assert.equal(review.requires_correction, false)
      assert.equal((await state()).binding, null)
      await reject(
        {
          type: 'confirm_music_recognition',
          args: { review_id: review.id, confirmed: false, correction: false },
        },
        'music_recognition_confirmation',
      )
      await execute({ type: 'discard_music_recognition', args: { review_id: review.id } })
      await page.reload()
      await navigate(page, english ? 'Music' : '音乐')
      await page.getByRole('tab', { name: english ? 'Local library' : '本地音乐库', exact: true }).click()
      await page
        .getByRole('button', {
          name: english ? 'Identify audio: Silence 夜曲.flac' : '识别音频：Silence 夜曲.flac',
          exact: true,
        })
        .click()
      const workingDialog = page.getByRole('dialog', {
        name: english ? 'Identify local audio' : '识别本地音频',
        exact: true,
      })
      await workingDialog
        .getByRole('button', {
          name: english ? 'Find candidates from tagged IDs' : '根据标签 ID 查找候选',
          exact: true,
        })
        .click()
      await workingDialog.locator(`button[data-track-id="${trackId}"]`).click()
      const workingReview = workingDialog.getByRole('region', {
        name: english ? 'Identity review' : '身份审核',
        exact: true,
      })
      await workingReview.waitFor()
      const uiReview = { id: await workingReview.getAttribute('data-review-id') }
      assert(uiReview.id)
      await workingReview
        .getByRole('heading', { name: english ? 'Identity review' : '身份审核', exact: true })
        .scrollIntoViewIfNeeded()
      await workingDialog.screenshot({
        path: `test-results/native/music-recognition-review-${language}.png`,
        animations: 'disabled',
      })
      await workingReview
        .getByRole('checkbox', {
          name: english ? 'I reviewed this file, edition and track.' : '我已核对文件、发行版本和曲目。',
          exact: true,
        })
        .check()
      await workingReview
        .getByRole('button', { name: english ? 'Save reviewed identity' : '保存已审核身份', exact: true })
        .click()
      await waitForNative(
        async () => Boolean((await state()).binding),
        'Reviewed identity did not save through the native UI',
      )
      const binding = (await state()).binding
      assert.equal(binding.candidate.album.id, groupId)
      assert.equal(binding.candidate.release.id, releaseId)
      assert.equal(binding.candidate.track.id, trackId)
      assert.equal(binding.candidate.track.recording_id, recordingId)
      assert.equal((await confirm(uiReview)).revision, binding.revision)
      await page.reload()
      await navigate(page, english ? 'Music' : '音乐')
      await page.getByRole('tab', { name: english ? 'Local library' : '本地音乐库', exact: true }).click()
      await page
        .getByRole('button', {
          name: english ? 'Identify audio: Silence 夜曲.flac' : '识别音频：Silence 夜曲.flac',
          exact: true,
        })
        .click()
      const dialog = page.getByRole('dialog', { name: english ? 'Identify local audio' : '识别本地音频', exact: true })
      const savedIdentity = dialog.getByRole('region', { name: english ? 'Saved identity' : '已保存身份', exact: true })
      await savedIdentity.getByText(trackId, { exact: true }).waitFor()
      await savedIdentity.getByText(recordingId, { exact: true }).waitFor()
      await waitForNative(async () => (await state()).binding?.revision === binding.revision, 'Saved identity was lost')
      await savedIdentity.scrollIntoViewIfNeeded()
      await dialog.screenshot({ path: `test-results/native/music-recognition-${language}.png`, animations: 'disabled' })
      await page.keyboard.press('Escape')
      await reject({
        type: 'delete_music_recognition',
        args: { file_id: fileId, revision: 'stale-revision', confirmed: true },
      })
      assert.equal((await state()).binding.revision, binding.revision)
      const correction = await preview(alternateTrack)
      assert.equal(correction.requires_correction, true)
      await reject(
        {
          type: 'confirm_music_recognition',
          args: { review_id: correction.id, confirmed: true, correction: false },
        },
        'music_recognition_confirmation',
      )
      const corrected = await confirm(correction, true)
      assert.equal(corrected.correction, true)
      assert.equal(corrected.candidate.track.id, alternateTrack)
      assert.equal(corrected.previous_binding_id, binding.id)
      assert.deepEqual((await state()).file.evidence.identity.recording_ids, [recordingId])
      await execute({
        type: 'delete_music_recognition',
        args: { file_id: fileId, revision: corrected.revision, confirmed: true },
      })
      assert.equal((await state()).binding, null)
      assert.deepEqual(await readFile(source), audio)
    }
    const duration = await preview(longTrack)
    assert.equal(duration.can_confirm, false)
    assert(duration.diagnostics.some((item) => item.field === 'duration' && item.status === 'conflict'))
    await reject(
      {
        type: 'confirm_music_recognition',
        args: { review_id: duration.id, confirmed: true, correction: true },
      },
      'music_recognition_blocked',
    )
    const changedEndpoint = await preview()
    await execute({
      type: 'save_settings',
      args: { settings: { ...settings, musicbrainz_url: `${endpoint}/changed` } },
    })
    await reject({
      type: 'confirm_music_recognition',
      args: { review_id: changedEndpoint.id, confirmed: true, correction: false },
    })
    await execute({ type: 'save_settings', args: { settings: { ...settings, musicbrainz_url: endpoint } } })
    const changedSource = await preview()
    await writeFile(source, Buffer.concat([audio, Buffer.from([0])]))
    await reject({
      type: 'confirm_music_recognition',
      args: { review_id: changedSource.id, confirmed: true, correction: false },
    })
    assert.equal((await state()).binding, null)
    await writeFile(source, audio)
    assert.deepEqual(await execute({ type: 'secret_status' }), secrets)
    assert(calls.length > 4)
    for (const call of calls) {
      assert(!call.headers.authorization)
      assert(!call.headers.cookie)
    }
    console.log(
      'PASS: native bilingual exact music identification, separate recording/release-track identities, durable review/confirmation/idempotency/correction/removal, duration and stale-source/endpoint rejection, unchanged source bytes and preserved OS vault.',
    )
  } finally {
    await execute({ type: 'save_settings', args: { settings } })
    await page.unroute('https://coverartarchive.org/**', coverRoute)
    await new Promise((resolve) => server.close(resolve))
    const cleanupRoot = await realpath(root)
    assert.equal(dirname(cleanupRoot).toLowerCase(), (await realpath(tmpdir())).toLowerCase())
    assert(basename(cleanupRoot).startsWith('moviepilot-music-identity-夜曲-'))
    await rm(cleanupRoot, { recursive: true, force: true })
  }
}
