import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { pathToFileURL } from 'node:url'
import { runNativeSmoke } from './harness.mjs'
import { smokeMusicServers } from './music-servers.mjs'
import { navigate } from './navigate.mjs'

// Real IPC and configured loopback MusicBrainz wire responses. No metadata
// requests or fixture credentials reach external services or the OS vault.
export async function smokeMusic(page, waitForNative) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const reject = (command) =>
    page.evaluate(async (command) => {
      try {
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        })
        return 'unexpected_success'
      } catch (error) {
        return error.code
      }
    }, command)
  const settings = await execute({ type: 'get_settings' })
  const secretStatus = await execute({ type: 'secret_status' })
  const artistId = '10000000-0000-4000-8000-000000000001'
  const albumId = '20000000-0000-4000-8000-000000000001'
  const releaseId = '30000000-0000-4000-8000-000000000001'
  const editionId = '30000000-0000-4000-8000-000000000002'
  const lastEditionId = '30000000-0000-4000-8000-000000000003'
  const foreignEditionId = '30000000-0000-4000-8000-000000000004'
  const secondAlbumId = '20000000-0000-4000-8000-000000000002'
  const secondReleaseId = '30000000-0000-4000-8000-000000000005'
  const artist = {
    id: artistId,
    name: 'Native 音乐人',
    'sort-name': 'Music, Native',
    country: 'CN',
    disambiguation: 'Native fixture',
  }
  const album = {
    id: albumId,
    title: 'Native 专辑',
    'first-release-date': '2026-10-01',
    'primary-type': 'Album',
    'artist-credit': [{ name: artist.name, artist }],
  }
  const calls = []
  const chartPath = '/listenbrainz/stats/sitewide/release-groups'
  let failSearch = false
  let failEdition = false
  const edition = (id, title) => ({
    id,
    title,
    status: 'Official',
    date: '2026-10-01',
    country: 'CN',
    packaging: 'Jewel Case',
    'release-group': { id: albumId },
    media: [{ format: 'CD', 'track-count': id === editionId ? 2 : 3 }],
  })
  const server = createServer((request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1')
    calls.push({ path: url.pathname, query: Object.fromEntries(url.searchParams), headers: request.headers })
    response.setHeader('Content-Type', 'application/json')
    const send = (value) => response.end(JSON.stringify(value))
    if (url.pathname === chartPath) return send({ payload: { release_groups: [] } })
    if (url.pathname === '/musicbrainz/ws/2/artist')
      return send({ artists: [artist], count: 1, offset: Number(url.searchParams.get('offset') ?? 0) })
    if (url.pathname === '/musicbrainz/ws/2/release-group') {
      if (url.searchParams.has('artist')) {
        const offset = Number(url.searchParams.get('offset') ?? 0)
        const single = url.searchParams.get('type') === 'single'
        return send({
          'release-groups': [
            single
              ? { ...album, id: secondAlbumId, title: 'Native 单曲', 'primary-type': 'Single' }
              : offset === 25
                ? { ...album, id: secondAlbumId, title: 'Native 第二张' }
                : album,
          ],
          'release-group-count': url.searchParams.get('limit') === '100' ? 120 : single ? 1 : 26,
          'release-group-offset': offset,
        })
      }
      if (failSearch)
        return send({
          'release-groups': [{ id: 'invalid', title: 'Invalid' }],
          count: 1,
          offset: Number(url.searchParams.get('offset') ?? 0),
        })
      return send({ 'release-groups': [album], count: 26, offset: Number(url.searchParams.get('offset') ?? 0) })
    }
    if (url.pathname === `/musicbrainz/ws/2/artist/${artistId}`) return send(artist)
    if (url.pathname === `/musicbrainz/ws/2/release-group/${albumId}`)
      return send({ ...album, releases: [edition(releaseId, 'Native 标准版')] })
    if (url.pathname === `/musicbrainz/ws/2/release-group/${secondAlbumId}`)
      return send({
        ...album,
        id: secondAlbumId,
        title: 'Native 第二张',
        releases: [{ ...edition(secondReleaseId, 'Native 第二张发行版'), 'release-group': { id: secondAlbumId } }],
      })
    if (url.pathname === `/musicbrainz/ws/2/release/${secondReleaseId}`)
      return send({
        ...edition(secondReleaseId, 'Native 第二张发行版'),
        'release-group': { id: secondAlbumId },
        media: [
          {
            position: 1,
            format: 'CD',
            'track-count': 1,
            tracks: [
              {
                id: '40000000-0000-4000-8000-000000000006',
                position: 1,
                number: '1',
                title: 'Native 第二张曲目',
                length: 180000,
                recording: { id: '50000000-0000-4000-8000-000000000006' },
              },
            ],
          },
        ],
      })
    if (url.pathname === '/musicbrainz/ws/2/release') {
      const offset = Number(url.searchParams.get('offset') ?? 0)
      return send({
        releases:
          offset === 25
            ? [edition(lastEditionId, 'Native 第三版')]
            : [edition(releaseId, 'Native 标准版'), edition(editionId, 'Native 双碟版')],
        'release-count': 26,
        'release-offset': offset,
      })
    }
    if (url.pathname === `/musicbrainz/ws/2/release/${foreignEditionId}`)
      return send({ ...edition(foreignEditionId, 'Other album'), 'release-group': { id: secondAlbumId }, media: [] })
    if (url.pathname === `/musicbrainz/ws/2/release/${editionId}`) {
      if (failEdition)
        return send({ ...edition(editionId, 'Native 双碟版'), 'release-group': { id: secondAlbumId }, media: [] })
      return send({
        ...edition(editionId, 'Native 双碟版'),
        media: [1, 2].map((disc) => ({
          position: disc,
          format: 'CD',
          'track-count': 1,
          tracks: [
            {
              id: `40000000-0000-4000-8000-00000000000${disc + 2}`,
              position: 1,
              number: '1',
              title: disc === 1 ? 'Native 双碟第一首' : 'Native 双碟第二首',
              length: 180000,
              recording: { id: `50000000-0000-4000-8000-00000000000${disc}`, title: 'Recording title' },
              'artist-credit': [{ name: artist.name, artist }],
            },
          ],
        })),
      })
    }
    if (url.pathname === `/musicbrainz/ws/2/release/${releaseId}`)
      return send({
        ...edition(releaseId, 'Native 标准版'),
        id: releaseId,
        'release-group': { id: albumId },
        media: [
          {
            position: 1,
            format: 'CD',
            'track-count': 3,
            tracks: [
              {
                id: '40000000-0000-4000-8000-000000000001',
                position: 1,
                number: '1',
                title: 'Native 第一首',
                length: 245000,
                recording: { id: '50000000-0000-4000-8000-000000000003' },
              },
              {
                id: '40000000-0000-4000-8000-000000000002',
                position: 2,
                number: '2',
                title: 'Native 未知时长',
                length: null,
              },
            ],
          },
        ],
      })
    response.statusCode = 404
    send({ error: 'Unexpected native music request' })
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const base = `http://127.0.0.1:${server.address().port}/musicbrainz/ws/2`
  const coverRoute = (route) => route.fulfill({ status: 404, body: '' })
  await page.route('https://coverartarchive.org/**', coverRoute)
  try {
    for (const args of [
      { query: '', page: 1 },
      { query: ' ', page: 1 },
      { query: 'x', page: 0 },
      { query: 'x', page: 501 },
      { query: '人'.repeat(201), page: 1 },
    ])
      assert.equal(await reject({ type: 'music_search', args }), 'music_query')
    for (const type of ['music_album', 'music_artist'])
      assert.equal(await reject({ type, args: { id: '../invalid' } }), 'music_id')
    for (const type of ['music_album_releases', 'music_artist_albums'])
      assert.equal(await reject({ type, args: { id: albumId, page: 0, album_type: null } }), 'music_query')
    assert.equal(
      await reject({ type: 'music_album_edition', args: { id: albumId, release_id: '../invalid' } }),
      'music_id',
    )
    assert.equal(calls.length, 0)
    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      await execute({
        type: 'save_settings',
        args: {
          settings: {
            ...settings,
            musicbrainz_url: base,
            listenbrainz_url: new URL('/listenbrainz', base).href,
            douban_url: '',
            theaudiodb_url: '',
            language,
            theme: english ? 'light' : 'dark',
          },
        },
      })
      await page.reload()
      assert.equal(
        await reject({ type: 'music_album_edition', args: { id: albumId, release_id: foreignEditionId } }),
        'music_response',
      )
      await navigate(page, english ? 'Music' : '音乐')
      const region = page.getByRole('region', { name: english ? 'Music' : '音乐', exact: true })
      await region.getByRole('tab', { name: english ? 'Catalog' : '在线目录', exact: true }).click()
      const query = region.getByRole('textbox', {
        name: english ? 'Search artists or albums…' : '搜索音乐人或专辑…',
        exact: true,
      })
      await query.fill('Native & 音乐')
      await region.getByRole('button', { name: english ? 'Search' : '搜索', exact: true }).click()
      await region
        .getByRole('heading', {
          name: english ? 'Music matching “Native & 音乐”' : '与“Native & 音乐”匹配的音乐',
          exact: true,
        })
        .waitFor()
      await query.fill('unapplied draft')
      await region.getByRole('button', { name: english ? 'Next' : '下一页', exact: true }).click()
      await region.getByText(english ? 'Page 2 of 2' : '第 2 / 2 页', { exact: true }).waitFor()
      const searchCall = calls
        .filter((call) => call.path.endsWith('/release-group') && call.query.query === 'Native & 音乐')
        .at(-1)
      assert.equal(searchCall.query.offset, '25')
      await page.screenshot({
        path: `test-results/native/music-browse-${language}-${english ? 'light' : 'dark'}.png`,
        animations: 'disabled',
      })
      await region
        .getByRole('button', { name: english ? 'Open album: Native 专辑' : '打开专辑：Native 专辑', exact: true })
        .click()
      const albumDialog = page.getByRole('dialog', { name: english ? 'Album details' : '专辑详情', exact: true })
      await albumDialog.getByText('Native 第一首', { exact: true }).waitFor()
      assert.equal(await albumDialog.getByText('4:05', { exact: true }).count(), 1)
      await albumDialog
        .getByText(
          english
            ? 'This release has an incomplete track listing. The provider may return only part of a large release.'
            : '此版本的曲目列表不完整，来源可能仅返回大型发行版本的一部分。',
          { exact: true },
        )
        .waitFor()
      assert.equal(await albumDialog.locator('.music-track-list li').count(), 2)
      const editions = albumDialog.getByRole('region', {
        name: english ? 'Album editions' : '专辑发行版本',
        exact: true,
      })
      const editionPager = editions.getByRole('navigation', {
        name: english ? 'Album editions' : '专辑发行版本',
        exact: true,
      })
      await editions.getByRole('button', { name: /Native 标准版/ }).waitFor()
      await editionPager.getByRole('button', { name: english ? 'Next' : '下一页', exact: true }).click()
      await editions.getByRole('button', { name: /Native 第三版/ }).waitFor()
      assert.equal(calls.filter((call) => call.path.endsWith('/release')).at(-1).query.offset, '25')
      await editionPager.getByRole('button', { name: english ? 'Previous' : '上一页', exact: true }).click()
      failEdition = true
      await editions.getByRole('button', { name: /Native 双碟版/ }).click()
      await albumDialog.getByRole('alert').waitFor()
      await albumDialog.getByText('Native 第一首', { exact: true }).waitFor()
      failEdition = false
      await albumDialog.getByRole('button', { name: english ? 'Try again' : '重试', exact: true }).click()
      await albumDialog.getByText('Native 双碟第二首', { exact: true }).waitFor()
      assert.equal(await editions.getByRole('button', { name: /Native 双碟版/ }).getAttribute('aria-pressed'), 'true')
      const selected = await execute({ type: 'music_album_edition', args: { id: albumId, release_id: editionId } })
      assert.equal(selected.selected_release.id, editionId)
      assert.deepEqual(
        selected.tracks.map((track) => track.disc_number),
        [1, 2],
      )
      assert.deepEqual(
        selected.tracks.map((track) => track.position),
        [1, 1],
      )
      assert(selected.tracks.every((track) => track.recording_id && track.recording_id !== track.id))
      assert.equal(selected.tracks_complete, true)
      await albumDialog.screenshot({
        path: `test-results/native/music-album-${language}-${english ? 'light' : 'dark'}.png`,
        animations: 'disabled',
      })
      await albumDialog.getByRole('button', { name: 'Native 音乐人', exact: true }).click()
      const artistDialog = page.getByRole('dialog', { name: english ? 'Artist details' : '音乐人详情', exact: true })
      const catalog = artistDialog.getByRole('region', {
        name: english ? 'Artist catalog' : '音乐人作品目录',
        exact: true,
      })
      const catalogPager = catalog.getByRole('navigation', {
        name: english ? 'Artist catalog' : '音乐人作品目录',
        exact: true,
      })
      await catalog.getByRole('button', { name: /Native 专辑/ }).waitFor()
      await catalogPager.getByRole('button', { name: english ? 'Next' : '下一页', exact: true }).click()
      await catalog.getByRole('button', { name: /Native 第二张/ }).waitFor()
      const artistCall = calls.filter((call) => call.path.endsWith('/release-group') && call.query.artist).at(-1)
      assert.equal(artistCall.query.offset, '25')
      assert.equal(artistCall.query.limit, '25')
      await catalog
        .getByRole('combobox', { name: english ? 'Release type' : '发行类型', exact: true })
        .selectOption('single')
      await catalog.getByRole('button', { name: /Native 单曲/ }).waitFor()
      const filtered = calls.filter((call) => call.path.endsWith('/release-group') && call.query.artist).at(-1)
      assert.equal(filtered.query.type, 'single')
      assert.equal(filtered.query.offset, '0')
      await artistDialog.screenshot({
        path: `test-results/native/music-artist-${language}.png`,
        animations: 'disabled',
      })
      await smokeArtistSubscriptions(page, {
        artistId,
        albumId,
        secondAlbumId,
        secondReleaseId,
        editionId,
        english,
      })
      await artistDialog.getByRole('button', { name: english ? 'Close' : '关闭', exact: true }).click()
      failSearch = true
      await query.fill('failure')
      await region.getByRole('button', { name: english ? 'Search' : '搜索', exact: true }).click()
      await region
        .getByRole('alert')
        .filter({
          hasText: english
            ? 'The music provider returned incomplete or inconsistent data. Try again.'
            : '音乐来源返回了不完整或不一致的数据，请重试。',
        })
        .waitFor()
      await region.getByRole('heading', { name: 'Native 专辑', exact: true }).waitFor()
      failSearch = false
      await query.fill('new draft')
      const retry = region.getByRole('button', { name: english ? 'Try again' : '重试', exact: true })
      await retry.evaluate((button) => button.scrollIntoView({ block: 'center' }))
      await retry.click()
      await waitForNative(() => region.getByRole('alert').isHidden(), 'Native Music retry did not finish')
      await region
        .getByRole('heading', { name: english ? 'Music matching “failure”' : '与“failure”匹配的音乐', exact: true })
        .waitFor()
      await smokeAlbumSubscriptions(page, waitForNative, albumId, editionId, english)
      await smokeMusicServers(page, waitForNative, albumId, editionId, english)
      await navigate(page, english ? 'Services & connections' : '服务与连接')
      assert.equal(
        await page
          .getByRole('textbox', { name: english ? 'MusicBrainz API URL' : 'MusicBrainz API 地址', exact: true })
          .inputValue(),
        base,
      )
    }
    assert(calls.length > 10)
    for (const call of calls) {
      assert(!call.headers.authorization)
      assert(!call.headers.cookie)
      if (call.path === chartPath) continue
      assert.match(call.headers['user-agent'], /MoviePilot-Desktop/)
      assert(call.path.startsWith('/musicbrainz/ws/2/'))
    }
    assert.deepEqual(await execute({ type: 'secret_status' }), secretStatus)
    console.log(
      'PASS: native bilingual MusicBrainz catalog/search, exact album edition ownership, failed-selection retention/retry, release paging, disc/recording identities, paged artist type filters, localized failures and saved endpoint without external metadata or OS-vault fixture writes.',
    )
  } finally {
    await page.unroute('https://coverartarchive.org/**', coverRoute)
    await execute({ type: 'save_settings', args: { settings } })
    await new Promise((resolve) => server.close(resolve))
  }
}

