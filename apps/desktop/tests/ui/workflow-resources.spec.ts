import { expect, test } from '@playwright/test'
import {
  DEFAULT_NAMING,
  DEFAULT_POSTPROCESSING,
  type NamingRules,
  type PostprocessPolicy,
} from '@/shared/api/generated'
import type { CommandPayload } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`resource workflow editor binds media, sources, filters and downloads in ${language}`, async ({ page }) => {
    const zh = language === 'zh-Hans',
      warnings: string[] = []
    page.on('pageerror', (error) => warnings.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) warnings.push(message.text())
    })
    await page.addInitScript(initializeResourceFixture, {
      language,
      naming: DEFAULT_NAMING,
      postprocessing: DEFAULT_POSTPROCESSING,
    })
    await page.goto('/')
    await navigate(page, zh ? '工作流' : 'Workflows')
    await page.getByRole('button', { name: zh ? '新建工作流' : 'New workflow', exact: true }).click()
    const dialog = page.getByRole('dialog', { name: zh ? '新建工作流' : 'New workflow', exact: true })
    await dialog.getByRole('textbox', { name: zh ? '工作流名称' : 'Workflow name', exact: true }).fill('Resource flow')
    const editors = dialog.locator('.workflow-action-editor')
    async function add(kind: string, name: string) {
      await dialog.getByRole('button', { name: zh ? '添加动作' : 'Add action', exact: true }).click()
      const editor = editors.last()
      await editor.getByRole('combobox', { name: zh ? '动作' : 'Action', exact: true }).selectOption(kind)
      await editor
        .getByRole('textbox', { name: zh ? '动作名称（可选）' : 'Action name (optional)', exact: true })
        .fill(name)
      return editor
    }
    await add('fetch_media', 'Media')
    const search = await add('search_resources', 'Search')
    await search.getByRole('combobox', { name: zh ? '搜索输入' : 'Search input', exact: true }).selectOption('media')
    await search
      .getByRole('combobox', { name: zh ? '媒体来源动作' : 'Media from action', exact: true })
      .selectOption({ label: 'Media' })
    await search
      .getByRole('checkbox', { name: zh ? '优先使用 IMDb ID 搜索' : 'Prefer IMDb ID for searches', exact: true })
      .check()
    await search.getByRole('spinbutton', { name: zh ? '最多资源条数' : 'Maximum resources', exact: true }).fill('50')
    await search
      .getByRole('checkbox', { name: zh ? '搜索所有已启用的站点' : 'Search all enabled direct sites', exact: true })
      .uncheck()
    await search.getByRole('checkbox', { name: 'Selected site', exact: true }).check()
    await expect(search.getByRole('checkbox', { name: /Disabled site/ })).toBeDisabled()
    await search
      .getByRole('checkbox', { name: zh ? '包含已配置的 Prowlarr' : 'Include configured Prowlarr', exact: true })
      .uncheck()
    await search
      .getByRole('checkbox', {
        name: zh ? '部分来源失败时仍使用其他来源的结果' : 'Allow results when some sources fail',
        exact: true,
      })
      .check()
    const filter = await add('filter_resources', 'Filter')
    async function choosePriority(editor: typeof filter) {
      const selector = editor.locator('.rule-group-selector')
      await selector.locator('summary').click()
      await selector
        .getByRole('combobox', { name: zh ? '可用规则组' : 'Available groups', exact: true })
        .selectOption('preferred')
      await selector.getByRole('button', { name: zh ? '添加规则组' : 'Add group', exact: true }).click()
    }
    await choosePriority(filter)
    await filter
      .getByRole('combobox', { name: zh ? '文本匹配方式' : 'Text matching', exact: true })
      .selectOption('regex')
    await filter.getByRole('textbox', { name: zh ? '包含规则' : 'Include rule', exact: true }).fill('1080p|2160p')
    await filter
      .getByRole('combobox', { name: zh ? '资源来源动作' : 'Resources from action', exact: true })
      .selectOption({ label: 'Search' })
    await filter
      .getByRole('combobox', { name: zh ? '资源排序' : 'Order resources', exact: true })
      .selectOption('seeders')
    await filter
      .getByRole('spinbutton', { name: zh ? '最小体积（GiB）' : 'Minimum size (GiB)', exact: true })
      .fill('1.5')
    await filter
      .getByRole('combobox', { name: zh ? '最低分辨率' : 'Minimum resolution', exact: true })
      .selectOption('1080')
    const download = await add('download_resources', 'Download')
    await download
      .getByRole('textbox', { name: zh ? '指定下载目录' : 'Download directory override', exact: true })
      .fill('/workflow/资源')
    await choosePriority(download)
    await download
      .getByRole('textbox', { name: zh ? '资源列表（JSON）' : 'Resource list (JSON)', exact: true })
      .fill('{broken')
    await dialog.getByRole('button', { name: zh ? '保存工作流' : 'Save workflow', exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveText(
      zh ? '请输入有效的资源或媒体 JSON 数组。' : 'Enter a valid JSON array of resources or media titles.',
    )
    await download
      .getByRole('combobox', { name: zh ? '资源来源动作' : 'Resources from action', exact: true })
      .selectOption({ label: 'Filter' })
    await download
      .getByRole('checkbox', { name: zh ? '仅下载缺失媒体' : 'Download only missing media', exact: true })
      .check()
    await download
      .getByRole('checkbox', {
        name: zh ? '发现更好版本时下载' : 'Download a better version when available',
        exact: true,
      })
      .check()
    await download
      .getByRole('combobox', { name: zh ? '达到此分辨率后停止升级' : 'Stop upgrades at resolution', exact: true })
      .selectOption('2160')
    await download
      .getByRole('spinbutton', {
        name: zh ? '电视剧季数（留空表示所有季）' : 'TV season (blank for all seasons)',
        exact: true,
      })
      .fill('0')
    await download.getByRole('spinbutton', { name: zh ? '起始集' : 'First episode', exact: true }).fill('2')
    await download
      .getByRole('spinbutton', { name: zh ? '结束集 / 本季总集数' : 'Last episode / season total', exact: true })
      .fill('10')
    await download.getByText(zh ? '数据与条件' : 'Data and conditions', { exact: true }).click()
    await expect(
      download.getByRole('textbox', {
        name: zh ? '输入表达式：resources（可选）' : 'Input expression: resources (optional)',
        exact: true,
      }),
    ).toHaveValue(/\.resources$/)
    await dialog.screenshot({ path: `test-results/ui/workflow-resources-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: zh ? '保存工作流' : 'Save workflow', exact: true }).click()
    await expect(dialog).not.toBeVisible()
    const saved = await page.evaluate(() => window.resourceFixture.workflow)
    expect(saved.nodes[3].action.policy).toEqual({
      downloader_id: null,
      category_id: null,
      download_directory: '/workflow/资源',
      labels: [],
      rule_groups: ['preferred'],
      only_missing: true,
      allow_upgrades: true,
      upgrade_until: 2160,
      season: 0,
      start_episode: 2,
      end_episode: 10,
    })
    expect(saved.edges).toHaveLength(3)
    expect(saved.nodes[1].inputs.medias).toBe(`outputs[${JSON.stringify(saved.nodes[0].id)}].medias`)
    expect(saved.nodes[1].action.request).toMatchObject({
      search_imdb: true,
      query: '',
      site_ids: ['11111111-1111-4111-8111-111111111111'],
      include_prowlarr: false,
      allow_partial: true,
      max_items: 50,
    })
    expect(saved.nodes[2].action.filter).toMatchObject({
      rule_groups: ['preferred'],
      text_match_mode: 'regex',
      required: '1080p|2160p',
      order: 'seeders',
      min_size_gib: 1.5,
      min_resolution: 1080,
      limit: 1,
      per_media: true,
    })
    await page.getByRole('button', { name: zh ? '编辑工作流' : 'Edit workflow', exact: true }).click()
    const edit = page.getByRole('dialog', { name: zh ? '编辑工作流' : 'Edit workflow', exact: true })
    await expect(
      edit
        .locator('.workflow-action-editor')
        .nth(1)
        .getByRole('combobox', { name: zh ? '媒体来源动作' : 'Media from action', exact: true }),
    ).toHaveValue(saved.nodes[0].id)
    await expect(
      edit
        .locator('.workflow-action-editor')
        .nth(2)
        .getByRole('spinbutton', { name: zh ? '最小体积（GiB）' : 'Minimum size (GiB)', exact: true }),
    ).toHaveValue('1.5')
    await expect(
      edit
        .locator('.workflow-action-editor')
        .nth(1)
        .getByRole('checkbox', { name: zh ? '优先使用 IMDb ID 搜索' : 'Prefer IMDb ID for searches', exact: true }),
    ).toBeChecked()
    const restoredDownload = edit.locator('.workflow-action-editor').nth(3)
    await expect(
      restoredDownload.getByRole('textbox', { name: zh ? '指定下载目录' : 'Download directory override', exact: true }),
    ).toHaveValue('/workflow/资源')
    await expect(restoredDownload.locator('.rule-selection')).toContainText('Preferred')
    await expect(
      restoredDownload.getByRole('checkbox', {
        name: zh ? '仅下载缺失媒体' : 'Download only missing media',
        exact: true,
      }),
    ).toBeChecked()
    await expect(
      restoredDownload.getByRole('spinbutton', { name: zh ? '起始集' : 'First episode', exact: true }),
    ).toHaveValue('2')
    expect(warnings).toEqual([])
  })
}

declare global {
  interface Window {
    resourceFixture: ReturnType<typeof initializeResourceFixture>
  }
}

function initializeResourceFixture({
  language,
  naming,
  postprocessing,
}: {
  language: 'en' | 'zh-Hans'
  naming: NamingRules
  postprocessing: PostprocessPolicy
}) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const fixture = { workflow: null }
  Object.assign(window, { resourceFixture: fixture })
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
        const request = payload.command
        switch (request.type) {
          case 'get_settings':
            return {
              tmdb_url: 'https://api.themoviedb.org/3',
              prowlarr_url: '',
              qbittorrent_url: '',
              qbittorrent_username: '',
              downloader_kind: 'qbittorrent',
              transmission_url: '',
              transmission_username: '',
              rtorrent_url: '',
              rtorrent_username: '',
              library_path: '',
              path_mappings: [],
              language,
              theme: language === 'en' ? 'light' : 'dark',
              media_server_url: '',
              media_server_kind: 'jellyfin',
              media_server_sync_enabled: false,
              naming,
              postprocessing,
            }
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'workflow_runs':
            return { items: [], page: 1, total: 0, pages: 0 }
          case 'workflow_runtime':
          case 'plugins':
            return []
          case 'release_rule_library':
            return {
              catalog: {
                revision: 'one',
                rules: [],
                groups: [{ id: 'preferred', name: 'Preferred', expression: 'H265 > H264', media_kind: null }],
              },
              builtins: [],
            }
          case 'workflows':
            return fixture.workflow ? [fixture.workflow] : []
          case 'sites':
            return [
              {
                config: { id: '11111111-1111-4111-8111-111111111111', name: 'Selected site', enabled: true },
                revision: 'one',
              },
              {
                config: { id: '22222222-2222-4222-8222-222222222222', name: 'Disabled site', enabled: false },
                revision: 'two',
              },
            ]
          case 'save_workflow':
            fixture.workflow = structuredClone({ ...request.args.workflow, id: 'resources', revision: 1 })
            return fixture.workflow
          default:
            return []
        }
      },
    },
  })

  return fixture
}
