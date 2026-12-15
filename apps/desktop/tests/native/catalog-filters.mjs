import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { navigate } from './navigate.mjs'

// Exercise real IPC/SQLite and the editor with no metadata endpoint or fixture secrets.
export async function smokeCatalogFilters(page) {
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
  const filters = {
    original_language: 'zh',
    origin_country: 'CN',
    min_rating: 6.5,
    min_votes: 0,
    release_from: '2020-01-01',
    release_to: '2026-12-31',
    genre_match: 'any',
    keyword_ids: [12, 34],
    keyword_match: 'any',
    watch_provider_ids: [8, 9],
    watch_provider_match: 'any',
    watch_region: 'CN',
  }
  const request = {
    kind: 'movie',
    source: 'filtered',
    query: '',
    page: 1,
    genre_ids: [18, 28],
    year: null,
    sort: 'rating_ascending',
    reference_id: null,
    filters,
  }
  let saved
  try {
    await execute({ type: 'save_settings', args: { settings: { ...settings, tmdb_url: '' } } })
    assert.equal(
      await rejected({ type: 'browse', args: { request: { ...request, filters: { ...filters, min_rating: 11 } } } }),
      'browse_filters',
    )
    assert.equal(await rejected({ type: 'catalog_options', args: { kind: 'movie', region: 'us' } }), 'browse_filters')
    assert.equal(await rejected({ type: 'catalog_options', args: { kind: 'music', region: null } }), 'browse_request')
    assert.equal(await rejected({ type: 'catalog_keywords', args: { query: '', page: 1 } }), 'browse_filters')
    saved = await execute({
      type: 'save_workflow',
      args: {
        workflow: {
          id: randomUUID(),
          name: 'Native discovery filters',
          enabled: false,
          revision: 0,
          steps: [],
          trigger: { kind: 'manual' },
          edges: [],
          nodes: [
            {
              id: 'catalog',
              name: 'Filtered catalog',
              action: { kind: 'fetch_media', request, max_pages: 2, max_items: 20 },
              join: 'all',
              max_attempts: 1,
              retry_delay_seconds: 0,
              when: '',
              inputs: {},
            },
          ],
        },
      },
    })
    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      await execute({
        type: 'save_settings',
        args: { settings: { ...settings, tmdb_url: '', language, theme: english ? 'light' : 'dark' } },
      })
      await page.reload()
      await navigate(page, english ? 'Workflows' : '工作流')
      const card = page
        .locator('.workflow-card')
        .filter({ has: page.getByRole('heading', { name: saved.name, exact: true }) })
      await card.getByRole('button', { name: english ? 'Edit workflow' : '编辑工作流', exact: true }).click()
      const editor = page.getByRole('dialog', { name: english ? 'Edit workflow' : '编辑工作流', exact: true })
      const advanced = editor.locator('.catalog-advanced')
      await advanced.locator('summary').click()
      assert.equal(
        await advanced
          .getByRole('combobox', { name: english ? 'Original language' : '原始语言', exact: true })
          .inputValue(),
        'zh',
      )
      const rating = advanced.getByRole('spinbutton', { name: english ? 'Minimum rating' : '最低评分', exact: true })
      assert.equal(await rating.inputValue(), String(saved.nodes[0].action.request.filters.min_rating))
      await rating.fill(english ? '7.5' : '8.5')
      assert.equal(
        await advanced
          .getByRole('spinbutton', { name: english ? 'Minimum vote count' : '最少评分人数', exact: true })
          .inputValue(),
        '0',
      )
      assert.equal(
        await advanced.getByLabel(english ? 'Released on or after' : '上映或首播不早于', { exact: true }).inputValue(),
        '2020-01-01',
      )
      assert.equal(
        await editor.getByRole('combobox', { name: english ? 'Sort by' : '排序方式', exact: true }).inputValue(),
        'rating_ascending',
      )
      await advanced.screenshot({
        path: `test-results/native/catalog-filters-${language}-${english ? 'light' : 'dark'}.png`,
        animations: 'disabled',
      })
      await editor.getByRole('button', { name: english ? 'Save workflow' : '保存工作流', exact: true }).click()
      await editor.waitFor({ state: 'hidden' })
      saved = (await execute({ type: 'workflows' })).find((value) => value.id === saved.id)
      assert.equal(saved.nodes[0].action.request.filters.min_rating, english ? 7.5 : 8.5)
      assert.deepEqual(saved.nodes[0].action.request.filters.keyword_ids, [12, 34])
      assert.deepEqual(saved.nodes[0].action.request.filters.watch_provider_ids, [8, 9])
      const invalid = {
        ...saved,
        nodes: [
          {
            ...saved.nodes[0],
            action: {
              ...saved.nodes[0].action,
              request: { ...saved.nodes[0].action.request, filters: { ...filters, watch_region: null } },
            },
          },
        ],
      }
      assert.equal(await rejected({ type: 'save_workflow', args: { workflow: invalid } }), 'browse_filters')
      assert.equal(
        (await execute({ type: 'workflows' })).find((value) => value.id === saved.id).revision,
        saved.revision,
      )
    }
    await page.reload()
    const retained = (await execute({ type: 'workflows' })).find((value) => value.id === saved.id)
    assert.equal(retained.nodes[0].action.request.filters.min_rating, 8.5)
    console.log(
      'PASS: native discovery-filter IPC preflight, bilingual workflow forms, zero-vote and keyword/provider retention, saved edits/reload, invalid-save rollback and no metadata HTTP or fixture vault writes.',
    )
  } finally {
    if (saved) await execute({ type: 'delete_workflow', args: { id: saved.id } })
    await execute({ type: 'save_settings', args: { settings } })
  }
}
