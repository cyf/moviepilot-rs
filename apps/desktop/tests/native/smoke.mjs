import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { cp, mkdir, mkdtemp, readFile, rm, unlink, writeFile } from 'node:fs/promises'
import { createServer as createHttpServer } from 'node:http'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { dirname, isAbsolute, join } from 'node:path'
import { workspaceRoot } from '../../../../tools/workspace/paths.mjs'
import { smokeArtwork } from './artwork.mjs'
import { smokeAssistant } from './assistant.mjs'
import { smokeDatabaseBackups } from './backups.mjs'
import { smokeCallbacks } from './callbacks.mjs'
import { smokeCatalogFilters } from './catalog-filters.mjs'
import { connectToCef, selectLocalServer } from './cef.mjs'
import { smokeClassificationAnalysis } from './classification-analysis.mjs'
import { smokeCookieCloud } from './cookiecloud.mjs'
import { smokeDownloadRemoval } from './download-removal.mjs'
import { smokeDownloaderConnections } from './downloader-connections.mjs'
import { updateFixture } from './fixture.mjs'
import { smokeIntake } from './intake.mjs'
import {
  callMpc,
  daemonStatus,
  initializeVault,
  smokeDaemonClientLifetime,
  smokeInterfaces,
  stopDaemon,
  terminateGui,
} from './interfaces.mjs'
import { smokeLibraryMatching } from './library-matching.mjs'
import { smokeMcpClients } from './mcp-clients.mjs'
import { smokeMediaServerConnections } from './media-server-connections.mjs'
import { prepareMessaging, smokeMessaging } from './messaging.mjs'
import { smokeModelProtocols } from './model-protocols.mjs'
import { smokeMusic } from './music.mjs'
import { smokeMusicLibrary } from './music-library.mjs'
import { smokeMusicOrganization } from './music-organization.mjs'
import { smokeMusicRecognition } from './music-recognition.mjs'
import { smokeMusicRecordings } from './music-recordings.mjs'
import { navigate, resolvedToken } from './navigate.mjs'
import { smokeNfoImports } from './nfo-import.mjs'
import { smokePeople } from './people.mjs'
import { smokeRecordingAcquisition } from './recording-acquisition.mjs'
import { smokeRecordingSubscriptions } from './recording-subscriptions.mjs'
import { smokeOfflineRecovery } from './recovery.mjs'
import { smokeRtorrentDirectory } from './rtorrent-directory.mjs'
import { smokeRtorrentSettings } from './rtorrent-settings.mjs'
import { smokeScrapeBatches } from './scrape-batch.mjs'
import { smokeSiteRss } from './site-rss.mjs'
import { smokeSiteStatistics } from './site-statistics.mjs'
import { smokeStorage } from './storage.mjs'
import { smokeSubscriptionShare } from './subscription-share.mjs'
import { smokeTorrentSettings } from './torrent-settings.mjs'
import { smokeWindowChrome } from './window-chrome.mjs'

if (process.platform !== 'win32') throw new Error('This smoke driver requires Windows.')
// An isolated acceptance binary lets checks run while the developer's usual
// target/debug executable is open and locked by Windows.
const executable = process.env.MOVIEPILOT_NATIVE_SMOKE_EXECUTABLE ?? join(workspaceRoot, 'target/debug/mpg.exe')
if (!isAbsolute(executable)) throw new Error('MOVIEPILOT_NATIVE_SMOKE_EXECUTABLE must be an absolute path.')
async function waitForNative(predicate, description, timeout = 10000) {
  const deadline = Date.now() + timeout
  while (Date.now() < deadline) {
    if (await predicate()) return
    await new Promise((resolve) => setTimeout(resolve, 50))
  }
  throw Error(description)
}
const root = await mkdtemp(join(tmpdir(), 'moviepilot-native-smoke-'))
await initializeVault(root)
prepareMessaging(root)
const socket = createServer()
await new Promise((resolve) => socket.listen(0, '127.0.0.1', resolve))
const port = socket.address().port
await new Promise((resolve) => socket.close(resolve))
const app = spawn(executable, [], {
  windowsHide: true,
  stdio: 'pipe',
  env: {
    ...process.env,
    MOVIEPILOT_TEST_DATA_DIR: root,
    MOVIEPILOT_TEST_DEBUG_PORT: String(port),
  },
})
let output = '',
  spawnError
