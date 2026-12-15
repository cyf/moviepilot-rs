import assert from 'node:assert/strict'
import { mkdir, readFile, writeFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { join } from 'node:path'
import { navigate } from './navigate.mjs'

// Anonymous loopback XML-RPC; directory rebinding never transfers fixture data.
export async function smokeRtorrentDirectory(page, root, waitForNative) {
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
    'd.directory',
    'd.directory.set',
    'd.is_multi_file',
  ]
  const escapeXml = (value) => String(value).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')
  const xml = (value) =>
    `<value>${Array.isArray(value) ? `<array><data>${value.map(xml).join('')}</data></array>` : typeof value === 'number' ? `<i8>${value}</i8>` : `<string>${escapeXml(value)}</string>`}</value>`
  const decode = (value) =>
    value
      .replaceAll('&lt;', '<')
      .replaceAll('&gt;', '>')
      .replaceAll('&quot;', '"')
      .replaceAll('&apos;', "'")
      .replaceAll('&amp;', '&')
  const writes = [],
    errors = []
  let row, directory, multi, target
  const server = createServer(async (request, response) => {
    try {
      assert.equal(request.headers.authorization, undefined)
      assert.equal(request.url, '/RPC2')
      const chunks = []
      for await (const chunk of request) chunks.push(chunk)
      const body = Buffer.concat(chunks).toString(),
        method = body.match(/<methodName>([^<]+)<\/methodName>/)[1]
      const params = [
        ...body.matchAll(/<param><value><(?:string|i8)>([\s\S]*?)<\/(?:string|i8)><\/value><\/param>/g),
      ].map((match) => decode(match[1]))
      let value = 0
      if (method === 'system.client_version') value = '0.9.8'
      else if (method === 'system.listMethods') value = methods
      else if (method === 'd.multicall2') value = [row]
      else if (/^throttle\.global_(down|up)\.(rate|total)$/.test(method)) assert.deepEqual(params, [])
      else if (method === 'd.directory' || method === 'd.is_multi_file') {
        assert.deepEqual(params, [row[0]])
        value = method === 'd.directory' ? directory : Number(multi)
      } else if (method === 'd.directory.set') {
        assert.deepEqual(params, [row[0], target])
        assert.equal(row[5], 0)
        assert.equal(row[9], 0)
        const record = (await execute({ type: 'torrent_settings_history', args: { page: 1 } })).items.find(
          (item) => item.hash === row[0].toLowerCase(),
        )
        assert(record.move_pending)
        assert.deepEqual(
          record.operations.map((op) => op.state),
          ['applying'],
        )
        writes.push({ method, params })
        directory = multi ? `${target}/${row[1]}` : target
        // d.base_path deliberately stays frozen until the fixture explicitly observes it.
      } else throw Error(`Unexpected RPC ${method}`)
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
        name = index ? 'Native.Season 电影' : 'Native.Directory.en.mkv'
      const source = join(root, `DirectorySource-${language}`).replaceAll('\\', '/')
      target = join(root, `DirectoryExisting-${language}`).replaceAll('\\', '/')
      multi = !!index
      directory = multi ? `${source}/Renamed.Root` : source
      const existingRoot = multi ? `${target}/${name}` : target
      const oldFile = join(directory, multi ? 'Episode 01.mkv' : name),
        newFile = join(existingRoot, multi ? 'Episode 01.mkv' : name)
      await mkdir(directory, { recursive: true })
      await mkdir(existingRoot, { recursive: true })
      await writeFile(oldFile, 'native original video')
      await writeFile(newFile, 'native existing video')
      row = [
        (index ? 'b9' : 'a9').repeat(20).toUpperCase(),
        name,
        21,
        21,
        0,
        0,
        1,
        multi ? directory : `${directory}/${name}`,
        'moviepilot,native-directory',
        0,
        1,
        0,
        0,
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
      const field = dialog.getByRole('textbox', {
        name: english ? 'Existing directory on the downloader' : '下载器上已存有数据的目录',
        exact: false,
      })
      await field.waitFor()
      assert.equal(await field.inputValue(), source)
      assert.equal(
        await dialog
          .getByRole('button', { name: english ? 'Classify source files' : '归类源文件', exact: true })
          .count(),
        0,
      )
      assert.equal(
        await dialog
          .getByRole('textbox', {
            name: english ? 'Save directory on the downloader' : '下载器上的保存目录',
            exact: false,
          })
          .count(),
        0,
      )
      await field.fill(target)
      await dialog.getByRole('button', { name: english ? 'Review changes' : '预览更改', exact: true }).click()
      const apply = dialog.getByRole('button', {
        name: english ? 'Apply reviewed changes' : '应用已核对的更改',
        exact: true,
      })
      await apply.waitFor()
      assert(await apply.isDisabled())
      await dialog
        .getByRole('checkbox', {
          name: english
            ? 'I confirm this directory contains the intended data. This request will not move files.'
            : '我确认此目录含有预期数据，并了解此请求不会移动文件。',
          exact: true,
        })
        .check()
      await dialog.screenshot({
        path: `test-results/native/rtorrent-directory-${language}.png`,
        animations: 'disabled',
      })
      const before = writes.length
      await apply.click()
      await dialog
        .getByRole('button', { name: english ? 'Reload current settings' : '重新加载当前设置', exact: true })
        .waitFor()
      const record = (await execute({ type: 'torrent_settings_history', args: { page: 1 } })).items.find(
        (item) => item.hash === row[0].toLowerCase(),
      )
      assert(record.move_pending)
      assert.deepEqual(
        record.operations.map((op) => [op.operation, op.state]),
        [['rebind_directory', 'accepted']],
      )
      assert.equal(writes.length, before + 1)
      assert.equal(directory, existingRoot)
      await dialog
        .getByRole('button', { name: english ? 'Close' : '关闭', exact: true })
        .last()
        .click()
      const article = page
        .getByRole('region', { name: english ? 'Torrent settings history' : '种子设置记录', exact: true })
        .locator('article')
        .filter({ hasText: name })
      const check = article.getByRole('button', {
        name: english ? 'Check configured location' : '核实配置位置',
        exact: true,
      })
      await check.click()
      await waitForNative(async () => !(await check.isDisabled()), 'Directory observation did not finish')
      assert(
        (await execute({ type: 'torrent_settings_history', args: { page: 1 } })).items.find(
          (item) => item.id === record.id,
        ).move_pending,
      )
      let current = await execute({ type: 'torrent_settings', args: { hash: row[0], downloader_id: 'legacy' } })
      assert.equal(current.directory_location.directory, existingRoot)
      assert.equal(current.directory_location.confirmed, false)
      assert(current.warnings.includes('directory_path_unconfirmed'))
      await page.reload()
      assert(
        (await execute({ type: 'torrent_settings_history', args: { page: 1 } })).items.find(
          (item) => item.id === record.id,
        ).move_pending,
      )
      assert.equal(writes.length, before + 1)
      row[7] = multi ? existingRoot : `${existingRoot}/${name}`
      await navigate(page, english ? 'Downloads' : '下载')
      await check.click()
      await waitForNative(
        async () =>
          !(await execute({ type: 'torrent_settings_history', args: { page: 1 } })).items.find(
            (item) => item.id === record.id,
          ).move_pending,
        'Observed directory stayed blocked',
      )
      current = await execute({ type: 'torrent_settings', args: { hash: row[0], downloader_id: 'legacy' } })
      assert.equal(current.directory_location.confirmed, true)
      assert.equal(current.save_path, target)
      assert.equal(await readFile(oldFile, 'utf8'), 'native original video')
      assert.equal(await readFile(newFile, 'utf8'), 'native existing video')
      assert.equal(row[5], 0)
      assert.equal(row[9], 0)
      assert.equal(writes.length, before + 1)
    }
    assert.deepEqual(errors, [])
    assert.deepEqual(await execute({ type: 'secret_status' }), secrets)
  } catch (error) {
    console.error('FAIL: native rTorrent directory', error)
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
