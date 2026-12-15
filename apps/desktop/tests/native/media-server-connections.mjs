import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { navigate } from './navigate.mjs'

// Anonymous loopback fixtures avoid the OS credential vault shared by test profiles.
export async function smokeMediaServerConnections(page, waitForNative) {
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
  const cover = Buffer.from(
    await page.evaluate(() => {
      const canvas = document.createElement('canvas')
      canvas.width = 96
      canvas.height = 144
      const context = canvas.getContext('2d')
      context.fillStyle = '#48625c'
      context.fillRect(0, 0, 96, 144)
      return canvas.toDataURL('image/png').split(',')[1]
    }),
    'base64',
  )
  const fixtures = [],
    ids = [],
    errors = []
  try {
    for (const [index, name] of ['Home 本地', 'NAS 远程'].entries()) {
      const calls = []
      const server = createServer((request, response) => {
        try {
          const url = new URL(request.url, 'http://localhost')
          calls.push({ method: request.method, path: url.pathname, parent: url.searchParams.get('ParentId') })
          assert.equal(request.headers['x-emby-token'] || '', '')
          let result
          if (url.pathname === '/System/Info') result = { Id: `fixture-${index}`, ServerName: name }
          else if (url.pathname === '/Users') result = [{ Id: 'profile', Policy: { IsAdministrator: true } }]
          else if (url.pathname === '/Users/profile/Items/Resume')
            result = {
              Items: [
                {
                  Id: 'same-item',
                  Type: 'Movie',
                  Name: `${name} film`,
                  Path: `/Remote/Movies/${name}.mkv`,
                  UserData: { PlayedPercentage: 35 + index },
                },
              ],
            }
          else if (url.pathname === '/Users/profile/Items/Latest')
            result = [{ Id: 'new-item', Type: 'Movie', Name: `${name} new film`, Path: '/Remote/Movies/new.mkv' }]
          else if (url.pathname === '/Users/profile/Items') {
            assert.equal(url.searchParams.get('Limit'), '1')
            assert.equal(url.searchParams.get('Recursive'), 'true')
            result = { Items: [], TotalRecordCount: Number(url.searchParams.get('IncludeItemTypes') === 'Movie') }
          } else if (url.pathname === '/Library/VirtualFolders')
            result = [
              { ItemId: 'films', Name: 'Films 电影', CollectionType: 'movies', Locations: ['/Remote/Movies'] },
              { ItemId: 'shows', Name: 'Shows 剧集', CollectionType: 'tvshows', Locations: [] },
            ]
          else if (url.pathname === '/Items') {
            assert.equal(url.searchParams.get('Limit'), '200')
            const items =
              url.searchParams.get('ParentId') === 'films'
                ? [
                    {
                      Id: 'same-item',
                      Type: 'Movie',
                      Name: `${name} film`,
                      ProductionYear: 2026,
                      ProviderIds: { Tmdb: `${80400 + index}` },
                      Path: `/Remote/${name}.1080p.WEB-DL.mkv`,
                    },
                  ]
                : []
            result = { Items: items, TotalRecordCount: items.length }
          } else if (url.pathname === '/Items/same-item/Images/Primary') {
            assert.equal(url.searchParams.get('maxWidth'), '720')
            response.writeHead(200, { 'Content-Type': 'image/png' }).end(cover)
            return
          } else if (url.pathname === '/Items/films/Refresh') {
            assert.equal(request.method, 'POST')
            assert.equal(url.searchParams.get('Recursive'), 'true')
            response.writeHead(204).end()
            return
          } else if (url.pathname === '/Library/Refresh') {
            assert.equal(request.method, 'POST')
            response.writeHead(204).end()
            return
          } else throw Error(`Unexpected fixture request: ${request.method} ${url.pathname}`)
          response.writeHead(200, { 'Content-Type': 'application/json; charset=utf-8' }).end(JSON.stringify(result))
        } catch (error) {
          errors.push(error)
          response.writeHead(500).end()
        }
      })
      await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
      fixtures.push({ index, name, calls, server })
    }
    for (const [index, language] of ['en', 'zh-Hans'].entries()) {
      const english = language === 'en',
        fixture = fixtures[index]
      await execute({
        type: 'save_settings',
        args: {
          settings: {
            ...previous,
            media_server_url: '',
            media_server_sync_enabled: false,
            language,
            theme: english ? 'light' : 'dark',
          },
        },
      })
      await page.reload()
      await navigate(page, english ? 'Services & connections' : '服务与连接')
      const panel = page.getByRole('region', {
        name: english ? 'Media server connections' : '媒体服务器连接',
        exact: true,
      })
      await panel.getByRole('button', { name: english ? 'Add media server' : '添加媒体服务器', exact: true }).click()
      const form = panel.getByRole('form', { name: english ? 'Edit media server' : '编辑媒体服务器', exact: true })
      await form.getByRole('textbox', { name: english ? 'Server name' : '服务器名称', exact: true }).fill(fixture.name)
      await form
        .getByRole('combobox', { name: english ? 'Media server' : '媒体服务器', exact: true })
        .selectOption(index ? 'emby' : 'jellyfin')
      await form
        .getByRole('textbox', { name: english ? 'Service URL' : '服务地址', exact: true })
        .fill(`http://127.0.0.1:${fixture.server.address().port}`)
      await form.getByRole('button', { name: english ? 'Save changes' : '保存设置', exact: true }).click()
      await form.waitFor({ state: 'detached' })
      let config = (await execute({ type: 'media_server_connections' })).find(
        (item) => item.config.name === fixture.name,
      ).config
      ids.push(config.id)
      const article = panel
        .locator('article')
        .filter({ has: page.getByRole('heading', { name: fixture.name, exact: true }) })
      await article.getByRole('button', { name: english ? 'Test connection' : '测试连接', exact: true }).click()
      await article.getByRole('button', { name: english ? 'Connection successful' : '连接成功', exact: true }).waitFor()
      await article.getByRole('button', { name: english ? 'Settings' : '设置', exact: true }).click()
      await form
        .getByRole('button', { name: english ? 'Load available libraries' : '加载可选媒体库', exact: true })
        .click()
      const all = form.getByRole('checkbox', {
        name: english ? 'All server libraries' : '全部服务器媒体库',
        exact: true,
      })
      await waitForNative(() => all.isEnabled(), 'Library choices did not load')
      await all.uncheck()
      await form.getByRole('checkbox', { name: 'Shows 剧集', exact: true }).uncheck()
      await form.getByRole('button', { name: english ? 'Save changes' : '保存设置', exact: true }).click()
      await form.waitFor({ state: 'detached' })
      config = (await execute({ type: 'media_server_connections' })).find((item) => item.config.id === config.id).config
      assert.deepEqual(config.sync_libraries, ['films'])
      await navigate(page, english ? 'Library' : '媒体库')
      await page.getByRole('button', { name: english ? 'Media server library' : '媒体服务器库', exact: true }).click()
      await page
        .getByRole('combobox', { name: english ? 'Media server connection' : '媒体服务器连接', exact: true })
        .selectOption(config.id)
      await page
        .getByRole('button', { name: english ? 'Synchronize server library' : '同步服务器媒体库', exact: true })
        .click()
      await page.getByRole('heading', { name: `${fixture.name} film 2026`, exact: true }).waitFor()
      const status = await execute({ type: 'server_library_status_on', args: { server_id: config.id } })
      assert.equal(status.current, true)
      assert.equal(status.movies, 1)
      assert.equal(status.libraries.length, 1)
      assert(fixture.calls.filter((call) => call.path === '/Items').every((call) => call.parent === 'films'))
      await page
        .getByRole('combobox', { name: english ? 'Server libraries' : '服务器媒体库', exact: true })
        .selectOption('films')
      await page
        .getByRole('button', { name: english ? 'Scan selected library' : '扫描所选媒体库', exact: true })
        .click()
      await waitForNative(
        () => fixture.calls.some((call) => call.path === '/Items/films/Refresh'),
        'Selected library did not receive refresh',
      )
      assert.equal(fixture.calls.filter((call) => call.path.endsWith('/Refresh')).length, 1)
      assert.equal(fixtures[1 - index].calls.filter((call) => call.path === '/Items/films/Refresh').length, index)
      await page.getByRole('button', { name: english ? 'Refresh media server' : '刷新媒体服务器', exact: true }).click()
      await waitForNative(
        () => fixture.calls.some((call) => call.path === '/Library/Refresh'),
        'Selected server did not receive refresh',
      )
      await page.getByRole('button', { name: english ? 'Server item details' : '服务器项目详情', exact: true }).click()
      await page.getByRole('dialog').getByText(`/Remote/${fixture.name}.1080p.WEB-DL.mkv`, { exact: true }).waitFor()
      const image = page.getByRole('dialog').locator('img')
      await image.waitFor()
      await waitForNative(() => image.evaluate((element) => element.naturalWidth === 96), 'Server artwork did not load')
      await page.screenshot({ path: `test-results/native/media-servers-${language}.png`, animations: 'disabled' })
      await page
        .getByRole('dialog')
        .getByRole('button', { name: english ? 'Close' : '关闭', exact: true })
        .click()
      await page.reload()
      const items = await execute({
        type: 'server_library_items',
        args: { request: { server_id: config.id, page: 1 } },
      })
      assert.equal(items.total, 1)
      assert.equal(items.items[0].title, `${fixture.name} film`)
      await navigate(page, english ? 'Overview' : '总览')
      const watching = page.getByRole('region', { name: english ? 'Continue watching' : '继续观看', exact: true })
      await watching.getByRole('link', { name: `${fixture.name} film`, exact: true }).waitFor()
      await watching.getByText(`${35 + index}%`, { exact: true }).waitFor()
      const latest = page.getByRole('region', { name: english ? 'Recently added' : '最近入库', exact: true })
      await latest.getByRole('link', { name: `${fixture.name} new film`, exact: true }).waitFor()
      if (index) {
        for (const source of fixtures) {
          await latest.getByRole('heading', { name: source.name, exact: true }).waitFor()
          await latest.getByRole('link', { name: `${source.name} new film`, exact: true }).waitFor()
        }
      }
    }
    const before = fixtures.map((f) => f.calls.filter((call) => call.path === '/Library/Refresh').length)
    await execute({ type: 'refresh_library' })
    fixtures.forEach((f, i) => {
      assert.equal(f.calls.filter((call) => call.path === '/Library/Refresh').length, before[i] + 1)
    })
    assert(
      (await execute({ type: 'media_server_connections' }))
        .filter((item) => ids.includes(item.config.id))
        .every((item) => !item.credential_saved),
    )
    assert.deepEqual(await execute({ type: 'secret_status' }), previousSecrets)
    assert.deepEqual(errors, [])
  } finally {
    for (const id of ids) {
      const saved = (await execute({ type: 'media_server_connections' })).find((item) => item.config.id === id)
      if (saved)
        await execute({ type: 'delete_media_server_connection', args: { id, revision: saved.config.revision } })
    }
    await execute({ type: 'save_settings', args: { settings: previous } })
    for (const fixture of fixtures) await new Promise((resolve) => fixture.server.close(resolve))
    await page.reload()
  }
  console.log(
    'PASS: named Jellyfin/Emby servers, independent library selection and same-ID snapshots, real native sync, refresh routing, persistence and bilingual details without vault writes.',
  )
}
