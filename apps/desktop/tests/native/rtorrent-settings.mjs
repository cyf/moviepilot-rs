import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { navigate } from './navigate.mjs'

// Anonymous loopback XML-RPC: no fixture credentials reach the shared OS vault.
export async function smokeRtorrentSettings(page, waitForNative) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const previous = await execute({ type: 'get_settings' }),
    secrets = await execute({ type: 'secret_status' })
  const fields = [
    'd.hash',
    'd.name',
    'd.size_bytes',
    'd.completed_bytes',
    'd.down.rate',
    'd.state',
    'd.complete',
    'd.base_path',
    'd.custom1',
    'd.is_active',
    'd.is_open',
    'd.hashing',
    'd.hashing_failed',
  ]
  const methods = [
    'd.multicall2',
    'load.start',
    'd.start',
    'd.stop',
    'd.custom1.set',
    ...fields,
    'd.throttle_name',
    'd.throttle_name.set',
    'throttle.down.max',
    'throttle.up.max',
    'throttle.global_down.max_rate',
    'throttle.global_up.max_rate',
    'throttle.down',
    'throttle.up',
    'f.multicall',
    'f.priority.set',
    'd.update_priorities',
  ]
  const escapeXml = (v) => String(v).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
  const xml = (v) =>
    `<value>${Array.isArray(v) ? `<array><data>${v.map(xml).join('')}</data></array>` : typeof v === 'number' ? `<i8>${v}</i8>` : `<string>${escapeXml(v)}</string>`}</value>`
  const decode = (v) =>
    v
      .replaceAll('&lt;', '<')
      .replaceAll('&gt;', '>')
      .replaceAll('&quot;', '"')
      .replaceAll('&apos;', "'")
      .replaceAll('&amp;', '&')
  const groups = new Map([['shared-native', [100 * 1024, 42 * 1024]]]),
    writes = [],
    errors = []
  let row,
    group,
    failUpload = false
  const fileWrites = []
  let fileRows = []
  let ignoreFileWrites = false
  const server = createServer(async (request, response) => {
    try {
      assert.equal(request.headers.authorization, undefined)
      assert.equal(request.url, '/RPC2')
      const chunks = []
      for await (const chunk of request) chunks.push(chunk)
      const body = Buffer.concat(chunks).toString(),
        method = body.match(/<methodName>([^<]+)<\/methodName>/)[1]
      const p = [...body.matchAll(/<param><value><(?:string|i8)>([\s\S]*?)<\/(?:string|i8)><\/value><\/param>/g)].map(
        (m) => decode(m[1]),
      )
      let value = 0
      if (method === 'system.client_version') value = '0.9.8'
      else if (method === 'system.listMethods') value = methods
      else if (method === 'd.multicall2') value = [row]
      else if (method === 'f.multicall') {
        assert.deepEqual(p, [
          row[0],
          '',
          'f.path=',
          'f.size_bytes=',
          'f.priority=',
          'f.completed_chunks=',
          'f.size_chunks=',
        ])
        value = fileRows
      } else if (method === 'f.priority.set') {
        assert.deepEqual(p, [`${row[0]}:f1`, '1'])
        fileWrites.push(method)
        if (!ignoreFileWrites) fileRows[1][2] = 1
      } else if (method === 'd.update_priorities') {
        assert.deepEqual(p, [row[0]])
        fileWrites.push(method)
      } else if (method === 'd.throttle_name') value = group
      else if (/^throttle\.global_(down|up)\.(rate|total)$/.test(method)) {
        assert.deepEqual(p, [])
      } else if (method.startsWith('throttle.global_')) {
        assert.deepEqual(p, [''])
        value = 1000 * 1024
      } else if (method.endsWith('.max')) {
        assert.equal(p[0], '')
        value = groups.get(p[1])?.[method === 'throttle.down.max' ? 0 : 1] ?? -1
      } else {
        writes.push({ method, p })
        const record = (await execute({ type: 'torrent_settings_history', args: { page: 1 } })).items.find(
          (item) => item.hash === row[0].toLowerCase(),
        )
        assert(record.operations.some((op) => op.state === 'applying'))
        if (method === 'throttle.up' && failUpload) {
          response.writeHead(500).end()
          return
        }
        if (method === 'throttle.down' || method === 'throttle.up') {
          assert.equal(p[0], '')
          assert.equal(p.length, 3)
          const limits = groups.get(p[1]) ?? [-1, -1]
          limits[method === 'throttle.down' ? 0 : 1] = Number(p[2]) * 1024
          groups.set(p[1], limits)
        } else if (method === 'd.throttle_name.set') {
          assert.equal(row[5], 0)
          assert.equal(row[9], 0)
          group = p[1]
        } else if (method === 'd.custom1.set') row[8] = p[1]
        else throw Error(`Unexpected write ${method}`)
      }
      response
        .writeHead(200, { 'Content-Type': 'text/xml' })
        .end(`<methodResponse><params><param>${xml(value)}</param></params></methodResponse>`)
    } catch (error) {
      errors.push(error.message)
      response.writeHead(500).end()
    }
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  try {
    for (const [index, language] of ['en', 'zh-Hans'].entries()) {
      const english = language === 'en',
        name = `Native rTorrent settings ${language}.mkv`,
        hash = `${index ? 'e' : 'd'}`.repeat(40).toUpperCase()
      row = [
        hash,
        name,
        1024,
        512,
        0,
        0,
        0,
        `/downloads/${name}`,
        'moviepilot,moviepilot-native-speed,original',
        0,
        1,
        0,
        0,
      ]
      group = 'shared-native'
      failUpload = !!index
      ignoreFileWrites = !!index
      fileRows = [
        ['Keep.mkv', 768, 2, 1, 2],
        ['Extra.mkv', 256, 0, 0, 2],
      ]
      await execute({
        type: 'save_settings',
        args: {
          settings: {
            ...previous,
            downloader_kind: 'rtorrent',
            rtorrent_url: `http://127.0.0.1:${server.address().port}`,
            rtorrent_username: '',
            language,
            theme: english ? 'light' : 'dark',
          },
        },
      })
      await page.reload()
      await navigate(page, english ? 'Downloads' : '下载')
      await page
        .getByRole('button', { name: `${english ? 'Settings for ' : '设置种子：'}${name}`, exact: true })
        .click()
      const dialog = page.getByRole('dialog', { name: english ? 'Torrent settings' : '种子设置', exact: true })
      await dialog
        .getByRole('spinbutton', { name: english ? 'Download limit (KiB/s)' : '下载限速（KiB/s）', exact: true })
        .fill('500')
      await dialog.getByRole('textbox', { name: english ? 'Add tags' : '添加标签', exact: false }).fill('native 中文')
      assert.equal(await dialog.getByRole('checkbox', { name: 'moviepilot-native-speed', exact: true }).count(), 0)
      await dialog.getByRole('checkbox', { name: 'original', exact: true }).check()
      await dialog.getByRole('button', { name: english ? 'Review changes' : '预览更改', exact: true }).click()
      const apply = dialog.getByRole('button', {
        name: english ? 'Apply reviewed changes' : '应用已核对的更改',
        exact: true,
      })
      await apply.waitFor()
      assert.equal(await dialog.getByRole('checkbox').count(), 0)
      await dialog.getByText('original', { exact: true }).waitFor()
      await dialog.screenshot({ path: `test-results/native/rtorrent-settings-${language}.png`, animations: 'disabled' })
      const before = writes.length
      await apply.click()
      await dialog
        .getByRole('button', { name: english ? 'Reload current settings' : '重新加载当前设置', exact: true })
        .waitFor()
      const record = (await execute({ type: 'torrent_settings_history', args: { page: 1 } })).items.find(
        (item) => item.hash === hash.toLowerCase(),
      )
      assert.deepEqual(
        record.operations.map((op) => op.state),
        index
          ? ['accepted', 'review', 'skipped', 'accepted', 'accepted']
          : ['accepted', 'accepted', 'accepted', 'accepted', 'accepted'],
      )
      assert.deepEqual(groups.get('shared-native'), [100 * 1024, 42 * 1024])
      if (!index) {
        assert.notEqual(group, 'shared-native')
        assert.deepEqual(groups.get(group), [500 * 1024, 42 * 1024])
      } else assert.equal(group, 'shared-native')
      assert.equal(row[8], 'moviepilot,moviepilot-native-speed,native 中文')
      assert.equal(writes.length - before, index ? 4 : 5)
      const afterSettings = writes.length
      await dialog
        .getByRole('button', { name: english ? 'Close' : '关闭', exact: true })
        .last()
        .click()
      const beforeFiles = fileWrites.length
      await page
        .getByRole('button', { name: `${english ? 'Choose files for ' : '选择文件：'}${name}`, exact: true })
        .click()
      const files = page.getByRole('dialog', { name: english ? 'Torrent files' : '种子文件', exact: true })
      const extra = files.getByRole('checkbox', { name: 'Extra.mkv' })
      await files.getByText('50%', { exact: true }).waitFor()
      const fileApply = files.getByRole('button', {
        name: english ? 'Apply file selection' : '应用文件选择',
        exact: true,
      })
      await extra.check()
      await fileApply.click()
      if (index) {
        await files.getByRole('alert').waitFor()
        await files.getByRole('button', { name: '重新加载文件列表', exact: true }).click()
        await extra.waitFor()
        assert.equal(await extra.isChecked(), false)
      } else {
        await waitForNative(async () => !(await fileApply.isDisabled()), 'rTorrent file write did not finish')
        assert.equal(await extra.isChecked(), true)
      }
      assert.equal(fileRows[0][2], 2)
      assert.deepEqual(fileWrites.slice(beforeFiles), ['f.priority.set', 'd.update_priorities'])
      await files.getByRole('button', { name: english ? 'Close' : '关闭', exact: true }).click()
      await page.reload()
      await waitForNative(
        async () =>
          (await execute({ type: 'torrent_settings_history', args: { page: 1 } })).items.some(
            (item) => item.id === record.id,
          ),
        'rTorrent settings history did not persist',
      )
      assert.equal(writes.length, afterSettings)
    }
    assert.deepEqual(errors, [])
    assert.deepEqual(await execute({ type: 'secret_status' }), secrets)
  } catch (error) {
    console.error('FAIL: native rTorrent settings', error)
    throw error
  } finally {
    try {
      if (!page.isClosed()) await execute({ type: 'save_settings', args: { settings: previous } })
    } finally {
      await new Promise((resolve) => server.close(resolve))
      if (!page.isClosed()) await page.reload()
    }
  }
}
