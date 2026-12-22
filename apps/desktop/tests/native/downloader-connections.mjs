import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { realpathSync } from 'node:fs'
import { mkdir, readFile, writeFile } from 'node:fs/promises'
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

export async function smokeDownloaderConnections(page, root, waitForNative) {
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
  const previous = await execute({ type: 'get_settings' })
  const original = await execute({ type: 'downloader_connections' })
  const library = join(root, 'Downloader connection library')
  const fixtures = [],
    ids = [],
    siteIds = [],
    taskIds = [],
    errors = []
  try {
    await mkdir(library)
    for (const label of ['Local 本地', 'NAS 远程']) {
      const folder = join(root, label)
      await mkdir(folder)
      const name = `${label}.mkv`,
        file = join(folder, name)
      await writeFile(file, `preserved ${label}`)
      const calls = [],
        hash = (fixtures.length ? 'd' : 'e').repeat(40)
      const routingName = `Route.Film.2026.${fixtures.length}.mkv`
      const info = Buffer.from(
        `d6:lengthi5e4:name${Buffer.byteLength(routingName)}:${routingName}12:piece lengthi16e6:pieces20:12345678901234567890e`,
      )
      const metainfo = Buffer.concat([Buffer.from('d4:info'), info, Buffer.from('e')])
      const routingHash = createHash('sha1').update(info).digest('hex')
      const server = createServer(async (request, response) => {
        try {
          const url = new URL(request.url, 'http://localhost')
          if (url.pathname === '/torrents.php') {
            response
              .writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' })
              .end(
                '<table class="torrents"><tr><th>Name</th><th>Size</th><th>Seeders</th></tr><tr><td><a href="details.php?id=1">Route Film 2026 1080p WEB-DL</a><a href="download.php?id=1">Download</a></td><td>5 B</td><td>12</td></tr></table>',
              )
            return
          }
          if (url.pathname === '/download.php') {
            response.writeHead(200, { 'Content-Type': 'application/x-bittorrent' }).end(metainfo)
            return
          }
          assert.equal(request.url, '/transmission/rpc')
          assert.equal(request.headers.authorization, undefined)
          if (request.headers['x-transmission-session-id'] !== 'connections-session') {
            response.writeHead(409, { 'X-Transmission-Session-Id': 'connections-session' }).end()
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
          else if (rpc.method === 'torrent-get')
            result = {
              torrents: [
                {
                  hashString: hash,
                  name,
                  status: 6,
                  percentDone: 1,
                  totalSize: 25,
                  rateDownload: 0,
                  downloadDir: '/remote',
                  labels: ['moviepilot'],
                  error: 0,
                  leftUntilDone: 0,
                  metadataPercentComplete: 1,
                },
              ],
            }
          else if (rpc.method === 'torrent-stop') assert.deepEqual(rpc.arguments.ids, [hash])
          else if (rpc.method === 'torrent-add') {
            assert.equal(rpc.arguments.metainfo, metainfo.toString('base64'))
            result = { 'torrent-added': { hashString: routingHash, name: routingName, id: 2 } }
          } else throw Error(`Unexpected RPC: ${rpc.method}`)
          response
            .writeHead(200, { 'Content-Type': 'application/json' })
            .end(JSON.stringify({ result: 'success', arguments: result, tag: rpc.tag }))
        } catch (error) {
          errors.push(error)
          response.writeHead(500).end()
        }
      })
      await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
      fixtures.push({ label, name, file, folder, hash, calls, server, routingHash })
    }
    for (const [index, language] of ['en', 'zh-Hans'].entries()) {
      const english = language === 'en',
        fixture = fixtures[index]
      await execute({
        type: 'save_settings',
        args: { settings: { ...previous, library_path: library, language, theme: english ? 'light' : 'dark' } },
      })
      await page.reload()
      await navigate(page, english ? 'Downloaders' : '下载器配置')
      const panel = page.getByRole('region', { name: english ? 'Downloader connections' : '下载器连接', exact: true })
      await panel.getByRole('button', { name: english ? 'Add downloader' : '添加下载器', exact: true }).click()
      const form = page.getByRole('dialog', { name: english ? 'Add downloader' : '添加下载器' }).locator('form')
      await form
        .getByRole('textbox', { name: english ? 'Connection name' : '连接名称', exact: true })
        .fill(fixture.label)
      await form
        .getByRole('combobox', { name: english ? 'Downloader' : '下载器', exact: true })
        .selectOption('transmission')
      await form
        .getByRole('textbox', { name: english ? 'Service URL' : '服务地址', exact: true })
        .fill(`http://127.0.0.1:${fixture.server.address().port}`)
      await form.getByRole('button', { name: english ? 'Save changes' : '保存设置', exact: true }).click()
      await form.waitFor({ state: 'detached' })
      const config = (await execute({ type: 'downloader_connections' })).instances.find(
        (item) => item.config.name === fixture.label,
      ).config
      ids.push(config.id)
      config.path_mappings = [{ remote: '/remote', local: fixture.folder }]
      await execute({ type: 'save_downloader_connection', args: { config, password: null } })
      await execute({ type: 'set_default_downloader', args: { id: config.id } })
      await execute({ type: 'test_downloader_connection', args: { id: config.id } })
      await page.reload()
      await navigate(page, english ? 'Downloaders' : '下载器配置')
      await panel.getByRole('heading', { name: fixture.label, exact: true }).waitFor()
      await panel.screenshot({ path: `test-results/native/downloaders-${language}.png`, animations: 'disabled' })
      await navigate(page, english ? 'Downloads' : '下载')
      await page.getByText(fixture.name, { exact: true }).waitFor()
      await page.getByRole('button', { name: english ? 'Pause' : '暂停', exact: true }).click()
      await waitForNative(
        () => fixture.calls.some((call) => call.method === 'torrent-stop'),
        `Pause did not reach ${fixture.label}`,
      )
      await execute({ type: 'set_default_downloader', args: { id: null } })
      const download = (await execute({ type: 'downloads_on', args: { downloader_id: config.id } }))[0]
      assert.equal(download.hash, fixture.hash)
      const media = {
        id: 71942 + index,
        kind: 'movie',
        title: fixture.label,
        original_title: fixture.label,
        year: '2026',
        overview: '',
        poster: null,
        backdrop: null,
        rating: 0,
      }
      const plan = await execute({
        type: 'preview_organization_on',
        args: { hash: fixture.hash, media, downloader_id: config.id },
      })
      assert.equal(plan.entries.length, 1)
      assert.equal(realPathKey(plan.entries[0].source), realPathKey(fixture.file))
      await execute({ type: 'execute_organization', args: { plan_id: plan.id } })
      assert.equal(await readFile(plan.entries[0].destination, 'utf8'), `preserved ${fixture.label}`)
      assert.equal(await readFile(fixture.file, 'utf8'), `preserved ${fixture.label}`)
    }
    for (const [index, language] of ['en', 'zh-Hans'].entries()) {
      const english = language === 'en',
        fixture = fixtures[index]
      await execute({
        type: 'save_settings',
        args: { settings: { ...previous, language, theme: english ? 'light' : 'dark' } },
      })
      const state = await execute({ type: 'downloader_connections' })
      const config = state.instances.find((item) => item.config.id === ids[index]).config
      config.download_directory = `/routing/${index}`
      await execute({ type: 'save_downloader_connection', args: { config, password: null } })
      await execute({ type: 'set_default_downloader', args: { id: ids[1 - index] } })
      await page.reload()
      await navigate(page, english ? 'Sites' : '站点')
      await page.getByRole('button', { name: english ? 'Add site' : '添加站点', exact: true }).click()
      let modal = page.getByRole('dialog')
      await modal
        .getByRole('textbox', { name: english ? 'Site name' : '站点名称', exact: true })
        .fill(`Routing ${index}`)
      await modal
        .getByRole('textbox', { name: english ? 'Service URL' : '服务地址', exact: true })
        .fill(`http://127.0.0.1:${fixture.server.address().port}`)
      await modal
        .getByRole('combobox', { name: english ? 'Download to' : '下载到', exact: true })
        .selectOption(ids[index])
      await modal.getByRole('button', { name: english ? 'Save changes' : '保存设置', exact: true }).click()
      await modal.waitFor({ state: 'hidden' })
      const site = (await execute({ type: 'sites' })).find((site) => site.config.name === `Routing ${index}`)
      siteIds.push(site.config.id)
      assert.equal(site.config.downloader_id, ids[index])
      await page.reload()
      await navigate(page, english ? 'Resource search' : '资源搜索')
      await page
        .getByRole('textbox', { name: english ? 'Search a release title…' : '搜索资源名称…', exact: true })
        .fill('Route Film')
      await page.getByRole('button', { name: english ? 'Search' : '搜索', exact: true }).click()
      const row = page.getByRole('row').filter({ hasText: 'Route Film 2026 1080p WEB-DL' })
      await row.getByRole('button', { name: english ? 'Download' : '下载', exact: true }).click()
      modal = page.getByRole('dialog')
      await modal
        .getByRole('heading', {
          name: english ? `Send this release to ${fixture.label}?` : `将此资源发送到 ${fixture.label}？`,
          exact: true,
        })
        .waitFor()
      await modal
        .getByText(
          english
            ? `Uses this downloader’s default directory: /routing/${index}`
            : `使用此下载器的默认目录：/routing/${index}`,
          { exact: true },
        )
        .waitFor()
      await page.screenshot({ path: `test-results/native/site-routing-${language}.png`, animations: 'disabled' })
      const before = fixture.calls.filter((call) => call.method === 'torrent-add').length
      await modal.getByRole('button', { name: english ? 'Send to downloader' : '发送下载', exact: true }).click()
      await modal.waitFor({ state: 'hidden' })
      const task = (await execute({ type: 'download_history' })).tasks.find(
        (task) => task.info_hash === fixture.routingHash,
      )
      assert(task)
      taskIds.push(task.id)
      assert.equal(task.downloader_id, ids[index])
      assert.equal(task.requested_directory, `/routing/${index}`)
      assert.equal(fixture.calls.filter((call) => call.method === 'torrent-add').length, before + 1)
      assert.equal(
        fixture.calls.filter((call) => call.method === 'torrent-add').at(-1).arguments['download-dir'],
        `/routing/${index}`,
      )
      await execute({ type: 'allow_download_retry', args: { task_id: task.id, confirmed_absent: true } })
      taskIds.splice(taskIds.indexOf(task.id), 1)
      await execute({ type: 'delete_site', args: { id: site.config.id } })
      siteIds.splice(siteIds.indexOf(site.config.id), 1)
    }
    assert.equal(
      (await execute({ type: 'downloader_connections' })).instances
        .filter((item) => ids.includes(item.config.id))
        .every((item) => !item.credential_saved),
      true,
    )
    assert.deepEqual(errors, [])
    console.log(
      'PASS: native bilingual named downloaders, independent mappings, site routing over another app default, reviewed destinations, real torrent-file submissions and fixed task routes without shared-vault credential writes.',
    )
  } finally {
    try {
      await execute({ type: 'set_default_downloader', args: { id: original.default_id } })
      for (const id of siteIds) await execute({ type: 'delete_site', args: { id } })
      for (const task_id of taskIds)
        await execute({ type: 'allow_download_retry', args: { task_id, confirmed_absent: true } })
      for (const id of ids) {
        const state = await execute({ type: 'downloader_connections' })
        const config = state.instances.find((item) => item.config.id === id)?.config
        if (config) await execute({ type: 'delete_downloader_connection', args: { id, revision: config.revision } })
      }
      await execute({ type: 'save_settings', args: { settings: previous } })
    } finally {
      for (const fixture of fixtures) {
        fixture.server.closeAllConnections()
        await new Promise((resolve) => fixture.server.close(resolve))
      }
    }
  }
}