async function smokeArtistSubscriptions(
  page,
  { artistId, albumId, secondAlbumId, secondReleaseId, editionId, english },
) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const before = new Set((await execute({ type: 'music_subscriptions' })).map((item) => item.id))
  const target = await execute({ type: 'music_acquisition_target', args: { album_id: albumId, release_id: editionId } })
  const existing = await execute({
    type: 'save_music_subscription',
    args: {
      request: {
        id: null,
        expected_revision: null,
        target_id: target.id,
        config: {
          enabled: false,
          query: 'Native existing subscription 保留',
          interval_minutes: 37,
          required: 'FLAC',
          server_policy: 'ignore',
        },
      },
    },
  })
  try {
    const dialog = page.getByRole('dialog', { name: english ? 'Artist details' : '音乐人详情', exact: true })
    const catalog = dialog.getByRole('region', { name: english ? 'Artist catalog' : '音乐人作品目录', exact: true })
    await catalog
      .getByRole('combobox', { name: english ? 'Release type' : '发行类型', exact: true })
      .selectOption('all')
    await catalog
      .getByRole('checkbox', { name: english ? 'Select album: Native 专辑' : '选择专辑：Native 专辑', exact: true })
      .check()
    await catalog
      .getByRole('navigation')
      .getByRole('button', { name: english ? 'Next' : '下一页', exact: true })
      .click()
    await catalog
      .getByRole('checkbox', { name: english ? 'Select album: Native 第二张' : '选择专辑：Native 第二张', exact: true })
      .check()
    const subscribe = catalog.getByRole('button', {
      name: english ? 'Subscribe selected releases' : '订阅所选发行版本',
      exact: true,
    })
    await subscribe.click()
    const results = dialog.getByRole('region', {
      name: english ? 'Artist subscription results' : '音乐人专辑订阅结果',
      exact: true,
    })
    await results
      .getByText(english ? 'Created 1; kept 1; failed 0.' : '已创建 1 个；保留 1 个；失败 0 个。', { exact: true })
      .waitFor()
    const first = (await execute({ type: 'music_subscriptions' })).filter((item) => !before.has(item.id))
    assert.equal(first.length, 2)
    assert.deepEqual(
      first.find((item) => item.id === existing.id),
      existing,
    )
    const created = first.find((item) => item.target.album.id === secondAlbumId)
    assert(created)
    assert.equal(created.target.release.id, secondReleaseId)
    assert.equal(created.config.enabled, false)
    assert.equal(created.config.server_policy, 'album')
    assert.equal(existing.target.release.id, editionId)
    await subscribe.click()
    await results
      .getByText(english ? 'Created 0; kept 2; failed 0.' : '已创建 0 个；保留 2 个；失败 0 个。', { exact: true })
      .waitFor()
    const repeated = (await execute({ type: 'music_subscriptions' })).filter((item) => !before.has(item.id))
    assert.deepEqual(repeated, first)
    assert.equal(created.target.album.artist_id, artistId)
    await dialog.screenshot({
      path: `test-results/native/music-artist-subscriptions-${english ? 'en-light' : 'zh-Hans-dark'}.png`,
      animations: 'disabled',
    })
    console.log(
      `PASS: native ${english ? 'en/light' : 'zh-Hans/dark'} artist selection across pages, paused preferred-edition creation, original edition/settings preservation, partial-result counts and duplicate-safe repeat.`,
    )
  } finally {
    for (const subscription of await execute({ type: 'music_subscriptions' })) {
      if (!before.has(subscription.id) && [albumId, secondAlbumId].includes(subscription.target.album.id))
        await execute({
          type: 'delete_music_subscription',
          args: { id: subscription.id, expected_revision: subscription.revision },
        })
    }
  }
}

