import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { realpathSync } from 'node:fs'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { workspaceRoot } from '../../../../tools/workspace/paths.mjs'
import { navigate } from './navigate.mjs'

const realPathKey = (value) => {
  let resolved = value
  for (const resolve of [realpathSync.native, realpathSync]) {
    try {
      resolved = resolve(value)
      break
    } catch {}
  }
  return resolved
    .replaceAll('\\', '/')
    .replace(/^\/\/\?\//, '')
    .toLowerCase()
}

function bencode(value) {
  if (typeof value === 'string') value = Buffer.from(value)
  if (Buffer.isBuffer(value)) return Buffer.concat([Buffer.from(`${value.length}:`), value])
  if (typeof value === 'number') return Buffer.from(`i${value}e`)
  return Buffer.concat([
    Buffer.from('d'),
    ...Object.keys(value)
      .sort()
      .flatMap((key) => [bencode(key), bencode(value[key])]),
    Buffer.from('e'),
  ])
}

// Real catalog/site/downloader HTTP and typed IPC. The public Nexus and
// credential-free Transmission fixture never writes secrets to the OS vault.
export async function smokeRecordingAcquisition(page, waitForNative) {
  const execute = (command) =>
    page.evaluate(async (command) => {
      try {
        return await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        })
      } catch (error) {
        throw new Error(`${command.type}: ${JSON.stringify(error)}`)
      }
    }, command)
  const original = await execute({ type: 'get_settings' })
  const secrets = await execute({ type: 'secret_status' })
  const subscriptions = await execute({ type: 'music_subscriptions' })
  const albumHistory = await execute({ type: 'music_acquisitions', args: { page: 1 } })
  const root = await mkdtemp(join(tmpdir(), 'moviepilot-recording-acquisition-夜曲-'))
  const artist = { id: '10000000-0000-4000-8000-000000000081', name: 'Native Recording Artist' }
  const recordingIds = ['50000000-0000-4000-8000-000000000081', '50000000-0000-4000-8000-000000000082']
  const fixtures = []
  const requests = []
  const errors = []
  let connection, site
  for (const [index, recordingId] of recordingIds.entries()) {
    const name = `Native-recording-${index}.flac`
    const bytes = await readFile(join(workspaceRoot, 'packages/core/tests/fixtures/audio/flac-16-44100.flac'))
    await writeFile(join(root, name), bytes)
    const info = bencode({
      length: bytes.length,
      name,
      'piece length': 16384,
      pieces: createHash('sha1').update(bytes).digest(),
    })
    const hash = createHash('sha1').update(info).digest('hex')
    fixtures.push({
      recordingId,
      name,
      bytes,
      hash,
      labels: [],
      submitted: false,
      complete: false,
      absent: false,
      title: `Native Recording 夜曲 ${index}`,
      metainfo: Buffer.concat([Buffer.from('d4:info'), info, Buffer.from('e')]),
    })
  }
  const recording = (fixture) => ({
    id: fixture.recordingId,
    title: fixture.title,
    length: 1500,
    video: false,
    'first-release-date': '2001-02',
    'artist-credit': [{ name: artist.name, artist }],
    aliases: [],
    genres: [],
    isrcs: ['USNAT2600081'],
  })
  const listing = (fixture) => `${artist.name} - ${fixture.title} FLAC 24bit 96kHz`
  const server = createServer(async (request, response) => {
    try {
      const url = new URL(request.url, 'http://127.0.0.1')
      requests.push({ path: url.pathname, query: Object.fromEntries(url.searchParams) })
      assert.equal(request.headers.authorization, undefined)
      assert.equal(request.headers.cookie, undefined)
      assert.equal(request.headers['x-api-key'], undefined)
      const send = (value) => response.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify(value))
      if (url.pathname === '/ws/2/recording')
        return send({ recordings: fixtures.map(recording), count: fixtures.length, offset: 0 })
      const selected = fixtures.find((fixture) => url.pathname === `/ws/2/recording/${fixture.recordingId}`)
      if (selected) return send(recording(selected))
      if (url.pathname === '/ws/2/release') return send({ releases: [], 'release-count': 0, 'release-offset': 0 })
      if (url.pathname === '/ws/2/artist') return send({ artists: [artist], count: 1, offset: 0 })
      if (url.pathname === '/ws/2/release-group') return send({ 'release-groups': [], count: 0, offset: 0 })
      if (url.pathname === '/torrents.php') {
        const query = url.searchParams.get('search') ?? ''
        const fixture = fixtures.find((item) => query.includes(item.title))
        assert(fixture, `Unexpected recording site query: ${query}`)
        response
          .writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' })
          .end(
            `<table class="torrents"><tr><th>Name</th><th>Size</th><th>Seeders</th></tr><tr><td><a href="details.php?id=${fixtures.indexOf(fixture) + 81}">${listing(fixture)}</a><a href="download.php?id=${fixtures.indexOf(fixture) + 81}">Download</a></td><td>${fixture.bytes.length} B</td><td>12</td></tr></table>`,
          )
        return
      }
      if (url.pathname === '/download.php') {
        const fixture = fixtures[Number(url.searchParams.get('id')) - 81]
        assert(fixture)
        response.writeHead(200, { 'Content-Type': 'application/x-bittorrent' }).end(fixture.metainfo)
        return
      }
      assert.equal(url.pathname, '/transmission/rpc')
      if (request.headers['x-transmission-session-id'] !== 'recording-acquisition') {
        response.writeHead(409, { 'X-Transmission-Session-Id': 'recording-acquisition' }).end()
        return
      }
      const chunks = []
      for await (const chunk of request) chunks.push(chunk)
      const rpc = JSON.parse(Buffer.concat(chunks).toString())
      let result
      if (rpc.method === 'session-get') result = { 'rpc-version': 17, version: '4.0.6' }
      else if (rpc.method === 'session-stats')
        result = { downloadSpeed: 0, uploadSpeed: 0, 'current-stats': { downloadedBytes: 0, uploadedBytes: 0 } }
      else if (rpc.method === 'torrent-add') {
        const fixture = fixtures.find((item) => rpc.arguments.metainfo === item.metainfo.toString('base64'))
        assert(fixture)
        assert.equal(fixture.submitted, false, 'A recording must not be submitted twice')
        assert.equal(rpc.arguments['download-dir'], '/recording-downloads')
        const history = await execute({ type: 'music_recording_acquisitions', args: { page: 1 } })
        const journal = history.items.find((item) => item.target.recording.id === fixture.recordingId)
        assert(journal, 'Recording identity must be journaled before the downloader mutation')
        assert.equal(journal.task.state, 'submitting')
        assert.equal(journal.task.media, null)
        assert.equal(journal.review.allow_candidate, true)
        taskIds.add(journal.task.id)
        fixture.labels = rpc.arguments.labels
        fixture.submitted = true
        result = {
          'torrent-added': { hashString: fixture.hash, name: fixture.name, id: fixtures.indexOf(fixture) + 81 },
        }
      } else if (rpc.method === 'torrent-get')
        result = {
          torrents: fixtures
            .filter((fixture) => fixture.submitted && !fixture.absent)
            .map((fixture) => ({
              hashString: fixture.hash,
              name: fixture.name,
              status: fixture.complete ? 6 : 4,
              percentDone: fixture.complete ? 1 : 0.5,
              totalSize: fixture.bytes.length,
              rateDownload: 0,
              downloadDir: '/recording-downloads',
              labels: fixture.labels,
              error: 0,
              leftUntilDone: fixture.complete ? 0 : Math.ceil(fixture.bytes.length / 2),
              metadataPercentComplete: 1,
            })),
        }
      else throw new Error(`Unexpected recording RPC: ${rpc.method}`)
      send({ result: 'success', arguments: result, tag: rpc.tag })
    } catch (error) {
      errors.push(error)
      response.writeHead(500).end()
    }
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const base = `http://127.0.0.1:${server.address().port}`
  const taskIds = new Set()
  try {
    connection = await execute({
      type: 'save_downloader_connection',
      args: {
        config: {
          id: '',
          revision: '',
          name: 'Recording NAS 录音',
          kind: 'transmission',
          url: base,
          username: '',
          enabled: true,
          download_directory: '/recording-downloads',
          path_mappings: [{ remote: '/recording-downloads', local: root }],
        },
        password: null,
      },
    })
    site = await execute({
      type: 'save_site',
      args: {
        config: {
          id: '',
          name: 'Recording public fixture',
          url: base,
          kind: 'nexus_php',
          enabled: true,
          downloader_id: connection.config.id,
        },
        credential: null,
      },
    })
    for (const [index, language] of ['en', 'zh-Hans'].entries()) {
      const english = language === 'en'
      const fixture = fixtures[index]
      await execute({
        type: 'save_settings',
        args: {
          settings: {
            ...original,
            musicbrainz_url: `${base}/ws/2`,
            prowlarr_url: '',
            language,
            theme: english ? 'light' : 'dark',
          },
        },
      })
      await page.reload()
      await navigate(page, english ? 'Music' : '音乐')
      await page
        .getByRole('combobox', { name: english ? 'Browse music' : '浏览音乐', exact: true })
        .selectOption('recordings')
      const catalog = page.getByRole('region', { name: english ? 'Recordings' : '录音', exact: true })
      await catalog
        .getByRole('textbox', { name: english ? 'Search recordings' : '搜索录音', exact: true })
        .fill(fixture.title)
      await catalog.getByRole('button', { name: english ? 'Search' : '搜索', exact: true }).click()
      await catalog.getByRole('button', { name: new RegExp(fixture.recordingId) }).click()
      await page
        .locator('.recording-dialog')
        .getByRole('button', {
          name: english ? 'Find recording resources' : '查找录音资源',
          exact: true,
        })
        .click()
      const dialog = page.locator('.recording-acquisition-dialog')
      await dialog.locator('.recording-acquisition-target').waitFor()
      const targetId = await dialog.locator('.recording-acquisition-target').getAttribute('data-target-id')
      assert((await dialog.locator('.recording-acquisition-target').textContent()).includes(fixture.recordingId))
      await dialog
        .getByRole('button', { name: english ? 'Search recording resources' : '搜索录音资源', exact: true })
        .click()
      const candidate = dialog.locator('.recording-resource').filter({ hasText: listing(fixture) })
      await candidate.waitFor()
      await candidate.getByRole('button').click()
      const review = dialog.locator('.recording-download-review')
      const submit = review.getByRole('button', {
        name: english ? 'Submit reviewed recording download' : '提交已审核录音下载',
        exact: true,
      })
      assert.equal(await submit.isDisabled(), true)
      await review
        .getByRole('checkbox', {
          name: english
            ? 'I reviewed the unresolved recording match and want to download this candidate.'
            : '我已审核尚未确定的录音匹配，并确认下载此候选资源。',
          exact: true,
        })
        .check()
      await waitForNative(() => submit.isEnabled(), 'Recording destination and consent did not enable submission')
      assert((await review.textContent()).includes('/recording-downloads'))
      await page.screenshot({ path: `test-results/native/recording-acquisition-review-${language}.png` })
      await submit.click()
      await waitForNative(async () => {
        const history = await execute({ type: 'music_recording_acquisitions', args: { page: 1 } })
        return history.items.some(
          (item) => item.target.id === targetId && ['awaiting', 'downloading'].includes(item.task.state),
        )
      }, 'Recording submission did not persist accepted download state')
      let history = await execute({ type: 'music_recording_acquisitions', args: { page: 1 } })
      const item = history.items.find((item) => item.target.id === targetId)
      assert.equal(item.target.recording.id, fixture.recordingId)
      assert.equal(item.task.downloader_id, connection.config.id)
      assert.equal(item.task.media, null)
      assert.equal(item.target.album, undefined)
      assert.equal(item.target.release, undefined)
      assert.equal(item.review.candidate.matching.status, 'candidate')
      assert(item.review.candidate.matching.reasons.includes('category_unverified'))
      assert.equal(item.review.candidate.audio.bit_depth, 24)
      assert.equal(item.review.candidate.release.download_url, '')
      const frozenReview = JSON.stringify(item.review)
      fixture.complete = true
      await dialog
        .getByRole('button', { name: english ? 'Check recording downloads' : '检查录音下载', exact: true })
        .click()
      await waitForNative(async () => {
        history = await execute({ type: 'music_recording_acquisitions', args: { page: 1 } })
        return history.items.find((entry) => entry.id === item.id)?.task.state === 'completed'
      }, 'Recording completion was not observed from its original downloader')
      assert.equal(JSON.stringify(history.items.find((entry) => entry.id === item.id).review), frozenReview)
      await page.reload()
      await navigate(page, english ? 'Music' : '音乐')
      await page
        .getByRole('combobox', { name: english ? 'Browse music' : '浏览音乐', exact: true })
        .selectOption('recordings')
      await page
        .getByRole('button', { name: english ? 'Recording download history' : '录音下载记录', exact: true })
        .click()
      const row = page.locator(`.recording-history-row[data-acquisition-id="${item.id}"]`)
      await row.waitFor()
      assert((await row.textContent()).includes(fixture.recordingId))
      await row.getByRole('button', { name: english ? 'Open downloaded files' : '打开已下载文件', exact: true }).click()
      const source = page.getByRole('region', {
        name: english ? 'Completed music download files' : '已完成音乐下载文件',
        exact: true,
      })
      await source.waitFor()
      assert((await source.textContent()).includes(fixture.name))
      const resolved = await execute({ type: 'music_download_source', args: { task_id: item.task.id } })
      assert.equal(resolved.target_id, targetId)
      assert.equal(resolved.is_directory, false)
      assert.equal(realPathKey(resolved.path), realPathKey(join(root, fixture.name)))
      const oldScan = (await execute({ type: 'music_library', args: { page: 1 } })).scan?.id
      await source
        .getByRole('button', { name: english ? 'Scan downloaded music' : '扫描已下载音乐', exact: true })
        .click()
      await waitForNative(async () => {
        const library = await execute({ type: 'music_library', args: { page: 1 } })
        return (
          library.scan?.id !== oldScan &&
          library.scan?.state === 'completed' &&
          library.files.some((file) => file.path.endsWith(fixture.name))
        )
      }, 'Recording downloaded-file scan did not finish')
      const library = await execute({ type: 'music_library', args: { page: 1 } })
      const file = library.files.find((file) => file.path.endsWith(fixture.name))
      assert.equal(file.evidence.properties.bit_depth, 16, 'Listing claims must not replace measured stream evidence')
      assert.deepEqual(await readFile(join(root, fixture.name)), fixture.bytes)
      await page.screenshot({ path: `test-results/native/recording-acquisition-files-${language}.png` })
    }
    assert.deepEqual(errors, [])
    assert.deepEqual(await execute({ type: 'secret_status' }), secrets)
    assert.deepEqual(await execute({ type: 'music_subscriptions' }), subscriptions)
    assert.deepEqual(await execute({ type: 'music_acquisitions', args: { page: 1 } }), albumHistory)
    assert(requests.filter((request) => request.path === '/torrents.php').length >= 2)
    assert(!requests.some((request) => request.path.startsWith('/ws/2/release-group/')))
    console.log(
      'PASS: native bilingual standalone recording discovery/search/review, explicit category consent, journal before real torrent-file submission, observed completion, immutable SQLite history/reload, original downloader mappings and read-only measured FLAC scans without album identities, source edits or OS-vault fixture writes.',
    )
  } finally {
    try {
      if (site) await execute({ type: 'delete_site', args: { id: site.config.id } })
      for (const fixture of fixtures) fixture.absent = true
      for (const task_id of taskIds)
        await execute({ type: 'allow_download_retry', args: { task_id, confirmed_absent: true } })
      if (connection)
        await execute({
          type: 'delete_downloader_connection',
          args: { id: connection.config.id, revision: connection.config.revision },
        })
    } finally {
      try {
        await execute({ type: 'save_settings', args: { settings: original } })
      } finally {
        server.closeAllConnections()
        await new Promise((resolve) => server.close(resolve))
        await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 })
      }
    }
  }
}
