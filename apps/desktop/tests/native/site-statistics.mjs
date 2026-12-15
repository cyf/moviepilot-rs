import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { updateFixture } from './fixture.mjs'
import { navigate } from './navigate.mjs'

// Successful authenticated contracts use Rust MemoryVault. Native fixtures only
// stage account snapshots; the temporary profile shares the real OS vault.
export async function smokeSiteStatistics(page, root, waitForNative) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const reject = (command) =>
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
  const site = sites.find((site) => site.config.enabled && !site.credential_saved && site.config.kind === 'nexus_php')
  assert(site, 'A native site without fixture credentials is required')
  const [original] = await execute({ type: 'site_statistics', args: { site_id: site.config.id } })
  assert.equal(original.latest, null)
  assert.equal(original.last_attempt_at, null)
  const originalPolicy = await execute({ type: 'site_statistics_policy' })
  const connection = createHash('sha256')
    .update(JSON.stringify([site.config.kind, new URL(site.config.url).href.replace(/\/+$/, '')]))
    .digest('hex')
  const accountKey = createHash('sha256').update(`${connection}\0native-account`).digest('hex')
  const today = new Date().toISOString().slice(0, 10)
  const yesterday = new Date(Date.now() - 86400000).toISOString().slice(0, 10)
  const account = {
    user_id: 'native-account',
    username: 'Native 影迷',
    level: 'Power User',
    joined_at: '2024-01-01',
    uploaded: 8 * 1024 ** 3,
    downloaded: 2 * 1024 ** 3,
    ratio: null,
    ratio_infinite: false,
    bonus: 0,
    seeding: 470,
    leeching: null,
    seeding_bytes: 5 * 1024 ** 4,
    distribution: [
      { seeders: 1, bytes: 1024 ** 3 },
      { seeders: 20, bytes: 2 * 1024 ** 3 },
    ],
    seeding_complete: false,
    seeding_summary: true,
    seeding_error: 'site_statistics_incomplete',
    unread_messages: 2,
    messages: [
      {
        source_id: 'nexus:native-fixture',
        title: 'Native 欢迎',
        date: '2026-10-24',
        body: 'Hello 影迷 🎬\n<script>literal text</script>',
      },
    ],
    messages_complete: false,
    messages_error: 'site_messages_response',
    messages_ack_error: null,
  }
  const latest = {
    site_id: site.config.id,
    account_key: accountKey,
    observed_at: `${today}T10:00:00Z`,
    day: today,
    account,
  }
  const previous = {
    ...latest,
    observed_at: `${yesterday}T10:00:00Z`,
    day: yesterday,
    account: { ...account, uploaded: 7 * 1024 ** 3, distribution: [], messages: [] },
  }
  const daily = { ...latest, account: { ...account, distribution: [], messages: [] } }
  const history = [previous, daily].map((snapshot) => [
    'site_account_history',
    `${site.config.id}:${accountKey}:${snapshot.day}`,
    snapshot,
  ])
  try {
    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      await updateFixture(page, root, [
        ...history,
        [
          'site_statistics',
          site.config.id,
          {
            connection,
            revision: site.revision,
            latest,
            last_attempt_at: null,
            last_error: null,
            running_job: null,
          },
        ],
      ])
      await execute({
        type: 'save_settings',
        args: { settings: { ...settings, language, theme: english ? 'light' : 'dark' } },
      })
      await page.reload()
      await navigate(page, english ? 'Sites' : '站点')
      const panel = page.getByRole('region', { name: english ? 'Account statistics' : '账号数据', exact: true })
      await panel
        .getByRole('button', { name: english ? 'Account refresh schedule' : '账号刷新计划', exact: true })
        .click()
      assert.equal(
        await panel
          .getByRole('checkbox', { name: english ? 'Refresh accounts automatically' : '自动刷新账号', exact: true })
          .isChecked(),
        false,
      )
      await panel.getByRole('checkbox', { name: site.config.name, exact: true }).check()
      await panel
        .getByRole('spinbutton', { name: english ? 'Refresh interval (minutes)' : '刷新间隔（分钟）', exact: true })
        .fill('60')
      await panel.getByRole('button', { name: english ? 'Save refresh schedule' : '保存刷新计划', exact: true }).click()
      await panel
        .getByRole('status')
        .filter({ hasText: english ? 'Account refresh schedule saved.' : '账号刷新计划已保存。' })
        .waitFor()
      const policy = await execute({ type: 'site_statistics_policy' })
      assert(policy.site_ids.includes(site.config.id))
      assert.equal(policy.interval_minutes, 60)
      assert(!policy.enabled)
      assert.equal(
        await reject({
          type: 'save_site_statistics_policy',
          args: { policy: { ...policy, revision: 'stale-review' } },
        }),
        'site_statistics_changed',
      )
      assert.equal(
        await reject({ type: 'save_site_statistics_policy', args: { policy: { ...policy, interval_minutes: 1 } } }),
        'site_statistics_configuration',
      )
      const card = page
        .locator('.site-card')
        .filter({ has: page.getByRole('heading', { name: site.config.name, exact: true }) })
      await card
        .getByRole('button', { name: english ? `Edit ${site.config.name}` : `编辑 ${site.config.name}`, exact: true })
        .click()
      const editor = page.getByRole('dialog', { name: english ? 'Edit site' : '编辑站点', exact: true })
      const template = editor.getByRole('combobox', {
        name: english ? 'Account page template' : '账号页面模板',
        exact: true,
      })
      await template.selectOption(english ? 'pterclub' : 'keepfrds')
      await editor
        .getByRole('checkbox', {
          name: english ? 'Collect unread messages during account refresh' : '刷新账号时收集未读消息',
          exact: true,
        })
        .check()
      await editor
        .getByRole('checkbox', { name: english ? 'Warn about a low share ratio' : '分享率较低时提醒', exact: true })
        .uncheck()
      await editor.getByRole('button', { name: english ? 'Save changes' : '保存设置', exact: true }).click()
      await waitForNative(() => editor.isHidden(), 'Native account-template editor did not save')
      const edited = (await execute({ type: 'sites' })).find((value) => value.config.id === site.config.id)
      assert.equal(edited.config.account_template, english ? 'pterclub' : 'keepfrds')
      assert.equal(edited.credential_saved, false)
      assert.equal(edited.config.collect_messages, true)
      assert.equal(edited.config.warn_low_ratio, false)
      await card.getByRole('button', { name: english ? 'Account statistics' : '账号数据', exact: true }).click()
      const dialog = page.getByRole('dialog', {
        name: english ? `${site.config.name} account` : `${site.config.name} 账号`,
        exact: true,
      })
      await dialog.getByText('Native 影迷', { exact: true }).waitFor()
      const metric = (label) =>
        dialog
          .locator('.statistics-grid>div')
          .filter({ has: page.getByText(label, { exact: true }) })
          .locator('dd')
      assert.equal(await metric(english ? 'Ratio' : '分享率').textContent(), english ? 'Unknown' : '未知')
      assert.equal(await metric(english ? 'Bonus points' : '魔力值').textContent(), '0')
      assert.equal(await metric(english ? 'Seeding torrents' : '做种数量').textContent(), '470')
      assert.equal(await metric(english ? 'Seeding size' : '做种体积').textContent(), '5 TiB')
      await dialog
        .getByText(
          english
            ? 'Seeding totals include values reported by the site. The distribution may contain fewer torrents.'
            : '做种总量包含站点明确提供的汇总值，分布图可能仅包含部分种子。',
          { exact: true },
        )
        .waitFor()
      await dialog.getByText(`${english ? 'Change since yesterday' : '较昨日变化'}: +1 GiB`, { exact: true }).waitFor()
      await dialog.getByText(english ? 'Unread messages: 2' : '未读消息：2', { exact: true }).waitFor()
      const message = dialog.locator('.site-messages details').filter({ hasText: 'Native 欢迎' })
      await message.locator('summary').click()
      assert.equal(await message.locator('p').textContent(), 'Hello 影迷 🎬\n<script>literal text</script>')
      assert.equal(await message.locator('a,img,script').count(), 0)
      await dialog
        .getByRole('alert')
        .filter({
          hasText: english
            ? 'The tracker mailbox or message was not recognized. Account statistics were kept.'
            : '无法识别站点收件箱或消息，账号数据已保留。',
        })
        .waitFor()
      await dialog.locator('.site-messages').screenshot({
        path: `test-results/native/site-messages-${language}-${english ? 'light' : 'dark'}.png`,
        animations: 'disabled',
      })
      await dialog.getByRole('button', { name: english ? 'Refresh account' : '刷新账号', exact: true }).click()
      await dialog
        .getByRole('alert')
        .filter({
          hasText: english ? 'Configure the service credentials in Settings.' : '请在设置中配置此服务的凭据。',
        })
        .waitFor()
      const cached = (await execute({ type: 'site_statistics', args: { site_id: site.config.id } }))[0]
      assert.equal(cached.last_error, 'credentials')
      assert.deepEqual(cached.latest, latest)
      assert.equal(cached.history.length, 2)
      assert.equal(cached.running_job, null)
      await dialog.screenshot({
        path: `test-results/native/nexus-account-summary-${language}-${english ? 'light' : 'dark'}.png`,
        animations: 'disabled',
      })
      await dialog.getByRole('button', { name: english ? 'Close' : '关闭', exact: true }).click()
      await page.reload()
      await navigate(page, english ? 'Sites' : '站点')
      await card.getByRole('button', { name: english ? 'Account statistics' : '账号数据', exact: true }).click()
      assert.equal(
        (await execute({ type: 'sites' })).find((value) => value.config.id === site.config.id).config.account_template,
        english ? 'pterclub' : 'keepfrds',
      )
      assert.equal(
        (await execute({ type: 'sites' })).find((value) => value.config.id === site.config.id).config.collect_messages,
        true,
      )
      await dialog.getByText('Native 影迷', { exact: true }).waitFor()
      await waitForNative(
        async () =>
          (await execute({ type: 'site_statistics', args: { site_id: site.config.id } }))[0].running_job === null,
        'Native statistics job did not finish',
      )
      await dialog.getByRole('button', { name: english ? 'Close' : '关闭', exact: true }).click()
    }
    assert.equal(
      (await execute({ type: 'sites' })).find((value) => value.config.id === site.config.id).credential_saved,
      false,
    )
    console.log(
      'PASS: native bilingual account templates/messages/summaries/charts/history, plaintext message expansion and partial errors, saved alert/collection controls, reported totals, unknown versus zero, schedule/revision/interval IPC, missing-credential refresh retaining cached data and persistence; no fixture secrets written to the shared OS vault.',
    )
  } finally {
    if (!page.isClosed()) {
      await updateFixture(
        page,
        root,
        [],
        [],
        [['site_statistics', site.config.id], ...history.map(([collection, id]) => [collection, id])],
      )
      const { revision } = await execute({ type: 'site_statistics_policy' })
      await execute({ type: 'save_site_statistics_policy', args: { policy: { ...originalPolicy, revision } } })
      await execute({ type: 'save_site', args: { config: site.config, credential: null } })
      await execute({ type: 'save_settings', args: { settings } })
    }
  }
}