app.stdout.on('data', (data) => (output += data))
app.stderr.on('data', (data) => (output += data))
app.on('error', (error) => {
  spawnError = error
  output += error.message
})
let browser, page, transmissionServer, rtorrentServer, siteServer, failure
const cleanupFailures = []
async function cleanup(description, action) {
  try {
    await action()
    return true
  } catch (error) {
    cleanupFailures.push(error)
    console.error(`Native cleanup failed (${description}):`, error)
    return false
  }
}
const rtorrentSockets = new Set()
try {
  const connection = await connectToCef(port, () => {
    if (spawnError) throw spawnError
    if (app.exitCode !== null || app.signalCode !== null)
      throw new Error(`Desktop exited with ${app.exitCode ?? app.signalCode}: ${output}`)
  })
  browser = connection.browser
  page = connection.page
  page.on('pageerror', (error) => console.error('Native renderer error:', error.message, error.stack ?? ''))
  assert.equal((await daemonStatus(root)).state, 'stopped')
  await selectLocalServer(page)
  await page.getByRole('heading', { name: 'Overview' }).waitFor()
  console.log('Native frontend origin:', new URL(page.url()).origin)
  const dashboard = await page.evaluate(async () =>
    window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'dashboard' },
    }),
  )
  assert.equal(dashboard.library_items, 0)
  let daemon = await smokeInterfaces(page, root, app.pid)
  await smokeWindowChrome(page, app.pid, waitForNative)
  for (const [anchor, tabs, target, label] of [
    ['.brand', 2, '.section-tab[data-section="automation"]', 'Topbar section'],
    ['.sidebar .nav-item[data-page="overview"]', 1, '.sidebar .nav-item[data-page="discover"]', 'Sidebar page'],
  ]) {
    await page.locator(anchor).focus()
    for (let index = 0; index < tabs; index++) await page.keyboard.press('Tab')
    const focus = await page.locator(target).evaluate((button) => {
      const navigation = button.closest('nav')
      const style = getComputedStyle(button)
      const bounds = button.getBoundingClientRect()
      const clip = navigation.getBoundingClientRect()
      const width = Number.parseFloat(style.outlineWidth)
      const expansion = width + Number.parseFloat(style.outlineOffset)
      return {
        visible:
          button === document.activeElement &&
          button.matches(':focus-visible') &&
          style.outlineStyle !== 'none' &&
          width > 0,
        contained:
          bounds.left - expansion >= clip.left + navigation.clientLeft - 0.5 &&
          bounds.top - expansion >= clip.top + navigation.clientTop - 0.5 &&
          bounds.right + expansion <= clip.left + navigation.clientLeft + navigation.clientWidth + 0.5 &&
          bounds.bottom + expansion <= clip.top + navigation.clientTop + navigation.clientHeight + 0.5,
      }
    })
    assert(focus.visible, `${label} keyboard focus is missing`)
    assert(focus.contained, `${label} keyboard focus is clipped by the scrolling navigation`)
  }
  await page.getByRole('button', { name: 'App center', exact: true }).click()
  await page
    .locator('.app-center-panel')
    .getByRole('searchbox', { name: 'Search pages and extensions…', exact: true })
    .fill('Appearance')
  await page.keyboard.press('Tab')
  await page.keyboard.press('Enter')
  await page.getByRole('heading', { name: 'Appearance & language', exact: true }).waitFor()
  await waitForNative(
    () => page.locator('main').evaluate((element) => element === document.activeElement),
    'App-center navigation did not focus the selected page',
  )
  assert.equal(await page.locator('.app-center-panel').count(), 0)
  await navigate(page, 'Overview')
  // The hue preview changes the rendered styles without replacing the saved
  // SQLite/cache preference. The Settings save below publishes this selection.
  const paletteTrigger = page.getByRole('button', { name: 'Theme color', exact: true })
  await paletteTrigger.click()
  const nativeHue = page.locator('.palette-panel').getByRole('slider', { name: 'Theme color', exact: true })
  await nativeHue.fill('150')
  await waitForNative(
    () => page.evaluate(() => document.documentElement.style.getPropertyValue('--hue') === '150'),
    'Hue preview did not apply',
  )
  assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem('moviepilot.appearance.v1')).hue), 250)
  await page.keyboard.press('Escape')
  assert.equal(await paletteTrigger.getAttribute('aria-expanded'), 'false')
  await paletteTrigger.click()
  await page.locator('.palette-panel').getByRole('button', { name: 'Open appearance settings', exact: true }).click()
  await page.getByRole('heading', { name: 'Appearance & language', exact: true }).waitFor()
  assert.equal(await page.locator('.palette-panel').count(), 0)
  assert.equal(await page.locator('.section-tab[data-section="manage"]').getAttribute('aria-current'), 'page')
  await waitForNative(
    () => page.locator('.theme-color-field input').evaluate((element) => element === document.activeElement),
    'Appearance shortcut did not focus the Settings slider',
  )
  assert.equal(await page.locator('.theme-color-field input').inputValue(), '150')
  await page.getByRole('combobox', { name: 'Theme', exact: true }).selectOption('light')
  await navigate(page, 'Services & connections')
  // The temporary SQLite profile shares the real OS vault. Never generate fixture tokens here.
  const mcpPanel = page.getByRole('region', { name: 'Remote API and MCP', exact: true })
  await mcpPanel.getByRole('button', { name: 'Remote API and MCP', exact: true }).click()
  await mcpPanel.getByText('API and MCP server is stopped', { exact: true }).waitFor()
  assert.equal(
    await mcpPanel.locator('.connection-tool-list').getByRole('checkbox').count(),
    (
      await page.evaluate(async () =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'service_tools' },
        }),
      )
    ).length,
  )
  await mcpPanel.getByRole('checkbox', { name: 'Enable API and MCP server', exact: true }).check()
  await mcpPanel.getByRole('button', { name: 'Save MCP settings', exact: true }).click()
  await mcpPanel
    .getByRole('alert')
    .filter({ hasText: 'Generate an access token before enabling API and MCP.' })
    .waitFor()
  await mcpPanel.getByRole('checkbox', { name: 'Enable API and MCP server', exact: true }).uncheck()
  await mcpPanel.getByRole('checkbox', { name: /Start workflow/ }).check()
  await mcpPanel.getByRole('spinbutton', { name: 'Server port', exact: true }).fill('33262')
  await mcpPanel.getByRole('button', { name: 'Save MCP settings', exact: true }).click()
  await waitForNative(
    () => mcpPanel.getByRole('button', { name: 'Generate access token', exact: true }).isEnabled(),
    'MCP settings did not save',
  )
  await mcpPanel.screenshot({ path: 'test-results/native/mcp-en-light.png', animations: 'disabled' })
  await mcpPanel.getByRole('button', { name: 'Remote API and MCP', exact: true }).click()
  await navigate(page, 'Appearance & language')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '自动化规则')
  const systemSubscriptionInterval = page.getByRole('spinbutton', { name: '系统订阅搜索间隔（小时）', exact: true })
  assert.equal(await systemSubscriptionInterval.inputValue(), '24')
  await systemSubscriptionInterval.fill('8760')
  await navigate(page, '下载器配置')
  const defaultDownloadDirectory = page.getByRole('textbox', { name: '默认下载目录', exact: true })
  assert.equal(await defaultDownloadDirectory.inputValue(), '')
  await defaultDownloadDirectory.fill('/remote-downloads')
  await navigate(page, '存储与整理')
  const globalRecognition = page.getByRole('group', { name: '全局识别词', exact: true })
  await globalRecognition
    .getByRole('textbox', { name: '自定义识别词', exact: true })
    .fill('Native.Alias => Native.Show')
  await globalRecognition.locator('summary').click()
  await globalRecognition
    .getByRole('textbox', { name: '示例资源名或文件名', exact: true })
    .fill('Native.Alias.S01E01.1080p')
  await globalRecognition.getByRole('button', { name: '预览识别', exact: true }).click()
  await globalRecognition.locator('output').filter({ hasText: 'Native.Show.S01E01.1080p' }).waitFor()
  await globalRecognition.screenshot({
    path: 'test-results/native/recognition-words-zh-Hans-dark.png',
    animations: 'disabled',
  })
  const namingPanel = page.getByRole('region', { name: '整理命名', exact: true })
  const namingRule = 'Custom/{{title}}/{{original_name}}{{fileExt}}'
  await namingPanel.getByRole('textbox', { name: '电影命名模板', exact: true }).fill(namingRule)
  await namingPanel.getByRole('button', { name: '预览命名', exact: true }).click()
  assert.equal(await namingPanel.locator('output code').textContent(), 'Custom/Example/Example.2026.1080p.WEB-DL.mkv')
  await namingPanel.getByRole('textbox', { name: '电影命名模板', exact: true }).fill('../{{title}}{{fileExt}}')
  await namingPanel.getByRole('button', { name: '预览命名', exact: true }).click()
  await namingPanel.getByRole('alert').filter({ hasText: '保留原扩展名的相对视频路径' }).waitFor()
  await namingPanel.getByRole('textbox', { name: '电影命名模板', exact: true }).fill(namingRule)
  await namingPanel.getByRole('combobox', { name: '示例类型', exact: true }).selectOption('tv')
  await namingPanel.getByRole('button', { name: '预览命名', exact: true }).click()
  assert.equal(
    await namingPanel.locator('output code').textContent(),
    'TV/Example (2026) [tmdb-42]/Season 01/Example (2026) - S01E02E03.mkv',
  )
  await namingPanel.screenshot({ path: 'test-results/native/naming-zh-Hans-dark.png', animations: 'disabled' })
  await page.getByRole('button', { name: '保存设置', exact: true }).click()
  await page.getByRole('status').filter({ hasText: '设置已保存。' }).waitFor()
  const saved = await page.evaluate(async () =>
    window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'get_settings' },
    }),
  )
  assert.equal(saved.language, 'zh-Hans')
  assert.equal(saved.theme, 'dark')
  assert.equal(saved.hue, 150)
  assert.equal(saved.subscription_search_interval_hours, 8760)
  assert.equal(saved.download_directory, '/remote-downloads')
  assert.equal(saved.naming.movie, namingRule)
  assert.deepEqual(saved.recognition_words, ['Native.Alias => Native.Show'])
  assert.equal(saved.postprocessing.enabled, false)
  assert.equal(await page.locator('html').evaluate((el) => getComputedStyle(el).colorScheme), 'dark')
  assert.deepEqual(await page.evaluate(() => JSON.parse(localStorage.getItem('moviepilot.appearance.v1'))), {
    language: 'zh-Hans',
    theme: 'dark',
    hue: 150,
  })
  // A transient toast follows the current language; an unsaved preview does not replace saved preferences.
  await navigate(page, '外观与语言')
  await page.getByRole('combobox', { name: '语言', exact: true }).selectOption('en')
  await page.getByRole('status').filter({ hasText: 'Settings saved.' }).waitFor()
  await page.getByRole('combobox', { name: 'Theme', exact: true }).selectOption('light')
  assert.equal(await page.locator('html').evaluate((el) => getComputedStyle(el).colorScheme), 'light')
  // The palette is hue-driven, so tie the rendered background to its token
  // rather than pinning a generated color.
  assert.equal(
    await page.locator('html').evaluate((el) => getComputedStyle(el).backgroundColor),
    await resolvedToken(page, '--bg'),
  )
  await paletteTrigger.click()
  await nativeHue.fill('320')
  await waitForNative(
    () => page.evaluate(() => document.documentElement.style.getPropertyValue('--hue') === '320'),
    'Unsaved hue did not apply',
  )
  assert.deepEqual(await page.evaluate(() => JSON.parse(localStorage.getItem('moviepilot.appearance.v1'))), {
    language: 'zh-Hans',
    theme: 'dark',
    hue: 150,
  })
  await page.keyboard.press('Escape')
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  assert.equal(await page.locator('html').getAttribute('lang'), 'zh-Hans')
  assert.equal(await page.locator('html').getAttribute('data-theme'), 'dark')
  assert.equal(await page.evaluate(() => document.documentElement.style.getPropertyValue('--hue')), '150')
  assert.equal(
    await page.locator('html').evaluate((el) => getComputedStyle(el).backgroundColor),
    await resolvedToken(page, '--bg'),
  )
  await page.screenshot({ path: 'test-results/native/zh-Hans-dark.png', animations: 'disabled' })
  await navigate(page, '发现')
  await page.getByRole('heading', { name: '发现', exact: true }).waitFor()
  assert(await page.getByRole('combobox', { name: '浏览分类', exact: true }).isDisabled())
  await page.getByRole('button', { name: '电影合集', exact: true }).click()
  await page.getByRole('textbox', { name: '合集名称', exact: true }).fill('Native collection')
  assert(await page.getByRole('button', { name: '搜索合集', exact: true }).isDisabled())
  for (const command of [
    { type: 'collection_details', args: { id: 0 } },
    { type: 'search_collections', args: { query: '', page: 1 } },
  ]) {
    const code = await page.evaluate(async (command) => {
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
    assert.equal(code, 'browse_request')
  }
  await page.screenshot({ path: 'test-results/native/collections-zh-Hans-dark.png', animations: 'disabled' })
  await page.getByRole('button', { name: '打开设置', exact: true }).click()
  await page.getByRole('heading', { name: '服务与连接', exact: true }).waitFor()
  await navigate(page, '下载器配置')
  assert.equal(await defaultDownloadDirectory.inputValue(), '/remote-downloads')
  await navigate(page, '存储与整理')
  assert.equal(await page.getByRole('textbox', { name: '电影命名模板', exact: true }).inputValue(), namingRule)
  assert.equal(
    await page
      .getByRole('group', { name: '全局识别词', exact: true })
      .getByRole('textbox', { name: '自定义识别词', exact: true })
      .inputValue(),
    'Native.Alias => Native.Show',
  )
  const savedMcp = await page.evaluate(async () =>
    window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'mcp_state' },
    }),
  )
  assert.equal(savedMcp.config.enabled, false)
  assert.equal(savedMcp.config.bind_address, '127.0.0.1')
  assert.equal(savedMcp.config.port, 33262)
  assert.equal(savedMcp.config.tools.length, 10)
  assert(savedMcp.config.tools.includes('moviepilot_start_workflow'))
  assert.equal(savedMcp.credential_saved, false)
  assert.equal(savedMcp.running, false)
  await navigate(page, '服务与连接')
  const localizedMcp = page.getByRole('region', { name: '远程 API 与 MCP', exact: true })
  await localizedMcp.getByRole('button', { name: '远程 API 与 MCP', exact: true }).click()
  await localizedMcp.getByText('API 与 MCP 服务已停止', { exact: true }).waitFor()
  assert(await localizedMcp.getByRole('checkbox', { name: /启动工作流/ }).isChecked())
  assert.equal(await localizedMcp.getByRole('textbox', { name: '监听地址', exact: true }).inputValue(), '127.0.0.1')
  assert.equal(await localizedMcp.getByRole('spinbutton', { name: '服务端口', exact: true }).inputValue(), '33262')
  await localizedMcp.screenshot({ path: 'test-results/native/mcp-zh-Hans-dark.png', animations: 'disabled' })
  await localizedMcp.getByRole('button', { name: '远程 API 与 MCP', exact: true }).click()
  // Classification uses offline facts, real IPC and the temporary SQLite profile.
  const nativeClassification = await page.evaluate(async () => {
    const execute = async (command) =>
      window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command,
      })
    const library = await execute({ type: 'classification_library' })
    const policy = {
      ...library.state.policy,
      enabled: true,
      fetch_missing_metadata: false,
      categories: [
        {
          id: 'native-series',
          name: 'Native Series',
          media_kind: 'tv',
          path: ['Series'],
          enabled: true,
          labels: ['native'],
        },
      ],
      rules: [
        {
          id: 'series',
          name: 'TV series',
          kind: 'category',
          enabled: true,
          media_kinds: ['tv'],
          sources: ['tmdb'],
          category_id: 'native-series',
          labels: [],
          when: { kind: 'compare', field: 'media.type', operator: 'equals', value: 'tv' },
        },
      ],
    }
    const state = await execute({ type: 'save_classification_policy', args: { policy } })
    const result = await execute({
      type: 'preview_classification',
      args: {
        request: {
          policy: state.policy,
          media: {
            id: 42,
            kind: 'tv',
            title: 'Native Show',
            original_title: 'Native Show',
            year: '2026',
            overview: '',
            poster: null,
            backdrop: null,
            rating: 8,
          },
          category_id: null,
          fetch_metadata: false,
        },
      },
    })
    return { policy: state.policy, result }
  })
  assert.equal(nativeClassification.result.snapshot.effective.category_id, 'native-series')
  assert.deepEqual(nativeClassification.result.snapshot.labels, ['native'])
  await navigate(page, '存储与整理')
  const classificationPanel = page.getByRole('region', { name: '媒体分类', exact: true })
  await classificationPanel.getByRole('button', { name: '重新加载已发布策略', exact: true }).click()
  await classificationPanel.getByRole('textbox', { name: '名称', exact: true }).first().waitFor()
  assert.equal(
    await classificationPanel.getByRole('textbox', { name: '名称', exact: true }).first().inputValue(),
    'Native Series',
  )
  await classificationPanel.screenshot({
    path: 'test-results/native/classification-zh-Hans-dark.png',
    animations: 'disabled',
  })
  // Keep subsequent integration fixtures independent of automatic classification.
  await classificationPanel.getByRole('checkbox', { name: '启用自动分类', exact: true }).uncheck()
  await classificationPanel.getByRole('button', { name: '发布分类策略', exact: true }).click()
  await classificationPanel.getByRole('status').filter({ hasText: '分类策略已发布。' }).waitFor()
  // Build and recover a graph using real UI, IPC and SQLite, with no service credentials.
  await smokeAssistant(page, waitForNative)
  await smokeModelProtocols(page, waitForNative)
  await smokeMcpClients(page, waitForNative, root)
  await navigate(page, '工作流')
  await page.getByRole('button', { name: '新建工作流', exact: true }).click()
  let workflowDialog = page.getByRole('dialog', { name: '新建工作流', exact: true })
  await workflowDialog.getByRole('textbox', { name: '工作流名称', exact: true }).fill('Native workflow')
  const actionEditors = workflowDialog.locator('.workflow-action-editor')
  await workflowDialog.getByRole('button', { name: '添加动作', exact: true }).click()
  await actionEditors.nth(0).getByRole('textbox', { name: '动作名称（可选）', exact: true }).fill('First')
  await actionEditors.nth(0).getByRole('textbox', { name: '通知内容', exact: true }).fill('Native workflow checkpoint')
  await actionEditors.nth(0).getByText('数据与条件', { exact: true }).click()
  await actionEditors
    .nth(0)
    .getByRole('textbox', { name: '条件表达式（可选）', exact: true })
    .fill("event is none and run.name == 'Native workflow'")
  await workflowDialog.getByRole('button', { name: '添加动作', exact: true }).click()
  await actionEditors.nth(1).getByRole('combobox', { name: '动作', exact: true }).selectOption('refresh_media_server')
  await actionEditors.nth(1).getByRole('textbox', { name: '动作名称（可选）', exact: true }).fill('Refresh')
  await workflowDialog.getByRole('button', { name: '添加动作', exact: true }).click()
  await actionEditors.nth(2).getByRole('textbox', { name: '动作名称（可选）', exact: true }).fill('Last')
  await actionEditors.nth(2).getByRole('textbox', { name: '通知内容', exact: true }).fill('Native workflow continued')
  const firstActionId = await actionEditors.nth(0).locator('.workflow-data-editor code').textContent()
  const refreshActionId = await actionEditors.nth(1).locator('.workflow-data-editor code').textContent()
  await actionEditors.nth(2).getByText('数据与条件', { exact: true }).click()
  await actionEditors
    .nth(2)
    .getByRole('textbox', { name: '条件表达式（可选）', exact: true })
    .fill(
      `nodes[${JSON.stringify(refreshActionId)}].state == 'succeeded' and not nodes[${JSON.stringify(refreshActionId)}].output_available`,
    )
  const inputExpression = `'Native workflow continued' if outputs[${JSON.stringify(firstActionId)}].message == 'Native workflow checkpoint' else 'unexpected'`
  await actionEditors.nth(2).getByRole('textbox', { name: '输入表达式（可选）', exact: true }).fill(inputExpression)
  await workflowDialog.getByRole('button', { name: '添加连接', exact: true }).click()
  await workflowDialog.getByRole('button', { name: '添加连接', exact: true }).click()
  const connections = workflowDialog.locator('.workflow-edge-editor')
  await connections.nth(1).getByRole('combobox', { name: '起始动作', exact: true }).selectOption({ label: 'Refresh' })
  await connections.nth(1).getByRole('combobox', { name: '目标动作', exact: true }).selectOption({ label: 'Last' })
  await workflowDialog.getByRole('button', { name: '保存工作流', exact: true }).click()
  await page.getByRole('heading', { name: 'Native workflow', exact: true }).waitFor()
  await page.getByRole('button', { name: '立即运行', exact: true }).click()
  workflowDialog = page.getByRole('dialog', { name: '执行详情', exact: true })
  await workflowDialog.getByRole('combobox', { name: '恢复方式', exact: true }).waitFor()
  assert(await workflowDialog.getByRole('button', { name: '从检查点继续', exact: true }).isDisabled())
  await workflowDialog.getByRole('combobox', { name: '恢复方式', exact: true }).selectOption('mark_succeeded')
  page.once('dialog', (dialog) => dialog.accept())
  await workflowDialog.getByRole('button', { name: '从检查点继续', exact: true }).click()
  await waitForNative(
    () =>
      page.evaluate(async () => {
        const history = await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'workflow_runs', args: { workflow_id: null, page: 1 } },
        })
        return history.items.find((run) => run.definition.name === 'Native workflow')?.state === 'completed'
      }),
    'Recovered workflow did not finish',
  )
  await workflowDialog.getByRole('button', { name: '关闭', exact: true }).click()
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  await navigate(page, '工作流')
  await page
    .locator('.workflow-run-row')
    .filter({ has: page.getByRole('heading', { name: 'Native workflow', exact: true }) })
    .getByRole('button', { name: '查看执行', exact: true })
    .click()
  workflowDialog = page.getByRole('dialog', { name: '执行详情', exact: true })
  const run = await page.evaluate(async () => {
    const history = await window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'workflow_runs', args: { workflow_id: null, page: 1 } },
    })
    return history.items.find((run) => run.definition.name === 'Native workflow')
  })
  assert.equal(run.state, 'completed')
  assert.equal(run.resumes, 1)
  assert.equal(run.nodes[0].attempts, 1)
  assert.equal(run.reviews[0].resolution, 'mark_succeeded')
  assert.equal(run.nodes[0].output.value.message, 'Native workflow checkpoint')
  assert.equal(run.nodes[1].output, null)
  assert.equal(run.nodes[2].output.value.message, 'Native workflow continued')
  assert.equal(run.definition.nodes[2].inputs.message, inputExpression)
  const savedOutput = workflowDialog.locator('.workflow-node-history > li').nth(2).locator('.workflow-output')
  await savedOutput.getByText('已保存的输出（JSON）', { exact: true }).click()
  assert.deepEqual(JSON.parse(await savedOutput.locator('pre').textContent()), { message: 'Native workflow continued' })
  const workflowNotices = await page.evaluate(async () =>
    window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'notifications' },
    }),
  )
  assert.equal(workflowNotices.filter((notice) => notice.message === 'Native workflow checkpoint').length, 1)
  assert.equal(workflowNotices.filter((notice) => notice.message === 'Native workflow continued').length, 1)
  const reviewedAction = workflowDialog.locator('.workflow-node-history > li').nth(1).locator('details')
  await reviewedAction.getByText('尝试记录', { exact: true }).click()
  await reviewedAction.getByRole('cell', { name: '第 1 次尝试', exact: true }).waitFor()
  await reviewedAction.getByRole('heading', { name: '恢复处理记录', exact: true }).waitFor()
  await reviewedAction.getByText(/^已完成 ·/).waitFor()
  await page.screenshot({ path: 'test-results/native/workflows-zh-Hans-dark.png', animations: 'disabled' })
  await workflowDialog.getByRole('button', { name: '关闭', exact: true }).click()
  await smokeMessaging(page, waitForNative, root)
  // SQLite isolation does not isolate the OS vault. Save no secret and send no real toast.
  await navigate(page, '通知')
  await page.getByRole('tab', { name: '收件箱', exact: true }).click()
  await page.getByRole('button', { name: '通知渠道', exact: true }).click()
  await page.getByRole('button', { name: '添加渠道', exact: true }).click()
  const notificationDialog = page.getByRole('dialog', { name: '添加渠道', exact: true })
  await notificationDialog.getByRole('textbox', { name: '渠道名称', exact: true }).fill('Native credential preflight')
  await notificationDialog.getByRole('combobox', { name: '渠道类型', exact: true }).selectOption('slack')
  await notificationDialog.getByRole('textbox', { name: 'API 基础地址', exact: true }).fill('http://127.0.0.1:1')
  await notificationDialog.getByRole('textbox', { name: '聊天 / 频道 ID', exact: true }).fill('C_NATIVE')
  await notificationDialog.getByRole('button', { name: '保存设置', exact: true }).click()
  await notificationDialog.waitFor({ state: 'hidden' })
  const notificationCard = page
    .locator('.notification-channel')
    .filter({ has: page.getByRole('heading', { name: 'Native credential preflight', exact: true }) })
  await notificationCard.getByText('未配置', { exact: true }).waitFor()
  await notificationCard.getByRole('button', { name: '发送测试通知', exact: true }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: '发送测试通知', exact: true }).click()
  const notificationRow = page.locator('.notification-delivery-row').filter({ hasText: 'Native credential preflight' })
  await notificationRow.locator('.badge').filter({ hasText: '失败' }).waitFor()
  await notificationRow.locator('.feed-error').filter({ hasText: '请检查已保存的令牌或 Webhook 地址' }).waitFor()
  const nativeDelivery = await page.evaluate(
    async () =>
      (
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'notification_deliveries', args: { page: 0 } },
        })
      ).items[0],
  )
  assert.equal(nativeDelivery.state, 'failed')
  assert.equal(nativeDelivery.error_code, 'credentials')
  assert.equal(nativeDelivery.language, 'zh-Hans')
  const nativeChannel = await page.evaluate(
    async () =>
      (
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'notification_channels' },
        })
      )[0],
  )
  assert.equal(nativeChannel.credential_saved, false)
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  await navigate(page, '通知')
  await page.getByRole('button', { name: '发送历史', exact: true }).click()
  await notificationRow.locator('.badge').filter({ hasText: '失败' }).waitFor()
  await page.getByText('MoviePilot Desktop 测试通知', { exact: true }).first().waitFor()
  await page.screenshot({ path: 'test-results/native/notifications-zh-Hans-dark.png', animations: 'disabled' })
  await page.getByRole('dialog', { name: '发送历史', exact: true }).press('Escape')
  // Exercise every new provider's real form/serde boundary without secrets or external sends.
  for (const kind of ['ding_talk', 'feishu', 'synology_chat', 'voce_chat']) {
    await page.getByRole('button', { name: '通知渠道', exact: true }).click()
    await page.getByRole('button', { name: '添加渠道', exact: true }).click()
    const editor = page.getByRole('dialog', { name: '添加渠道', exact: true })
    await editor.getByRole('textbox', { name: '渠道名称', exact: true }).fill(`Native ${kind}`)
    await editor.getByRole('combobox', { name: '渠道类型', exact: true }).selectOption(kind)
    if (kind === 'feishu' || kind === 'voce_chat') {
      await editor.getByRole('textbox', { name: 'API 基础地址', exact: true }).fill('http://127.0.0.1:1')
      await editor
        .getByRole('textbox', {
          name: kind === 'feishu' ? '接收标识' : '接收对象（频道 ID、GID#ID 或 UID#ID）',
          exact: true,
        })
        .fill(kind === 'feishu' ? 'ou_native' : 'UID#42')
    }
    if (kind === 'feishu')
      await editor.getByRole('combobox', { name: '接收标识类型', exact: true }).selectOption('open_id')
    await editor.getByRole('button', { name: '保存设置', exact: true }).click()
    await editor.waitFor({ state: 'hidden' })
    const card = page
      .locator('.notification-channel')
      .filter({ has: page.getByRole('heading', { name: `Native ${kind}`, exact: true }) })
    await card.getByRole('button', { name: '发送测试通知', exact: true }).click()
    await page.getByRole('alertdialog').getByRole('button', { name: '发送测试通知', exact: true }).click()
    const row = page.locator('.notification-delivery-row').filter({ hasText: `Native ${kind}` })
    await row.locator('.badge').filter({ hasText: '失败' }).waitFor()
    await row.locator('.feed-error').filter({ hasText: '请检查已保存的令牌或 Webhook 地址' }).waitFor()
    await page.getByRole('dialog', { name: '发送历史', exact: true }).press('Escape')
    await page.getByRole('button', { name: '通知渠道', exact: true }).click()
    await card.getByRole('button', { name: '暂停', exact: true }).click()
    await page.getByRole('dialog', { name: '通知渠道', exact: true }).press('Escape')
  }
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  await navigate(page, '通知')
  const enterpriseChannels = await page.evaluate(
    async () =>
      await window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'notification_channels' },
      }),
  )
  for (const kind of ['ding_talk', 'feishu', 'synology_chat', 'voce_chat']) {
    const channel = enterpriseChannels.find((channel) => channel.config.kind === kind)
    assert(channel)
    assert.equal(channel.credential_saved, false)
    assert.equal(channel.config.enabled, false)
    if (kind === 'feishu') assert.equal(channel.config.feishu_recipient_type, 'open_id')
  }
  const enterpriseDeliveries = await page.evaluate(
    async () =>
      (
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'notification_deliveries', args: { page: 0 } },
        })
      ).items,
  )
  for (const kind of ['ding_talk', 'feishu', 'synology_chat', 'voce_chat'])
    assert(
      enterpriseDeliveries.some(
        (delivery) =>
          delivery.channel_name === `Native ${kind}` &&
          delivery.state === 'failed' &&
          delivery.error_code === 'credentials',
      ),
    )
  await page.screenshot({ path: 'test-results/native/messaging-channels-zh-Hans-dark.png', animations: 'disabled' })
  // Exercise persisted priority groups and real Rust previews without fixture credentials.
  await navigate(page, '自动化规则')
  const priorityPanel = page.getByRole('region', { name: '资源规则', exact: true })
  await priorityPanel.getByRole('button', { name: '添加规则组', exact: true }).click()
  const priorityGroup = priorityPanel.locator('.rule-card').first()
  await priorityGroup.getByRole('textbox', { name: '规则 ID', exact: true }).fill('native-preferred')
  await priorityGroup.getByRole('textbox', { name: '名称', exact: true }).fill('Native priority')
  await priorityGroup.getByRole('textbox', { name: '优先级表达式', exact: true }).fill('H265 > 1080P > 4K')
  await priorityPanel.getByRole('button', { name: '保存资源规则', exact: true }).click()
  await priorityPanel.getByRole('status').filter({ hasText: '资源规则已保存' }).waitFor()
  await priorityPanel.getByText('试用优先级规则组', { exact: true }).click()
  const priorityPreview = priorityPanel.locator('.rule-preview')
  await priorityPreview.getByRole('checkbox', { name: 'Native priority', exact: true }).check()
  await priorityPreview.getByRole('button', { name: '测试优先级规则组', exact: true }).click()
  await priorityPreview.locator('output').filter({ hasText: '优先级 · 99' }).waitFor()
  await priorityGroup
    .getByRole('textbox', { name: '优先级表达式', exact: true })
    .fill('FREE > CNSUB > H265 > 1080P > 4K')
  await priorityPanel.getByRole('button', { name: '保存资源规则', exact: true }).click()
  await priorityPanel.getByRole('status').filter({ hasText: '资源规则已保存' }).waitFor()
  await priorityPreview.getByText('更多示例信息', { exact: true }).click()
  await priorityPreview.getByRole('spinbutton', { name: '下载量系数', exact: true }).fill('0')
  await priorityPreview.getByRole('button', { name: '测试优先级规则组', exact: true }).click()
  await priorityPreview.locator('output').filter({ hasText: '优先级 · 100' }).waitFor()
  await priorityPreview
    .getByRole('textbox', { name: '优惠到期时间（ISO 8601）', exact: true })
    .fill('2000-01-01T00:00:00Z')
  await priorityPreview.getByRole('button', { name: '测试优先级规则组', exact: true }).click()
  await priorityPreview.locator('output').filter({ hasText: '优先级 · 97' }).waitFor()
  await priorityPreview.getByRole('textbox', { name: '原始语言代码', exact: true }).fill('zh')
  await priorityPreview.getByRole('button', { name: '测试优先级规则组', exact: true }).click()
  await priorityPreview.locator('output').filter({ hasText: '优先级 · 99' }).waitFor()
  await priorityPreview.getByRole('textbox', { name: '原始语言代码', exact: true }).fill('')
  await priorityPreview.getByRole('textbox', { name: '优惠到期时间（ISO 8601）', exact: true }).fill('')
  await priorityPreview.getByRole('spinbutton', { name: '下载量系数', exact: true }).fill('')
  // A typed group applies to its effective category and skips an unknown category.
  await priorityGroup.getByRole('combobox', { name: '媒体类型', exact: true }).selectOption('tv')
  await priorityGroup.getByRole('combobox', { name: '适用分类', exact: true }).selectOption('native-series')
  await priorityPanel.getByRole('button', { name: '保存资源规则', exact: true }).click()
  await priorityPanel.getByRole('status').filter({ hasText: '资源规则已保存' }).waitFor()
  await priorityPreview.getByRole('combobox', { name: '媒体类型', exact: true }).selectOption('tv')
  await priorityPreview.getByRole('button', { name: '测试优先级规则组', exact: true }).click()
  await priorityPreview.locator('output').filter({ hasText: '不适用' }).waitFor()
  await priorityPreview.getByRole('combobox', { name: '示例实际分类', exact: true }).selectOption('native-series')
  await priorityPreview.getByRole('button', { name: '测试优先级规则组', exact: true }).click()
  await priorityPreview.locator('output').filter({ hasText: '优先级 · 97' }).waitFor()
  const nativeRuleCatalog = await page.evaluate(
    async () =>
      (
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'release_rule_library' },
        })
      ).catalog,
  )
  assert(nativeRuleCatalog.revision)
  assert.equal(nativeRuleCatalog.groups[0].id, 'native-preferred')
  assert.equal(nativeRuleCatalog.groups[0].category_id, 'native-series')
  assert.equal(nativeRuleCatalog.groups[0].media_kind, 'tv')
  await priorityPanel.screenshot({ path: 'test-results/native/release-rules-zh-Hans-dark.png', animations: 'disabled' })
  // Verify the new subscription policy and recognition boundary with the actual Rust engine.
  const recognized = await page.evaluate(async () =>
    window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'recognize', args: { name: 'Native.Test.Show.S01E01-E02.2160p.WEB-DL' } },
    }),
  )
  assert.deepEqual(recognized.episodes, [1, 2])
  assert.equal(recognized.resolution, 2160)
  await page.evaluate(async () =>
    window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: {
        type: 'save_subscription',
        args: {
          subscription: {
            category_id: 'native-series',
            id: '',
            media: {
              id: 42,
              kind: 'tv',
              title: 'Native Test Show',
              original_title: 'Native Test Show',
              year: '2026',
              overview: '',
              poster: null,
              backdrop: null,
              rating: 0,
            },
            query: 'Native Test Show',
            min_seeders: 0,
            required: '',
            excluded: '',
            interval_minutes: 60,
            enabled: true,
            last_run: null,
            source: 'rss',
            season: 1,
            start_episode: 1,
            end_episode: 2,
            quality: {
              min_resolution: 1080,
              max_resolution: 2160,
              sources: ['webdl'],
              allow_upgrades: true,
              upgrade_until: 2160,
            },
          },
        },
      },
    }),
  )
  await navigate(page, '订阅')
  await page.getByRole('heading', { name: 'Native Test Show', exact: true }).waitFor()
  const initialSubscriptionProgress = await page.evaluate(async () =>
    window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'subscription_progress' },
    }),
  )
  assert.equal(initialSubscriptionProgress[0].total, 2)
  assert.equal(initialSubscriptionProgress[0].acquired, 0)
  assert.equal(initialSubscriptionProgress[0].available, 0)
  await page.getByRole('tabpanel').getByRole('button', { name: '暂停', exact: true }).click()
  await page.getByRole('tabpanel').getByRole('button', { name: '设置', exact: true }).click()
  assert.equal(
    await page.getByRole('dialog').getByRole('combobox', { name: '订阅来源', exact: true }).inputValue(),
    'rss',
  )
  assert.equal(
    await page.getByRole('dialog').getByRole('combobox', { name: '指定分类', exact: true }).inputValue(),
    'native-series',
  )
  const subscriptionDownloadDirectory = page
    .getByRole('dialog')
    .getByRole('textbox', { name: '指定下载目录', exact: true })
  assert.equal(await subscriptionDownloadDirectory.inputValue(), '')
  await page.getByRole('dialog').getByText('使用此下载器的默认目录：/remote-downloads', { exact: true }).waitFor()
  await subscriptionDownloadDirectory.fill('/subscriptions/本机')
  assert.equal(
    await page.getByRole('dialog').getByRole('combobox', { name: '最低分辨率', exact: true }).inputValue(),
    '1080',
  )
  assert.equal(
    await page.getByRole('dialog').getByRole('combobox', { name: '达到此分辨率后停止升级', exact: true }).inputValue(),
    '2160',
  )
  await page.getByRole('dialog').getByRole('combobox', { name: '集数跟踪', exact: true }).selectOption('metadata')
  assert(
    await page.getByRole('dialog').getByRole('spinbutton', { name: '结束集 / 本季总集数', exact: true }).isDisabled(),
  )
  await page.getByRole('dialog').getByRole('checkbox', { name: '仅使用完整季资源升级', exact: true }).check()
  await page.getByRole('dialog').getByRole('combobox', { name: '订阅来源', exact: true }).selectOption('search')
  await page.getByRole('dialog').getByRole('checkbox', { name: '跟随所有已启用站点', exact: true }).uncheck()
  await page
    .getByRole('dialog')
    .getByRole('checkbox', { name: '来源失败或达到结果上限时，允许使用已取得的结果', exact: true })
    .uncheck()
  const subscriptionRecognition = page.getByRole('dialog').getByRole('group', { name: '订阅专用识别词', exact: true })
  await subscriptionRecognition
    .getByRole('textbox', { name: '自定义识别词', exact: true })
    .fill('Native.Alias => Native.Test.Show\nS01E <> .1080p >> EP+1')
  await subscriptionRecognition.locator('summary').click()
  await subscriptionRecognition
    .getByRole('textbox', { name: '示例资源名或文件名', exact: true })
    .fill('Native.Alias.S01E01.1080p')
  await subscriptionRecognition.getByRole('button', { name: '预览识别', exact: true }).click()
  await subscriptionRecognition.locator('output').filter({ hasText: 'Native.Test.Show.S01E02.1080p' }).waitFor()
  const textRules = page.getByRole('dialog').getByRole('group', { name: '资源文本规则', exact: true })
  await textRules.getByRole('combobox', { name: '文本匹配方式', exact: true }).selectOption('regex')
  await textRules.getByRole('textbox', { name: '包含规则', exact: true }).fill('(?=.*1080p)(?=.*国语)')
  await textRules.getByRole('textbox', { name: '排除规则', exact: true }).fill('CAM|加长版')
  await textRules.getByText('试用文本规则', { exact: true }).click()
  await textRules.getByRole('textbox', { name: '示例副标题', exact: true }).fill('国语')
  await textRules.getByRole('button', { name: '测试文本规则', exact: true }).click()
  await textRules.locator('output').filter({ hasText: '此资源通过文本规则' }).waitFor()
  await textRules.screenshot({ path: 'test-results/native/release-filters-zh-Hans-dark.png', animations: 'disabled' })
  await textRules.getByRole('textbox', { name: '示例标签', exact: true }).fill('加长版')
  await textRules.getByRole('button', { name: '测试文本规则', exact: true }).click()
  await textRules.locator('output').filter({ hasText: '此资源未通过文本规则' }).waitFor()
  await textRules.getByRole('textbox', { name: '排除规则', exact: true }).fill('[')
  await textRules.getByRole('button', { name: '测试文本规则', exact: true }).click()
  await textRules.getByRole('alert').filter({ hasText: '排除表达式无效或过于复杂' }).waitFor()
  await textRules.getByRole('textbox', { name: '排除规则', exact: true }).fill('CAM|加长版')
  const prioritySelector = page.getByRole('dialog').locator('.rule-group-selector')
  await prioritySelector.locator('summary').click()
  await prioritySelector.getByRole('combobox', { name: '可用规则组', exact: true }).selectOption('native-preferred')
  await prioritySelector.getByRole('button', { name: '添加规则组', exact: true }).click()
  await page.getByRole('dialog').getByRole('button', { name: '创建订阅', exact: true }).click()
  await page.getByRole('dialog').waitFor({ state: 'hidden' })
  const trackedSubscription = await page.evaluate(
    async () =>
      (
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'subscriptions' },
        })
      )[0],
  )
  assert.equal(trackedSubscription.episode_policy, 'metadata')
  assert.equal(trackedSubscription.end_episode, null)
  assert.equal(trackedSubscription.enabled, false)
  assert(trackedSubscription.revision)
  assert.equal(trackedSubscription.quality.full_season_upgrades, true)
  assert.deepEqual(trackedSubscription.quality.rule_groups, ['native-preferred'])
  assert.equal(trackedSubscription.text_match_mode, 'regex')
  assert.equal(trackedSubscription.required, '(?=.*1080p)(?=.*国语)')
  assert.equal(trackedSubscription.excluded, 'CAM|加长版')
  assert.deepEqual(trackedSubscription.source_policy, {
    site_ids: [],
    include_prowlarr: true,
    allow_partial: false,
    rss_feed_ids: null,
  })
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  await navigate(page, '订阅')
  await page
    .getByRole('tabpanel', { name: '订阅' })
    .getByRole('heading', { name: 'Native Test Show', exact: true })
    .waitFor()
  const restoredQuality = await page.evaluate(
    async () =>
      (
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'subscriptions' },
        })
      )[0].quality,
  )
  assert.equal(restoredQuality.full_season_upgrades, true)
  assert.deepEqual(restoredQuality.rule_groups, ['native-preferred'])
  const restoredSources = await page.evaluate(
    async () =>
      (
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'subscriptions' },
        })
      )[0].source_policy,
  )
  assert.deepEqual(restoredSources, trackedSubscription.source_policy)
  const restoredText = await page.evaluate(
    async () =>
      (
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'subscriptions' },
        })
      )[0],
  )
  assert.equal(restoredText.text_match_mode, 'regex')
  assert.equal(restoredText.required, trackedSubscription.required)
  assert.equal(restoredText.excluded, trackedSubscription.excluded)
  assert.equal(restoredText.interval_minutes, 60)
  assert.equal(restoredText.download_directory, '/subscriptions/本机')
  assert.equal(restoredText.category_id, 'native-series')
  assert.deepEqual(restoredText.custom_words, ['Native.Alias => Native.Test.Show', 'S01E <> .1080p >> EP+1'])
  assert(await page.getByRole('tabpanel').getByRole('button', { name: '立即搜索', exact: true }).isDisabled())
  // An inherited interval and actionable search failure through real IPC, without credentials or network.
  const manualSearchSubscription = await page.evaluate(async () => {
    const invoke = window.__TAURI_INTERNALS__.invoke
    const subscription = {
      id: '',
      media: {
        id: 987654,
        kind: 'movie',
        title: 'Native search control',
        original_title: 'Native search control',
        year: '2026',
        overview: '',
        poster: null,
        backdrop: null,
        rating: 0,
      },
      query: 'Native search control',
      min_seeders: 0,
      required: '',
      excluded: '',
      interval_minutes: null,
      enabled: true,
      last_run: null,
      source_policy: {
        site_ids: ['native-removed-site'],
        include_prowlarr: false,
        allow_partial: false,
        rss_feed_ids: null,
      },
    }
    await invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'save_subscription', args: { subscription } },
    })
    return (
      await invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'subscriptions' },
      })
    ).find((sub) => sub.id === 'movie:987654')
  })
  assert.equal(manualSearchSubscription.interval_minutes, null)
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  await navigate(page, '订阅')
  const manualSearchCard = page
    .locator('.subscription-card')
    .filter({ has: page.getByRole('heading', { name: 'Native search control', exact: true }) })
  await manualSearchCard.getByText('每 8760 小时（跟随系统） · 定时搜索', { exact: true }).waitFor()
  await manualSearchCard.getByRole('button', { name: '立即搜索', exact: true }).click()
  await manualSearchCard.getByRole('status').filter({ hasText: '失败' }).waitFor()
  const manualSearchJob = await page.evaluate(async () =>
    (
      await window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'jobs' },
      })
    ).find((job) => job.subscription_search?.subscription_id === 'movie:987654'),
  )
  assert.equal(manualSearchJob.state, 'failed')
  assert.equal(manualSearchJob.subscription_search.trigger, 'manual')
  assert(manualSearchJob.subscription_search.started_at)
  assert(manualSearchJob.subscription_search.finished_at)
  assert(manualSearchJob.subscription_search.error_code)
  const searchedSubscription = await page.evaluate(async () =>
    (
      await window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'subscriptions' },
      })
    ).find((sub) => sub.id === 'movie:987654'),
  )
  assert.equal(searchedSubscription.last_run, manualSearchJob.subscription_search.started_at)
  await page.screenshot({ path: 'test-results/native/subscription-search-zh-Hans-dark.png', animations: 'disabled' })
  await page.evaluate(async () =>
    window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'delete_subscription', args: { id: 'movie:987654' } },
    }),
  )

  await page.screenshot({ path: 'test-results/native/subscriptions-zh-Hans-dark.png', animations: 'disabled' })
  // Scan and reconcile an isolated existing video through the real engine and SQLite.
  const libraryRoot = join(root, 'Media')
  await mkdir(libraryRoot)
  const libraryFile = join(libraryRoot, 'Native.Show.S01E02E04.1080p.WEB-DL.mkv')
  await writeFile(libraryFile, 'native smoke media fixture')
  await page.evaluate(async (libraryPath) => {
    const invoke = window.__TAURI_INTERNALS__.invoke
    const settings = await invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'get_settings' },
    })
    await invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'save_settings', args: { settings: { ...settings, library_path: libraryPath } } },
    })
  }, libraryRoot)
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  await navigate(page, '媒体库')
  await page.getByRole('button', { name: '扫描媒体库', exact: true }).click()
  await page.getByText('1 个存在 · 0 个缺失 · 0 个无法访问 · 1 个待识别', { exact: true }).waitFor()
  await page.getByRole('button', { name: '待识别文件', exact: true }).click()
  await page.getByRole('button', { name: '识别文件', exact: true }).click()
  assert.equal(
    await page.getByRole('dialog').getByRole('textbox', { name: '此文件包含的集数', exact: true }).inputValue(),
    '2,4',
  )
  await page.getByRole('dialog').getByRole('button', { name: '取消', exact: true }).click()
  // Seed only an identified record in the isolated test database to inspect scraping controls.
  // No metadata request or OS-vault credential write is made by this native UI check.
  const fixtureDocuments = []
  const seed = (collection, id, value) => fixtureDocuments.push([collection, id, value])
  // A paused subscription and a persisted catalog exercise progress without using vault credentials.
  seed('subscription_metadata', 'tv:42:1', {
    subscription_id: 'tv:42:1',
    episodes: [
      { episode: 1, air_date: '2026-01-01' },
      { episode: 2, air_date: '2026-01-02' },
    ],
    refreshed_at: new Date().toISOString(),
    attempted_at: new Date().toISOString(),
    error_code: null,
  })
  // Cache calendar dates directly; never use the OS vault or a live TMDB account.
  const calendarDate = new Date().toISOString().slice(0, 10)
  seed('subscription_calendar', 'tv:42:1', {
    subscription_id: 'tv:42:1',
    episodes: [1, 2].map((episode) => ({
      season: 1,
      episode,
      title: `Native episode ${episode}`,
      air_date: calendarDate,
      runtime_minutes: 45,
    })),
    release_date: null,
    runtime_minutes: null,
    refreshed_at: new Date().toISOString(),
    attempted_at: new Date().toISOString(),
    error_code: null,
    language: 'zh-Hans',
  })
  seed('library', 'native-library-item', {
    id: 'native-library-item',
    media: {
      id: 42,
      kind: 'tv',
      title: 'Native Test Show',
      original_title: 'Native Test Show',
      year: '2026',
      overview: '',
      poster: null,
      backdrop: null,
      rating: 0,
    },
    path: libraryFile,
    added_at: new Date().toISOString(),
    recognition: {
      title: 'Native Show',
      year: null,
      season: 1,
      episodes: [2, 4],
      resolution: 1080,
      source: 'webdl',
      proper: false,
    },
    availability: 'present',
    checked_at: null,
  })
  seed('download_tasks', 'native-download-task', {
    id: 'native-download-task',
    release_id: 'native-opaque-release',
    release_title: 'Native tracked release',
    media: null,
    info_hash: null,
    torrent_hash: null,
    reference: 'moviepilot-native-task',
    connection_key: null,
    state: 'uncertain',
    progress: 0,
    downloader_state: null,
    error_code: 'download_interrupted',
    content_path: null,
    created_at: new Date().toISOString(),
    accepted_at: null,
    last_seen_at: null,
    checked_at: null,
    library_item_ids: [],
    organized_at: null,
  })
  const processingRecord = {
    id: 'native-download-task',
    title: 'Native tracked release',
    state: 'review',
    phase: 'organization',
    policy: saved.postprocessing,
    context_key: 'isolated-test-context',
    organization_plan_id: 'native-processing-plan',
    scrapes: [],
    job_id: null,
    error_code: 'postprocess_interrupted',
    created_at: new Date().toISOString(),
    updated_at: new Date().toISOString(),
  }
  seed('postprocess', processingRecord.id, processingRecord)
  seed('postprocess_plans', 'native-processing-plan', {
    id: 'native-processing-plan',
    entries: [{ source: '/Downloads/Native.mkv', destination: '/Media/Native.mkv', size: 10, collision: false }],
    warnings: [],
    localized_warnings: [],
  })
  const serverShow = {
    id: 'native-show',
    library_id: 'native-server-tv',
    kind: 'tv',
    title: 'Native server show',
    year: '2026',
    overview: 'Native saved server metadata',
    tmdb_id: 42,
    series_id: null,
    series_title: '',
    season: null,
    episodes: [],
    paths: ['/Remote/TV/Native.Show'],
    recognition: {
      title: 'Native Show',
      year: 2026,
      season: null,
      episodes: [],
      resolution: 0,
      source: 'unknown',
      proper: false,
    },
  }
  const serverEpisode = {
    ...serverShow,
    id: 'native-episode',
    kind: 'episode',
    title: 'Native server episode',
    series_id: serverShow.id,
    series_title: serverShow.title,
    season: 1,
    episodes: [2, 4],
    paths: ['/Remote/TV/Native.Show.S01E02E04.mkv'],
    recognition: { ...serverShow.recognition, season: 1, episodes: [2, 4], resolution: 1080 },
  }
  for (const item of [serverShow, serverEpisode]) seed('server_items', `${item.library_id}:${item.id}`, item)
  seed('server_library', 'snapshot', {
    key: 'isolated-unconfigured-server',
    status: {
      server_kind: 'plex',
      libraries: [{ id: serverShow.library_id, name: 'Native remote TV', kind: 'tv', locations: ['/Remote/TV'] }],
      synced_at: new Date().toISOString(),
      attempted_at: null,
      error_code: null,
      job_id: null,
      syncing: false,
      current: false,
      enabled: false,
      movies: 0,
      shows: 1,
      episodes: 1,
      matched: 1,
    },
  })
  daemon = await updateFixture(page, root, fixtureDocuments, ['download:native-opaque-release'])
  const expectedNativeProgress = await callMpc(root, 'subscription_progress')
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  await navigate(page, '订阅')
  const nativeSubscriptionProgress = await page.evaluate(async () => {
    try {
      return await window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'subscription_progress' },
      })
    } catch (error) {
      throw new Error(JSON.stringify(error))
    }
  })
  const comparableProgress = (records) => records.map(({ checked_at: _checkedAt, ...record }) => record)
  assert.deepEqual(comparableProgress(nativeSubscriptionProgress), comparableProgress(expectedNativeProgress))
  assert.equal(nativeSubscriptionProgress[0].total, 2)
  assert.equal(nativeSubscriptionProgress[0].acquired, 1)
  assert.equal(nativeSubscriptionProgress[0].available, 1)
  assert.deepEqual(nativeSubscriptionProgress[0].missing_episodes, [1])
  assert.deepEqual(nativeSubscriptionProgress[0].upgrade_episodes, [2])
  await page
    .getByRole('region', { name: '订阅进度', exact: true })
    .getByText('预计 2 集 / 部 · 已获取 1 · 媒体库已有 1', { exact: true })
    .waitFor()
  await page.screenshot({ path: 'test-results/native/subscription-progress-zh-Hans-dark.png', animations: 'disabled' })
  await page.getByRole('tab', { name: '日历', exact: true }).click()
  const nativeCalendar = page.getByRole('region', { name: '日历', exact: true })
  await nativeCalendar.getByText('E02 · Native episode 2', { exact: true }).waitFor()
  await nativeCalendar.getByText('媒体库部分已有', { exact: true }).waitFor()
  const nativeCalendarPage = await page.evaluate(
    async ({ start, end }) =>
      window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: {
          type: 'subscription_calendar',
          args: {
            request: { start, end, subscription_id: 'tv:42:1', media_kind: 'tv', include_paused: true, page: 1 },
          },
        },
      }),
    { start: calendarDate, end: calendarDate },
  )
  assert.equal(nativeCalendarPage.total, 1)
  assert.equal(nativeCalendarPage.items[0].episodes.length, 2)
  assert.equal(nativeCalendarPage.items[0].acquired, 1)
  assert.equal(nativeCalendarPage.items[0].available, 1)
  assert.equal(nativeCalendarPage.items[0].availability, 'partial')
  await nativeCalendar.screenshot({
    path: 'test-results/native/subscription-calendar-zh-Hans-dark.png',
    animations: 'disabled',
  })
  await page.getByRole('tab', { name: '订阅', exact: true }).click()

  await navigate(page, '媒体库')
  await page.getByRole('button', { name: '刮削 Native Test Show 的元数据', exact: true }).click()
  await page.getByRole('dialog').getByRole('heading', { name: '刮削元数据', exact: true }).waitFor()
  assert(await page.getByRole('dialog').getByRole('checkbox', { name: '生成 Kodi NFO 文件', exact: true }).isChecked())
  assert(await page.getByRole('dialog').getByRole('checkbox', { name: '下载图片', exact: true }).isChecked())
  await page.getByRole('dialog').getByRole('checkbox', { name: '同时生成剧集与季的元数据', exact: true }).check()
  await page.getByRole('dialog').getByRole('textbox', { name: '剧集根目录', exact: true }).waitFor()
  await page.screenshot({ path: 'test-results/native/scrape-options-zh-Hans-dark.png', animations: 'disabled' })
  await page.getByRole('dialog').getByRole('button', { name: '取消', exact: true }).click()
  await unlink(libraryFile)
  const missingSubscriptionProgress = await page.evaluate(async () =>
    window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'subscription_progress' },
    }),
  )
  assert.equal(missingSubscriptionProgress[0].available, 0)
  assert.equal(missingSubscriptionProgress[0].acquired, 0)
  await page.getByRole('button', { name: '扫描媒体库', exact: true }).click()
  await page.getByText('0 个存在 · 1 个缺失 · 0 个无法访问 · 0 个待识别', { exact: true }).waitFor()
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  await navigate(page, '媒体库')
  await page.getByText('0 个存在 · 1 个缺失 · 0 个无法访问 · 0 个待识别', { exact: true }).waitFor()
  await page.getByRole('button', { name: '全部扫描文件', exact: true }).click()
  await page.getByRole('article').getByText('文件缺失', { exact: true }).waitFor()
  await page.screenshot({ path: 'test-results/native/library-zh-Hans-dark.png', animations: 'disabled' })
  // Browse a persisted server snapshot through real Rust/SQLite, without vault writes or live services.
  await page.getByRole('button', { name: '媒体服务器库', exact: true }).click()
  await page.getByRole('heading', { name: 'Native server show 2026', exact: true }).waitFor()
  assert(await page.getByRole('button', { name: '同步服务器媒体库', exact: true }).isDisabled())
  await page.getByText(/^这些保存的结果来自之前的服务器连接/).waitFor()
  await page.getByRole('button', { name: '查看单集', exact: true }).click()
  await page.getByRole('heading', { name: 'Native server episode 2026', exact: true }).waitFor()
  await page.getByRole('button', { name: '服务器项目详情', exact: true }).click()
  await page.getByRole('dialog').getByText('/Remote/TV/Native.Show.S01E02E04.mkv', { exact: true }).waitFor()
  assert.equal(
    await page.getByRole('dialog').evaluate((el) => getComputedStyle(el).backgroundColor),
    await resolvedToken(page, '--surface'),
  )
  await page.screenshot({ path: 'test-results/native/server-library-zh-Hans-dark.png', animations: 'disabled' })
  await page.getByRole('dialog').getByRole('button', { name: '关闭', exact: true }).click()
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  await navigate(page, '媒体库')
  await page.getByRole('button', { name: '媒体服务器库', exact: true }).click()
  await page.getByRole('heading', { name: 'Native server show 2026', exact: true }).waitFor()
  // A persisted download intent remains reviewable even without a configured downloader.
  await navigate(page, '下载')
  const downloadHistory = page.getByRole('region', { name: '下载记录', exact: true })
  const processingPanel = page.getByRole('region', { name: '下载完成后处理', exact: true })
  await processingPanel.getByText('Native tracked release', { exact: true }).waitFor()
  assert(await processingPanel.getByRole('button', { name: '处理已完成的下载', exact: true }).isDisabled())
  await processingPanel.getByRole('button', { name: '查看处理详情', exact: true }).click()
  const processingDialog = page.getByRole('dialog', { name: '查看处理详情', exact: true })
  await processingDialog.getByText('/Downloads/Native.mkv', { exact: true }).waitFor()
  await processingDialog.getByText('处理已中断，请核对已完成的文件后继续已保存的任务。', { exact: true }).waitFor()
  assert(await processingDialog.getByRole('button', { name: '继续已保存的任务', exact: true }).isDisabled())
  await page.screenshot({ path: 'test-results/native/postprocess-zh-Hans-dark.png', animations: 'disabled' })
  await processingDialog.getByRole('button', { name: '跳过自动处理', exact: true }).click()
  await processingPanel.getByText('已跳过', { exact: true }).waitFor()
  await downloadHistory.getByText('Native tracked release', { exact: true }).waitFor()
  await downloadHistory
    .locator('.download-history-row')
    .filter({ hasText: 'Native tracked release' })
    .getByText('需要核对', { exact: true })
    .waitFor()
  await downloadHistory.getByRole('button', { name: '核对下载器', exact: true }).click()
  await downloadHistory.getByText('最近一次核对失败，已保留上次成功获取的状态。', { exact: true }).waitFor()
  const tracked = await page.evaluate(async () =>
    window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'download_history' },
    }),
  )
  assert.equal(tracked.tasks[0].state, 'uncertain')
  assert.equal(tracked.monitor.error_code, 'configuration')
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  await navigate(page, '下载')
  await page
    .getByRole('region', { name: '下载记录', exact: true })
    .getByText('Native tracked release', { exact: true })
    .waitFor()
  await page.getByRole('region', { name: '下载完成后处理', exact: true }).getByText('已跳过', { exact: true }).waitFor()
  await page.screenshot({ path: 'test-results/native/download-history-zh-Hans-dark.png', animations: 'disabled' })
  // Exercise the real Transmission adapter against a local RPC contract fixture. Authentication
  // is disabled on this loopback fixture, so the shared OS credential vault stays untouched.
  const transmissionRoot = join(root, 'TransmissionDownloads')
  await mkdir(transmissionRoot)
  const transmissionName = 'Native.Transmission.2026.mkv'
  const transmissionSource = join(transmissionRoot, transmissionName)
  await writeFile(transmissionSource, 'native transmission fixture')
  const transmissionSubtitle = join(transmissionRoot, 'Native.Transmission.2026.简体.forced.srt')
  const transmissionSubtitleBytes = '1\n00:00:00,000 --> 00:00:01,000\n本地字幕\n'
  await writeFile(transmissionSubtitle, transmissionSubtitleBytes)
  const transmissionHash = '3333333333333333333333333333333333333333'
  const rpcCalls = []
  const mediaServerCalls = []
  let mediaServerDirectory
  const directMetainfo = Buffer.from(
    'd4:infod6:lengthi5e4:name15:A.Film.2026.mkv12:piece lengthi16e6:pieces20:12345678901234567890ee',
  )
  const directHash = '016059aee685bdaf5c74839f81b7e91398ba55ac'
  let directLabels = null
  transmissionServer = createHttpServer(async (request, response) => {
    if (mediaServerDirectory && request.url === '/Library/VirtualFolders' && request.method === 'GET') {
      mediaServerCalls.push(request.url)
      response
        .writeHead(200, { 'Content-Type': 'application/json' })
        .end(
          JSON.stringify([
            { ItemId: 'films', Name: 'Films', CollectionType: 'movies', Locations: [mediaServerDirectory] },
          ]),
        )
      return
    }
    if (mediaServerDirectory && request.method === 'POST' && request.url.includes('/Refresh')) {
      mediaServerCalls.push(request.url)
      response.writeHead(request.url === '/Items/films/Refresh?Recursive=true' ? 204 : 404).end()
      return
    }
    if (request.url !== '/transmission/rpc' || request.method !== 'POST') {
      response.writeHead(404).end()
      return
    }
    if (request.headers['x-transmission-session-id'] !== 'native-session') {
      response.writeHead(409, { 'X-Transmission-Session-Id': 'native-session' }).end()
      return
    }
    const buffers = []
    for await (const chunk of request) buffers.push(chunk)
    const body = JSON.parse(Buffer.concat(buffers).toString())
    rpcCalls.push(body)
    let args = {}
    if (body.method === 'session-get') args = { 'rpc-version': 17, version: '4.0.6' }
    else if (body.method === 'session-stats')
      args = { downloadSpeed: 0, uploadSpeed: 0, 'current-stats': { downloadedBytes: 0, uploadedBytes: 0 } }
    else if (body.method === 'torrent-get')
      args = {
        torrents: [
          {
            hashString: transmissionHash,
            name: transmissionName,
            status: 6,
            percentDone: 1,
            totalSize: 27,
            rateDownload: 0,
            downloadDir: '/remote-downloads',
            labels: ['moviepilot', 'moviepilot-native-task'],
            error: 0,
            leftUntilDone: 0,
            metadataPercentComplete: 1,
          },
          ...(directLabels
            ? [
                {
                  hashString: directHash,
                  name: 'A.Film.2026.mkv',
                  status: 6,
                  percentDone: 1,
                  totalSize: 5,
                  rateDownload: 0,
                  downloadDir: '/remote-downloads',
                  labels: directLabels,
                  error: 0,
                  leftUntilDone: 0,
                  metadataPercentComplete: 1,
                },
              ]
            : []),
        ],
      }
    else if (body.method === 'torrent-add') {
      assert.deepEqual(Buffer.from(body.arguments.metainfo, 'base64'), directMetainfo)
      assert(!('filename' in body.arguments))
      assert.equal(body.arguments.labels[0], 'moviepilot')
      directLabels = body.arguments.labels
      args = { 'torrent-added': { hashString: directHash } }
    } else if (!['torrent-stop', 'torrent-start'].includes(body.method)) {
      response.writeHead(400).end()
      return
    }
    response
      .writeHead(200, { 'Content-Type': 'application/json' })
      .end(JSON.stringify({ arguments: args, result: 'success', tag: body.tag }))
  })
  await new Promise((resolve) => transmissionServer.listen(0, '127.0.0.1', resolve))
  const transmissionUrl = `http://127.0.0.1:${transmissionServer.address().port}`
  await navigate(page, '下载器配置')
  const downloaderGroup = page.getByRole('group', { name: '下载器', exact: true })
  assert.equal(await downloaderGroup.getByRole('combobox', { name: '下载器', exact: true }).inputValue(), 'qbittorrent')
  await downloaderGroup.getByRole('combobox', { name: '下载器', exact: true }).selectOption('transmission')
  await downloaderGroup.getByRole('textbox', { name: 'Transmission RPC 地址', exact: true }).fill(transmissionUrl)
  assert(await downloaderGroup.getByRole('button', { name: '测试连接', exact: true }).isDisabled())
  await page.getByRole('button', { name: '保存设置', exact: true }).click()
  await page.getByRole('status').filter({ hasText: '设置已保存。' }).waitFor()
  await downloaderGroup.getByRole('button', { name: '测试连接', exact: true }).click()
  await downloaderGroup.getByRole('button', { name: '连接成功', exact: true }).waitFor()
  await downloaderGroup.screenshot({
    path: 'test-results/native/transmission-zh-Hans-dark.png',
    animations: 'disabled',
  })
  const transmissionSettings = await page.evaluate(async () =>
    window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'get_settings' },
    }),
  )
  assert.equal(transmissionSettings.downloader_kind, 'transmission')
  assert.equal(transmissionSettings.transmission_url, transmissionUrl)
  await page.evaluate(
    async ({ local, hash }) => {
      const invoke = window.__TAURI_INTERNALS__.invoke
      const settings = await invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'get_settings' },
      })
      await invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: {
          type: 'save_settings',
          args: { settings: { ...settings, path_mappings: [{ remote: '/remote-downloads', local }] } },
        },
      })
      await invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'reconcile_downloads' },
      })
      await invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'control_download', args: { hash, action: 'pause' } },
      })
    },
    { local: transmissionRoot, hash: transmissionHash },
  )
  const transmissionPlan = await page.evaluate(
    async (hash) =>
      window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: {
          type: 'preview_organization',
          args: {
            hash,
            media: {
              id: 43,
              kind: 'movie',
              title: 'Native Transmission',
              original_title: 'Native Transmission',
              year: '2026',
              overview: '',
              poster: null,
              backdrop: null,
              rating: 0,
            },
          },
        },
      }),
    transmissionHash,
  )
  assert.equal(transmissionPlan.entries.length, 2)
  const transmissionSubtitleEntry = transmissionPlan.entries.find((entry) => entry.kind === 'subtitle')
  assert.equal(
    transmissionSubtitleEntry?.video_source,
    transmissionPlan.entries.find((entry) => entry.kind === 'video').source,
  )
  assert(transmissionSubtitleEntry.destination.endsWith('.zh-Hans.forced.srt'))
  const beforeOrganization = await page.evaluate(async () =>
    window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'dashboard' },
    }),
  )
  const localLibraryDirectory = dirname(transmissionPlan.entries.find((entry) => entry.kind === 'video').destination)
  mediaServerDirectory = '/server/Films'
  await page.evaluate(
    async ({ planId, url, mapping }) => {
      const invoke = async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        })
      const { config } = await invoke({
        type: 'save_media_server_connection',
        args: {
          config: {
            id: '',
            revision: '',
            name: 'Organization scan fixture',
            kind: 'jellyfin',
            url,
            enabled: true,
            sync_enabled: false,
            sync_interval_minutes: 30,
            sync_libraries: [],
            scan_paths: [mapping],
          },
        },
      })
      try {
        await invoke({ type: 'execute_organization', args: { plan_id: planId } })
      } finally {
        await invoke({
          type: 'delete_media_server_connection',
          args: { id: config.id, revision: config.revision },
        })
      }
    },
    {
      planId: transmissionPlan.id,
      url: transmissionUrl,
      mapping: { local: localLibraryDirectory, remote: mediaServerDirectory },
    },
  )
  mediaServerDirectory = undefined
  assert.deepEqual(mediaServerCalls, ['/Library/VirtualFolders', '/Items/films/Refresh?Recursive=true'])
  console.log('PASS: native Transmission organization requests a Jellyfin scan of the matching library.')
  assert.equal(await readFile(transmissionSource, 'utf8'), 'native transmission fixture')
  assert.equal(await readFile(transmissionPlan.entries[0].destination, 'utf8'), 'native transmission fixture')
  assert.equal(await readFile(transmissionSubtitle, 'utf8'), transmissionSubtitleBytes)
  assert.equal(await readFile(transmissionSubtitleEntry.destination, 'utf8'), transmissionSubtitleBytes)
  const afterOrganization = await page.evaluate(async () =>
    window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'dashboard' },
    }),
  )
  assert.equal(afterOrganization.library_items, beforeOrganization.library_items + 1)
  assert(rpcCalls.some((call) => call.method === 'torrent-stop' && call.arguments.ids[0] === transmissionHash))
  assert(
    rpcCalls.every((call) => ['session-get', 'session-stats', 'torrent-get', 'torrent-stop'].includes(call.method)),
  )
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  await navigate(page, '下载器配置')
  assert.equal(
    await page
      .getByRole('group', { name: '下载器', exact: true })
      .getByRole('combobox', { name: '下载器', exact: true })
      .inputValue(),
    'transmission',
  )
  // Search a public loopback tracker and submit actual torrent bytes without any vault writes.
  const directSource = join(transmissionRoot, 'A.Film.2026.mkv')
  await writeFile(directSource, 'hello')
  const siteCalls = [],
    siteQueries = []
  siteServer = createHttpServer((request, response) => {
    const url = new URL(request.url, 'http://localhost')
    siteCalls.push(url.pathname)
    if (url.pathname === '/torrents.php') siteQueries.push(Object.fromEntries(url.searchParams))
    assert(!request.headers.cookie)
    assert(!request.headers['x-api-key'])
    if (url.pathname === '/torrents.php' && url.searchParams.get('search') === 'Paged Fixture') {
      const first = url.searchParams.get('page') === '0'
      const id = first ? 81 : 82
      response
        .writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' })
        .end(
          `<table class="torrents"><tr><th>Name</th><th>Size</th><th>Seeders</th></tr><tr><td><a href="details.php?id=${id}">Paged Fixture ${id}</a><a href="download.php?id=${id}">Download</a></td><td>5 B</td><td>12</td></tr></table>${first ? '<a href="?page=1">Next</a>' : ''}`,
        )
    } else if (url.pathname === '/torrents.php')
      response
        .writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' })
        .end(
          '<table class="torrents"><tr><th>Name</th><th>Size</th><th>Seeders</th></tr><tr><td><a href="details.php?id=1">A Film 2026 1080p WEB-DL</a><a href="download.php?id=1">Download</a></td><td>5 B</td><td>12</td></tr></table>',
        )
    else if (url.pathname === '/download.php')
      response.writeHead(200, { 'Content-Type': 'application/x-bittorrent' }).end(directMetainfo)
    else response.writeHead(404).end()
  })
  await new Promise((resolve) => siteServer.listen(0, '127.0.0.1', resolve))
  const siteUrl = `http://127.0.0.1:${siteServer.address().port}`
  await navigate(page, '站点')
  await page.getByRole('button', { name: '添加站点', exact: true }).click()
  const siteDialog = page.getByRole('dialog', { name: '添加站点', exact: true })
  await siteDialog.getByRole('textbox', { name: '站点名称', exact: true }).fill('Native Nexus')
  await siteDialog.getByRole('textbox', { name: '服务地址', exact: true }).fill(siteUrl)
  await siteDialog.getByRole('spinbutton', { name: 'IMDb 搜索范围（可选）', exact: false }).fill('4')
  await siteDialog.getByRole('spinbutton', { name: '搜索页数上限', exact: true }).fill('2')
  await siteDialog.getByRole('button', { name: '保存设置', exact: true }).click()
  await page.getByRole('heading', { name: 'Native Nexus', exact: true }).waitFor()
  await page.getByRole('button', { name: '测试连接', exact: true }).click()
  await page.getByText('上次检查：1 条资源', { exact: true }).waitFor()
  await navigate(page, '资源搜索')
  const beforeCategorizedSearch = siteQueries.length
  await page.getByRole('combobox', { name: '搜索方式', exact: true }).selectOption('movie-keywords')
  await page.getByRole('textbox', { name: '搜索资源名称…', exact: true }).fill('A Film')
  await page.getByRole('button', { name: '搜索', exact: true }).click()
  await page.getByText('Native Nexus: 请选择“关键词”搜索此来源。', { exact: true }).waitFor()
  assert.equal(siteQueries.length, beforeCategorizedSearch)
  await page.getByRole('combobox', { name: '搜索方式', exact: true }).selectOption('movie')
  await page.getByRole('textbox', { name: '搜索资源名称…', exact: true }).fill('tt0000045')
  await page.getByRole('button', { name: '搜索', exact: true }).click()
  await page.getByRole('table').getByRole('button', { name: '下载', exact: true }).waitFor()
  assert(siteQueries.some((query) => query.search === 'tt0000045' && query.search_area === '4'))
  await page.getByText('搜索来源', { exact: true }).click()
  await page.getByRole('checkbox', { name: '所有已配置的来源', exact: true }).uncheck()
  await page.getByRole('checkbox', { name: 'Native Nexus', exact: true }).check()
  await page.getByRole('combobox', { name: '搜索方式', exact: true }).selectOption('text')
  const onePage = page.getByRole('checkbox', { name: '每次加载一页', exact: true })
  await onePage.check()
  await page.getByRole('textbox', { name: '搜索资源名称…', exact: true }).fill('Paged Fixture')
  await page.getByRole('button', { name: '搜索', exact: true }).click()
  await page.getByText('Paged Fixture 81', { exact: true }).waitFor()
  await page.getByRole('button', { name: '加载更多结果', exact: true }).click()
  await page.getByText('Paged Fixture 82', { exact: true }).waitFor()
  assert.deepEqual(
    siteQueries.filter((query) => query.search === 'Paged Fixture').map((query) => query.page),
    ['0', '1'],
  )
  await onePage.uncheck()
  const beforeScopedSearch = siteQueries.length
  await page.getByRole('textbox', { name: '搜索资源名称…', exact: true }).fill('A Film')
  await page.getByRole('button', { name: '搜索', exact: true }).click()
  await waitForNative(
    async () => siteQueries.length > beforeScopedSearch,
    'The selected site did not receive the scoped query',
  )
  await page
    .getByRole('row', { name: /A Film 2026 1080p WEB-DL/ })
    .getByRole('button', { name: '下载', exact: true })
    .click()
  await page.getByRole('button', { name: '发送下载', exact: true }).click()
  await page.getByText('A.Film.2026.mkv', { exact: true }).waitFor()
  await page.evaluate(async () =>
    window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'reconcile_downloads' },
    }),
  )
  const directPlan = await page.evaluate(
    async (hash) =>
      window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: {
          type: 'preview_organization',
          args: {
            hash,
            media: {
              id: 45,
              kind: 'movie',
              title: 'A Film',
              original_title: 'A Film',
              year: '2026',
              overview: '',
              poster: null,
              backdrop: null,
              rating: 0,
            },
          },
        },
      }),
    directHash,
  )
  await page.evaluate(
    async (planId) =>
      window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'execute_organization', args: { plan_id: planId } },
      }),
    directPlan.id,
  )
  assert.equal(await readFile(directSource, 'utf8'), 'hello')
  assert.equal(await readFile(directPlan.entries[0].destination, 'utf8'), 'hello')
  assert.equal(rpcCalls.filter((call) => call.method === 'torrent-add').length, 1)
  assert.equal(siteCalls.filter((path) => path === '/download.php').length, 1)
  assert.equal(rpcCalls.find((call) => call.method === 'torrent-add').arguments['download-dir'], '/remote-downloads')
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  await navigate(page, '站点')
  await page.getByRole('heading', { name: 'Native Nexus', exact: true }).waitFor()
  const nativeSites = await page.evaluate(async () =>
    window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'sites' },
    }),
  )
  assert.equal(nativeSites[0].config.url, siteUrl)
  assert.equal(nativeSites[0].credential_saved, false)
  const nativeDirectTask = await page.evaluate(
    async (hash) =>
      (
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'download_history' },
        })
      ).tasks.find((task) => task.info_hash === hash),
    directHash,
  )
  assert.equal(nativeDirectTask.state, 'completed')
  assert(nativeDirectTask.organized_at)
  assert.equal(nativeDirectTask.requested_directory, '/remote-downloads')
  assert.equal(nativeDirectTask.media.id, 45)
  assert.equal(nativeDirectTask.library_item_ids.length, 1)
  await page.screenshot({ path: 'test-results/native/sites-zh-Hans-dark.png', animations: 'disabled' })
  // Run direct-site search/filter/download through the native editor and reuse the recorded task.
  await navigate(page, '工作流')
  await page.getByRole('button', { name: '新建工作流', exact: true }).click()
  const resourceEditor = page.getByRole('dialog', { name: '新建工作流', exact: true })
  await resourceEditor.getByRole('textbox', { name: '工作流名称', exact: true }).fill('Native resource workflow')
  const resourceActions = resourceEditor.locator('.workflow-action-editor')
  for (const [kind, name] of [
    ['search_resources', 'Search'],
    ['filter_resources', 'Filter'],
    ['download_resources', 'Download'],
  ]) {
    await resourceEditor.getByRole('button', { name: '添加动作', exact: true }).click()
    const editor = resourceActions.last()
    await editor.getByRole('combobox', { name: '动作', exact: true }).selectOption(kind)
    await editor.getByRole('textbox', { name: '动作名称（可选）', exact: true }).fill(name)
    if (kind === 'search_resources') {
      await editor.getByRole('combobox', { name: '搜索输入', exact: true }).selectOption('media')
      await editor
        .getByRole('textbox', { name: '媒体列表（JSON）', exact: true })
        .fill(JSON.stringify([{ ...nativeDirectTask.media, imdb_id: 'tt0000045' }]))
      await editor.getByRole('checkbox', { name: '包含已配置的 Prowlarr', exact: true }).uncheck()
      await editor.getByRole('checkbox', { name: '搜索所有已启用的站点', exact: true }).uncheck()
      await editor.getByRole('checkbox', { name: 'Native Nexus', exact: true }).check()
      await editor.getByRole('checkbox', { name: '优先使用 IMDb ID 搜索', exact: true }).check()
    } else {
      await editor
        .getByRole('combobox', { name: '资源来源动作', exact: true })
        .selectOption({ label: kind === 'filter_resources' ? 'Search' : 'Filter' })
      if (kind === 'download_resources')
        await editor.getByRole('checkbox', { name: '仅下载缺失媒体', exact: true }).check()
    }
  }
  await resourceEditor.screenshot({
    path: 'test-results/native/workflow-download-policy-zh-Hans-dark.png',
    animations: 'disabled',
  })
  await resourceEditor.getByRole('button', { name: '保存工作流', exact: true }).click()
  const resourceCard = page
    .locator('.workflow-card')
    .filter({ has: page.getByRole('heading', { name: 'Native resource workflow', exact: true }) })
  await resourceCard.getByRole('button', { name: '立即运行', exact: true }).click()
  const resourceDeadline = Date.now() + 10000
  let resourceRun
  while (Date.now() < resourceDeadline) {
    resourceRun = await page.evaluate(async () =>
      (
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'workflow_runs', args: { workflow_id: null, page: 1 } },
        })
      ).items.find((run) => run.definition.name === 'Native resource workflow'),
    )
    if (resourceRun && !['queued', 'running'].includes(resourceRun.state)) break
    await new Promise((resolve) => setTimeout(resolve, 50))
  }
  assert.equal(resourceRun.definition.nodes[0].action.request.search_imdb, true)
  assert(siteQueries.filter((query) => query.search === 'tt0000045' && query.search_area === '4').length >= 2)
  assert.equal(resourceRun.state, 'completed')
  assert.equal(resourceRun.nodes[0].output.value.count, 1)
  assert.equal(resourceRun.nodes[1].output.value.count, 1)
  assert.equal(resourceRun.nodes[2].output.value.tasks[0].task_id, nativeDirectTask.id)
  assert.equal(rpcCalls.filter((call) => call.method === 'torrent-add').length, 1)
  assert.equal(siteCalls.filter((path) => path === '/download.php').length, 1)
  await page
    .getByRole('dialog', { name: '执行详情', exact: true })
    .locator('.workflow-output')
    .last()
    .getByText('已保存的输出（JSON）', { exact: true })
    .click()
  await page.screenshot({ path: 'test-results/native/workflow-resources-zh-Hans-dark.png', animations: 'disabled' })
  await page
    .getByRole('dialog', { name: '执行详情', exact: true })
    .getByRole('button', { name: '关闭', exact: true })
    .click()
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  const restoredResources = await page.evaluate(
    async (id) =>
      window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'workflow_run', args: { id } },
      }),
    resourceRun.id,
  )
  assert.equal(restoredResources.nodes[2].output.value.tasks[0].task_id, nativeDirectTask.id)
  assert.equal(restoredResources.definition.nodes[2].action.policy.only_missing, true)
  await navigate(page, '站点')
  // Check the new cookie-only adapter's native form, preflight error and persistence.
  // Keep it paused and save no cookie: this must not touch the user's shared OS vault.
  await page.getByRole('button', { name: '添加站点', exact: true }).click()
  const leechDialog = page.getByRole('dialog', { name: '添加站点', exact: true })
  await leechDialog.getByRole('combobox', { name: '站点类型', exact: true }).selectOption('torrent_leech')
  await leechDialog.getByText(/关键词搜索仅获取一次响应，最多 100 条/).waitFor()
  assert(await leechDialog.getByRole('spinbutton', { name: '搜索页数上限', exact: true }).isDisabled())
  await leechDialog.getByRole('textbox', { name: '站点名称', exact: true }).fill('Native TorrentLeech')
  await leechDialog.getByRole('textbox', { name: '服务地址', exact: true }).fill(siteUrl)
  await leechDialog.getByRole('checkbox', { name: '参与资源搜索与订阅搜索', exact: true }).uncheck()
  await leechDialog.getByRole('button', { name: '保存设置', exact: true }).click()
  const leechCard = page
    .locator('.site-card')
    .filter({ has: page.getByRole('heading', { name: 'Native TorrentLeech', exact: true }) })
  const callsBeforeLeechTest = siteCalls.length
  await leechCard.getByRole('button', { name: '测试连接', exact: true }).click()
  await leechCard.locator('.feed-error').filter({ hasText: '配置此服务的凭据' }).waitFor()
  assert.equal(siteCalls.length, callsBeforeLeechTest)
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  await navigate(page, '站点')
  const savedLeech = await page.evaluate(async () =>
    (
      await window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'sites' },
      })
    ).find((site) => site.config.kind === 'torrent_leech'),
  )
  assert.equal(savedLeech.config.enabled, false)
  assert.equal(savedLeech.credential_saved, false)
  assert.equal(savedLeech.last_error, 'credentials')
  await page.screenshot({ path: 'test-results/native/torrentleech-zh-Hans-dark.png', animations: 'disabled' })
  // Exercise native TCP SCGI without touching the shared OS credential vault.
  const rtorrentRoot = join(root, 'RtorrentDownloads')
  await mkdir(rtorrentRoot)
  const rtorrentName = 'Native.rTorrent.2026.mkv',
    rtorrentHash = '4444444444444444444444444444444444444444'
  const rtorrentExtra = []
  const rtorrentSource = join(rtorrentRoot, rtorrentName)
  await writeFile(rtorrentSource, 'native rtorrent fixture')
  const rtorrentCalls = [],
    rtorrentErrors = []
  const xml = (value) =>
    `<value>${Array.isArray(value) ? `<array><data>${value.map(xml).join('')}</data></array>` : typeof value === 'number' ? `<i8>${value}</i8>` : `<string>${value.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;')}</string>`}</value>`
  rtorrentServer = createServer((socket) => {
    rtorrentSockets.add(socket)
    socket.on('close', () => rtorrentSockets.delete(socket))
    socket.on('error', () => {})
    let incoming = Buffer.alloc(0),
      handled = false
    socket.on('data', (chunk) => {
      try {
        if (handled) return
        incoming = Buffer.concat([incoming, chunk])
        assert(incoming.length < 1024 * 1024)
        const colon = incoming.indexOf(58)
        if (colon < 0) return
        const headerSize = Number(incoming.subarray(0, colon).toString())
        assert(Number.isSafeInteger(headerSize) && headerSize > 0 && headerSize < 65536)
        const headerEnd = colon + 1 + headerSize
        if (incoming.length <= headerEnd) return
        assert.equal(incoming[headerEnd], 44)
        const fields = incoming
          .subarray(colon + 1, headerEnd)
          .toString()
          .split('\0')
        assert.equal(fields.pop(), '')
        const headers = {}
        for (let i = 0; i < fields.length; i += 2) headers[fields[i]] = fields[i + 1]
        assert.equal(headers.SCGI, '1')
        assert.equal(headers.REQUEST_METHOD, 'POST')
        assert.equal(headers.REQUEST_URI, '/RPC2')
        const contentSize = Number(headers.CONTENT_LENGTH)
        assert(Number.isSafeInteger(contentSize) && contentSize > 0)
        if (incoming.length < headerEnd + 1 + contentSize) return
        handled = true
        const request = incoming.subarray(headerEnd + 1, headerEnd + 1 + contentSize).toString()
        const method = request.match(/<methodName>([^<]+)<\/methodName>/)?.[1]
        rtorrentCalls.push({ method, request })
        let result
        if (method === 'system.client_version') result = '0.9.8'
        else if (method === 'system.listMethods')
          result = [
            'd.multicall2',
            'load.start',
            'd.start',
            'd.stop',
            'd.custom1.set',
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
        else if (method === 'd.multicall2')
          result = [
            [
              rtorrentHash,
              rtorrentName,
              23,
              23,
              0,
              1,
              1,
              `/rt-downloads/${rtorrentName}`,
              'moviepilot,moviepilot-native-rtorrent',
              1,
              1,
              0,
              0,
            ],
            ...rtorrentExtra,
          ]
        else if (method === 'd.stop') result = 0
        else throw new Error(`Unexpected SCGI method: ${method}`)
        const body = Buffer.from(
          `<?xml version="1.0"?><methodResponse><params><param>${xml(result)}</param></params></methodResponse>`,
        )
        socket.end(
          Buffer.concat([
            Buffer.from(`Status: 200 OK\r\nContent-Type: text/xml\r\nContent-Length: ${body.length}\r\n\r\n`),
            body,
          ]),
        )
      } catch (error) {
        rtorrentErrors.push(error)
        socket.destroy()
      }
    })
  })
  await new Promise((resolve) => rtorrentServer.listen(0, '127.0.0.1', resolve))
  const rtorrentUrl = `scgi://127.0.0.1:${rtorrentServer.address().port}/RPC2`
  await navigate(page, '下载器配置')
  const rtorrentGroup = page.getByRole('group', { name: '下载器', exact: true })
  await rtorrentGroup.getByRole('combobox', { name: '下载器', exact: true }).selectOption('rtorrent')
  await rtorrentGroup.getByRole('textbox', { name: 'rTorrent RPC 地址', exact: true }).fill(rtorrentUrl)
  assert.equal(await rtorrentGroup.getByLabel('密码', { exact: true }).count(), 0)
  assert(await rtorrentGroup.getByRole('button', { name: '测试连接', exact: true }).isDisabled())
  await page.getByRole('button', { name: '保存设置', exact: true }).click()
  await page.getByRole('status').filter({ hasText: '设置已保存。' }).waitFor()
  await rtorrentGroup.getByRole('button', { name: '测试连接', exact: true }).click()
  await rtorrentGroup.getByRole('button', { name: '连接成功', exact: true }).waitFor()
  await rtorrentGroup.screenshot({ path: 'test-results/native/rtorrent-zh-Hans-dark.png', animations: 'disabled' })
  daemon = await updateFixture(
    page,
    root,
    [
      [
        'download_tasks',
        'native-rtorrent-task',
        {
          id: 'native-rtorrent-task',
          release_id: 'native-rtorrent-release',
          release_title: rtorrentName,
          media: {
            id: 44,
            kind: 'movie',
            title: 'Native rTorrent',
            original_title: 'Native rTorrent',
            year: '2026',
            overview: '',
            poster: null,
            backdrop: null,
            rating: 0,
          },
          info_hash: null,
          torrent_hash: null,
          reference: 'moviepilot-native-rtorrent',
          connection_key: createHash('sha256').update(`rtorrent\0${rtorrentUrl}`).digest('hex'),
          state: 'awaiting',
          progress: 0,
          downloader_state: null,
          error_code: null,
          content_path: null,
          created_at: new Date().toISOString(),
          accepted_at: new Date().toISOString(),
          last_seen_at: null,
          checked_at: null,
          library_item_ids: [],
          organized_at: null,
        },
      ],
    ],
    ['download:native-rtorrent-release'],
  )
  await page.evaluate(
    async ({ local, hash }) => {
      const invoke = window.__TAURI_INTERNALS__.invoke,
        settings = await invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'get_settings' },
        })
      await invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: {
          type: 'save_settings',
          args: { settings: { ...settings, path_mappings: [{ remote: '/rt-downloads', local }] } },
        },
      })
      await invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'reconcile_downloads' },
      })
      await invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'control_download', args: { hash, action: 'pause' } },
      })
    },
    { local: rtorrentRoot, hash: rtorrentHash },
  )
  const rtorrentTask = await page.evaluate(async () => {
    const history = await window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'download_history' },
    })
    return history.tasks.find((task) => task.id === 'native-rtorrent-task')
  })
  assert.equal(rtorrentTask.state, 'completed')
  assert.equal(rtorrentTask.torrent_hash, rtorrentHash)
  const rtorrentPlan = await page.evaluate(
    async (hash) =>
      window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: {
          type: 'preview_organization',
          args: {
            hash,
            media: {
              id: 44,
              kind: 'movie',
              title: 'Native rTorrent',
              original_title: 'Native rTorrent',
              year: '2026',
              overview: '',
              poster: null,
              backdrop: null,
              rating: 0,
            },
          },
        },
      }),
    rtorrentHash,
  )
  assert.equal(rtorrentPlan.entries.length, 1)
  const organizeRun = await page.evaluate(async (taskId) => {
    const execute = async (command) =>
      window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command,
      })
    const workflow = await execute({
      type: 'save_workflow',
      args: {
        workflow: {
          id: '',
          name: 'Native download organization',
          enabled: true,
          trigger: { kind: 'manual' },
          edges: [{ source: 'check', target: 'organize', condition: 'success' }],
          nodes: [
            {
              id: 'check',
              name: '',
              action: { kind: 'fetch_downloads', task_ids: [taskId, 'missing-download'], wait_seconds: 0 },
              join: 'all',
              max_attempts: 1,
              retry_delay_seconds: 0,
            },
            {
              id: 'organize',
              name: '',
              action: { kind: 'organize_downloads', task_ids: [] },
              inputs: { task_ids: "outputs['check'].task_ids" },
              join: 'all',
              max_attempts: 1,
              retry_delay_seconds: 0,
            },
          ],
        },
      },
    })
    return execute({ type: 'start_workflow', args: { id: workflow.id } })
  }, rtorrentTask.id)
  await waitForNative(async () => {
    const run = await page.evaluate(
      async (id) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'workflow_run', args: { id } },
        }),
      organizeRun.id,
    )
    if (['queued', 'running'].includes(run.state)) return false
    assert.equal(run.state, 'completed', JSON.stringify(run))
    assert.equal(run.nodes[0].output.value.downloads[1].state, 'not_found')
    assert.equal(run.nodes[1].output.value.organized[0].task_id, rtorrentTask.id)
    return true
  }, 'Native download organization workflow did not finish')
  assert.equal(await readFile(rtorrentSource, 'utf8'), 'native rtorrent fixture')
  assert.equal(await readFile(rtorrentPlan.entries[0].destination, 'utf8'), 'native rtorrent fixture')
  assert(
    rtorrentCalls.some((call) => call.method === 'd.stop' && call.request.includes(`<string>${rtorrentHash}</string>`)),
  )
  assert.deepEqual(rtorrentErrors, [])
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  await navigate(page, '下载器配置')
  assert.equal(await rtorrentGroup.getByRole('combobox', { name: '下载器', exact: true }).inputValue(), 'rtorrent')
  assert.equal(
    await rtorrentGroup.getByRole('textbox', { name: 'rTorrent RPC 地址', exact: true }).inputValue(),
    rtorrentUrl,
  )
  // Exercise media filtering and transactional subscription creation without live credentials.
  await navigate(page, '工作流')
  await page.getByRole('button', { name: '新建工作流', exact: true }).click()
  const mediaEditor = page.getByRole('dialog', { name: '新建工作流', exact: true })
  await mediaEditor.getByRole('textbox', { name: '工作流名称', exact: true }).fill('Native media workflow')
  await mediaEditor.getByRole('button', { name: '添加动作', exact: true }).click()
  const mediaActions = mediaEditor.locator('.workflow-action-editor')
  await mediaActions.nth(0).getByRole('combobox', { name: '动作', exact: true }).selectOption('filter_media')
  await mediaActions.nth(0).getByRole('textbox', { name: '动作名称（可选）', exact: true }).fill('Native selection')
  const nativeMedia = {
    id: 424242,
    kind: 'movie',
    title: 'Native workflow film',
    original_title: 'Native workflow film',
    year: '2026',
    overview: '',
    poster: null,
    backdrop: null,
    rating: 8.5,
  }
  await mediaActions
    .nth(0)
    .getByRole('textbox', { name: '媒体列表（JSON）', exact: true })
    .fill(JSON.stringify([nativeMedia, nativeMedia, { ...nativeMedia, id: 424243, rating: 5 }]))
  await mediaActions.nth(0).getByRole('spinbutton', { name: '最低 TMDB 评分', exact: true }).fill('8')
  await mediaEditor.getByRole('button', { name: '添加动作', exact: true }).click()
  await mediaActions.nth(1).getByRole('combobox', { name: '动作', exact: true }).selectOption('add_subscriptions')
  await mediaActions
    .nth(1)
    .getByRole('combobox', { name: '媒体来源动作', exact: true })
    .selectOption({ label: 'Native selection' })
  await mediaActions.nth(1).getByRole('spinbutton', { name: '最少做种数', exact: true }).fill('2')
  await mediaActions.nth(1).getByRole('checkbox', { name: '启用新建订阅', exact: true }).uncheck()
  await mediaEditor.getByRole('button', { name: '保存工作流', exact: true }).click()
  const mediaCard = page
    .locator('.workflow-card')
    .filter({ has: page.getByRole('heading', { name: 'Native media workflow', exact: true }) })
  await mediaCard.getByRole('button', { name: '立即运行', exact: true }).click()
  const mediaRunDialog = page.getByRole('dialog', { name: '执行详情', exact: true })
  const waitForMediaRun = async (previous = null) => {
    const deadline = Date.now() + 10000
    while (Date.now() < deadline) {
      const runs = await page.evaluate(async () =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'workflow_runs', args: { workflow_id: null, page: 1 } },
        }),
      )
      const value = runs.items.find((run) => run.definition.name === 'Native media workflow' && run.id !== previous)
      if (value?.state === 'completed') return value
      if (value && !['queued', 'running'].includes(value.state))
        throw Error(`Media workflow stopped: ${JSON.stringify(value)}`)
      await new Promise((resolve) => setTimeout(resolve, 50))
    }
    throw Error('Media workflow did not complete before the deadline.')
  }
  const mediaRun = await waitForMediaRun()
  assert.equal(mediaRun.nodes[0].output.value.count, 1)
  assert.deepEqual(mediaRun.nodes[1].output.value, {
    created: 1,
    existing: 0,
    duplicates: 0,
    completed: 0,
    subscription_ids: ['movie:424242'],
    history_ids: [],
  })
  const workflowSubscription = await page.evaluate(async () => {
    const values = await window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: { type: 'subscriptions' },
    })
    return values.find((value) => value.id === 'movie:424242')
  })
  assert.equal(workflowSubscription.enabled, false)
  assert.equal(workflowSubscription.min_seeders, 2)
  assert.equal(workflowSubscription.season, null)
  await mediaRunDialog.getByRole('button', { name: '关闭', exact: true }).click()
  await page.evaluate(async (subscription) => {
    await window.__TAURI_INTERNALS__.invoke('execute', {
      generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
      command: {
        type: 'save_subscription',
        args: { subscription: { ...subscription, query: 'Retain this custom query', min_seeders: 9 } },
      },
    })
  }, workflowSubscription)
  await mediaCard.getByRole('button', { name: '立即运行', exact: true }).click()
  const repeatedMedia = await waitForMediaRun(mediaRun.id)
  assert.deepEqual(repeatedMedia.nodes[1].output.value, {
    created: 0,
    existing: 1,
    duplicates: 0,
    completed: 0,
    subscription_ids: ['movie:424242'],
    history_ids: [],
  })
  await mediaRunDialog.getByRole('button', { name: '关闭', exact: true }).click()
  await page.reload()
  await page.getByRole('heading', { name: '总览' }).waitFor()
  await navigate(page, '工作流')
  const restoredMedia = await page.evaluate(
    async (id) =>
      window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'workflow_run', args: { id } },
      }),
    repeatedMedia.id,
  )
  assert.equal(restoredMedia.nodes[0].output.value.count, 1)
  assert.equal(
    restoredMedia.definition.nodes[1].inputs.medias,
    `outputs[${JSON.stringify(restoredMedia.definition.nodes[0].id)}].medias`,
  )
  const mediaSubscriptions = (await callMpc(root, 'subscriptions')).filter(({ media }) => media.id === 424242)
  const savedMediaSubscription = mediaSubscriptions.find(({ id }) => id === 'movie:424242')
  assert.equal(savedMediaSubscription.query, 'Retain this custom query')
  assert.equal(savedMediaSubscription.min_seeders, 9)
  assert.equal(savedMediaSubscription.enabled, false)
  assert.equal(mediaSubscriptions.length, 1)
  await page
    .locator('.workflow-run-row')
    .filter({ has: page.getByRole('heading', { name: 'Native media workflow', exact: true }) })
    .first()
    .getByRole('button', { name: '查看执行', exact: true })
    .click()
  await mediaRunDialog.locator('.workflow-output').nth(1).getByText('已保存的输出（JSON）', { exact: true }).click()
  await page.screenshot({ path: 'test-results/native/workflow-media-zh-Hans-dark.png', animations: 'disabled' })
  await mediaRunDialog.getByRole('button', { name: '关闭', exact: true }).click()
  if (!process.argv.includes('--without-plugins')) {
    // Import the standalone Hello World plugin, run it through UI and workflows, then update/uninstall.
    const pluginSource = join(root, 'sdk-package')
    await cp(join(workspaceRoot, 'target/plugins/hello-world'), pluginSource, { recursive: true })
    await navigate(page, '插件')
    await page.getByRole('textbox', { name: '本地插件包目录', exact: true }).fill(pluginSource)
    await page.getByRole('button', { name: '核对插件包', exact: true }).click()
    const pluginPreview = page.getByRole('dialog', { name: '核对插件包', exact: true })
    await pluginPreview.getByText('Hello World · v1.0.0', { exact: true }).waitFor()
    await page.getByRole('button', { name: '安装插件', exact: true }).click()
    const pluginCard = page
      .locator('.plugin-card')
      .filter({ has: page.getByRole('heading', { name: 'Hello World', exact: true }) })
    assert(await pluginCard.getByRole('button', { name: '运行能力', exact: true }).isDisabled())
    // Public settings exercise real SQLite and SDK context without writing to the shared OS vault.
    await pluginCard.getByRole('button', { name: '插件设置', exact: true }).click()
    const pluginSettings = page.getByRole('dialog', { name: '插件设置', exact: true })
    await pluginSettings.getByRole('textbox', { name: '问候语', exact: true }).fill('原生设置')
    await pluginSettings.getByRole('spinbutton', { name: '重复次数', exact: true }).fill('3')
    await pluginSettings.getByRole('combobox', { name: '响应模式', exact: true }).selectOption('detailed')
    await pluginSettings.screenshot({
      path: 'test-results/native/plugin-settings-zh-Hans-dark.png',
      animations: 'disabled',
    })
    await pluginSettings.getByRole('button', { name: '保存设置', exact: true }).click()
    await pluginSettings.waitFor({ state: 'hidden' })
    await pluginCard.getByRole('button', { name: '启用插件', exact: true }).click()
    await pluginCard.getByRole('button', { name: '运行能力', exact: true }).click()
    const pluginRunner = page.getByRole('dialog', { name: '运行能力', exact: true })
    await pluginRunner
      .getByRole('textbox', { name: '插件参数（JSON）', exact: true })
      .fill('{"message":"原生插件","values":[1,null,true]}')
    await pluginRunner.getByRole('button', { name: '运行能力', exact: true }).click()
    await pluginRunner.getByRole('heading', { name: '运行结果（JSON）', exact: true }).waitFor()
    assert.deepEqual(JSON.parse(await pluginRunner.locator('pre').textContent()), {
      message: '原生插件',
      values: [1, null, true],
    })
    await pluginRunner.getByRole('combobox', { name: '插件能力', exact: true }).selectOption('hello.configuration')
    await pluginRunner.getByRole('button', { name: '运行能力', exact: true }).click()
    await waitForNative(
      async () => ((await pluginRunner.locator('pre').textContent()) ?? '').includes('原生设置'),
      'Plugin configuration result was not shown',
    )
    assert.deepEqual(JSON.parse(await pluginRunner.locator('pre').textContent()), {
      greeting: '原生设置',
      repetitions: 3,
      enabled: true,
      mode: 'detailed',
      language: 'zh-Hans',
    })
    await pluginRunner.getByRole('button', { name: '关闭', exact: true }).last().click()
    // Real downloader reconciliation and confirmed file organization drive the SDK event hooks.
    const eventHash = '5555555555555555555555555555555555555555',
      eventName = 'Native.Plugin.Event.2026.mkv'
    const eventSource = join(rtorrentRoot, eventName)
    await writeFile(eventSource, 'native plugin event')
    rtorrentExtra.push([
      eventHash,
      eventName,
      19,
      19,
      0,
      1,
      1,
      `/rt-downloads/${eventName}`,
      'moviepilot,moviepilot-native-plugin-event',
      1,
      1,
      0,
      0,
    ])
    daemon = await updateFixture(page, root, [
      [
        'download_tasks',
        'native-plugin-event-task',
        {
          ...rtorrentTask,
          id: 'native-plugin-event-task',
          release_id: 'native-plugin-event-release',
          release_title: eventName,
          media: null,
          torrent_hash: eventHash,
          reference: 'moviepilot-native-plugin-event',
          state: 'awaiting',
          progress: 0,
          content_path: null,
          library_item_ids: [],
          organized_at: null,
        },
      ],
    ])
    const eventPlan = await page.evaluate(async (hash) => {
      const invoke = window.__TAURI_INTERNALS__.invoke
      await invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'reconcile_downloads' },
      })
      const plan = await invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: {
          type: 'preview_organization',
          args: {
            hash,
            media: {
              id: 46,
              kind: 'movie',
              title: 'Native plugin event',
              original_title: 'Native plugin event',
              year: '2026',
              overview: '',
              poster: null,
              backdrop: null,
              rating: 0,
            },
          },
        },
      })
      await invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'execute_organization', args: { plan_id: plan.id } },
      })
      return plan
    }, eventHash)
    assert.equal(await readFile(eventSource, 'utf8'), 'native plugin event')
    assert.equal(await readFile(eventPlan.entries[0].destination, 'utf8'), 'native plugin event')
    const eventDeadline = Date.now() + 15000
    let eventHistory
    while (Date.now() < eventDeadline) {
      eventHistory = await page.evaluate(async () =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'plugin_event_history', args: { plugin_id: 'hello-world', page: 1 } },
        }),
      )
      if (eventHistory.items.length === 2 && eventHistory.items.every((delivery) => delivery.state === 'succeeded'))
        break
      if (eventHistory.items.some((delivery) => delivery.state === 'review'))
        throw Error(
          `Native plugin event needs review: ${JSON.stringify(eventHistory.items.map((delivery) => ({ id: delivery.id, state: delivery.state, error: delivery.error_code })))}`,
        )
      await new Promise((resolve) => setTimeout(resolve, 50))
    }
    assert.equal(eventHistory.total, 2)
    assert.deepEqual(eventHistory.items.map((delivery) => delivery.event.kind).sort(), [
      'download_completed',
      'files_organized',
    ])
    for (const delivery of eventHistory.items) {
      assert.equal(delivery.attempts.length, 1)
      assert.equal(delivery.result.delivery_id, delivery.id)
      assert.equal(delivery.result.event, delivery.event.kind)
    }
    assert.equal(
      eventHistory.items.find((delivery) => delivery.event.kind === 'files_organized').data.organization.entries[0]
        .destination,
      eventPlan.entries[0].destination,
    )
    const eventPanel = page.getByRole('region', { name: '插件事件历史', exact: true })
    await eventPanel.getByRole('button', { name: '重新加载事件历史', exact: true }).click()
    await eventPanel.locator('.badge').filter({ hasText: '成功' }).first().waitFor()
    await eventPanel.screenshot({ path: 'test-results/native/plugin-events-zh-Hans-dark.png', animations: 'disabled' })
    // Use a distinct media identity: the earlier Transmission task needs review after switching downloaders.
    // Actual organized media permits completion; history restore stays paused and the SDK sees one immutable event.
    const completionSubscription = await page.evaluate(async () => {
      const invoke = window.__TAURI_INTERNALS__.invoke
      await invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: {
          type: 'save_subscription',
          args: {
            subscription: {
              id: '',
              media: {
                id: 46,
                kind: 'movie',
                title: 'Native subscription archive',
                original_title: 'Native plugin event',
                year: '2026',
                overview: '',
                poster: null,
                backdrop: null,
                rating: 0,
              },
              query: 'Native subscription archive',
              min_seeders: 0,
              required: '',
              excluded: '',
              interval_minutes: 60,
              enabled: false,
              last_run: null,
              completion_policy: 'keep_watching',
            },
          },
        },
      })
      return (
        await invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'subscriptions' },
        })
      ).find((sub) => sub.id === 'movie:46')
    })
    await navigate(page, '订阅')
    const completionProgress = await page.evaluate(async () =>
      (
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'subscription_progress' },
        })
      ).find((progress) => progress.subscription_id === 'movie:46'),
    )
    assert.equal(completionProgress.state, 'complete', JSON.stringify(completionProgress))
    const completionCard = page
      .locator('.subscription-card')
      .filter({ has: page.getByRole('heading', { name: 'Native subscription archive', exact: true }) })
    page.once('dialog', (dialog) => dialog.accept())
    await completionCard.getByRole('button', { name: '完成并归档', exact: true }).click()
    const completionPanel = page.getByRole('region', { name: '已完成订阅', exact: true })
    await completionPanel.getByRole('button', { name: 'Native subscription archive', exact: true }).waitFor()
    const completionRecord = await page.evaluate(
      async () =>
        (
          await window.__TAURI_INTERNALS__.invoke('execute', {
            generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
            command: {
              type: 'subscription_history',
              args: { request: { page: 1, media_kind: null, query: 'Native subscription archive' } },
            },
          })
        ).items[0],
    )
    assert.equal(completionRecord.progress.available, 1)
    assert.equal(completionRecord.basis, 'available')
    assert.equal(completionRecord.subscription.revision, completionSubscription.revision)
    await completionPanel.screenshot({
      path: 'test-results/native/subscription-history-zh-Hans-dark.png',
      animations: 'disabled',
    })
    page.once('dialog', (dialog) => dialog.accept())
    await completionPanel.getByRole('button', { name: '恢复为暂停', exact: true }).click()
    await waitForNative(
      () => completionPanel.getByRole('button', { name: '恢复为暂停', exact: true }).isDisabled(),
      'Restored completion history did not update',
    )
    const restoredSubscription = await page.evaluate(async () =>
      (
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'subscriptions' },
        })
      ).find((sub) => sub.id === 'movie:46'),
    )
    assert.equal(restoredSubscription.enabled, false)
    assert.notEqual(restoredSubscription.revision, completionSubscription.revision)
    await page.reload()
    await page.getByRole('heading', { name: '总览' }).waitFor()
    const retainedCompletion = await page.evaluate(
      async () =>
        (
          await window.__TAURI_INTERNALS__.invoke('execute', {
            generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
            command: {
              type: 'subscription_history',
              args: { request: { page: 1, media_kind: null, query: 'Native subscription archive' } },
            },
          })
        ).items[0],
    )
    assert(retainedCompletion.restored_at)
    assert.equal(retainedCompletion.id, completionRecord.id)
    await navigate(page, '插件')
    await waitForNative(
      async () => {
        eventHistory = await page.evaluate(async () =>
          window.__TAURI_INTERNALS__.invoke('execute', {
            generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
            command: { type: 'plugin_event_history', args: { plugin_id: 'hello-world', page: 1 } },
          }),
        )
        return eventHistory.items.length === 3 && eventHistory.items.every((delivery) => delivery.state === 'succeeded')
      },
      'Subscription completion did not reach the native SDK process',
      15000,
    )
    const completionEvent = eventHistory.items.find((delivery) => delivery.event.kind === 'subscription_completed')
    assert.equal(completionEvent.data.completion.id, completionRecord.id)
    assert.equal(completionEvent.result.event, 'subscription_completed')
    assert.equal(completionEvent.attempts.length, 1)
    // Authenticated account refresh publication is covered with Rust MemoryVault.
    // Stage its credential-free outbox payload here to exercise the actual SDK process.
    const sitePayload = {
      site: { id: 'native-site', name: 'Native 影迷' },
      refresh: { observed_at: new Date().toISOString(), batch: false },
    }
    daemon = await updateFixture(
      page,
      root,
      [],
      [],
      [],
      [],
      [
        {
          id: 'native-site-refreshed',
          kind: 'site_refreshed',
          subject: 'native-site',
          title: 'Native 影迷',
          payload: sitePayload,
        },
      ],
    )
    await page.evaluate(async () =>
      window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'process_plugin_events' },
      }),
    )
    await waitForNative(
      async () => {
        eventHistory = await page.evaluate(async () =>
          window.__TAURI_INTERNALS__.invoke('execute', {
            generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
            command: { type: 'plugin_event_history', args: { plugin_id: 'hello-world', page: 1 } },
          }),
        )
        return eventHistory.items.length === 4 && eventHistory.items.every((delivery) => delivery.state === 'succeeded')
      },
      'Site refresh did not reach the native SDK process',
      15000,
    )
    const siteEvent = eventHistory.items.find((delivery) => delivery.event.kind === 'site_refreshed')
    assert.equal(siteEvent.result.event, 'site_refreshed')
    assert.equal(siteEvent.result.title, 'Native 影迷')
    assert.equal(siteEvent.data.site.id, 'native-site')
    assert.equal(siteEvent.attempts.length, 1)
    const pluginRun = await page.evaluate(async () => {
      const invoke = window.__TAURI_INTERNALS__.invoke
      const definition = await invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: {
          type: 'save_workflow',
          args: {
            workflow: {
              id: 'native-plugin-flow',
              name: 'Native SDK workflow',
              enabled: false,
              steps: [],
              revision: 0,
              trigger: { kind: 'manual' },
              edges: [],
              nodes: [
                {
                  id: 'plugin',
                  name: 'SDK echo',
                  action: {
                    kind: 'invoke_plugin',
                    plugin_id: 'hello-world',
                    method: 'hello.echo',
                    params: { from: 'native workflow', optional: null },
                  },
                  join: 'all',
                  max_attempts: 1,
                  retry_delay_seconds: 0,
                  when: '',
                  inputs: {},
                },
              ],
            },
          },
        },
      })
      return invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'start_workflow', args: { id: definition.id } },
      })
    })
    const sdkDeadline = Date.now() + 10000
    let sdkResult
    while (Date.now() < sdkDeadline) {
      sdkResult = await page.evaluate(
        async (id) =>
          window.__TAURI_INTERNALS__.invoke('execute', {
            generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
            command: { type: 'workflow_run', args: { id } },
          }),
        pluginRun.id,
      )
      if (!['queued', 'running'].includes(sdkResult.state)) break
      await new Promise((resolve) => setTimeout(resolve, 50))
    }
    assert.equal(sdkResult.state, 'completed')
    assert.deepEqual(sdkResult.nodes[0].output.value, { from: 'native workflow', optional: null })
    await page.reload()
    await page.getByRole('heading', { name: '总览' }).waitFor()
    await navigate(page, '插件')
    await pluginCard.getByRole('button', { name: '停用插件', exact: true }).waitFor()
    const packageManifest = JSON.parse(await readFile(join(pluginSource, 'manifest.json'), 'utf8'))
    packageManifest.version = '2.0.0'
    await writeFile(join(pluginSource, 'manifest.json'), JSON.stringify(packageManifest))
    await page.getByRole('textbox', { name: '本地插件包目录', exact: true }).fill(pluginSource)
    await page.getByRole('button', { name: '核对插件包', exact: true }).click()
    await page.getByRole('button', { name: '更新插件', exact: true }).click()
    await pluginCard.getByText(/v2\.0\.0 · SDK 1/).waitFor()
    const savedPluginConfiguration = await page.evaluate(async () =>
      window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'plugin_configuration', args: { id: 'hello-world' } },
      }),
    )
    assert.equal(savedPluginConfiguration.values.greeting, '原生设置')
    assert.equal(savedPluginConfiguration.values.repetitions, 3)
    assert.equal(savedPluginConfiguration.secrets.apiToken, false)
    await page.screenshot({ path: 'test-results/native/plugins-zh-Hans-dark.png', animations: 'disabled' })
    await pluginCard.getByRole('button', { name: '停用插件', exact: true }).click()
    assert(await pluginCard.getByRole('button', { name: '运行能力', exact: true }).isDisabled())
    await pluginCard.getByRole('button', { name: '删除', exact: true }).click()
    await page.getByRole('alertdialog').getByRole('button', { name: '删除', exact: true }).click()
    await page.getByText('尚未安装插件', { exact: true }).waitFor()
    assert.deepEqual(
      await page.evaluate(async () =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'plugin_catalog' },
        }),
      ),
      [],
    )
    const preservedPluginRun = await page.evaluate(
      async (id) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'workflow_run', args: { id } },
        }),
      pluginRun.id,
    )
    assert.deepEqual(preservedPluginRun.nodes[0].output.value, { from: 'native workflow', optional: null })
    const retainedEvents = await page.evaluate(async () =>
      window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'plugin_event_history', args: { plugin_id: 'hello-world', page: 1 } },
      }),
    )
    assert.deepEqual(
      retainedEvents.items.map((delivery) => delivery.id),
      eventHistory.items.map((delivery) => delivery.id),
    )
    assert(retainedEvents.items.every((delivery) => delivery.attempts.length === 1))
  }
  await smokeNfoImports(page, waitForNative, root)
  await smokeScrapeBatches(page, root)
  await smokeLibraryMatching(page, root)
  await smokeIntake(page, waitForNative)
  await smokeStorage(page, waitForNative)
  await smokeCallbacks(page, waitForNative, root)
  await smokeArtwork(page)
  await smokeClassificationAnalysis(page, root)
  await smokeCookieCloud(page)
  await smokeSiteRss(page, root)
  await smokeSiteStatistics(page, root, waitForNative)
  await smokeCatalogFilters(page)
  await smokePeople(page)
  await smokeMusic(page, waitForNative)
  await smokeMusicRecordings(page, waitForNative)
  await smokeRecordingAcquisition(page, waitForNative)
  await smokeRecordingSubscriptions(page, waitForNative, root)
  await smokeMusicLibrary(page, waitForNative)
  await smokeMusicRecognition(page, waitForNative)
  await smokeMusicOrganization(page, waitForNative)
  await smokeSubscriptionShare(page, waitForNative)
  await smokeTorrentSettings(page, root, waitForNative)
  await smokeRtorrentSettings(page, waitForNative)
  await smokeRtorrentDirectory(page, root, waitForNative)
  await smokeDownloadRemoval(page, root)
  await smokeDownloaderConnections(page, root)
  await smokeMediaServerConnections(page, waitForNative)
  await smokeDatabaseBackups(page, root, waitForNative)
  daemon = await daemonStatus(root)
  // A real native close request hides the GUI while its separate daemon stays alive.
  await page.locator('.window-close').click()
  await waitForNative(
    () =>
      page.evaluate(
        async () => !(await window.__TAURI_INTERNALS__.invoke('plugin:window|is_visible', { label: 'main' })),
      ),
    'Native close did not hide the window',
  )
  assert.equal(app.exitCode, null)
  await smokeOfflineRecovery(
    page,
    root,
    executable,
    async () => {
      await browser?.close().catch(() => {})
      await terminateGui(app)
      await smokeDaemonClientLifetime(root, executable, daemon, waitForNative)
    },
    waitForNative,
  )
  console.log('PASS: native desktop smoke checks completed.')
} catch (error) {
  console.error('Native desktop failure:', { exitCode: app.exitCode, signalCode: app.signalCode }, output)
  if (page) {
    console.error('Native renderer URL:', page.url())
    console.error(
      'Native renderer text:',
      (
        await page
          .locator('body')
          .textContent()
          .catch(() => '')
      ).slice(0, 2000),
    )
  }
  failure = error
} finally {
  await browser?.close().catch(() => {})
  await cleanup('original GUI', () => terminateGui(app))
  // A failed fixture may leave either isolated daemon running. Stop each by its
  // authenticated profile endpoint before deleting any SQLite/log/runtime files.
  let daemonsStopped = true
  for (const profile of [root, join(root, 'Recovery 电影')])
    if (!(await cleanup(`daemon ${profile}`, () => stopDaemon(profile)))) daemonsStopped = false
  if (transmissionServer)
    await cleanup('Transmission fixture', () => new Promise((resolve) => transmissionServer.close(resolve)))
  if (siteServer) await cleanup('site fixture', () => new Promise((resolve) => siteServer.close(resolve)))
  for (const socket of rtorrentSockets) socket.destroy()
  if (rtorrentServer) await cleanup('rTorrent fixture', () => new Promise((resolve) => rtorrentServer.close(resolve)))
  if (daemonsStopped && root.startsWith(join(tmpdir(), 'moviepilot-native-smoke-')))
    await cleanup('temporary profile', () =>
      rm(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 }),
    )
  else console.error(`Preserving isolated profile because its daemon may still be running: ${root}`)
}
if (failure) throw failure
if (cleanupFailures.length) throw new AggregateError(cleanupFailures, 'Native smoke cleanup failed')
