import assert from 'node:assert/strict'
import { mkdir, readFile, unlink, writeFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { join } from 'node:path'
import { navigate } from './navigate.mjs'

// A dedicated unauthenticated loopback downloader owns only these temporary files.
// No fixture credentials are written to the process's shared OS credential store.
export async function smokeDownloadRemoval(page, root) {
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
  const directory = join(root, 'RemovalSources')
  await mkdir(directory)
  const torrents = new Map(),
    files = new Map(),
    writes = [],
    errors = []
  const server = createServer(async (request, response) => {
    try {
      assert.equal(request.url, '/transmission/rpc')
      assert.equal(request.headers.authorization, undefined)
      if (request.headers['x-transmission-session-id'] !== 'removal-session') {
        response.writeHead(409, { 'X-Transmission-Session-Id': 'removal-session' }).end()
        return
      }
      const chunks = []
      for await (const chunk of request) chunks.push(chunk)
      const rpc = JSON.parse(Buffer.concat(chunks).toString())
      let arguments_ = {}
      if (rpc.method === 'session-get') arguments_ = { 'rpc-version': 17, version: '4.0.6' }
      else if (rpc.method === 'session-stats')
        arguments_ = { downloadSpeed: 0, uploadSpeed: 0, 'current-stats': { downloadedBytes: 0, uploadedBytes: 0 } }
      else if (rpc.method === 'torrent-get') arguments_ = { torrents: [...torrents.values()] }
      else if (rpc.method === 'torrent-remove') {
        assert.equal(rpc.arguments.ids.length, 1)
        const hash = rpc.arguments.ids[0]
        assert(files.has(hash))
        writes.push(rpc.arguments)
        if (rpc.arguments['delete-local-data']) {
          await unlink(files.get(hash))
          torrents.delete(hash)
        }
        // Keep-files removals deliberately remain pending until the explicit observation below.
      } else throw Error(`Unexpected downloader mutation: ${rpc.method}`)
      response
        .writeHead(200, { 'Content-Type': 'application/json' })
        .end(JSON.stringify({ result: 'success', arguments: arguments_, tag: rpc.tag }))
    } catch (error) {
      errors.push(error)
      response.writeHead(500).end()
    }
  })
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  const add = async (hash, name) => {
    const path = join(directory, name)
    await writeFile(path, 'preserved removal fixture')
    files.set(hash, path)
    torrents.set(hash, {
      hashString: hash,
      name,
      status: 6,
      percentDone: 1,
      totalSize: 25,
      rateDownload: 0,
      downloadDir: directory,
      labels: ['moviepilot'],
      error: 0,
      leftUntilDone: 0,
      metadataPercentComplete: 1,
    })
    return path
  }
  try {
    for (const [index, language] of ['en', 'zh-Hans'].entries()) {
      const english = language === 'en'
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
      const hash = `${index + 5}`.repeat(40),
        name = `Keep files ${language}.mkv`
      const source = await add(hash, name)
      await page.reload()
      await navigate(page, english ? 'Downloads' : '下载')
      await page
        .getByRole('button', { name: `${english ? 'Remove download: ' : '移除下载：'}${name}`, exact: true })
        .click()
      const dialog = page.getByRole('dialog', { name: english ? 'Remove download' : '移除下载', exact: true })
      const mode = dialog.getByRole('combobox', { name: english ? 'Downloaded files' : '已下载的文件', exact: true })
      await mode.waitFor()
      assert.equal(await mode.inputValue(), 'keep')
      const submit = dialog.getByRole('button', { name: english ? 'Remove torrent' : '移除种子', exact: true })
      assert(await submit.isDisabled())
      await dialog.getByRole('checkbox').check()
      await submit.click()
      await page.waitForFunction(() => !document.querySelector('dialog[open]'))
      const history = page.getByRole('region', { name: english ? 'Removal history' : '移除记录', exact: true })
      const record = history.getByRole('listitem').filter({ hasText: name })
      await record.getByText(english ? 'Needs review' : '需要核实', { exact: true }).waitFor()
      assert.equal(writes.at(-1)['delete-local-data'], false)
      assert.equal(await readFile(source, 'utf8'), 'preserved removal fixture')
      const count = writes.length
      await page.reload()
      await navigate(page, english ? 'Downloads' : '下载')
      await record.getByText(english ? 'Needs review' : '需要核实', { exact: true }).waitFor()
      assert.equal(writes.length, count)
      torrents.delete(hash)
      await record
        .getByRole('button', { name: english ? 'Check removal outcome' : '核实移除结果', exact: true })
        .click()
      await record.getByText(english ? 'Torrent absent' : '种子已不存在', { exact: true }).waitFor()
      assert.equal(writes.length, count)
      assert.equal(await readFile(source, 'utf8'), 'preserved removal fixture')

      const deleteHash = `${index + 7}`.repeat(40),
        deleteName = `Delete files ${language}.mkv`
      const deletable = await add(deleteHash, deleteName)
      await page.reload()
      await navigate(page, english ? 'Downloads' : '下载')
      await page
        .getByRole('button', { name: `${english ? 'Remove download: ' : '移除下载：'}${deleteName}`, exact: true })
        .click()
      await mode.selectOption('delete')
      const deleteButton = dialog.getByRole('button', {
        name: english ? 'Remove torrent and delete files' : '移除种子并删除文件',
        exact: true,
      })
      await dialog.getByRole('checkbox').first().check()
      assert(await deleteButton.isDisabled())
      await dialog.getByRole('checkbox').last().check()
      await dialog.screenshot({ path: `test-results/native/download-removal-${language}.png`, animations: 'disabled' })
      await deleteButton.click()
      await page.waitForFunction(() => !document.querySelector('dialog[open]'))
      await history
        .getByRole('listitem')
        .filter({ hasText: deleteName })
        .getByText(english ? 'Torrent absent' : '种子已不存在', { exact: true })
        .waitFor()
      assert.equal(writes.length, count + 1)
      assert.equal(writes.at(-1)['delete-local-data'], true)
      await assert.rejects(readFile(deletable), { code: 'ENOENT' })
      assert.equal(await readFile(source, 'utf8'), 'preserved removal fixture')
    }
    assert.deepEqual(errors, [])
    console.log(
      'PASS: native bilingual/light-dark removal previews, default source preservation, separate file-deletion consent, Transmission wire flags, durable pending history and read-only outcome checks without replay or shared-vault writes.',
    )
  } finally {
    await execute({ type: 'save_settings', args: { settings: previous } })
    await new Promise((resolve) => server.close(resolve))
  }
}
