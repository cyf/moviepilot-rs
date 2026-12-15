import assert from 'node:assert/strict'
import { navigate } from './navigate.mjs'

// Real IPC validation and setup controls; never write secrets to the shared OS vault.
export async function smokePeople(page) {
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
  const subscriptionRevisions = async () =>
    Object.fromEntries((await execute({ type: 'subscriptions' })).map((value) => [value.id, value.revision]))
  const subscriptions = await subscriptionRevisions()
  try {
    await execute({ type: 'save_settings', args: { settings: { ...settings, tmdb_url: '' } } })
    for (const args of [
      { query: 'Person', page: 0 },
      { query: 'Person', page: 501 },
      { query: '人'.repeat(201), page: 1 },
      { query: 'Person\n', page: 1 },
    ]) {
      assert.equal(await rejected({ type: 'search_people', args }), 'browse_request')
    }
    assert.equal(await rejected({ type: 'person_details', args: { id: 0 } }), 'browse_request')
    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      await execute({
        type: 'save_settings',
        args: { settings: { ...settings, tmdb_url: '', language, theme: english ? 'light' : 'dark' } },
      })
      await page.reload()
      await navigate(page, english ? 'Discover' : '发现')
      await page.getByRole('button', { name: english ? 'People' : '人物', exact: true }).click()
      const region = page.getByRole('region', { name: english ? 'Find people' : '查找人物', exact: true })
      await region
        .getByRole('textbox', { name: english ? 'Person name' : '人物姓名', exact: true })
        .fill('演员 & Person')
      assert(
        await region.getByRole('button', { name: english ? 'Search people' : '搜索人物', exact: true }).isDisabled(),
      )
      assert.equal(await region.getByRole('textbox').getAttribute('maxlength'), '200')
      await page.screenshot({
        path: `test-results/native/people-${language}-${english ? 'light' : 'dark'}.png`,
        animations: 'disabled',
      })
      await region.getByRole('button', { name: english ? 'Open settings' : '打开设置', exact: true }).click()
      await page
        .getByRole('heading', { name: english ? 'Services & connections' : '服务与连接', exact: true })
        .waitFor()
    }
    assert.deepEqual(await subscriptionRevisions(), subscriptions)
    console.log(
      'PASS: native person-search and ID preflight, English/light and Simplified Chinese/dark People controls, missing-endpoint setup navigation and unchanged subscriptions without metadata HTTP or shared-vault fixture writes.',
    )
  } finally {
    await execute({ type: 'save_settings', args: { settings } })
  }
}
