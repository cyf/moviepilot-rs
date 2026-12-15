import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { mkdtemp, readdir, rm } from 'node:fs/promises'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { basename, dirname, join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { updateFixture, writeFixture } from './fixture.mjs'
import { runNativeSmoke } from './harness.mjs'
import { navigate } from './navigate.mjs'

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

// Actual Tauri IPC, RSS XML and Transmission HTTP. The deliberately empty local
// mapping proves that recording acceptance does not pretend to verify audio.
// Only a newly allocated RSS credential is created; deleting the feed removes it.
export async function smokeRecordingSubscriptions(page, waitForNative, profileRoot) {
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
  const originalFeeds = await execute({ type: 'rss_feeds' })
  const root = await mkdtemp(join(tmpdir(), 'moviepilot-recording-subscriptions-夜曲-'))
  const artist = { id: '10000000-0000-4000-8000-000000000091', name: 'Native Subscription Artist' }
  const fixtures = [0, 1].map((index) => {
    const name = `Unpublished recording ${index}.flac`
    const info = bencode({ name, length: 1000, 'piece length': 16384, pieces: Buffer.alloc(20, index + 1) })
    return {
      id: `50000000-0000-4000-8000-00000000009${index + 1}`,
      title: `Native subscribed 夜曲 ${index}`,
      name,
      hash: createHash('sha1').update(info).digest('hex'),
      metainfo: Buffer.concat([Buffer.from('d4:info'), info, Buffer.from('e')]),
      submitted: false,
      labels: [],
      category: false,
      absent: false,
    }
  })
  const errors = []
  const taskIds = new Set()
  let primaryFailure
  let feed, connection
  const metadata = (fixture) => ({
    id: fixture.id,
    title: fixture.title,
    length: 1500,
    video: false,
    'first-release-date': '2026',
    'artist-credit': [{ name: artist.name, artist }],
    aliases: [],
    genres: [],
    isrcs: [],
  })
  const listing = (fixture) => `${artist.name} - ${fixture.title} FLAC 24bit 192kHz`
  const server = createServer(async (request, response) => {
    try {
      const url = new URL(request.url, 'http://127.0.0.1')
      assert.equal(request.headers.authorization, undefined)
      assert.equal(request.headers.cookie, undefined)
      assert.equal(request.headers['x-api-key'], undefined)
      const send = (value) => response.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify(value))
      if (url.pathname === '/ws/2/recording')
        return send({ recordings: fixtures.map(metadata), count: fixtures.length, offset: 0 })
      const recording = fixtures.find((fixture) => url.pathname === `/ws/2/recording/${fixture.id}`)
      if (recording) return send(metadata(recording))
      if (url.pathname === '/ws/2/release') return send({ releases: [], 'release-count': 0, 'release-offset': 0 })
      if (url.pathname === '/ws/2/artist') return send({ artists: [artist], count: 1, offset: 0 })
      if (url.pathname === '/ws/2/release-group') return send({ 'release-groups': [], count: 0, offset: 0 })
      if (url.pathname === '/feed.xml') {
        response
          .writeHead(200, { 'Content-Type': 'application/rss+xml' })
          .end(
            `<rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel><title>Native recording RSS</title>${fixtures
              .map(
                (fixture, index) =>
                  `<item><guid>recording-${index}</guid><title>${listing(fixture)}</title><category>Music</category><enclosure url="${base}/recording-${index}.torrent" type="application/x-bittorrent" length="1000"/><torznab:attr name="seeders" value="12"/>${fixture.category ? '<torznab:attr name="category" value="3000"/>' : ''}</item>`,
              )
              .join('')}</channel></rss>`,
          )
        return
      }
      const torrent = fixtures.find((_, index) => url.pathname === `/recording-${index}.torrent`)
      if (torrent) return response.writeHead(200, { 'Content-Type': 'application/x-bittorrent' }).end(torrent.metainfo)
      assert.equal(url.pathname, '/transmission/rpc')
      if (request.headers['x-transmission-session-id'] !== 'recording-subscriptions') {
        response.writeHead(409, { 'X-Transmission-Session-Id': 'recording-subscriptions' }).end()
        return
      }
      const chunks = []
      for await (const chunk of request) chunks.push(chunk)
      const rpc = JSON.parse(Buffer.concat(chunks).toString())
      let result
      if (rpc.method === 'session-get') result = { 'rpc-version': 17, version: '4.0.6' }
      else if (rpc.method === 'session-stats')
        result = { downloadSpeed: 0, uploadSpeed: 0, 'current-stats': { downloadedBytes: 0, uploadedBytes: 0 } }
      else if (rpc.method === 'torrent-get')
        result = {
          torrents: fixtures
            .filter((fixture) => fixture.submitted && !fixture.absent)
            .map((fixture, index) => ({
              hashString: fixture.hash,
              name: fixture.name,
              id: 91 + index,
              status: 4,
              percentDone: 0.1,
              totalSize: 1000,
              downloadDir: '/recording-subscriptions',
              labels: fixture.labels,
              error: 0,
              rateDownload: 0,
              leftUntilDone: 900,
              metadataPercentComplete: 1,
            })),
        }
      else if (rpc.method === 'torrent-add') {
        const fixture = fixtures.find(
          (item, index) =>
            rpc.arguments.metainfo === item.metainfo.toString('base64') ||
            rpc.arguments.filename === `${base}/recording-${index}.torrent`,
        )
        assert(fixture)
        if (rpc.arguments.filename) {
          const torrent = await fetch(rpc.arguments.filename)
          assert(torrent.ok)
          assert.deepEqual(Buffer.from(await torrent.arrayBuffer()), fixture.metainfo)
        }
        assert.equal(fixture.submitted, false, 'Recording acceptance must not duplicate the remote mutation')
        assert.equal(rpc.arguments['download-dir'], '/recording-subscriptions')
        const subscriptions = await execute({ type: 'music_recording_subscriptions' })
        const subscription = subscriptions.find((item) => item.target.recording.id === fixture.id)
        assert(subscription)
        const progress = await execute({ type: 'music_recording_subscription_progress', args: { id: subscription.id } })
        const acquisitions = await execute({ type: 'music_recording_acquisitions', args: { page: 1 } })
        const acquisition = acquisitions.items.find((item) => progress.active_task_ids.includes(item.task.id))
        assert(acquisition, 'Recording subscription association must exist before external write')
        assert.equal(acquisition.target.recording.id, fixture.id)
        const { task } = acquisition
        taskIds.add(task.id)
        assert.equal(task.state, 'submitting')
        assert.equal(task.accepted_at, null)
        assert.equal(task.media, null)
        assert.equal(acquisition.review.candidate.matching.status, 'matched')
        assert.equal(acquisition.review.allow_candidate, false)
        assert.equal(acquisition.review.candidate.release.attributes.media_category, 'music')
        fixture.submitted = true
        fixture.labels = rpc.arguments.labels
        result = {
          'torrent-added': { hashString: fixture.hash, name: fixture.name, id: 91 + fixtures.indexOf(fixture) },
        }
      } else throw new Error(`Unexpected recording subscription RPC: ${rpc.method}`)
      send({ result: 'success', arguments: result, tag: rpc.tag })
    } catch (error) {
      errors.push(error)
      response.writeHead(500).end()
    }
  })
  await new Promise((done) => server.listen(0, '127.0.0.1', done))
  const base = `http://127.0.0.1:${server.address().port}`
  try {
    connection = await execute({
      type: 'save_downloader_connection',
      args: {
        config: {
          id: '',
          revision: '',
          name: 'Recording subscription NAS',
          kind: 'transmission',
          url: base,
          username: '',
          enabled: true,
          download_directory: '/recording-subscriptions',
          path_mappings: [{ remote: '/recording-subscriptions', local: root }],
        },
        password: null,
      },
    })
    await execute({
      type: 'save_rss_feed',
      args: {
        feed: {
          id: '',
          revision: '',
          name: 'Native recording RSS',
          enabled: true,
          interval_minutes: 30,
          last_run: null,
          last_error: null,
        },
        url: `${base}/feed.xml`,
      },
    })
    feed = (await execute({ type: 'rss_feeds' })).find(
      (item) => !originalFeeds.some((original) => item.id === original.id),
    )
    assert(feed)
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
      await catalog.getByRole('button', { name: new RegExp(fixture.id) }).click()
      await page
        .locator('.recording-dialog')
        .getByRole('button', {
          name: english ? 'Create recording subscription' : '创建录音订阅',
          exact: true,
        })
        .click()
      const editor = page.locator('.recording-subscription-editor')
      await editor.waitFor()
      await editor
        .getByRole('checkbox', {
          name: english ? 'Enable automatic searches and downloads' : '启用自动搜索与下载',
          exact: true,
        })
        .check()
      await editor
        .getByRole('combobox', { name: english ? 'Search and feed mode' : '搜索与订阅源模式', exact: true })
        .selectOption('rss')
      await editor
        .getByRole('checkbox', {
          name: english ? 'Follow all enabled RSS feeds' : '跟随所有已启用 RSS 订阅源',
          exact: true,
        })
        .uncheck()
      await editor.getByRole('checkbox', { name: feed.name, exact: true }).check()
      await editor
        .getByRole('combobox', { name: english ? 'Download to' : '下载到', exact: true })
        .selectOption(connection.config.id)
      await editor.getByRole('button', { name: english ? 'Save changes' : '保存设置', exact: true }).click()
      const section = page.locator('.recording-subscriptions')
      const card = section.locator('.music-subscription-card').filter({ hasText: fixture.id })
      await card.waitFor()
      const subscriptionId = await card.getAttribute('data-subscription-id')
      const initial = (await execute({ type: 'music_recording_subscriptions' })).find(
        (item) => item.id === subscriptionId,
      )
      assert.equal(initial.config.source, 'rss')
      assert.equal(initial.config.downloader_id, connection.config.id)
      await execute({ type: 'run_rss' })
      assert.equal(fixture.submitted, false, 'Text Music category cannot authorize automatic recording acquisition')
      fixture.category = true
      await execute({ type: 'run_rss' })
      assert.deepEqual(errors, [])
      await execute({ type: 'reconcile_music_recording_subscription_completions' })
      let history
      await waitForNative(async () => {
        history = await execute({
          type: 'music_recording_subscription_history',
          args: { request: { page: 1, query: fixture.title } },
        })
        return history.items.length === 1
      }, 'Accepted recording subscription did not archive')
      const record = history.items[0]
      assert.equal(record.basis, 'download_accepted')
      assert.equal(record.subscription.activation, initial.activation)
      assert.equal(record.acceptance.listing_score, 100)
      assert(record.acceptance.accepted_at)
      assert.equal(record.acceptance.task.media, null)
      assert.equal(record.acceptance.task.downloader_id, connection.config.id)
      assert.notEqual(record.acceptance.task.state, 'completed')
      assert.equal(record.subscription.target.album, undefined)
      assert.deepEqual(await readdir(root), [], 'Acceptance must not create or claim local audio files')
      await page.reload()
      await navigate(page, english ? 'Music' : '音乐')
      await page.getByRole('tab', { name: english ? 'Recording subscriptions' : '录音订阅', exact: true }).click()
      const accepted = page.locator(`.recording-completion-history [data-completion-id="${record.id}"]`)
      await accepted.waitFor()
      assert((await accepted.textContent()).includes(english ? 'Download accepted' : '下载已接受'))
      await accepted.screenshot({
        path: `test-results/native/recording-subscription-acceptance-${language}.png`,
        animations: 'disabled',
      })
      page.once('dialog', (dialog) => dialog.accept())
      await accepted.getByRole('button', { name: english ? 'Restore paused' : '恢复为暂停订阅', exact: true }).click()
      await card.waitFor()
      let restored = (await execute({ type: 'music_recording_subscriptions' })).find(
        (item) => item.id === subscriptionId,
      )
      assert.equal(restored.config.enabled, false)
      assert.notEqual(restored.activation, initial.activation)
      assert.equal(restored.best_accepted, null)
      const progress = await execute({ type: 'music_recording_subscription_progresses' })
      assert.equal(progress.find((item) => item.subscription_id === subscriptionId).best_accepted, null)
      assert.equal(await execute({ type: 'reconcile_music_recording_subscription_completions' }), 0)
      const updatedHistory = await execute({
        type: 'music_recording_subscription_history',
        args: { request: { page: 1, query: fixture.title } },
      })
      const updatedRecord = updatedHistory.items[0]
      assert(updatedRecord.restored_at)
      await execute({
        type: 'delete_music_recording_subscription_history',
        args: { id: updatedRecord.id, expected_revision: updatedRecord.revision, confirmed: true },
      })
      assert((await execute({ type: 'download_history' })).tasks.some((task) => task.id === record.acceptance.task.id))
      restored = (await execute({ type: 'music_recording_subscriptions' })).find((item) => item.id === subscriptionId)
      await execute({
        type: 'delete_music_recording_subscription',
        args: { id: restored.id, expected_revision: restored.revision },
      })
    }
    assert.deepEqual(errors, [])
    assert(fixtures.every((fixture) => fixture.submitted))
    assert.deepEqual(await execute({ type: 'secret_status' }), secrets)
    console.log(
      'PASS: native bilingual recording RSS subscriptions, authoritative categories, atomic pre-wire intent, acceptance without local files, frozen history/reload, new paused restoration activation and archive deletion preserving download tasks.',
    )
  } catch (error) {
    primaryFailure = error
    console.error('Recording subscription acceptance failure:', error, errors)
    await page
      .screenshot({ path: 'test-results/native/recording-subscription-failure.png', fullPage: true })
      .catch(() => {})
  } finally {
    try {
      if (feed) {
        await execute({ type: 'delete_rss_feed', args: { id: feed.id } })
        await updateFixture(page, profileRoot, [], [], [], [['rss_cleanup', feed.id]])
      }
      for (const fixture of fixtures) fixture.absent = true
      if (connection) {
        for (const task of (await execute({ type: 'download_history' })).tasks) {
          if (task.downloader_id === connection.config.id && !['failed', 'retired'].includes(task.state))
            taskIds.add(task.id)
        }
      }
      for (const task_id of taskIds)
        await execute({ type: 'allow_download_retry', args: { task_id, confirmed_absent: true } })
      for (const sub of await execute({ type: 'music_recording_subscriptions' })) {
        if (fixtures.some((fixture) => fixture.id === sub.target.recording.id))
          await execute({
            type: 'delete_music_recording_subscription',
            args: { id: sub.id, expected_revision: sub.revision },
          })
      }
      if (connection)
        await execute({
          type: 'delete_downloader_connection',
          args: { id: connection.config.id, revision: connection.config.revision },
        })
      assert.deepEqual(await execute({ type: 'rss_feeds' }), originalFeeds)
    } catch (error) {
      primaryFailure ??= error
      console.error('Recording subscription fixture cleanup failed:', error)
    }
    for (const cleanup of [
      async () => execute({ type: 'save_settings', args: { settings: original } }),
      async () => {
        server.closeAllConnections()
        await new Promise((done) => server.close(done))
      },
      async () => {
        const target = resolve(root)
        assert.equal(dirname(target).toLowerCase(), resolve(tmpdir()).toLowerCase())
        assert(basename(target).startsWith('moviepilot-recording-subscriptions-夜曲-'))
        await rm(target, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 })
      },
    ]) {
      try {
        await cleanup()
      } catch (error) {
        primaryFailure ??= error
        console.error('Recording subscription fixture cleanup failed:', error)
      }
    }
  }
  if (primaryFailure) throw primaryFailure
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  await runNativeSmoke(smokeRecordingSubscriptions, {
    prefix: 'recording-subscriptions',
    prepare: (profile) => writeFixture(profile, []),
  })