async function smokeAlbumSubscriptions(page, waitForNative, albumId, releaseId, english) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const target = await execute({ type: 'music_acquisition_target', args: { album_id: albumId, release_id: releaseId } })
  const subscription = await execute({
    type: 'save_music_subscription',
    args: {
      request: {
        id: null,
        expected_revision: null,
        target_id: target.id,
        config: {
          enabled: false,
          query: 'Native subscription 原始',
          source: 'search',
          // A missing selected site proves an actionable search failure without
          // metadata/indexer credentials or requests to external services.
          source_policy: {
            site_ids: ['native-unavailable-site'],
            include_prowlarr: false,
            allow_partial: false,
            rss_feed_ids: null,
          },
          audio_policy: {
            qualities: ['lossless'],
            format_pattern: 'flac|alac',
            min_bitrate_bps: null,
            min_bit_depth: 16,
            min_sample_rate_hz: 44100,
          },
        },
      },
    },
  })
  await navigate(page, english ? 'Music' : '音乐')
  await page.getByRole('tab', { name: english ? 'Album subscriptions' : '专辑订阅', exact: true }).click()
  const panel = page.getByRole('region', { name: english ? 'Album subscriptions' : '专辑订阅', exact: true })
  const card = panel.locator(`[data-subscription-id="${subscription.id}"]`)
  await card.getByRole('button', { name: english ? 'Edit album subscription' : '编辑专辑订阅', exact: true }).click()
  const editor = panel.getByRole('form', { name: english ? 'Edit album subscription' : '编辑专辑订阅', exact: true })
  await editor
    .getByRole('textbox', { name: english ? 'Subscription search query' : '订阅搜索词', exact: true })
    .fill('Native subscription 审核')
  await editor
    .getByRole('spinbutton', { name: english ? 'Search interval (minutes)' : '搜索间隔（分钟）', exact: true })
    .fill('37')
  await editor.getByRole('button', { name: english ? 'Save changes' : '保存设置', exact: true }).click()
  await waitForNative(async () => {
    const saved = (await execute({ type: 'music_subscriptions' })).find((item) => item.id === subscription.id)
    return saved?.config.interval_minutes === 37 && saved.config.query === 'Native subscription 审核'
  }, 'Native album subscription configuration was not saved')
  await card.getByRole('button', { name: english ? 'Resume' : '继续', exact: true }).click()
  await card.getByRole('button', { name: english ? 'Search subscription now' : '立即搜索此订阅', exact: true }).click()
  let run
  await waitForNative(async () => {
    const history = await execute({
      type: 'music_subscription_runs',
      args: { subscription_id: subscription.id, page: 1 },
    })
    run = history.items[0]
    return run?.state === 'failed'
  }, 'Native album subscription failure was not journaled')
  assert.equal(run.error_code, 'site_changed')
  assert.equal(run.subscription.config.interval_minutes, 37)
  assert.equal(run.subscription.config.audio_policy.min_sample_rate_hz, 44100)
  assert.deepEqual(run.submitted_task_ids, [])
  await card.getByRole('button', { name: english ? 'Pause' : '暂停', exact: true }).click()
  await page.reload()
  await navigate(page, english ? 'Music' : '音乐')
  await page.getByRole('tab', { name: english ? 'Album subscriptions' : '专辑订阅', exact: true }).click()
  await card
    .getByText(english ? 'Paused' : '已暂停', { exact: true })
    .first()
    .waitFor()
  assert.equal(
    (await execute({ type: 'music_subscriptions' })).find((item) => item.id === subscription.id).config.enabled,
    false,
  )
  await panel.locator(`[data-run-id="${run.id}"]`).waitFor()
  await panel.screenshot({
    path: `test-results/native/music-subscriptions-${english ? 'en' : 'zh-Hans'}.png`,
    animations: 'disabled',
  })
  page.once('dialog', (dialog) => void dialog.accept())
  await card.getByRole('button', { name: english ? 'Remove album subscription' : '删除专辑订阅', exact: true }).click()
  await waitForNative(
    async () => !(await execute({ type: 'music_subscriptions' })).some((item) => item.id === subscription.id),
    'Native album subscription was not removed',
  )
  const history = await execute({
    type: 'music_subscription_runs',
    args: { subscription_id: subscription.id, page: 1 },
  })
  assert.equal(history.items[0].id, run.id)
  assert.equal(history.items[0].subscription.config.enabled, true)
  console.log(
    `PASS: native ${english ? 'en/light' : 'zh-Hans/dark'} album subscription editing, scheduling/audio policy, pause/resume, isolated search failure, frozen run history, reload and removal without external requests.`,
  )
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  await runNativeSmoke(smokeMusic, { prefix: 'music' })
