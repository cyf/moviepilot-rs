import { expect, test } from '@playwright/test'
import type { NamingPreviewRequest } from '../../src/shared/api/generated'
import type { CommandPayload, FixtureSettings } from './fixtures'
import { navigate, resolvedToken } from './navigate'

test('naming settings preview snapshots, translate errors and persist only saved rules', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 1300 })
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.addInitScript(initializeNamingFixture)
  await page.goto('/')
  await navigate(page, 'Storage & organization')
  const panel = page.getByRole('region', { name: 'Organization naming', exact: true })
  await panel.locator('summary').click()
  await expect(panel.getByText('collection_name, collection_id', { exact: true })).toBeVisible()
  await expect(panel.getByText('season, season_fmt, episode, season_episode', { exact: true })).toBeVisible()
  await panel.locator('.naming-variables').evaluate((element) => element.scrollIntoView({ block: 'center' }))
  await panel.locator('.naming-variables').screenshot({ path: 'test-results/ui/naming-variables-en.png' })
  await panel.locator('summary').click()
  const movie = panel.getByRole('textbox', { name: 'Movie naming template', exact: true })
  await expect(movie).toHaveValue(/^Movies\//)
  await movie.fill('{{title}}/{{original_name}}{{fileExt}}')
  await panel.getByRole('combobox', { name: 'Example type', exact: true }).selectOption('tv')
  await panel.getByRole('textbox', { name: 'Example title', exact: true }).fill('A Show')
  await panel.getByRole('button', { name: 'Preview naming', exact: true }).click()
  await expect(panel.locator('output')).toContainText('A Show/Example.S01E02-E03.1080p.WEB-DL.mkv')
  await panel.screenshot({ path: 'test-results/ui/naming-en-light.png', animations: 'disabled' })
  expect(await page.evaluate(() => window.namingFixture.requests[0].media.kind)).toBe('tv')
  await page.evaluate(() => {
    window.namingFixture.hold = true
  })
  await panel.getByRole('button', { name: 'Preview naming', exact: true }).click()
  await expect.poll(() => page.evaluate(() => typeof window.namingFixture.release)).toBe('function')
  await panel.getByRole('textbox', { name: 'Example title', exact: true }).fill('New title')
  await page.evaluate(() => {
    const f = window.namingFixture
    f.hold = false
    f.release?.()
  })
  await expect(panel.locator('output')).toHaveCount(0)
  await movie.fill('../{{title}}{{fileExt}}')
  await panel.getByRole('button', { name: 'Preview naming', exact: true }).click()
  await expect(panel.getByRole('alert')).toContainText('relative video path')
  await navigate(page, 'Appearance & language')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '存储与整理')
  const chinese = page.getByRole('region', { name: '整理命名', exact: true })
  await chinese.getByRole('button', { name: '预览命名', exact: true }).click()
  await expect(chinese.getByRole('alert')).toContainText('保留原扩展名的相对视频路径')
  await expect(chinese).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)')
  await expect(page.locator('html')).toHaveCSS('background-color', await resolvedToken(page, '--bg'))
  await chinese.locator('summary').click()
  await expect(
    chinese.getByText('season_year, episode_title, episode_date, total_episodes, actors, directors, writers', {
      exact: true,
    }),
  ).toBeVisible()
  await chinese.locator('.naming-variables').evaluate((element) => element.scrollIntoView({ block: 'center' }))
  await chinese.locator('.naming-variables').screenshot({ path: 'test-results/ui/naming-variables-zh-Hans.png' })
  await chinese.locator('summary').click()
  await chinese.getByRole('button', { name: '恢复默认命名', exact: true }).click()
  await expect(chinese.getByRole('textbox', { name: '电影命名模板', exact: true })).toHaveValue(/^Movies\//)
  await chinese
    .getByRole('textbox', { name: '电影命名模板', exact: true })
    .fill('{{title}}/{{original_name}}{{fileExt}}')
  await page.getByRole('button', { name: '保存设置', exact: true }).click()
  await expect(page.getByRole('status').filter({ hasText: '设置已保存。' })).toBeVisible()
  expect(await page.evaluate(() => window.namingFixture.settings.naming.movie)).toBe(
    '{{title}}/{{original_name}}{{fileExt}}',
  )
  await chinese.getByRole('textbox', { name: '示例影视名称', exact: true }).fill('New title')
  await chinese.getByRole('button', { name: '预览命名', exact: true }).click()
  await expect(chinese.locator('output')).toContainText('New title/')
  await chinese.screenshot({ path: 'test-results/ui/naming-zh-Hans-dark.png', animations: 'disabled' })
  expect(errors).toEqual([])
})

declare global {
  interface Window {
    namingFixture: ReturnType<typeof initializeNamingFixture>
  }
}

function initializeNamingFixture() {
  Object.defineProperty(window, 'isTauri', { value: true })
  const fixture = {
    settings: {
      tmdb_url: 'https://api.themoviedb.org/3',
      prowlarr_url: '',
      qbittorrent_url: '',
      qbittorrent_username: '',
      library_path: '',
      path_mappings: [],
      language: 'en',
      theme: 'light',
      media_server_url: '',
      media_server_kind: 'jellyfin',
      media_server_sync_enabled: false,
    } as FixtureSettings,
    requests: [] as NamingPreviewRequest[],
    release: null as (() => void) | null,
    hold: false,
  }
  Object.assign(window, { namingFixture: fixture })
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
        switch (type) {
          case 'get_settings':
            return structuredClone(fixture.settings)
          case 'save_settings':
            fixture.settings = structuredClone(args.settings)
            return null
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'server_media_counts': {
            const counts = { movies: 0, shows: 0, episodes: null, music: 0 }
            return { totals: counts, monthly: counts, week: [] }
          }
          case 'system_activity':
            return { cpu_percent: 0, received_per_second: 0, sent_per_second: 0 }
          case 'preview_naming':
            fixture.requests.push(structuredClone(args.request))
            if (fixture.hold)
              await new Promise<void>((resolve) => {
                fixture.release = resolve
              })
            if (args.request.rules.movie.startsWith('..'))
              throw { code: 'naming_path', message: 'English provider error', retryable: false }
            return `${args.request.media.title}/${args.request.filename}`
          default:
            return []
        }
      },
    },
  })

  return fixture
}
