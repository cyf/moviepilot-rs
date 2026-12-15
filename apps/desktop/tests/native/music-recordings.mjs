import assert from 'node:assert/strict'
import { mkdir } from 'node:fs/promises'
import { createServer } from 'node:http'
import { navigate } from './navigate.mjs'

export async function smokeMusicRecordings(page, waitForNative) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const original = await execute({ type: 'get_settings' })
  const vault = await execute({ type: 'secret_status' })
  const subscriptions = await execute({ type: 'music_subscriptions' })
  const artistId = '10000000-0000-4000-8000-000000000071'
  const albumId = '20000000-0000-4000-8000-000000000071'
  const preferredId = '30000000-0000-4000-8000-000000000071'
  const editionId = '30000000-0000-4000-8000-000000000072'
  const recordingId = '50000000-0000-4000-8000-000000000071'
  const trackId = '40000000-0000-4000-8000-000000000071'
  const artist = { id: artistId, name: 'Native 录音人', 'sort-name': 'Native Recording Artist' }
  const credits = [{ name: artist.name, artist }]
  const recording = {
    id: recordingId,
    title: 'Native 录音',
    length: 245000,
    video: false,
    disambiguation: 'Studio master',
    'first-release-date': '2001-02',
    'artist-credit': credits,
    isrcs: ['USNAT2600001'],
    aliases: [{ name: 'Recording 别名' }],
    genres: [{ name: 'Classical' }],
    relations: [{ type: 'conductor', artist: { id: artistId, name: 'Native 指挥' } }],
  }
  const album = {
    id: albumId,
    title: 'Native 录音专辑',
    'artist-credit': credits,
    'primary-type': 'Album',
    'first-release-date': '2002-03-04',
  }
  const edition = (id) => ({
    id,
    title: id === editionId ? 'Native 特定版本' : 'Native 默认版本',
    status: 'Official',
    date: '2026-10-01',
    country: 'CN',
    packaging: 'Jewel Case',
    'artist-credit': credits,
    'release-group': album,
    media: [{ position: 1, format: 'CD', 'track-count': 1 }],
  })
  const calls = []
  const server = createServer((request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1')
    calls.push({ path: url.pathname, query: Object.fromEntries(url.searchParams), headers: request.headers })
    response.setHeader('Content-Type', 'application/json')
    const send = (value) => response.end(JSON.stringify(value))
    const offset = Number(url.searchParams.get('offset') ?? 0)
    if (url.pathname === '/ws/2/recording') {
      if (url.searchParams.get('query') === 'broken') return send({ recordings: 'invalid', count: 1, offset })
      return send({ recordings: [recording], count: 26, offset })
    }
    if (url.pathname === `/ws/2/recording/${recordingId}`) return send(recording)
    if (url.pathname === '/ws/2/release')
      return send({
        releases: url.searchParams.has('recording') ? [edition(editionId)] : [edition(preferredId), edition(editionId)],
        'release-count': url.searchParams.has('recording') ? 26 : 2,
        'release-offset': offset,
      })
    if (url.pathname === `/ws/2/release-group/${albumId}`) return send({ ...album, releases: [edition(preferredId)] })
    if ([`/ws/2/release/${editionId}`, `/ws/2/release/${preferredId}`].includes(url.pathname)) {
      const id = url.pathname.split('/').at(-1)
      return send({
        ...edition(id),
        media: [
          {
            position: 1,
            format: 'CD',
            'track-count': 1,
            tracks: [{ id: trackId, title: recording.title, number: '1', position: 1, length: 245000, recording }],
          },
        ],
      })
    }
    // The existing catalog still loads when entering the Music page.
    if (url.pathname === '/ws/2/artist') return send({ artists: [artist], count: 1, offset })
    if (url.pathname === '/ws/2/release-group') return send({ 'release-groups': [album], count: 1, offset })
    response.statusCode = 404
    send({ error: 'Unexpected recording fixture request' })
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const base = `http://127.0.0.1:${server.address().port}/ws/2`
  const artwork = (route) => route.fulfill({ status: 404, body: '' })
  await page.route('https://coverartarchive.org/**', artwork)
  try {
    await mkdir('test-results/native', { recursive: true })
    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      await execute({
        type: 'save_settings',
        args: { settings: { ...original, musicbrainz_url: base, language, theme: english ? 'light' : 'dark' } },
      })
      const detail = await execute({ type: 'music_recording', args: { id: recordingId } })
      assert.equal(detail.id, recordingId)
      assert.equal(detail.length_seconds, 245)
      assert.equal(detail.first_release_date, '2001-02')
      assert.deepEqual(detail.metadata.isrcs, ['USNAT2600001'])
      assert.deepEqual(detail.aliases, ['Recording 别名'])
      assert.deepEqual(detail.genres, ['Classical'])
      const contexts = await execute({ type: 'music_recording_releases', args: { id: recordingId, page: 2 } })
      assert.equal(contexts.recording_id, recordingId)
      assert.equal(contexts.releases[0].album.id, albumId)
      assert.equal(contexts.releases[0].release.id, editionId)
      assert.equal(contexts.pages, 2)
      await page.reload()
      await navigate(page, english ? 'Music' : '音乐')
      await page
        .getByRole('combobox', { name: english ? 'Browse music' : '浏览音乐', exact: true })
        .selectOption('recordings')
      const catalog = page.getByRole('region', { name: english ? 'Recordings' : '录音', exact: true })
      const search = catalog.getByRole('textbox', { name: english ? 'Search recordings' : '搜索录音', exact: true })
      await search.fill('Native 录音 & artist')
      await search.press('Enter')
      const row = catalog.locator('.recording-result')
      await row.waitFor()
      assert((await row.getAttribute('aria-label')).includes(recordingId))
      await search.fill('unsent draft')
      await catalog.getByRole('button', { name: english ? 'Next' : '下一页', exact: true }).click()
      await waitForNative(
        () =>
          catalog
            .locator('.music-detail-pagination')
            .textContent()
            .then((text) => /2\s*\/\s*2|2 of 2|第 2 页/.test(text)),
        'Recording paging did not retain the applied query',
      )
      assert(calls.some((call) => call.query.query === 'Native 录音 & artist' && call.query.offset === '25'))
      await row.click()
      const dialog = page.locator('.recording-dialog')
      await dialog.waitFor({ state: 'visible' })
      await dialog.getByText('USNAT2600001', { exact: true }).waitFor()
      await dialog.getByText('Recording 别名', { exact: true }).waitFor()
      await dialog.getByText('Native 指挥', { exact: true }).waitFor()
      const releases = dialog.getByRole('region', {
        name: english ? 'Releases containing this recording' : '收录此录音的发行版本',
        exact: true,
      })
      await releases.locator('.recording-release').waitFor()
      await releases.getByRole('button', { name: english ? 'Next' : '下一页', exact: true }).click()
      await waitForNative(
        () =>
          releases
            .locator('.music-detail-pagination')
            .textContent()
            .then((text) => /2\s*\/\s*2|2 of 2|第 2 页/.test(text)),
        'Recording release contexts did not page',
      )
      await page.screenshot({ path: `test-results/native/music-recordings-${language}.png` })
      await releases.locator('.recording-release').click()
      const albumDialog = page.getByRole('dialog', { name: english ? 'Album details' : '专辑详情', exact: true })
      await albumDialog.waitFor({ state: 'visible' })
      await albumDialog.locator('.music-track-list').getByText(recording.title, { exact: true }).waitFor()
      assert.equal(await albumDialog.locator('.music-edition-identifier dd').textContent(), editionId)
      const exact = await execute({ type: 'music_album_edition', args: { id: albumId, release_id: editionId } })
      assert.equal(exact.release_id, editionId)
      assert.equal(exact.tracks[0].id, trackId)
      assert.equal(exact.tracks[0].recording_id, recordingId)
      assert.notEqual(exact.tracks[0].id, exact.tracks[0].recording_id)
      assert.equal(
        await albumDialog
          .getByRole('button', { name: english ? 'Find releases' : '查找资源', exact: true })
          .isEnabled(),
        true,
      )
      await albumDialog.getByRole('button', { name: english ? 'Close' : '关闭', exact: true }).click()
      await page
        .getByRole('combobox', { name: english ? 'Browse music' : '浏览音乐', exact: true })
        .selectOption('recordings')
      await search.fill('broken')
      await search.press('Enter')
      await catalog.getByRole('alert').waitFor()
      assert(
        (await row.getAttribute('aria-label')).includes(recordingId),
        'Failed searches must retain existing results',
      )
    }
    assert.deepEqual(await execute({ type: 'music_subscriptions' }), subscriptions)
    assert.deepEqual(await execute({ type: 'secret_status' }), vault)
    assert(calls.some((call) => call.query.recording === recordingId && call.query.offset === '25'))
    assert(calls.every((call) => !call.headers.authorization && !call.headers.cookie))
    console.log(
      'PASS: native bilingual recording search/paging, aliases/genres/credits/ISRC, exact-edition context navigation and failure retention through real Rust/IPC without subscription or vault writes.',
    )
  } finally {
    await execute({ type: 'save_settings', args: { settings: original } })
    await page.unroute('https://coverartarchive.org/**', artwork)
    await new Promise((resolve) => server.close(resolve))
    await page.reload()
  }
}
