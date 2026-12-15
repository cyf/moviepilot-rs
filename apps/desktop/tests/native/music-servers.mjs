import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { navigate } from './navigate.mjs'

// The loopback fixture uses anonymous access to avoid writes to the shared OS vault.
export async function smokeMusicServers(page, waitForNative, albumId, releaseId, english) {
  const execute = (command) =>
    page.evaluate(async (command) => {
      try {
        return await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        })
      } catch (error) {
        throw Error(`${command.type}: ${JSON.stringify(error)}`)
      }
    }, command)
  const previous = await execute({ type: 'get_settings' })
  const previousSecrets = await execute({ type: 'secret_status' })
  const previousConnections = await execute({ type: 'media_server_connections' })
  const target = await execute({ type: 'music_acquisition_target', args: { album_id: albumId, release_id: releaseId } })
  const acquisitionsBefore = await execute({ type: 'music_acquisitions', args: { page: 1 } })
  const name = 'Native 音乐服务器'
  const remoteAlbumId = 'native-music-album'
  const libraryId = 'native-music-library'
  const albumTitle = target.album.title
  const artistName = target.release.artist_name || target.album.artist_name
  const album = {
    Id: remoteAlbumId,
    Type: 'MusicAlbum',
    Name: albumTitle,
    ProductionYear: 2026,
    Artists: [artistName],
    AlbumArtists: [{ Name: artistName }],
    ChildCount: target.release.track_count,
    ProviderIds: { MusicBrainzAlbum: releaseId, MusicBrainzReleaseGroup: albumId },
    Path: `/Remote/音乐/${albumTitle}`,
  }
  const tracks = target.tracks.map((track, index) => ({
    Id: `native-server-track-${index + 1}`,
    Type: 'Audio',
    Name: `Native 服务器曲目 ${index + 1}`,
    ProductionYear: 2026,
    Album: albumTitle,
    AlbumId: remoteAlbumId,
    Artists: [artistName],
    AlbumArtists: [{ Name: artistName }],
    ParentIndexNumber: track.disc_number,
    IndexNumber: track.position,
    ProviderIds: {
      MusicBrainzAlbum: releaseId,
      MusicBrainzReleaseGroup: albumId,
      MusicBrainzTrack: track.recording_id,
      MusicBrainzReleaseTrack: track.id,
    },
    Path: `/Remote/音乐/${albumTitle}/Disc ${track.disc_number}/${track.position}.flac`,
    MediaStreams: [{ Type: 'Audio', Codec: 'flac', SampleRate: 96000, BitDepth: 24, BitRate: 900000, Channels: 2 }],
  }))
  assert.equal(target.tracks_complete, true)
  assert.equal(target.release.track_count, 2)
  assert.equal(tracks.length, 2)
  const calls = [],
    errors = [],
    isolatedConnections = []
  let config, subscription, completion
  const server = createServer((request, response) => {
    try {
      const url = new URL(request.url, 'http://127.0.0.1')
      calls.push({ method: request.method, path: url.pathname, query: Object.fromEntries(url.searchParams) })
      assert.equal(request.headers['x-emby-token'] || '', '')
      let result
      if (url.pathname === '/System/Info') result = { Id: 'native-music-server', ServerName: name }
      else if (url.pathname === '/Users') result = []
      else if (url.pathname === '/Library/VirtualFolders')
        result = [{ ItemId: libraryId, Name: 'Native 音乐库', CollectionType: 'music', Locations: ['/Remote/音乐'] }]
      else if (url.pathname === '/Items') {
        assert.equal(url.searchParams.get('ParentId'), libraryId)
        assert.equal(url.searchParams.get('StartIndex'), '0')
        const kind = url.searchParams.get('IncludeItemTypes')
        assert(['MusicAlbum', 'Audio'].includes(kind))
        const items = kind === 'MusicAlbum' ? [album] : tracks
        result = { Items: items, TotalRecordCount: items.length }
      } else if (tracks.some((track) => url.pathname === `/Items/${track.Id}/Images/Primary`)) {
        response.writeHead(404).end()
        return
      } else throw Error(`Unexpected music-server request: ${request.method} ${url.pathname}`)
      response.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8' }).end(JSON.stringify(result))
    } catch (error) {
      errors.push(error)
      response.writeHead(500).end()
    }
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  try {
    // Other smoke fixtures may leave a legacy server configured. Availability
    // must depend only on the deliberately synchronized participating snapshot.
    await execute({
      type: 'save_settings',
      args: { settings: { ...previous, media_server_sync_enabled: false } },
    })
    for (const instance of previousConnections) {
      if (!instance.config.enabled || !instance.config.sync_enabled) continue
      await execute({
        type: 'save_media_server_connection',
        args: { config: { ...instance.config, sync_enabled: false }, token: null },
      })
      isolatedConnections.push(instance.config)
    }
    const saved = await execute({
      type: 'save_media_server_connection',
      args: {
        config: {
          id: '',
          revision: '',
          name,
          kind: 'jellyfin',
          url: `http://127.0.0.1:${server.address().port}`,
          enabled: true,
          sync_enabled: true,
          sync_interval_minutes: 30,
          sync_libraries: [libraryId],
        },
        token: null,
      },
    })
    config = saved.config
    assert.equal(saved.credential_saved, false)
    await execute({ type: 'test_media_server_connection', args: { id: config.id } })
    await page.reload()
    await navigate(page, english ? 'Library' : '媒体库')
    await page.getByRole('button', { name: english ? 'Media server library' : '媒体服务器库', exact: true }).click()
    const library = page.getByRole('region', { name: english ? 'Media server library' : '媒体服务器库', exact: true })
    await library
      .getByRole('combobox', { name: english ? 'Media server connection' : '媒体服务器连接', exact: true })
      .selectOption(config.id)
    await library
      .getByRole('button', { name: english ? 'Synchronize server library' : '同步服务器媒体库', exact: true })
      .click()
    await waitForNative(async () => {
      const status = await execute({ type: 'server_library_status_on', args: { server_id: config.id } })
      return status.current && !status.syncing && status.albums === 1 && status.tracks === 2
    }, 'Native music-server snapshot did not finish')
    await library.getByRole('heading', { name: `${albumTitle} 2026`, exact: true }).waitFor()
    await library.getByRole('button', { name: english ? 'Browse tracks' : '查看曲目', exact: true }).click()
    await library.getByRole('heading', { name: 'Native 服务器曲目 1 2026', exact: true }).waitFor()
    assert.equal(await library.locator('.server-item').count(), 2)
    await library
      .locator('.server-item')
      .first()
      .getByRole('button', { name: english ? 'Server item details' : '服务器项目详情', exact: true })
      .click()
    const details = page.getByRole('dialog', { name: english ? 'Server item details' : '服务器项目详情', exact: true })
    await details.getByText(target.tracks[0].id, { exact: true }).waitFor()
    await details.getByText(target.tracks[0].recording_id, { exact: true }).waitFor()
    await details.getByText(releaseId, { exact: true }).waitFor()
    await details.getByText(/flac · 96000 Hz/).waitFor()
    await details
      .getByText(
        english
          ? 'These properties come from the server. They do not verify local files or audio quality.'
          : '这些属性来自服务器，不能验证本地文件或实测音质。',
        { exact: true },
      )
      .waitFor()
    await details.screenshot({
      path: `test-results/native/music-server-track-${english ? 'en' : 'zh-Hans'}.png`,
      animations: 'disabled',
    })
    await details.getByRole('button', { name: english ? 'Close' : '关闭', exact: true }).click()
    await page.reload()
    const items = await execute({
      type: 'server_library_items',
      args: { request: { server_id: config.id, library_id: libraryId, album_id: remoteAlbumId, page: 1 } },
    })
    assert.equal(items.total, 2)
    assert.deepEqual(
      items.items.map((item) => item.music.disc),
      [1, 2],
    )
    assert.equal(items.items[0].music.recording_id, target.tracks[0].recording_id)
    assert.equal(items.items[0].music.release_track_id, target.tracks[0].id)
    assert.equal(items.items[0].music.audio[0].sample_rate_hz, 96000)
    const presence = await execute({ type: 'music_server_presence', args: { target_id: target.id } })
    assert.equal(presence.current, true)
    assert.equal(presence.reported_present, true)
    assert.equal(presence.exact_edition_present, true)
    assert.equal(presence.sources.length, 1)
    assert.equal(presence.sources[0].server_id, config.id)
    assert.equal(presence.sources[0].albums[0].edition, 'exact')
    assert.equal(presence.sources[0].albums[0].reported_tracks, 2)
    assert.equal((await execute({ type: 'music_album_coverage', args: { target_id: target.id } })).present_tracks, 0)
    subscription = await execute({
      type: 'save_music_subscription',
      args: {
        request: {
          id: null,
          expected_revision: null,
          target_id: target.id,
          config: {
            enabled: false,
            query: 'Native remote-only album',
            source: 'search',
            source_policy: {
              site_ids: ['native-unavailable-site'],
              include_prowlarr: false,
              allow_partial: false,
              rss_feed_ids: null,
            },
            server_policy: 'album',
            allow_upgrades: false,
          },
        },
      },
    })
    await navigate(page, english ? 'Music' : '音乐')
    await page.getByRole('tab', { name: english ? 'Album subscriptions' : '专辑订阅', exact: true }).click()
    const subscriptions = page.getByRole('region', { name: english ? 'Album subscriptions' : '专辑订阅', exact: true })
    const card = subscriptions.locator(`[data-subscription-id="${subscription.id}"]`)
    const batch = subscriptions.getByRole('region', {
      name: english ? 'Subscription album availability' : '订阅专辑可用情况',
      exact: true,
    })
    const batchCard = batch.locator(`[data-batch-target-id="${target.id}"]`)
    await waitForNative(
      async () => (await batchCard.getAttribute('data-batch-state')) === 'available',
      'Album availability did not resolve to available',
    )
    await batch.getByText(english ? '1/1 current' : '1/1 个当前', { exact: false }).waitFor()
    const nativeBatch = await execute({
      type: 'music_server_album_status',
      args: { request: { target_ids: [target.id] } },
    })
    assert.equal(nativeBatch.items.length, 1)
    assert.equal(nativeBatch.items[0].current, true)
    assert.equal(nativeBatch.items[0].exact_edition_present, true)
    await batch.screenshot({
      path: `test-results/native/music-server-batch-${english ? 'en' : 'zh-Hans'}.png`,
      animations: 'disabled',
    })
    await card.getByRole('button', { name: english ? 'Resume' : '继续', exact: true }).click()
    // A scheduler tick can archive an enabled server-fulfilled subscription at
    // any point. Accept that lifecycle transition instead of requiring an
    // indefinitely active card. When still active, also exercise suppression.
    const findCompletion = async () =>
      (await execute({ type: 'music_subscription_history', args: { request: { page: 1, query: '' } } })).items.find(
        (item) => item.subscription.id === subscription.id,
      )
    let current
    await waitForNative(async () => {
      current = (await execute({ type: 'music_subscriptions' })).find((item) => item.id === subscription.id)
      return (current?.config.enabled && current.revision !== subscription.revision) || !!(await findCompletion())
    }, 'The server-fulfilled subscription did not resume or archive')
    let run
    if (current) {
      const started = await page.evaluate(async (id) => {
        try {
          return {
            job: await window.__TAURI_INTERNALS__.invoke('execute', {
              generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
              command: { type: 'start_music_subscription_search', args: { id } },
            }),
          }
        } catch (error) {
          return { error }
        }
      }, subscription.id)
      if (started.job) {
        await waitForNative(async () => {
          const history = await execute({
            type: 'music_subscription_runs',
            args: { subscription_id: subscription.id, page: 1 },
          })
          run = history.items.find((item) => item.id === started.job.id)
          return run?.state === 'completed'
        }, 'Server-reported album did not suppress the native subscription search')
        assert.equal(run.error_code, null)
        assert.equal(run.considered, 0)
        assert.equal(run.search_id, null)
        assert.deepEqual(run.submitted_task_ids, [])
        assert.equal(run.subscription.config.server_policy, 'album')
      } else {
        assert(await findCompletion(), 'Only an archived subscription may disappear before search reservation')
      }
    }
    await waitForNative(async () => {
      try {
        await execute({ type: 'reconcile_music_subscription_completions' })
      } catch (error) {
        if (!String(error.message).includes('busy')) throw error
      }
      completion = await findCompletion()
      return !!completion
    }, 'Server-fulfilled album was not moved to completion history')
    assert.equal(completion.basis, 'media_server')
    const progress = completion.progress
    assert.equal(progress.state, 'available')
    assert.equal(progress.coverage.present_tracks, 0)
    assert.equal(progress.coverage.complete, false)
    assert.equal(progress.quality.measured_tracks, 0)
    assert.equal(progress.server_presence.exact_edition_present, true)
    assert.equal(
      (await execute({ type: 'music_subscriptions' })).some((item) => item.id === subscription.id),
      false,
    )
    await page.reload()
    await navigate(page, english ? 'Music' : '音乐')
    await page.getByRole('tab', { name: english ? 'Album subscriptions' : '专辑订阅', exact: true }).click()
    const completionPanel = page.getByRole('region', {
      name: english ? 'Album completion history' : '专辑完成历史',
      exact: true,
    })
    const completedCard = completionPanel.locator(`[data-completion-id="${completion.id}"]`)
    await completedCard
      .getByText(english ? 'Reported by a media server' : '媒体服务器报告已存在', { exact: true })
      .waitFor()
    await completedCard.locator('summary').click()
    await completedCard.screenshot({
      path: `test-results/native/music-server-completion-${english ? 'en' : 'zh-Hans'}.png`,
      animations: 'disabled',
    })
    page.once('dialog', (dialog) => dialog.accept())
    await completedCard
      .getByRole('button', { name: english ? 'Restore paused' : '恢复为暂停订阅', exact: true })
      .click()
    await waitForNative(async () => {
      const restored = (await execute({ type: 'music_subscriptions' })).find((item) => item.id === subscription.id)
      return restored && !restored.config.enabled
    }, 'Server completion was not restored as a paused subscription')
    const persisted = (await execute({ type: 'music_subscriptions' })).find((item) => item.id === subscription.id)
    assert.notEqual(persisted.revision, completion.subscription.revision)
    assert.equal(persisted.config.enabled, false)
    assert.equal(persisted.config.server_policy, 'album')
    await card
      .getByRole('region', { name: english ? 'Media server availability' : '媒体服务器可用情况', exact: true })
      .getByText(english ? 'A current server reports the selected edition.' : '当前服务器报告了所选发行版本。', {
        exact: true,
      })
      .waitFor()
    await card.getByRole('heading', { name: target.release.title, exact: true }).waitFor()
    await card.screenshot({
      path: `test-results/native/music-server-presence-${english ? 'en' : 'zh-Hans'}.png`,
      animations: 'disabled',
    })
    const acquisitionsAfter = await execute({ type: 'music_acquisitions', args: { page: 1 } })
    assert.equal(acquisitionsAfter.total, acquisitionsBefore.total)
    assert.deepEqual(
      acquisitionsAfter.items.map((item) => item.id),
      acquisitionsBefore.items.map((item) => item.id),
    )
    await execute({
      type: 'delete_music_subscription',
      args: { id: persisted.id, expected_revision: persisted.revision },
    })
    const retained = await execute({
      type: 'music_subscription_runs',
      args: { subscription_id: subscription.id, page: 1 },
    })
    if (run) {
      assert(retained.items.some((item) => item.id === run.id))
      assert.equal(retained.items.find((item) => item.id === run.id).subscription.config.server_policy, 'album')
    }
    assert(calls.some((call) => call.query.IncludeItemTypes === 'MusicAlbum'))
    assert(calls.some((call) => call.query.IncludeItemTypes === 'Audio'))
    assert.deepEqual(errors, [])
    assert.deepEqual(await execute({ type: 'secret_status' }), previousSecrets)
  } finally {
    if (subscription) {
      const current = (await execute({ type: 'music_subscriptions' })).find((item) => item.id === subscription.id)
      if (current)
        await execute({
          type: 'delete_music_subscription',
          args: { id: current.id, expected_revision: current.revision },
        })
    }
    if (completion) {
      const current = (
        await execute({ type: 'music_subscription_history', args: { request: { page: 1, query: '' } } })
      ).items.find((item) => item.id === completion.id)
      if (current)
        await execute({
          type: 'delete_music_subscription_history',
          args: { id: current.id, expected_revision: current.revision, confirmed: true },
        })
    }
    if (config) {
      const current = (await execute({ type: 'media_server_connections' })).find((item) => item.config.id === config.id)
      if (current)
        await execute({
          type: 'delete_media_server_connection',
          args: { id: config.id, revision: current.config.revision },
        })
    }
    for (const original of isolatedConnections) {
      const current = (await execute({ type: 'media_server_connections' })).find(
        (item) => item.config.id === original.id,
      )
      if (current)
        await execute({
          type: 'save_media_server_connection',
          args: { config: { ...original, revision: current.config.revision }, token: null },
        })
    }
    await execute({ type: 'save_settings', args: { settings: previous } })
    await new Promise((resolve) => server.close(resolve))
    await page.reload()
  }
  console.log(
    `PASS: native ${english ? 'en/light' : 'zh-Hans/dark'} Jellyfin music inventory, album/track browsing, typed catalog/audio facts, inventory persistence after reload, remote completion basis and paused restoration without local-proof or vault changes.`,
  )
}
