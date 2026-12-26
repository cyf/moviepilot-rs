import { expect, test } from '@playwright/test'
import type { CookieCloudPreview } from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import type { CommandPayload, FixtureCommand, FixtureJob, FixtureSettings } from './fixtures'
import { fixturePassword } from './fixtures'
import { navigate } from './navigate'

for (const language of ['en', 'zh-Hans'] as const) {
  test(`CookieCloud keeps credential drafts private and reviews selected updates in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.type() === 'warning' && message.text().includes('[intlify]')) errors.push(message.text())
    })
    await page.addInitScript(initializeCookiecloudFixture, { language })
    await page.goto('/')
    const openSites = () => navigate(page, c.sites)
    await openSites()
    const panel = page.getByRole('region', { name: c.cookiecloud, exact: true })
    const automatic = panel.getByRole('checkbox', { name: c.cookiecloudAutomatic, exact: true })
    const save = panel.getByRole('button', { name: c.cookiecloudSave, exact: true })
    const start = panel.getByRole('button', { name: c.cookiecloudPreview, exact: true })
    const key = panel.getByLabel(c.cookiecloudKey, { exact: true }),
      password = panel.getByLabel(c.cookiecloudPassword, { exact: true })
    const passwordValue = fixturePassword()
    await expect(automatic).not.toBeChecked()
    await expect(save).toBeDisabled()
    await expect(start).toBeDisabled()
    await expect(panel.getByRole('group', { name: c.cookiecloudSites, exact: true }).getByRole('checkbox')).toHaveCount(
      3,
    )
    await panel.getByRole('textbox', { name: c.cookiecloudUrl, exact: true }).fill('https://cloud.example.com/prefix')
    await key.fill('fixture-key')
    await expect(save).toBeDisabled()
    await password.fill(passwordValue)
    await panel.getByRole('checkbox', { name: 'Tracker A', exact: true }).check()
    await panel.getByRole('checkbox', { name: 'Tracker B', exact: true }).check()
    await panel
      .getByRole('textbox', { name: c.cookiecloudExcluded, exact: true })
      .fill('excluded.example.com\nother.example.com')
    await automatic.check()
    await save.click()
    await expect(panel.getByRole('status').filter({ hasText: c.cookiecloudSaved })).toBeVisible()
    await expect(key).toHaveValue('')
    await expect(password).toHaveValue('')
    const write = await page.evaluate(() => window.cookiecloudFixture.calls.find((r) => r.type === 'save_cookiecloud'))
    expect(write.args.credentials).toEqual({ key: 'fixture-key', password: passwordValue })
    expect(write.args.config.site_ids).toEqual(['site-0', 'site-1'])
    expect(write.args.config.enabled).toBe(true)
    expect(write.args.config.excluded_domains).toEqual(['excluded.example.com', 'other.example.com'])
    expect(await page.evaluate(() => sessionStorage.getItem('cloud.state'))).not.toContain(passwordValue)
    expect(await page.locator('body').textContent()).not.toContain(passwordValue)
    await page.reload()
    await openSites()
    await expect(key).toHaveValue('')
    await expect(key).toHaveAttribute('placeholder', '••••••••')
    await expect(automatic).toBeChecked()
    await expect(start).toBeEnabled()
    await panel.getByRole('spinbutton', { name: c.cookiecloudInterval, exact: true }).fill('30')
    await expect(start).toBeDisabled()
    await expect(panel.getByText(c.cookiecloudSaveFirst, { exact: true })).toBeVisible()
    await panel.getByRole('button', { name: c.cookiecloudReload, exact: true }).click()
    await expect(panel.getByRole('spinbutton', { name: c.cookiecloudInterval, exact: true })).toHaveValue('20')
    await start.click()
    const dialog = page.getByRole('dialog', { name: c.cookiecloudReview, exact: true })
    await expect(dialog).toBeVisible()
    await expect(dialog.getByText(c.cookiecloudEntry_disabled, { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.cookiecloudEntry_unsupported, { exact: true })).toBeVisible()
    const chooseA = dialog.getByRole('checkbox', {
      name: c.cookiecloudSelect.replace('{name}', 'Tracker A'),
      exact: true,
    })
    const chooseB = dialog.getByRole('checkbox', {
      name: c.cookiecloudSelect.replace('{name}', 'Tracker B'),
      exact: true,
    })
    await chooseB.uncheck()
    await chooseA.uncheck()
    await expect(dialog.getByRole('button', { name: c.cookiecloudApply, exact: true })).toBeDisabled()
    await chooseA.check()
    await page.evaluate(() => (window.cookiecloudFixture.failApply = true))
    await dialog.getByRole('button', { name: c.cookiecloudApply, exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveText(c.errorCookiecloudChanged)
    await dialog.screenshot({ path: `test-results/ui/cookiecloud-review-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: c.cookiecloudDiscard, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    await expect
      .poll(() =>
        page.evaluate(
          () => window.cookiecloudFixture.calls.filter((r) => r.type === 'discard_cookiecloud_preview').length,
        ),
      )
      .toBe(1)
    await start.click()
    await expect(dialog).toBeVisible()
    await chooseB.uncheck()
    await dialog.getByRole('button', { name: c.cookiecloudApply, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    await expect(
      panel.getByRole('status').filter({ hasText: c.cookiecloudUpdated.replace('{count}', '1') }),
    ).toBeVisible()
    await expect(
      panel.getByRole('status').filter({
        hasText: c.cookiecloudRssCandidates.replace('{names}', 'Tracker A'),
      }),
    ).toBeVisible()
    expect(
      await page.evaluate(
        () =>
          window.cookiecloudFixture.calls.filter((r) => r.type === 'apply_cookiecloud_preview').at(-1).args.site_ids,
      ),
    ).toEqual(['site-0'])
    await page.evaluate(() => (window.cookiecloudFixture.mode = 'unchanged'))
    await start.click()
    await expect(dialog.getByText(c.cookiecloudNoUpdates, { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: c.cookiecloudDiscard, exact: true }).click()
    await expect(dialog).not.toBeVisible()
    await page.evaluate(() => (window.cookiecloudFixture.mode = 'running'))
    await start.click()
    await expect(panel.getByText(c.cookiecloudRunning, { exact: true })).toBeVisible()
    await panel.getByRole('button', { name: c.cancelJob, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.cookiecloudCancelled)
    await panel.screenshot({ path: `test-results/ui/cookiecloud-${language}.png`, animations: 'disabled' })
    await panel.getByRole('checkbox', { name: c.cookiecloudClear, exact: true }).check()
    await automatic.uncheck()
    await save.click()
    await expect(panel.getByRole('status').filter({ hasText: c.cookiecloudSaved })).toBeVisible()
    expect(
      await page.evaluate(
        () => window.cookiecloudFixture.calls.filter((r) => r.type === 'save_cookiecloud').at(-1).args.credentials,
      ),
    ).toEqual({ key: '', password: '' })
    await expect(start).toBeDisabled()
    expect(errors).toEqual([])
  })
}

declare global {
  interface Window {
    cookiecloudFixture: ReturnType<typeof initializeCookiecloudFixture>
  }
}

function initializeCookiecloudFixture({ language }: { language: 'en' | 'zh-Hans' }) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(v: T): T => JSON.parse(JSON.stringify(v))
  const config = {
    revision: 'initial',
    url: '',
    enabled: false,
    interval_minutes: 20,
    timeout_seconds: 20,
    site_ids: [],
    excluded_domains: [],
  }
  const saved = {
    config,
    credentials_saved: false,
    last_attempt_at: null,
    last_success_at: null,
    last_error: null,
    last_result: null,
  }
  const fixture = {
    calls: [] as FixtureCommand[],
    state: JSON.parse(sessionStorage.getItem('cloud.state') ?? JSON.stringify(saved)),
    mode: 'ready',
    job: null as FixtureJob | null,
    preview: null as CookieCloudPreview | null,
    failApply: false,
  }
  Object.assign(window, { cookiecloudFixture: fixture })
  const persist = () => sessionStorage.setItem('cloud.state', JSON.stringify(fixture.state))
  const settings: FixtureSettings = {
    tmdb_url: 'https://api.themoviedb.org/3',
    prowlarr_url: '',
    qbittorrent_url: '',
    qbittorrent_username: '',
    library_path: 'C:/Media',
    path_mappings: [],
    language,
    theme: language === 'en' ? 'light' : 'dark',
    media_server_url: '',
    media_server_kind: 'jellyfin',
  }
  const sites = ['Tracker A', 'Tracker B', 'Paused tracker', 'API tracker'].map((name, index) => ({
    config: {
      id: `site-${index}`,
      name,
      url: `https://tracker${index}.example.com`,
      kind: index === 3 ? 'mtorrent' : 'nexus_php',
      enabled: index !== 2,
      priority: 0,
      user_agent: '',
      timeout_seconds: 15,
      max_pages: 1,
      imdb_search_area: null,
    },
    revision: `site-revision-${index}`,
    credential_saved: true,
    last_checked: null,
    last_error: null,
    last_results: null,
    truncated: false,
  }))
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
        const request = copy(payload.command)
        fixture.calls.push(request)
        switch (request.type) {
          case 'get_settings':
            return copy(settings)
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'sites':
            return copy(sites)
          case 'cookiecloud':
            return copy(fixture.state)
          case 'save_cookiecloud': {
            fixture.state.config = { ...copy(request.args.config), revision: crypto.randomUUID() }
            if (request.args.credentials) fixture.state.credentials_saved = !!request.args.credentials.key
            persist()
            return copy(fixture.state)
          }
          case 'start_cookiecloud_preview': {
            fixture.job = {
              id: crypto.randomUUID(),
              kind: 'cookiecloud',
              title: 'CookieCloud',
              state: 'running',
              detail: '',
              localized_detail: null,
              updated_at: '2026-10-24T00:00:00Z',
            }
            fixture.preview = {
              id: fixture.job.id,
              revision: fixture.state.config.revision,
              created_at: '2026-10-24T00:00:00Z',
              expires_at: '2026-10-24T00:05:00Z',
              entries: sites.map((site, index) => ({
                site_id: site.config.id,
                name: site.config.name,
                host: `tracker${index}.example.com`,
                state:
                  index === 3
                    ? 'unsupported'
                    : index === 2
                      ? 'disabled'
                      : fixture.mode === 'unchanged'
                        ? 'unchanged'
                        : 'ready',
                cookie_count: index < 2 ? 2 : 0,
              })),
            }
            return copy(fixture.job)
          }
          case 'cookiecloud_review': {
            if (fixture.mode !== 'running' && fixture.job.state === 'running') fixture.job.state = 'completed'
            return {
              job: copy(fixture.job),
              preview: fixture.job.state === 'completed' ? copy(fixture.preview) : null,
            }
          }
          case 'cancel_job':
            fixture.job.state = 'cancelled'
            fixture.job.localized_detail = { kind: 'error', code: 'cancelled' }
            return null
          case 'apply_cookiecloud_preview': {
            if (fixture.failApply) {
              fixture.failApply = false
              throw { code: 'cookiecloud_changed', message: 'Private server diagnostics' }
            }
            const result = {
              id: request.args.preview_id,
              automatic: false,
              completed_at: '2026-10-24T00:01:00Z',
              entries: copy(fixture.preview.entries),
              updated_site_ids: copy(request.args.site_ids),
              rss_candidate_site_ids: copy(request.args.site_ids).filter((id: string) => id !== 'site-3'),
            }
            fixture.state.last_result = result
            fixture.state.last_attempt_at = result.completed_at
            fixture.state.last_success_at = result.completed_at
            persist()
            return copy(result)
          }
          case 'discard_cookiecloud_preview':
            fixture.preview = null
            return null
          default:
            return []
        }
      },
    },
  })

  return fixture
}
