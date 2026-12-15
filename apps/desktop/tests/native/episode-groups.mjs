import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { createServer } from 'node:http'
import { pathToFileURL } from 'node:url'
import { updateFixture, writeFixture } from './fixture.mjs'
import { runNativeSmoke } from './harness.mjs'
import { callMpc, daemonStatus, runMpc, runMpd } from './interfaces.mjs'
import { navigate } from './navigate.mjs'

// Success-path group selection is covered by browser fixtures. This isolated
// native check seeds only a paused subscription with an unavailable group.
// An anonymous loopback failure fixture prevents requests to a live TMDB server.
// No token is generated, saved, cleared, printed or included in fixture data.
export async function smokeEpisodeGroups(page, waitForNative, profile) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const previous = await execute({ type: 'get_settings' })
  const server = createServer((_request, response) => {
    response
      .writeHead(404, { 'Content-Type': 'application/json' })
      .end(JSON.stringify({ status_code: 34, status_message: 'Unavailable native episode group fixture' }))
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const id = `native-episode-group-${randomUUID()}`
  const group = 'native-unavailable-group'
  const subscription = {
    id,
    revision: 'native-unavailable-revision',
    media: {
      provider: 'tmdb',
      episode_group: group,
      episode_order_revision: null,
      id: 42,
      kind: 'tv',
      title: 'Native Grouped Show 剧集',
      original_title: 'Native Grouped Show',
      year: '2026',
      overview: '',
      original_language: 'en',
      imdb_id: null,
      facts: {},
      poster: null,
      backdrop: null,
      rating: 0,
    },
    downloader_id: null,
    search_imdb: false,
    category_id: null,
    custom_words: [],
    download_directory: null,
    query: 'Native Grouped Show',
    min_seeders: 1,
    required: '',
    excluded: '',
    text_match_mode: 'terms',
    interval_minutes: null,
    enabled: false,
    last_run: null,
    source: 'search',
    source_policy: { site_ids: null, include_prowlarr: true, allow_partial: true, rss_feed_ids: null },
    season: 1,
    start_episode: 1,
    end_episode: 2,
    episode_policy: 'manual',
    completion_policy: 'keep_watching',
    quality: {
      rule_groups: [],
      min_resolution: 0,
      max_resolution: 0,
      sources: [],
      allow_upgrades: false,
      upgrade_until: 0,
      full_season_upgrades: false,
    },
  }
  try {
    await execute({
      type: 'save_settings',
      args: { settings: { ...previous, tmdb_url: `http://127.0.0.1:${server.address().port}` } },
    })
    await updateFixture(page, profile, [['subscriptions', id, subscription]])
    const daemon = await daemonStatus(profile)
    assert.equal(daemon.state, 'running')
    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      const labels = english
        ? {
            subscriptions: 'Subscriptions',
            settings: 'Settings',
            order: 'Episode order',
            season: 'Season',
            group: `Episode group: ${group}`,
            save: 'Create subscription',
            cancel: 'Cancel',
            unavailable:
              'The selected episode group could not be loaded. Your selection is preserved. Reload it before subscribing or saving.',
          }
        : {
            subscriptions: '订阅',
            settings: '设置',
            order: '剧集顺序',
            season: '季',
            group: `剧集组：${group}`,
            save: '创建订阅',
            cancel: '取消',
            unavailable: '无法加载所选剧集组，已保留当前选择。请重新加载后再订阅或保存。',
          }
      await execute({
        type: 'save_settings',
        args: {
          settings: {
            ...previous,
            language,
            theme: english ? 'light' : 'dark',
            tmdb_url: `http://127.0.0.1:${server.address().port}`,
          },
        },
      })
      await page.reload()
      await navigate(page, labels.subscriptions)
      const card = page
        .locator('.subscription-card')
        .filter({ has: page.getByRole('heading', { name: subscription.media.title, exact: true }) })
      await card.getByText(labels.group, { exact: true }).first().waitFor()
      assert.equal(await page.locator('html').getAttribute('lang'), language)
      assert.equal(await page.locator('html').getAttribute('data-theme'), english ? 'light' : 'dark')
      assert.equal((await callMpc(profile, 'subscriptions')).find((item) => item.id === id).media.episode_group, group)
      await card.getByRole('button', { name: labels.settings, exact: true }).click()
      const dialog = page.getByRole('dialog')
      const order = dialog.getByRole('combobox', { name: labels.order, exact: true })
      await waitForNative(
        () => order.inputValue().then((value) => value === group),
        'Unavailable group selection was lost',
      )
      assert.equal(await order.isDisabled(), true)
      assert.equal(await dialog.getByRole('combobox', { name: labels.season, exact: true }).isDisabled(), true)
      await dialog.getByRole('alert').filter({ hasText: labels.unavailable }).waitFor()
      const save = dialog.getByRole('button', { name: labels.save, exact: true })
      assert.equal(await save.isDisabled(), true)
      await dialog.locator('form').dispatchEvent('submit')
      const persisted = (await execute({ type: 'subscriptions' })).find((item) => item.id === id)
      assert.equal(persisted.revision, subscription.revision)
      assert.equal(persisted.media.episode_group, group)
      assert.equal(persisted.season, 1)
      await dialog.locator('.subscription-episode-scope').screenshot({
        path: `test-results/native/episode-group-unavailable-${language}-${english ? 'light' : 'dark'}.png`,
        animations: 'disabled',
      })
      await dialog.getByRole('button', { name: labels.cancel, exact: true }).click()
    }
    for (const operation of ['media_episode_groups', 'media_episode_group']) {
      const result = await runMpc(profile, ['describe', operation])
      assert.equal(result.code, 0, result.stderr || result.stdout)
      const description = JSON.parse(result.stdout).data
      assert.equal(description.name, operation)
      assert.equal(description.read_only, true)
      assert.equal(description.mcp_exposed, true)
    }
    const messages = [
      {
        jsonrpc: '2.0',
        id: 1,
        method: 'initialize',
        params: {
          protocolVersion: '2025-11-25',
          capabilities: {},
          clientInfo: { name: 'native episode group acceptance', version: '1' },
        },
      },
      { jsonrpc: '2.0', method: 'notifications/initialized' },
      { jsonrpc: '2.0', id: 2, method: 'tools/list', params: {} },
    ]
    const stdio = await runMpd(
      profile,
      ['mcp', '--allow', 'media_episode_groups,media_episode_group'],
      `${messages.map((message) => JSON.stringify(message)).join('\n')}\n`,
    )
    assert.equal(stdio.code, 0, stdio.stderr || stdio.stdout)
    const replies = stdio.stdout
      .trim()
      .split(/\r?\n/)
      .map((line) => JSON.parse(line))
    assert.equal(replies.length, 2)
    assert.deepEqual(
      replies[1].result.tools.map((tool) => tool.name),
      ['mpc_media_episode_group', 'mpc_media_episode_groups'],
    )
    assert(replies[1].result.tools.every((tool) => tool.annotations.readOnlyHint))
    const retained = await daemonStatus(profile)
    assert.equal(retained.pid, daemon.pid)
    assert.equal(retained.instance, daemon.instance)
    console.log(
      'PASS: native seeded unavailable episode group remains visible/locked, GUI save and synthetic submit are blocked, CLI preserves the selection and describes both read-only group operations, and opt-in stdio MCP exposes their schemas through the same daemon. English/light and Chinese/dark; no OS-vault writes. Successful group fetching/selection is covered separately by browser and Rust provider tests.',
    )
  } finally {
    try {
      await updateFixture(page, profile, [], [], [['subscriptions', id]])
    } finally {
      try {
        await execute({ type: 'save_settings', args: { settings: previous } })
      } finally {
        server.closeAllConnections()
        await new Promise((resolve) => server.close(resolve))
      }
    }
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  await runNativeSmoke(smokeEpisodeGroups, {
    prefix: 'episode-groups',
    prepare: (profile) => writeFixture(profile, []),
  })
