import assert from 'node:assert/strict'
import { realpathSync } from 'node:fs'
import { mkdir, readFile, rename, writeFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { join } from 'node:path'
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

// Anonymous loopback Transmission contract; temporary profiles share the real OS vault.
export async function smokeTorrentSettings(page, root, waitForNative) {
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
  const previousSecrets = await execute({ type: 'secret_status' })
  const writes = [],
    errors = []
  let torrent, source, destination
  const server = createServer(async (request, response) => {
    try {
      assert.equal(request.headers.authorization, undefined)
      assert.equal(request.url, '/transmission/rpc')
      if (request.headers['x-transmission-session-id'] !== 'settings-session') {
        response.writeHead(409, { 'X-Transmission-Session-Id': 'settings-session' }).end()
        return
      }
      const chunks = []
      for await (const chunk of request) chunks.push(chunk)
      const rpc = JSON.parse(Buffer.concat(chunks).toString())
      let args = {}
      if (rpc.method === 'session-get') args = { 'rpc-version': 17, units: { 'speed-bytes': 1000 } }
      else if (rpc.method === 'session-stats')
        args = { downloadSpeed: 0, uploadSpeed: 0, 'current-stats': { downloadedBytes: 0, uploadedBytes: 0 } }
      else if (rpc.method === 'torrent-get') args = { torrents: [torrent] }
      else if (rpc.method === 'torrent-set') {
        writes.push(rpc)
        assert.deepEqual(rpc.arguments.ids, [torrent.hashString])
        for (const [key, value] of Object.entries(rpc.arguments)) {
          if (key === 'ids') continue
          if (key === 'trackerAdd') torrent.trackers.push(...value.map((announce) => ({ announce })))
          else torrent[key] = value
        }
      } else if (rpc.method === 'torrent-set-location') {
        writes.push(rpc)
        assert.equal(rpc.arguments.move, true)
        assert.equal(realPathKey(rpc.arguments.location), realPathKey(destination))
        await rename(join(source, torrent.name), join(destination, torrent.name))
        torrent.downloadDir = destination
      } else throw Error(`Unexpected RPC ${rpc.method}`)
      response
        .writeHead(200, { 'Content-Type': 'application/json' })
        .end(JSON.stringify({ tag: 1, result: 'success', arguments: args }))
    } catch (error) {
      errors.push(error.message)
      response.writeHead(500).end()
    }
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  try {
    for (const [index, language] of ['en', 'zh-Hans'].entries()) {
      const english = language === 'en',
        name = `Native settings ${language}.mkv`
      source = join(root, `SettingsSource-${language}`)
      destination = join(root, `SettingsDestination-${language}`)
      await mkdir(source)
      await mkdir(destination)
      await writeFile(join(source, name), 'native settings preserved media')
      torrent = {
        hashString: `${index + 8}`.repeat(40),
        name,
        status: 6,
        percentDone: 1,
        totalSize: 31,
        rateDownload: 0,
        downloadDir: source,
        labels: ['moviepilot', 'moviepilot-native-settings', 'original'],
        error: 0,
        leftUntilDone: 0,
        metadataPercentComplete: 1,
        downloadLimit: 100,
        downloadLimited: true,
        uploadLimit: 0,
        uploadLimited: false,
        seedRatioMode: 1,
        seedRatioLimit: 2.5,
        seedIdleMode: 0,
        seedIdleLimit: 30,
        trackers: [{ announce: 'https://tracker.example/PRIVATE/announce' }],
      }
      await execute({
        type: 'save_settings',
        args: {
          settings: {
            ...previous,
            downloader_kind: 'transmission',
            transmission_url: `http://127.0.0.1:${server.address().port}`,
            transmission_username: '',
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
        .getByRole('spinbutton', {
          name: english ? 'Idle seeding time (minutes)' : '空闲做种时间（分钟）',
          exact: true,
        })
        .waitFor()
      await dialog.getByRole('textbox', { name: english ? 'Add tags' : '添加标签', exact: false }).fill('native 中文')
      await dialog
        .getByRole('spinbutton', { name: english ? 'Download limit (kB/s)' : '下载限速（kB/s）', exact: true })
        .fill('500')
      await dialog
        .getByRole('spinbutton', { name: english ? 'Seeding ratio limit' : '做种分享率上限', exact: true })
        .fill('3')
      await dialog
        .getByRole('textbox', {
          name: english ? 'Save directory on the downloader' : '下载器上的保存目录',
          exact: false,
        })
        .fill(destination)
      await dialog.getByRole('button', { name: english ? 'Review changes' : '预览更改', exact: true }).click()
      const apply = dialog.getByRole('button', {
        name: english ? 'Apply reviewed changes' : '应用已核对的更改',
        exact: true,
      })
      await apply.waitFor()
      assert(await apply.isDisabled())
      const before = writes.length
      await dialog.getByRole('checkbox').check()
      await dialog.screenshot({ path: `test-results/native/torrent-settings-${language}.png`, animations: 'disabled' })
      await apply.click()
      await dialog
        .getByRole('button', { name: english ? 'Reload current settings' : '重新加载当前设置', exact: true })
        .waitFor()
      await waitForNative(() => writes.length === before + 4, 'Torrent settings were not applied exactly once')
      assert.deepEqual(torrent.labels, ['moviepilot', 'moviepilot-native-settings', 'original', 'native 中文'])
      assert.equal(torrent.downloadLimit, 500)
      assert.equal(torrent.seedRatioLimit, 3)
      assert.equal(torrent.seedIdleMode, 0)
      assert.equal(await readFile(join(destination, name), 'utf8'), 'native settings preserved media')
      const record = (await execute({ type: 'torrent_settings_history', args: { page: 1 } })).items.find(
        (item) => item.hash === torrent.hashString,
      )
      assert(record.move_pending)
      assert(record.operations.every((op) => op.state === 'accepted'))
      assert(!JSON.stringify(record).includes('PRIVATE'))
      await dialog
        .getByRole('button', { name: english ? 'Close' : '关闭', exact: true })
        .last()
        .click()
      const article = page
        .getByRole('region', { name: english ? 'Torrent settings history' : '种子设置记录', exact: true })
        .locator('article')
        .filter({ hasText: name })
      await article.getByRole('button', { name: english ? 'Check move outcome' : '核实移动结果', exact: true }).click()
      await waitForNative(
        async () =>
          !(await execute({ type: 'torrent_settings_history', args: { page: 1 } })).items.find(
            (item) => item.id === record.id,
          ).move_pending,
        'Observed move stayed blocked',
      )
      await page.reload()
      assert.equal(writes.length, before + 4)
      assert.equal(
        (await execute({ type: 'torrent_settings', args: { hash: torrent.hashString, downloader_id: 'legacy' } }))
          .save_path,
        destination,
      )
      // Source organization uses the actual IPC/service path without metadata or vault fixtures.
      source = destination
      destination = join(root, `SourceClassified-${language}`).replaceAll('\\', '/')
      await mkdir(destination)
      await navigate(page, english ? 'Downloads' : '下载')
      await page
        .getByRole('button', { name: `${english ? 'Settings for ' : '设置种子：'}${name}`, exact: true })
        .click()
      await dialog.getByRole('button', { name: english ? 'Classify source files' : '归类源文件', exact: true }).click()
      const editor = dialog.getByRole('region', { name: english ? 'Classify source files' : '归类源文件', exact: true })
      await editor
        .getByRole('combobox', { name: english ? 'Destination mode' : '目标目录模式', exact: true })
        .selectOption('manual')
      assert(
        await editor
          .getByRole('checkbox', {
            name: english ? 'Rename the torrent root folder' : '重命名种子的根文件夹',
            exact: true,
          })
          .isDisabled(),
      )
      await editor.getByRole('button', { name: english ? 'Source directories' : '源目录', exact: true }).click()
      await editor.getByRole('button', { name: english ? 'Add source directory' : '添加源目录', exact: true }).click()
      await editor
        .getByRole('textbox', { name: english ? 'Directory name' : '目录名称', exact: true })
        .last()
        .fill(`Native ${language}`)
      await editor
        .getByRole('textbox', {
          name: english ? 'Directory path on the downloader' : '下载器上的目录路径',
          exact: true,
        })
        .last()
        .fill(destination)
      await editor
        .getByRole('button', { name: english ? 'Save source directories' : '保存源目录', exact: true })
        .click()
      await editor
        .getByRole('status')
        .filter({ hasText: english ? 'Source directories saved.' : '源目录已保存。' })
        .waitFor()
      await editor.getByRole('button', { name: english ? 'Source directories' : '源目录', exact: true }).click()
      await editor
        .getByRole('textbox', { name: english ? 'Target source directory' : '目标源目录', exact: true })
        .fill(destination)
      await editor
        .getByRole('button', { name: english ? 'Review source destination' : '预览源文件目标', exact: true })
        .click()
      await apply.waitFor()
      assert(await apply.isDisabled())
      const sourceBefore = writes.length
      await dialog
        .getByRole('checkbox', {
          name: english
            ? 'I confirm moving or renaming this torrent’s source files on the downloader.'
            : '我确认在下载器上移动或重命名此种子的源文件。',
          exact: true,
        })
        .check()
      await dialog.screenshot({
        path: `test-results/native/source-organization-${language}.png`,
        animations: 'disabled',
      })
      await apply.click()
      await dialog
        .getByRole('button', { name: english ? 'Reload current settings' : '重新加载当前设置', exact: true })
        .waitFor()
      assert.equal(writes.length, sourceBefore + 1)
      assert.equal(await readFile(join(destination, name), 'utf8'), 'native settings preserved media')
      const sourceRecord = (await execute({ type: 'torrent_settings_history', args: { page: 1 } })).items.find(
        (item) => item.hash === torrent.hashString && item.source,
      )
      assert.equal(sourceRecord.source.mode, 'manual')
      assert.equal(realPathKey(sourceRecord.destination), realPathKey(destination))
      assert.equal(
        (await execute({ type: 'check_torrent_settings', args: { id: sourceRecord.id } })).move_pending,
        false,
      )
      await dialog
        .getByRole('button', { name: english ? 'Close' : '关闭', exact: true })
        .last()
        .click()
      await page.reload()
      assert.equal(writes.length, sourceBefore + 1)
      assert(
        (await execute({ type: 'source_directories', args: { downloader_id: 'legacy' } })).directories.some(
          (d) => d.name === `Native ${language}` && realPathKey(d.path) === realPathKey(destination),
        ),
      )
    }
    assert.deepEqual(await execute({ type: 'secret_status' }), previousSecrets)
    assert.deepEqual(errors, [])
  } finally {
    await execute({ type: 'save_settings', args: { settings: previous } })
    await new Promise((resolve) => server.close(resolve))
    await page.reload()
  }
}
