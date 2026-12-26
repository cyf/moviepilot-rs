import { expect, test } from '@playwright/test'
import type { CommandPayload, FixtureCommand, FixtureSettings } from './fixtures'
import { fixturePassword } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'])
  test(`save and reopen scan path mappings in ${language}`, async ({ page }) => {
    const english = language === 'en'
    await page.addInitScript(initializeServerConnectionsFixture, language)
    await page.goto('/')
    await navigate(page, english ? 'Connections' : '连接配置')
    const panel = page.getByRole('region', {
      name: english ? 'Media server connections' : '媒体服务器连接',
      exact: true,
    })
    const server = panel.locator('article').filter({ hasText: 'Home 本地' })
    await server.getByRole('button', { name: english ? 'Settings' : '设置', exact: true }).click()
    const form = panel.getByRole('form', { name: english ? 'Edit media server' : '编辑媒体服务器', exact: true })
    const add = form.getByRole('button', { name: english ? 'Add scan path mapping' : '添加扫描路径映射', exact: true })
    const local = form.getByRole('textbox', {
      name: english ? 'Local library directory' : '本机媒体库目录',
      exact: true,
    })
    const remote = form.getByRole('textbox', {
      name: english ? 'Path on media server' : '媒体服务器上的路径',
      exact: true,
    })
    await add.click()
    await local.fill('D:/Media')
    await remote.fill('/srv/library')
    await form.screenshot({ path: `test-results/ui/server-scan-paths-${language}.png`, animations: 'disabled' })
    const save = form.getByRole('button', { name: english ? 'Save changes' : '保存设置', exact: true })
    await save.click()
    await expect(form).toBeHidden()
    await server.getByRole('button', { name: english ? 'Settings' : '设置', exact: true }).click()
    await expect(local).toHaveValue('D:/Media')
    await expect(remote).toHaveValue('/srv/library')
    await form.getByRole('button', { name: english ? 'Remove mapping 1' : '移除第 1 条映射' }).click()
    await save.click()
    await expect(form).toBeHidden()
    const saves = await page.evaluate(() =>
      window.serverConnectionsFixture.calls
        .filter((call) => call.type === 'save_media_server_connection')
        .map((call) => call.args.config.scan_paths),
    )
    expect(saves).toEqual([[{ local: 'D:/Media', remote: '/srv/library' }], []])
  })

