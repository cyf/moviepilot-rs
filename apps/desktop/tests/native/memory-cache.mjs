import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { pathToFileURL } from 'node:url'
import { runNativeSmoke } from './harness.mjs'
import { callMpc, daemonStatus, runMpd, stopDaemon } from './interfaces.mjs'
import { navigate } from './navigate.mjs'

// Exercise the real daemon through all three clients. The anonymous Bangumi
// fixture has no artwork, credentials, subscriptions or scheduled work.
export async function smokeMemoryCache(page, waitForNative, profile) {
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
  assert.equal(previous.memory_cache, true, 'A fresh profile enables the optional cache by default')
  const original = await daemonStatus(profile)
  assert.equal(original.state, 'running')
  const query = 'Native memory cache fixture'
  let requests = 0
  let probes = 0
  const unexpected = []
  const server = createServer((request, response) => {
    const url = new URL(request.url, 'http://127.0.0.1')
    if (request.method === 'GET' && url.pathname === '/search/subject/test') {
      probes++
      setTimeout(() => response.writeHead(200, { 'Content-Type': 'application/json' }).end('{"list":[]}'), 250)
      return
    }
    if (
      request.method !== 'GET' ||
      decodeURIComponent(url.pathname) !== `/search/subject/${query}` ||
      url.searchParams.get('type') !== '2' ||
      url.searchParams.get('sort') !== 'match' ||
      url.searchParams.get('limit') !== '20'
    ) {
      unexpected.push(`${request.method} ${request.url}`)
      response.writeHead(404).end()
      return
    }
    requests++
    response.writeHead(200, { 'Content-Type': 'application/json' }).end(
      JSON.stringify({
        list: [
          {
            id: 42,
            type: 2,
            name: 'Native cache fixture',
            name_cn: '本地缓存测试',
            date: '2026-01-01',
            summary: 'Anonymous loopback metadata fixture',
            rating: { score: 8 },
          },
        ],
      }),
    )
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const base = {
    ...previous,
    metadata_provider: 'bangumi',
    bangumi_url: `http://127.0.0.1:${server.address().port}`,
  }
  const save = (settings) => callMpc(profile, 'save_settings', { settings })
  const args = { query, kind: 'tv', provider: 'bangumi' }
  const discover = () => execute({ type: 'discover', args })
  let failure
  try {
    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      const labels = english
        ? {
            settings: 'System & backups',
            cache: 'Enable memory cache',
            hint: 'Keep recently used data in memory for faster responses. Save to apply. Turning this off clears the cache.',
            save: 'Save changes',
            saved: 'Settings saved.',
          }
        : {
            settings: '系统与备份',
            cache: '启用内存缓存',
            hint: '在内存中保留近期使用的数据以加快响应。保存后生效。关闭会清空缓存。',
            save: '保存设置',
            saved: '设置已保存。',
          }
      const settings = { ...base, language, theme: english ? 'light' : 'dark', memory_cache: true }
      await save(settings)
      await page.reload()
      await navigate(page, labels.settings)
      const toggle = page.getByRole('checkbox', { name: labels.cache, exact: true })
      await toggle.waitFor()
      assert.equal(await toggle.isChecked(), true)
      assert.equal(await toggle.getAttribute('aria-describedby'), 'memory-cache-hint')
      assert.equal(await page.locator('#memory-cache-hint').textContent(), labels.hint)
      assert.equal(await page.locator('html').getAttribute('lang'), language)
      assert.equal(await page.locator('html').getAttribute('data-theme'), settings.theme)
      await toggle.uncheck()
      assert.equal((await callMpc(profile, 'get_settings')).memory_cache, true, 'A draft must not change daemon policy')
      await page.locator('.settings-form').getByRole('button', { name: labels.save, exact: true }).click()
      await page.getByRole('status').filter({ hasText: labels.saved }).waitFor()
      assert.equal((await callMpc(profile, 'get_settings')).memory_cache, false)
      await page
        .locator('.memory-cache')
        .filter({ has: toggle })
        .screenshot({
          path: `test-results/native/memory-cache-${language}-${settings.theme}.png`,
          animations: 'disabled',
        })
      await save(settings)
      await waitForNative(() => toggle.isChecked(), 'A saved CLI cache preference did not synchronize to the GUI')
    }

    const current = await callMpc(profile, 'get_settings')
    await save({ ...current, memory_cache: true })
    // Keep uncached requests in flight long enough to exceed the daemon's command limit.
    const errors = await page.evaluate(async () => {
      const { invoke } = window.__TAURI_INTERNALS__
      const { session } = await invoke('server_selection')
      const results = await Promise.allSettled(
        Array.from({ length: 32 }, () =>
          invoke('execute', {
            generation: session.generation,
            command: { type: 'test_connection', args: { provider: 'bangumi' } },
          }),
        ),
      )
      return results.filter((result) => result.status === 'rejected').map((result) => result.reason)
    })
    assert.deepEqual(errors, [])
    assert.equal(probes, 32, 'Each command must reach the provider exactly once')
    const media = await discover()
    assert.equal(media.length, 1)
    assert.equal(media[0].id, 42)
    assert.equal(media[0].provider, 'bangumi')
    assert.equal(requests, 1)
    assert.deepEqual(await callMpc(profile, 'discover', args), media)
    assert.equal(requests, 1, 'GUI and CLI must share the daemon cache')

    const messages = [
      {
        jsonrpc: '2.0',
        id: 1,
        method: 'initialize',
        params: {
          protocolVersion: '2025-11-25',
          capabilities: {},
          clientInfo: { name: 'native memory cache acceptance', version: '1' },
        },
      },
      { jsonrpc: '2.0', method: 'notifications/initialized' },
      { jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'mpc_get_settings', arguments: {} } },
      { jsonrpc: '2.0', id: 3, method: 'tools/call', params: { name: 'mpc_discover', arguments: args } },
    ]
    const stdio = await runMpd(
      profile,
      ['mcp', '--allow', 'get_settings,discover'],
      `${messages.map((message) => JSON.stringify(message)).join('\n')}\n`,
    )
    assert.equal(stdio.code, 0, stdio.stderr || stdio.stdout)
    const replies = stdio.stdout
      .trim()
      .split(/\r?\n/)
      .map((line) => JSON.parse(line))
    assert.equal(replies.length, 3)
    assert.equal(replies[0].id, 1)
    assert.equal(replies[1].id, 2)
    assert.equal(replies[1].result.isError, false, JSON.stringify(replies[1]))
    assert.equal(replies[1].result.structuredContent.data.memory_cache, true)
    assert.equal(replies[2].id, 3)
    assert.equal(replies[2].result.isError, false, JSON.stringify(replies[2]))
    assert.deepEqual(replies[2].result.structuredContent.data, media)
    assert.equal(requests, 1, 'Stdio MCP must share the GUI and CLI cache')

    await save({ ...current, memory_cache: false })
    assert.deepEqual(await discover(), media)
    assert.deepEqual(await callMpc(profile, 'discover', args), media)
    assert.equal(requests, 3, 'Disabled caching must bypass both reads and writes')
    await save({ ...current, memory_cache: true })
    assert.deepEqual(await discover(), media)
    assert.equal(requests, 4, 'Reenabling must not reuse values from before cache invalidation')
    assert.deepEqual(await callMpc(profile, 'discover', args), media)
    assert.equal(requests, 4)
    const retained = await daemonStatus(profile)
    assert.equal(retained.pid, original.pid)
    assert.equal(retained.instance, original.instance)

    await save({ ...current, memory_cache: false })
    await stopDaemon(profile)
    assert.equal((await daemonStatus(profile)).state, 'stopped')
    assert.equal((await callMpc(profile, 'get_settings')).memory_cache, false)
    const restarted = await daemonStatus(profile)
    assert.equal(restarted.state, 'running')
    assert.notEqual(restarted.instance, original.instance)
    await waitForNative(async () => {
      try {
        return (await execute({ type: 'get_settings' })).memory_cache === false
      } catch {
        return false
      }
    }, 'The GUI did not reconnect to the restarted daemon')
    await page.reload()
    await navigate(page, '系统与备份')
    await waitForNative(
      async () => !(await page.getByRole('checkbox', { name: '启用内存缓存', exact: true }).isChecked()),
      'The reloaded GUI did not restore the saved disabled cache preference',
    )
    assert.deepEqual(await discover(), media)
    assert.deepEqual(await callMpc(profile, 'discover', args), media)
    assert.equal(requests, 6, 'The restarted daemon must retain the disabled cache policy')
    assert.deepEqual(unexpected, [])
    console.log('PASS: Cache settings, shared cache hits and restart persistence in Windows CEF.')
  } catch (error) {
    failure = error
  } finally {
    try {
      await save(previous)
    } catch (error) {
      console.error('Native memory cache settings restoration failed:', error)
      failure ??= error
    } finally {
      server.closeAllConnections()
      await new Promise((resolve) => server.close(resolve))
    }
  }
  if (failure) throw failure
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  await runNativeSmoke(smokeMemoryCache, { prefix: 'memory-cache' })
