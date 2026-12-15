import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { updateFixture } from './fixture.mjs'
import { navigate } from './navigate.mjs'

// Native profiles share the real OS vault. Never stage fixture feed URLs or cookies.
export async function smokeSiteRss(page, root) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const rejected = (command) =>
    page.evaluate(async (command) => {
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
  const settings = await execute({ type: 'get_settings' })
  const sites = await execute({ type: 'sites' })
  const nexus = sites.find((site) => site.config.kind === 'nexus_php' && site.config.enabled && !site.credential_saved)
  const paused = sites.find((site) => !site.config.enabled)
  assert(nexus, 'An enabled, credential-free native NexusPHP fixture is required')
  assert(paused, 'A paused native site fixture is required')
  const originalFeeds = await execute({ type: 'rss_feeds' })
  const feed = {
    id: randomUUID(),
    revision: randomUUID(),
    name: 'Native private RSS',
    enabled: false,
    interval_minutes: 30,
    last_run: null,
    last_error: null,
    auth_saved: false,
  }
  await updateFixture(page, root, [['rss_feeds', feed.id, feed]])
  try {
    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      await execute({
        type: 'save_settings',
        args: { settings: { ...settings, language, theme: english ? 'light' : 'dark' } },
      })
      await page.reload()
      await navigate(page, english ? 'Sites' : '站点')
      const card = page
        .locator('.site-card')
        .filter({ has: page.getByRole('heading', { name: nexus.config.name, exact: true }) })
      assert(
        await card
          .getByRole('button', { name: english ? 'Generate RSS feed' : '生成 RSS 订阅源', exact: true })
          .isDisabled(),
      )
      assert(
        await card.evaluate((element) => {
          const bounds = element.getBoundingClientRect()
          return [...element.querySelectorAll('.card-actions>button')].every((button) => {
            const rect = button.getBoundingClientRect()
            return rect.left >= bounds.left && rect.right <= bounds.right && rect.bottom <= bounds.bottom
          })
        }),
        'Site actions must stay inside their card in either locale',
      )
      assert.equal(await rejected({ type: 'start_site_rss', args: { site_id: nexus.config.id } }), 'credentials')
      assert.equal(await rejected({ type: 'start_site_rss', args: { site_id: paused.config.id } }), 'site_rss_changed')
      assert.equal(
        await rejected({
          type: 'save_site_rss',
          args: { preview_id: randomUUID(), options: { name: 'Expired review', interval_minutes: 15, enabled: false } },
        }),
        'site_rss_expired',
      )
      await card.screenshot({
        path: `test-results/native/site-rss-${language}-${english ? 'light' : 'dark'}.png`,
        animations: 'disabled',
      })
      await navigate(page, english ? 'Subscriptions' : '订阅')
      await page.getByRole('tab', { name: english ? 'RSS feeds' : 'RSS 订阅源', exact: true }).click()
      const feedCard = page
        .getByRole('article')
        .filter({ has: page.getByRole('heading', { name: feed.name, exact: true }) })
      await feedCard.getByRole('button', { name: english ? 'Settings' : '设置', exact: true }).click()
      const editor = page.getByRole('tabpanel')
      assert.equal(
        await editor.getByLabel(english ? 'RSS / Torznab URL' : 'RSS / Torznab 地址', { exact: true }).inputValue(),
        '',
      )
      // A blank replacement only reads this random fixture's missing credential.
      await editor.getByRole('button', { name: english ? 'Save changes' : '保存设置', exact: true }).click()
      await page
        .getByRole('alert')
        .filter({ hasText: english ? 'Configure the service credentials in Settings.' : '配置此服务的凭据' })
        .waitFor()
      assert.equal(
        await rejected({ type: 'save_rss_feed', args: { feed: { ...feed, revision: randomUUID() }, url: null } }),
        'rss_changed',
      )
      assert.equal(
        await rejected({ type: 'save_rss_feed', args: { feed, url: 'file:///private/feed.xml' } }),
        'rss_url',
      )
      assert.equal(
        await rejected({ type: 'save_rss_feed', args: { feed: { ...feed, interval_minutes: 1 }, url: null } }),
        'rss_configuration',
      )
      const unchanged = (await execute({ type: 'rss_feeds' })).find((value) => value.id === feed.id)
      assert.deepEqual(unchanged, feed)
      await editor.screenshot({
        path: `test-results/native/rss-editor-${language}-${english ? 'light' : 'dark'}.png`,
        animations: 'disabled',
      })
    }
    console.log(
      'PASS: native site RSS disabled controls and missing-cookie/paused/expired preflight, bilingual private feed editor, missing credential/URL/revision/interval rejection and unchanged feed metadata.',
    )
  } finally {
    await updateFixture(
      page,
      root,
      [],
      [],
      [['rss_feeds', feed.id]],
      [
        ['rss_credentials', ''],
        ['site_rss', ''],
      ],
    )
    await execute({ type: 'save_settings', args: { settings } })
    assert.deepEqual(await execute({ type: 'rss_feeds' }), originalFeeds)
  }
}