for (const language of ['en', 'zh-Hans'])
  test(`TrimeMedia connection asks for a complete sign-in (${language})`, async ({ page }) => {
    const english = language === 'en'
    const credentialPassword = fixturePassword()
    await page.addInitScript(initializeServerConnectionsFixture, language)
    await page.goto('/')
    await navigate(page, english ? 'Connections' : '连接配置')
    const panel = page.getByRole('region', {
      name: english ? 'Media server connections' : '媒体服务器连接',
      exact: true,
    })
    await panel.getByRole('button', { name: english ? 'Add media server' : '添加媒体服务器', exact: true }).click()
    const form = panel.getByRole('form', { name: english ? 'Edit media server' : '编辑媒体服务器', exact: true })
    await form
      .getByRole('combobox', { name: english ? 'Media server' : '媒体服务器', exact: true })
      .selectOption('trimemedia')
    await form.getByRole('textbox', { name: english ? 'Server name' : '服务器名称', exact: true }).fill('Video 影视')
    await form
      .getByRole('textbox', { name: english ? 'Service URL' : '服务地址', exact: true })
      .fill('https://video.invalid')
    await form.getByLabel(english ? 'Username' : '用户名', { exact: true }).fill('fixture')
    const save = form.getByRole('button', { name: english ? 'Save changes' : '保存设置', exact: true })
    await expect(save).toBeDisabled()
    await form.getByLabel(english ? 'Password' : '密码', { exact: true }).fill(credentialPassword)
    await form
      .getByLabel(english ? 'Device access code (optional)' : '设备访问码（可选）', { exact: true })
      .fill('123456')
    await form.screenshot({ path: `test-results/ui/trimemedia-connection-${language}.png`, animations: 'disabled' })
    await save.click()
    await expect(form).not.toBeVisible()
    const saved = await page.evaluate(
      () => window.serverConnectionsFixture.calls.find((call) => call.type === 'save_media_server_connection').args,
    )
    expect(saved.config.kind).toBe('trimemedia')
    expect(JSON.parse(saved.token)).toEqual({
      username: 'fixture',
      password: credentialPassword,
      access_code: '123456',
    })
    await panel.getByRole('button', { name: english ? 'Add media server' : '添加媒体服务器', exact: true }).click()
    await form
      .getByRole('combobox', { name: english ? 'Media server' : '媒体服务器', exact: true })
      .selectOption('zspace')
    await expect(form.getByLabel(english ? 'Password' : '密码', { exact: true })).toBeVisible()
    await expect(
      form.getByLabel(english ? 'Device access code (optional)' : '设备访问码（可选）', { exact: true }),
    ).toHaveCount(0)
    await form.screenshot({ path: `test-results/ui/zspace-connection-${language}.png`, animations: 'disabled' })
    await form
      .getByRole('combobox', { name: english ? 'Media server' : '媒体服务器', exact: true })
      .selectOption('ugreen')
    await form.getByRole('textbox', { name: english ? 'Server name' : '服务器名称', exact: true }).fill('UGREEN')
    await form
      .getByRole('textbox', { name: english ? 'Service URL' : '服务地址', exact: true })
      .fill('https://nas.invalid')
    await form.getByLabel(english ? 'Username' : '用户名', { exact: true }).fill('fixture')
    await expect(save).toBeDisabled()
    await form.getByLabel(english ? 'Password' : '密码', { exact: true }).fill(credentialPassword)
    await expect(
      form.getByLabel(english ? 'Device access code (optional)' : '设备访问码（可选）', { exact: true }),
    ).toHaveCount(0)
    await form.screenshot({ path: `test-results/ui/ugreen-connection-${language}.png`, animations: 'disabled' })
    await save.click()
    await expect(form).not.toBeVisible()
    const ugreen = await page.evaluate(
      () =>
        window.serverConnectionsFixture.calls.filter((call) => call.type === 'save_media_server_connection').at(-1)
          ?.args,
    )
    expect(ugreen?.config.kind).toBe('ugreen')
    expect(JSON.parse(ugreen?.token ?? '')).toEqual({ username: 'fixture', password: credentialPassword })
  })

