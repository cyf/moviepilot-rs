import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { readdir, readFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { basename, dirname, join } from 'node:path'
import { navigate } from './navigate.mjs'

function bencode(value) {
  if (typeof value === 'string') value = Buffer.from(value)
  if (Buffer.isBuffer(value)) return Buffer.concat([Buffer.from(`${value.length}:`), value])
  if (typeof value === 'number') return Buffer.from(`i${value}e`)
  if (Array.isArray(value)) return Buffer.concat([Buffer.from('l'), ...value.map(bencode), Buffer.from('e')])
  return Buffer.concat([
    Buffer.from('d'),
    ...Object.keys(value)
      .sort()
      .flatMap((key) => [bencode(key), bencode(value[key])]),
    Buffer.from('e'),
  ])
}

async function albumTorrent(sourceRoot) {
  const files = []
  async function collect(parts = []) {
    const entries = await readdir(join(sourceRoot, ...parts), { withFileTypes: true })
    entries.sort((left, right) => left.name.localeCompare(right.name))
    for (const entry of entries) {
      assert.equal(entry.isSymbolicLink(), false)
      const path = [...parts, entry.name]
      if (entry.isDirectory()) await collect(path)
      else if (entry.isFile()) files.push({ path, bytes: await readFile(join(sourceRoot, ...path)) })
    }
  }
  await collect()
  const payload = Buffer.concat(files.map((file) => file.bytes))
  const pieces = []
  for (let offset = 0; offset < payload.length; offset += 16384)
    pieces.push(
      createHash('sha1')
        .update(payload.subarray(offset, offset + 16384))
        .digest(),
    )
  return {
    size: payload.length,
    info: bencode({
      files: files.map((file) => ({ length: file.bytes.length, path: file.path })),
      name: basename(sourceRoot),
      'piece length': 16384,
      pieces: Buffer.concat(pieces),
    }),
  }
}

// A public Nexus listing and credential-free Transmission keep this acceptance
// fixture independent of the shared OS vault. The audio and catalog are supplied
// by the organization fixture so coverage can be checked before and after writes.
export async function beginMusicAcquisition(page, { sourceRoot, groupId, releaseId }) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const { info, size } = await albumTorrent(sourceRoot)
  const metainfo = Buffer.concat([Buffer.from('d4:info'), info, Buffer.from('e')])
  const hash = createHash('sha1').update(info).digest('hex')
  const title = 'Edition artist - Fixture Edition 日本版 2026 FLAC 24bit 96kHz'
  const calls = []
  const errors = []
  let labels = ['moviepilot'],
    submitted = false,
    absent = false
  let connection, site, task, target
  const server = createServer(async (request, response) => {
    try {
      const url = new URL(request.url, 'http://127.0.0.1')
      assert.equal(request.headers.authorization, undefined)
      assert.equal(request.headers.cookie, undefined)
      assert.equal(request.headers['x-api-key'], undefined)
      if (url.pathname === '/torrents.php') {
        response
          .writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' })
          .end(
            `<table class="torrents"><tr><th>Name</th><th>Size</th><th>Seeders</th></tr><tr><td><a href="details.php?id=73">${title}</a><a href="download.php?id=73">Download</a></td><td>${size} B</td><td>12</td></tr></table>`,
          )
        return
      }
      if (url.pathname === '/download.php') {
        response.writeHead(200, { 'Content-Type': 'application/x-bittorrent' }).end(metainfo)
        return
      }
      assert.equal(url.pathname, '/transmission/rpc')
      if (request.headers['x-transmission-session-id'] !== 'music-acquisition') {
        response.writeHead(409, { 'X-Transmission-Session-Id': 'music-acquisition' }).end()
        return
      }
      const chunks = []
      for await (const chunk of request) chunks.push(chunk)
      const rpc = JSON.parse(Buffer.concat(chunks).toString())
      calls.push(rpc)
      let result = {}
      if (rpc.method === 'session-get') result = { 'rpc-version': 17, version: '4.0.6' }
      else if (rpc.method === 'session-stats')
        result = { downloadSpeed: 0, uploadSpeed: 0, 'current-stats': { downloadedBytes: 0, uploadedBytes: 0 } }
      else if (rpc.method === 'torrent-add') {
        assert.equal(rpc.arguments.metainfo, metainfo.toString('base64'))
        assert.equal(rpc.arguments['download-dir'], '/music-downloads')
        labels = rpc.arguments.labels
        submitted = true
        result = { 'torrent-added': { hashString: hash, name: basename(sourceRoot), id: 73 } }
      } else if (rpc.method === 'torrent-get')
        result = {
          torrents:
            submitted && !absent
              ? [
                  {
                    hashString: hash,
                    name: basename(sourceRoot),
                    status: 6,
                    percentDone: 1,
                    totalSize: size,
                    rateDownload: 0,
                    downloadDir: '/music-downloads',
                    labels,
                    error: 0,
                    leftUntilDone: 0,
                    metadataPercentComplete: 1,
                  },
                ]
              : [],
        }
      else throw Error(`Unexpected music acquisition RPC: ${rpc.method}`)
      response
        .writeHead(200, { 'Content-Type': 'application/json' })
        .end(JSON.stringify({ result: 'success', arguments: result, tag: rpc.tag }))
    } catch (error) {
      errors.push(error)
      response.writeHead(500).end()
    }
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const base = `http://127.0.0.1:${server.address().port}`
  async function cleanup() {
    try {
      if (site) await execute({ type: 'delete_site', args: { id: site.config.id } })
      absent = true
      if (task) await execute({ type: 'allow_download_retry', args: { task_id: task.id, confirmed_absent: true } })
      if (connection)
        await execute({
          type: 'delete_downloader_connection',
          args: { id: connection.config.id, revision: connection.config.revision },
        })
    } finally {
      server.closeAllConnections()
      await new Promise((resolve) => server.close(resolve))
    }
    assert.deepEqual(errors, [])
  }
  try {
    connection = await execute({
      type: 'save_downloader_connection',
      args: {
        config: {
          id: '',
          revision: '',
          name: 'Music NAS 音乐',
          kind: 'transmission',
          url: base,
          username: '',
          enabled: true,
          download_directory: '/music-downloads',
          path_mappings: [{ remote: '/music-downloads', local: dirname(sourceRoot) }],
        },
        password: null,
      },
    })
    site = await execute({
      type: 'save_site',
      args: {
        config: {
          id: '',
          name: 'Music public fixture',
          url: base,
          kind: 'nexus_php',
          enabled: true,
          downloader_id: connection.config.id,
        },
        credential: null,
      },
    })
    target = await execute({ type: 'music_acquisition_target', args: { album_id: groupId, release_id: releaseId } })
    assert.equal(target.release.id, releaseId)
    const policy = {
      qualities: ['hires'],
      format_pattern: '^flac$',
      min_bit_depth: 24,
      min_sample_rate_hz: 96000,
      min_bitrate_bps: null,
    }
    const result = await execute({
      type: 'search_music_resources',
      args: { target_id: target.id, query: null, policy },
    })
    assert.deepEqual(result.policy, policy)
    const candidate = result.candidates.find((candidate) => candidate.release.title === title)
    assert(candidate, JSON.stringify(result))
    assert.equal(candidate.edition, 'unproven')
    assert.equal(candidate.release.download_url, '')
    assert.equal(candidate.audio.lossless, true)
    assert.equal(candidate.audio.sample_rate_hz, 96000)
    assert.equal(candidate.matching.status, 'matched')
    assert.equal(candidate.policy_evaluation.accepted, true)
    assert.equal(candidate.audio.quality, 'hires')
    const route = await execute({
      type: 'download_destination',
      args: {
        release_id: candidate.release.guid,
        downloader_id: null,
        download_directory: null,
      },
    })
    assert.equal(route.downloader_id, connection.config.id)
    const submission = await execute({
      type: 'submit_music_resource',
      args: {
        target_id: target.id,
        release_id: candidate.release.guid,
        directory: null,
        downloader_id: null,
        expected_destination: route.fingerprint,
        expected_search: result.id,
        allow_candidate: false,
      },
    })
    const recorded = (await execute({ type: 'music_acquisitions', args: { page: 1 } })).items.find(
      (item) => item.id === submission.id,
    )
    assert.equal(recorded.review.search_id, result.id)
    assert.deepEqual(recorded.review.policy, policy)
    assert.equal(recorded.review.candidate.matching.status, 'matched')
    assert.equal(recorded.review.candidate.edition, 'unproven')
    assert.equal(recorded.review.candidate.release.download_url, '')
    task = recorded.task
    assert(task)
    assert.equal(task.media, null)
    assert.equal(task.downloader_id, connection.config.id)
    await execute({ type: 'reconcile_downloads' })
    task = (await execute({ type: 'music_acquisitions', args: { page: 1 } })).items.find(
      (item) => item.id === task.id,
    )?.task
    assert.equal(task.state, 'completed')
    const source = await execute({ type: 'music_download_source', args: { task_id: task.id } })
    assert.equal(source.target_id, target.id)
    assert.equal(source.is_directory, true)
    assert.equal(basename(source.path), basename(sourceRoot))
    assert.equal(source.path, source.scan_root)
    const before = await execute({ type: 'music_album_coverage', args: { target_id: target.id } })
    assert.equal(before.present_tracks, 0)
    assert.equal(before.complete, false)
    assert.equal(calls.filter((call) => call.method === 'torrent-add').length, 1)
    return {
      target,
      task,
      cleanup,
      async checkCoverage(expected) {
        const coverage = await execute({ type: 'music_album_coverage', args: { target_id: target.id } })
        assert.equal(coverage.present_tracks, expected)
        assert.equal(coverage.complete, expected === target.tracks.length)
        return coverage
      },
      async openFiles(language, waitForNative) {
        const english = language === 'en'
        await navigate(page, english ? 'Music' : '音乐')
        await page
          .getByRole('button', { name: english ? 'Album download history' : '专辑下载记录', exact: true })
          .click()
        const dialog = page.getByRole('dialog', {
          name: english ? 'Album resources and local coverage' : '专辑资源与本地覆盖',
          exact: true,
        })
        const row = dialog.locator(`[data-acquisition-id="${task.id}"]`)
        await row
          .getByRole('button', {
            name: english
              ? 'Review recorded edition: Fixture Edition 日本版'
              : '审核记录中的发行版本：Fixture Edition 日本版',
            exact: true,
          })
          .click()
        const coverage = await execute({ type: 'music_album_coverage', args: { target_id: target.id } })
        const coveragePanel = dialog.getByRole('region', {
          name: english ? 'Local edition coverage' : '本地版本覆盖',
          exact: true,
        })
        await coveragePanel
          .getByText(
            english
              ? `${coverage.present_tracks} present · ${coverage.missing_tracks} missing from the reviewed track list`
              : `已存在 ${coverage.present_tracks} 首 · 已审核曲目中缺少 ${coverage.missing_tracks} 首`,
            { exact: true },
          )
          .waitFor()
        await coveragePanel.scrollIntoViewIfNeeded()
        await dialog.screenshot({
          path: `test-results/native/music-acquisition-coverage-${language}.png`,
          animations: 'disabled',
        })
        const requirements = dialog.getByRole('group', {
          name: english ? 'Audio requirements' : '音频要求',
          exact: true,
        })
        await requirements
          .getByRole('textbox', {
            name: english ? 'Codec pattern (regular expression)' : '编码匹配表达式（正则表达式）',
            exact: true,
          })
          .fill('^flac$')
        const depth = requirements.getByRole('spinbutton', {
          name: english ? 'Minimum listed bit depth' : '最低标注位深',
          exact: true,
        })
        await depth.fill('32')
        await requirements
          .getByRole('spinbutton', {
            name: english ? 'Minimum listed sample rate (kHz)' : '最低标注采样率（kHz）',
            exact: true,
          })
          .fill('96')
        const search = dialog.getByRole('button', {
          name: english ? 'Search album resources' : '搜索专辑资源',
          exact: true,
        })
        await search.click()
        const resource = dialog.locator('[data-resource-id]').filter({ hasText: title })
        await resource.getByText(english ? 'Audio requirements not met' : '未满足音频要求', { exact: true }).waitFor()
        assert.equal(await resource.getAttribute('data-match-status'), 'matched')
        assert.equal(await resource.getByRole('button').isDisabled(), true)
        assert.equal(calls.filter((call) => call.method === 'torrent-add').length, 1)
        await depth.fill('24')
        await search.click()
        await resource.getByText(english ? 'Audio requirements passed' : '已通过音频要求', { exact: true }).waitFor()
        assert.equal(await resource.getAttribute('data-policy-accepted'), 'true')
        await resource.getByText(english ? 'Edition not verified' : '尚未验证发行版本', { exact: true }).waitFor()
        await resource.getByRole('button').click()
        const downloadReview = dialog.getByRole('region', {
          name: english ? 'Review album download' : '审核专辑下载',
          exact: true,
        })
        await downloadReview
          .locator('dd')
          .filter({ hasText: /^Music NAS 音乐$/ })
          .waitFor()
        assert.equal(
          await downloadReview
            .getByRole('button', {
              name: english ? 'Submit reviewed album download' : '提交已审核专辑下载',
              exact: true,
            })
            .isEnabled(),
          true,
        )
        await downloadReview.scrollIntoViewIfNeeded()
        await dialog.screenshot({
          path: `test-results/native/music-resource-policy-${language}.png`,
          animations: 'disabled',
        })
        const saved = (await execute({ type: 'music_acquisitions', args: { page: 1 } })).items.find(
          (item) => item.id === task.id,
        )
        assert.deepEqual(saved.review.policy, policy)
        assert.equal(saved.review.search_id, result.id)
        assert.equal(calls.filter((call) => call.method === 'torrent-add').length, 1)
        await row
          .getByRole('button', { name: english ? 'Open downloaded files' : '打开已下载文件', exact: true })
          .click()
        await dialog.waitFor({ state: 'hidden' })
        const sourcePanel = page.getByRole('region', {
          name: english ? 'Completed music download files' : '已完成音乐下载文件',
          exact: true,
        })
        await sourcePanel
          .getByRole('button', { name: english ? 'Scan downloaded music' : '扫描已下载音乐', exact: true })
          .waitFor()
        const oldScan = (await execute({ type: 'music_library', args: { page: 1 } })).scan?.id
        await sourcePanel
          .getByRole('button', { name: english ? 'Scan downloaded music' : '扫描已下载音乐', exact: true })
          .click()
        await waitForNative(async () => {
          const inventory = await execute({ type: 'music_library', args: { page: 1 } })
          return inventory.scan?.id !== oldScan && inventory.scan?.state === 'completed'
        }, 'Native mapped music download scan did not complete')
        await page.screenshot({
          path: `test-results/native/music-acquisition-source-${language}.png`,
          animations: 'disabled',
        })
      },
    }
  } catch (error) {
    await cleanup()
    throw error
  }
}