for (const language of ['en', 'zh-Hans'])
  test(`independent media servers, library choices and stale responses (${language})`, async ({ page }) => {
    const english = language === 'en',
      errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.addInitScript(initializeServerConnectionsFixture, language)
    await page.goto('/')
    await navigate(page, english ? 'Connections' : '连接配置')
    const panel = page.getByRole('region', {
      name: english ? 'Media server connections' : '媒体服务器连接',
      exact: true,
    })
    await panel.getByRole('heading', { name: 'Home 本地', exact: true }).waitFor()
    await panel.getByRole('button', { name: english ? 'Add media server' : '添加媒体服务器', exact: true }).click()
    const form = panel.getByRole('form', { name: english ? 'Edit media server' : '编辑媒体服务器', exact: true })
    await form.getByRole('combobox', { name: english ? 'Media server' : '媒体服务器', exact: true }).selectOption('vyo')
    await form.getByRole('textbox', { name: english ? 'Server name' : '服务器名称', exact: true }).fill('Cinema 影院')
    await form
      .getByRole('textbox', { name: english ? 'Service URL' : '服务地址', exact: true })
      .fill('http://cinema.invalid')
    await expect(
      form.getByRole('button', { name: english ? 'Load available libraries' : '加载可选媒体库', exact: true }),
    ).toBeDisabled()
    await page.evaluate(() => {
      window.serverConnectionsFixture.reject = true
    })
    await form.getByRole('button', { name: english ? 'Save changes' : '保存设置', exact: true }).click()
    await expect(form.getByRole('textbox', { name: english ? 'Server name' : '服务器名称', exact: true })).toHaveValue(
      'Cinema 影院',
    )
    await expect(panel.getByRole('alert')).toBeVisible()
    await form.getByRole('button', { name: english ? 'Save changes' : '保存设置', exact: true }).click()
    await expect(form).not.toBeVisible()
    const cinema = panel
      .locator('article')
      .filter({ has: page.getByRole('heading', { name: 'Cinema 影院', exact: true }) })
    expect(
      await page.evaluate(
        () => window.serverConnectionsFixture.instances.find((item) => item.config.id === 'server-c').config.kind,
      ),
    ).toBe('vyo')
    await cinema.getByRole('button', { name: english ? 'Settings' : '设置', exact: true }).click()
    await form
      .getByRole('button', { name: english ? 'Load available libraries' : '加载可选媒体库', exact: true })
      .click()
    const all = form.getByRole('checkbox', { name: english ? 'All server libraries' : '全部服务器媒体库', exact: true })
    await expect(all).toBeEnabled()
    await all.uncheck()
    await form.getByRole('checkbox', { name: 'Shows 剧集', exact: true }).uncheck()
    await form.getByRole('checkbox', { name: 'Films 电影', exact: true }).uncheck()
    await expect(form.getByRole('button', { name: english ? 'Save changes' : '保存设置', exact: true })).toBeDisabled()
    await form.getByRole('checkbox', { name: 'Films 电影', exact: true }).check()
    await form
      .getByRole('checkbox', {
        name: english
          ? 'Keep the server library in sync and use it for subscriptions'
          : '自动同步服务器媒体库，并用于订阅判断',
        exact: true,
      })
      .check()
    await form
      .getByRole('spinbutton', {
        name: english ? 'Synchronization interval (minutes)' : '同步间隔（分钟）',
        exact: true,
      })
      .fill('90')
    await form.screenshot({ path: `test-results/ui/media-servers-settings-${language}.png`, animations: 'disabled' })
    await form.getByRole('button', { name: english ? 'Save changes' : '保存设置', exact: true }).click()
    await expect(form).not.toBeVisible()
    expect(
      await page.evaluate(
        () =>
          window.serverConnectionsFixture.instances.find((item) => item.config.id === 'server-c').config.sync_libraries,
      ),
    ).toEqual(['films'])
    await cinema.getByRole('button', { name: english ? 'Test connection' : '测试连接', exact: true }).click()
    await expect(
      cinema.getByRole('button', { name: english ? 'Connection successful' : '连接成功', exact: true }),
    ).toBeVisible()
    await navigate(page, english ? 'Library' : '媒体库')
    await page.getByRole('button', { name: english ? 'Media server library' : '媒体服务器库', exact: true }).click()
    const selector = page.getByRole('combobox', {
      name: english ? 'Media server connection' : '媒体服务器连接',
      exact: true,
    })
    await selector.selectOption('server-a')
    await expect(page.getByRole('heading', { name: 'server-a film 2026', exact: true })).toBeVisible()
    await page
      .getByRole('textbox', {
        name: english ? 'Search the synchronized server library…' : '搜索已同步的服务器媒体库…',
        exact: true,
      })
      .fill('late')
    await page
      .locator('.server-filters')
      .getByRole('button', { name: english ? 'Search' : '搜索', exact: true })
      .click()
    await expect.poll(() => page.evaluate(() => !!window.serverConnectionsFixture.release)).toBe(true)
    await selector.selectOption('server-b')
    await expect(page.getByRole('heading', { name: 'server-b film 2026', exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.serverConnectionsFixture.release?.()
    })
    await expect(page.getByRole('heading', { name: 'server-a film 2026', exact: true })).not.toBeVisible()
    await page
      .getByRole('button', { name: english ? 'Synchronize server library' : '同步服务器媒体库', exact: true })
      .click()
    await page.getByRole('button', { name: english ? 'Refresh media server' : '刷新媒体服务器', exact: true }).click()
    const calls = await page.evaluate(() => window.serverConnectionsFixture.calls)
    expect(calls.some((call) => call.type === 'sync_server_library_on' && call.args.server_id === 'server-b')).toBe(
      true,
    )
    expect(calls.some((call) => call.type === 'refresh_server_library_on' && call.args.server_id === 'server-b')).toBe(
      true,
    )
    await page.screenshot({ path: `test-results/ui/media-servers-${language}.png`, animations: 'disabled' })
    await navigate(page, english ? 'Connections' : '连接配置')
    page.once('dialog', (dialog) => dialog.accept())
    await cinema.getByRole('button', { name: english ? 'Remove' : '删除', exact: true }).click()
    await expect(cinema).not.toBeVisible()
    expect(errors).toEqual([])
  })

declare global {
  interface Window {
    serverConnectionsFixture: ReturnType<typeof initializeServerConnectionsFixture>
  }
}

function initializeServerConnectionsFixture(language: string) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const config = (id: string, name: string) => ({
    id,
    revision: 'r1',
    name,
    kind: 'jellyfin',
    url: `http://${id}.invalid`,
    enabled: true,
    sync_enabled: false,
    sync_interval_minutes: 30,
    sync_libraries: [],
  })
  const state = {
    settings: {
      tmdb_url: 'https://api.themoviedb.org/3',
      prowlarr_url: '',
      qbittorrent_url: '',
      qbittorrent_username: '',
      library_path: '',
      path_mappings: [],
      language,
      theme: language === 'en' ? 'light' : 'dark',
      media_server_url: '',
      media_server_kind: 'jellyfin',
      media_server_sync_enabled: false,
    } as FixtureSettings,
    instances: [
      { config: config('server-a', 'Home 本地'), credential_saved: true },
      { config: config('server-b', 'NAS 远程'), credential_saved: false },
    ],
    calls: [] as FixtureCommand[],
    reject: false,
    release: null as (() => void) | null,
  }
  Object.assign(window, { serverConnectionsFixture: state })
  Object.defineProperty(window, '__TAURI_INTERNALS__', {
    value: {
      transformCallback: () => 1,
      invoke: async (command: string, payload: CommandPayload) => {
        if (command === 'server_selection') {
          const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
          const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
          return {
            target: 'local',
            endpoint: null,
            session: { target: 'local', endpoint: null, generation: 1, settings },
          }
        }
        if (command === 'plugin:event|listen') return 1
        if (command === 'plugin:event|unlisten') return
        const { type, args } = payload.command
        state.calls.push({ type, args: structuredClone(args) })
        switch (type) {
          case 'get_settings':
            return structuredClone(state.settings)
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'library_inventory':
            return { files: [], last_scan: null }
          case 'media_server_connections':
            return structuredClone(state.instances)
          case 'save_media_server_connection': {
            if (state.reject) {
              state.reject = false
              throw { code: 'server_changed', message: '' }
            }
            const entry = {
              config: { ...args.config, id: args.config.id || 'server-c', revision: 'r2' },
              credential_saved: args.token !== null ? !!args.token : true,
            }
            state.instances = [...state.instances.filter((item) => item.config.id !== entry.config.id), entry]
            return structuredClone(entry)
          }
          case 'delete_media_server_connection':
            state.instances = state.instances.filter((item) => item.config.id !== args.id)
            return
          case 'media_server_libraries':
            return [
              { id: 'films', name: 'Films 电影', kind: 'movie', locations: [] },
              { id: 'shows', name: 'Shows 剧集', kind: 'tv', locations: [] },
            ]
          case 'test_media_server_connection':
            return
          case 'refresh_server_library_on':
            return
          case 'sync_server_library_on':
            return { id: 'job', state: 'completed' }
          case 'server_library_status':
          case 'server_library_status_on':
            return {
              server_kind: 'jellyfin',
              libraries: [{ id: 'films', name: 'Films 电影', kind: 'movie', locations: [] }],
              synced_at: '2026-10-24T00:00:00Z',
              attempted_at: null,
              error_code: null,
              job_id: null,
              syncing: false,
              current: true,
              enabled: false,
              movies: 1,
              shows: 0,
              episodes: 0,
              matched: 1,
            }
          case 'server_library_items': {
            if (args.request.query === 'late')
              await new Promise<void>((resolve) => {
                state.release = resolve
              })
            const item = {
              id: 'same-id',
              library_id: 'films',
              title: `${args.request.server_id || 'legacy'} film`,
              year: '2026',
              kind: 'movie',
              overview: '',
              tmdb_id: 42,
              series_id: null,
              series_title: '',
              season: null,
              episodes: [],
              paths: [`/${args.request.server_id}/film.mkv`],
              recognition: {
                rule_priority: null,
                rule_facts: null,
                title: '',
                year: null,
                season: null,
                episodes: [],
                resolution: 1080,
                source: 'unknown',
                proper: false,
              },
            }
            return { items: [item], page: 1, total: 1, pages: 1 }
          }
          default:
            return []
        }
      },
    },
  })

  return state
}
