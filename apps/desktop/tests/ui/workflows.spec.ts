import { expect, type Page, test } from '@playwright/test'
import type { Workflow, WorkflowDecision, WorkflowNode, WorkflowNodeRun, WorkflowRun } from '@/shared/api/generated'
import { en, zhHans } from '@/shared/i18n'
import type { CommandPayload } from './fixtures'
import { navigate, resolvedToken } from './navigate'

async function fixture(page: Page, existing = false) {
  await page.addInitScript(initializeWorkflowFixture, existing)
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`movie collection workflows retain the collection ID in ${language}`, async ({ page }) => {
    const messages = language === 'en' ? en : zhHans
    const theme = language === 'en' ? 'light' : 'dark'
    await fixture(page)
    await page.addInitScript(({ language, theme }) => Object.assign(window.workflowFixture, { language, theme }), {
      language,
      theme,
    })
    await page.goto('/')
    await navigate(page, messages.workflows)
    await page.getByRole('button', { name: messages.newWorkflow, exact: true }).click()
    const editor = page.getByRole('dialog')
    await editor.getByRole('textbox', { name: messages.workflowName, exact: true }).fill('Movie series')
    await editor.getByRole('button', { name: messages.workflowAddAction, exact: true }).click()
    const action = editor.locator('.workflow-action-editor').first()
    await action.getByRole('combobox', { name: messages.workflowAction, exact: true }).selectOption('fetch_media')
    await action.getByRole('combobox', { name: messages.workflowMediaType, exact: true }).selectOption('movie')
    const category = action.getByRole('combobox', { name: messages.browseCategory, exact: true })
    await category.selectOption('collection')
    await expect(category.locator('option:checked')).toHaveText(messages.collections)
    const reference = action.getByRole('spinbutton', { name: messages.workflowReferenceId, exact: true })
    await reference.fill('7')
    await action.screenshot({
      path: `test-results/ui/workflow-collection-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: messages.workflowSave, exact: true }).click()
    const saved = await page.evaluate(() => window.workflowFixture.submissions.at(-1))
    expect(saved?.nodes[0]?.action).toMatchObject({
      kind: 'fetch_media',
      request: { kind: 'movie', source: 'collection', reference_id: 7 },
    })
    await page.getByRole('button', { name: messages.workflowEdit, exact: true }).click()
    await expect(category).toHaveValue('collection')
    await expect(reference).toHaveValue('7')
  })

  test(`workflow concurrency settings save and clear in ${language}`, async ({ page }) => {
    const messages = language === 'en' ? en : zhHans
    const theme = language === 'en' ? 'light' : 'dark'
    await fixture(page)
    await page.addInitScript(({ language, theme }) => Object.assign(window.workflowFixture, { language, theme }), {
      language,
      theme,
    })
    await page.goto('/')
    await navigate(page, messages.workflows)
    await page.getByRole('button', { name: messages.newWorkflow, exact: true }).click()
    const editor = page.getByRole('dialog')
    await editor.getByRole('textbox', { name: messages.workflowName, exact: true }).fill('Concurrent workflow')
    const limit = editor.getByRole('spinbutton', { name: messages.workflowConcurrentActions, exact: true })
    await expect(limit).toHaveAttribute('placeholder', '4')
    await limit.fill('2')
    await editor.getByRole('button', { name: messages.workflowAddAction, exact: true }).click()
    const action = editor.locator('.workflow-action-editor').first()
    await action.getByRole('combobox', { name: messages.workflowAction, exact: true }).selectOption('wait')
    const group = action.getByRole('textbox', { name: messages.workflowConcurrencyGroup })
    await group.fill('library')
    await editor.screenshot({
      path: `test-results/ui/workflow-concurrency-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: messages.workflowSave, exact: true }).click()
    const saved = await page.evaluate(() => window.workflowFixture.submissions.at(-1))
    expect(saved?.max_workers).toBe(2)
    expect(saved?.nodes[0]?.concurrency_key).toBe('library')
    await page.getByRole('button', { name: messages.workflowEdit, exact: true }).click()
    await expect(limit).toHaveValue('2')
    await expect(group).toHaveValue('library')
    await limit.clear()
    await group.clear()
    await editor.getByRole('button', { name: messages.workflowSave, exact: true }).click()
    const cleared = await page.evaluate(() => window.workflowFixture.submissions.at(-1))
    expect(cleared?.max_workers).toBeUndefined()
    expect(cleared?.nodes[0]?.concurrency_key).toBeUndefined()
  })

  test(`workflow summary saves the selected channel binding in ${language}`, async ({ page }) => {
    const messages = language === 'en' ? en : zhHans
    const theme = language === 'en' ? 'light' : 'dark'
    await fixture(page)
    await page.addInitScript(({ language, theme }) => Object.assign(window.workflowFixture, { language, theme }), {
      language,
      theme,
    })
    await page.goto('/')
    await navigate(page, messages.workflows)
    await page.getByRole('button', { name: messages.newWorkflow, exact: true }).click()
    const editor = page.getByRole('dialog')
    await editor.getByRole('textbox', { name: messages.workflowName, exact: true }).fill('Send a summary')
    await editor.getByRole('button', { name: messages.workflowAddAction, exact: true }).click()
    const action = editor.locator('.workflow-action-editor').first()
    const selector = action.getByRole('combobox', { name: messages.workflowAction, exact: true })
    await selector.selectOption('notify_workflow_result')
    await expect(selector.locator('option:checked')).toHaveText(messages.action_notify_workflow_result)
    await action.getByText(messages.workflowData, { exact: true }).click()
    await expect(action.getByText(messages.workflowInput_channel_ids, { exact: true })).toBeVisible()
    const binding = '["channel-id"]'
    await action.getByRole('textbox', { name: messages.workflowInputExpression, exact: true }).fill(binding)
    await action.screenshot({
      path: `test-results/ui/workflow-notify-result-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: messages.workflowAddAction, exact: true }).click()
    const note = editor.locator('.workflow-action-editor').last()
    const noteSelector = note.getByRole('combobox', { name: messages.workflowAction, exact: true })
    await noteSelector.selectOption('note')
    await expect(noteSelector.locator('option:checked')).toHaveText(messages.action_note)
    await note.getByText(messages.workflowData, { exact: true }).click()
    const noteBinding = '"Review complete"'
    await note.getByRole('textbox', { name: messages.workflowInputExpression, exact: true }).fill(noteBinding)
    await note.screenshot({
      path: `test-results/ui/workflow-note-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: messages.workflowSave, exact: true }).click()
    const [saved, savedNote] = await page.evaluate(() => window.workflowFixture.submissions.at(-1)?.nodes ?? [])
    expect(saved?.action).toEqual({ kind: 'notify_workflow_result', channel_ids: [] })
    expect(saved?.inputs).toEqual({ channel_ids: binding })
    expect(savedNote?.action).toEqual({ kind: 'note', text: '' })
    expect(savedNote?.inputs).toEqual({ text: noteBinding })
  })

  test(`reviewed file actions save input bindings in ${language}`, async ({ page }) => {
    const messages = language === 'en' ? en : zhHans
    const theme = language === 'en' ? 'light' : 'dark'
    await fixture(page)
    await page.addInitScript(({ language, theme }) => Object.assign(window.workflowFixture, { language, theme }), {
      language,
      theme,
    })
    await page.goto('/')
    await navigate(page, messages.workflows)
    await page.getByRole('button', { name: messages.newWorkflow, exact: true }).click()
    const editor = page.getByRole('dialog')
    await editor.getByRole('textbox', { name: messages.workflowName, exact: true }).fill('Organize local videos')
    await editor.getByRole('button', { name: messages.workflowAddAction, exact: true }).click()
    const action = editor.locator('.workflow-action-editor').first()
    const selector = action.getByRole('combobox', { name: messages.workflowAction, exact: true })
    await selector.selectOption('organize_intake')
    await expect(selector.locator('option:checked')).toHaveText(messages.action_organize_intake)
    await action.getByText(messages.workflowData, { exact: true }).click()
    await expect(action.getByText(messages.workflowInput_entries, { exact: true })).toBeVisible()
    const binding = '[{"id":"entry-id","revision":"review-revision"}]'
    await action.getByRole('textbox', { name: messages.workflowInputExpression, exact: true }).fill(binding)
    await action.screenshot({
      path: `test-results/ui/workflow-organize-intake-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: messages.workflowAddAction, exact: true }).click()
    const transfer = editor.locator('.workflow-action-editor').last()
    const transferSelector = transfer.getByRole('combobox', { name: messages.workflowAction, exact: true })
    await transferSelector.selectOption('transfer_storage')
    await expect(transferSelector.locator('option:checked')).toHaveText(messages.action_transfer_storage)
    await transfer.getByText(messages.workflowData, { exact: true }).click()
    await expect(transfer.getByText(messages.workflowInput_review, { exact: true })).toBeVisible()
    await expect(transfer.getByText(messages.workflowInput_reviews, { exact: true })).toBeVisible()
    const reviewsBinding = "outputs['preview'].reviews"
    await transfer
      .getByRole('textbox', { name: messages.workflowInputBinding.replace('{name}', 'reviews'), exact: true })
      .fill(reviewsBinding)
    await transfer.screenshot({
      path: `test-results/ui/workflow-transfer-storage-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: messages.workflowAddAction, exact: true }).click()
    const scan = editor.locator('.workflow-action-editor').last()
    const scanSelector = scan.getByRole('combobox', { name: messages.workflowAction, exact: true })
    await scanSelector.selectOption('scan_storage')
    await expect(scanSelector.locator('option:checked')).toHaveText(messages.action_scan_storage)
    await scan.getByText(messages.workflowData, { exact: true }).click()
    await expect(scan.getByText(messages.workflowStorageScanInput, { exact: true })).toBeVisible()
    const folderBinding = '{"root_id":"library","path":"Movies"}'
    await scan.getByRole('textbox', { name: messages.workflowInputExpression, exact: true }).fill(folderBinding)
    await scan.screenshot({
      path: `test-results/ui/workflow-scan-storage-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: messages.workflowAddAction, exact: true }).click()
    const recognize = editor.locator('.workflow-action-editor').last()
    await recognize
      .getByRole('combobox', { name: messages.workflowAction, exact: true })
      .selectOption('recognize_storage')
    await recognize.getByText(messages.workflowData, { exact: true }).click()
    await expect(recognize.getByText(messages.workflowStorageRecognitionInput, { exact: true })).toBeVisible()
    const filesBinding = "outputs['scan'].files"
    await recognize.getByRole('textbox', { name: messages.workflowInputExpression, exact: true }).fill(filesBinding)
    await recognize.screenshot({
      path: `test-results/ui/workflow-recognize-storage-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: messages.workflowAddAction, exact: true }).click()
    const preview = editor.locator('.workflow-action-editor').last()
    const previewSelector = preview.getByRole('combobox', { name: messages.workflowAction, exact: true })
    await previewSelector.selectOption('preview_storage_organization')
    await expect(previewSelector.locator('option:checked')).toHaveText(messages.action_preview_storage_organization)
    await preview.getByText(messages.workflowData, { exact: true }).click()
    await preview
      .getByRole('textbox', { name: messages.workflowInputBinding.replace('{name}', 'files') })
      .fill(filesBinding)
    await preview
      .getByRole('textbox', { name: messages.workflowInputBinding.replace('{name}', 'target') })
      .fill(folderBinding)
    await preview.screenshot({
      path: `test-results/ui/workflow-preview-storage-organization-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: messages.workflowAddAction, exact: true }).click()
    const webdav = editor.locator('.workflow-action-editor').last()
    await webdav.getByRole('combobox', { name: messages.workflowAction, exact: true }).selectOption('scrape_webdav')
    const artwork = webdav.getByRole('checkbox', { name: messages.workflowWebdavArtwork })
    await expect(artwork).not.toBeChecked()
    await artwork.check()
    await webdav.getByText(messages.workflowData, { exact: true }).click()
    await expect(webdav.getByText(messages.workflowWebdavScrapeInput, { exact: true })).toBeVisible()
    await webdav.getByRole('textbox', { name: messages.workflowInputExpression, exact: true }).fill(filesBinding)
    await webdav.screenshot({
      path: `test-results/ui/workflow-scrape-webdav-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: messages.workflowAddAction, exact: true }).click()
    const scrape = editor.locator('.workflow-action-editor').last()
    const scrapeSelector = scrape.getByRole('combobox', { name: messages.workflowAction, exact: true })
    await scrapeSelector.selectOption('scrape_library_files')
    await expect(scrapeSelector.locator('option:checked')).toHaveText(messages.action_scrape_library_files)
    await scrape.getByText(messages.workflowData, { exact: true }).click()
    const scrapeInputs = scrape.locator('.workflow-data-editor textarea')
    await scrapeInputs.nth(1).fill('webhook.batch_id')
    await scrapeInputs.nth(2).fill('webhook.item_ids')
    await scrape.screenshot({
      path: `test-results/ui/workflow-scrape-library-files-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: messages.workflowSave, exact: true }).click()
    await expect(editor).not.toBeVisible()
    const [saved, savedTransfer, savedScan, savedRecognition, savedPreview, savedWebdav, savedScrape] =
      await page.evaluate(() => window.workflowFixture.submissions.at(-1)?.nodes ?? [])
    expect(saved?.action).toEqual({ kind: 'organize_intake', entries: [] })
    expect(saved?.inputs).toEqual({ entries: binding })
    expect(savedTransfer?.action).toEqual({ kind: 'transfer_storage', review: null })
    expect(savedTransfer?.inputs).toEqual({ reviews: reviewsBinding })
    expect(savedScan?.action).toEqual({ kind: 'scan_storage', request: null })
    expect(savedScan?.inputs).toEqual({ request: folderBinding })
    expect(savedRecognition?.action).toEqual({ kind: 'recognize_storage', files: [] })
    expect(savedRecognition?.inputs).toEqual({ files: filesBinding })
    expect(savedPreview?.action).toEqual({ kind: 'preview_storage_organization', files: [], target: null })
    expect(savedPreview?.inputs).toEqual({ files: filesBinding, target: folderBinding })
    expect(savedWebdav?.action).toEqual({ kind: 'scrape_webdav', files: [], artwork: true })
    expect(savedWebdav?.inputs).toEqual({ files: filesBinding })
    expect(savedScrape?.action).toEqual({ kind: 'scrape_library_files', batch_id: '', item_ids: [] })
    expect(savedScrape?.inputs).toEqual({ batch_id: 'webhook.batch_id', item_ids: 'webhook.item_ids' })
  })

  test(`organize downloads action saves a task binding in ${language}`, async ({ page }) => {
    const messages = language === 'en' ? en : zhHans
    const theme = language === 'en' ? 'light' : 'dark'
    await fixture(page)
    await page.addInitScript(({ language, theme }) => Object.assign(window.workflowFixture, { language, theme }), {
      language,
      theme,
    })
    await page.goto('/')
    await navigate(page, messages.workflows)
    await page.getByRole('button', { name: messages.newWorkflow, exact: true }).click()
    const editor = page.getByRole('dialog')
    await editor.getByRole('textbox', { name: messages.workflowName, exact: true }).fill('Organize media')
    await editor.getByRole('button', { name: messages.workflowAddAction, exact: true }).click()
    const action = editor.locator('.workflow-action-editor').first()
    const selector = action.getByRole('combobox', { name: messages.workflowAction, exact: true })
    await selector.selectOption('organize_downloads')
    await expect(selector.locator('option:checked')).toHaveText(messages.action_organize_downloads)
    await action.getByText(messages.workflowData, { exact: true }).click()
    const binding = '["tracked-task-id"]'
    await action.getByRole('textbox', { name: messages.workflowInputExpression, exact: true }).fill(binding)
    await action.screenshot({
      path: `test-results/ui/workflow-organize-downloads-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: messages.workflowAddAction, exact: true }).click()
    const check = editor.locator('.workflow-action-editor').last()
    const checkSelector = check.getByRole('combobox', { name: messages.workflowAction, exact: true })
    await checkSelector.selectOption('fetch_downloads')
    await expect(checkSelector.locator('option:checked')).toHaveText(messages.action_fetch_downloads)
    await check.getByText(messages.workflowData, { exact: true }).click()
    const checkInputs = check.locator('.workflow-data-editor textarea')
    await checkInputs.nth(1).fill(binding)
    await checkInputs.nth(2).fill('30')
    await expect(check.getByText(messages.workflowInput_wait_seconds, { exact: true })).toBeVisible()
    await check.screenshot({
      path: `test-results/ui/workflow-fetch-downloads-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: messages.workflowAddAction, exact: true }).click()
    const rss = editor.locator('.workflow-action-editor').last()
    const rssSelector = rss.getByRole('combobox', { name: messages.workflowAction, exact: true })
    await rssSelector.selectOption('fetch_rss')
    await expect(rssSelector.locator('option:checked')).toHaveText(messages.action_fetch_rss)
    const matchMedia = rss.getByRole('checkbox', { name: messages.workflowRssMatchMedia })
    await expect(matchMedia).not.toBeChecked()
    await matchMedia.check()
    await rss.getByText(messages.workflowRssRequest, { exact: true }).click()
    await rss.getByRole('spinbutton', { name: messages.workflowRssTimeout, exact: true }).fill('15')
    await rss.getByRole('textbox', { name: messages.workflowRssContentType }).fill('application/rss+xml')
    await rss.getByRole('textbox', { name: messages.workflowRssReferer }).fill('https://tracker.example/releases')
    await rss.getByRole('textbox', { name: messages.workflowRssUserAgent }).fill('RSS Reader')
    const connection = rss.getByRole('combobox', { name: messages.workflowRssConnection, exact: true })
    await expect(connection).toHaveValue('system')
    await connection.selectOption('direct')
    await expect(connection.locator('option:checked')).toHaveText(messages.workflowRssDirect)
    await connection.selectOption('configured')
    await rss.screenshot({
      path: `test-results/ui/workflow-rss-request-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await rss.getByText(messages.workflowRssRequest, { exact: true }).click()
    await rss.getByText(messages.workflowData, { exact: true }).click()
    const rssInputs = rss.locator('.workflow-data-editor textarea')
    await rssInputs.nth(1).fill('"saved-feed-id"')
    await rssInputs.nth(2).fill('25')
    await rss.screenshot({
      path: `test-results/ui/workflow-fetch-rss-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await editor.getByRole('button', { name: messages.workflowSave, exact: true }).click()
    await expect(editor).not.toBeVisible()
    const [saved, savedCheck, savedRss] = await page.evaluate(
      () => window.workflowFixture.submissions.at(-1)?.nodes ?? [],
    )
    expect(saved?.action).toEqual({ kind: 'organize_downloads', task_ids: [] })
    expect(saved?.inputs).toEqual({ task_ids: binding })
    expect(savedCheck?.action).toEqual({ kind: 'fetch_downloads', task_ids: [], wait_seconds: 0 })
    expect(savedCheck?.inputs).toEqual({ task_ids: binding, wait_seconds: '30' })
    expect(savedRss?.action).toEqual({
      kind: 'fetch_rss',
      feed_id: '',
      max_items: 25,
      match_media: true,
      request: {
        timeout_seconds: 15,
        content_type: 'application/rss+xml',
        referer: 'https://tracker.example/releases',
        user_agent: 'RSS Reader',
        direct: false,
        use_proxy: true,
      },
    })
    expect(savedRss?.inputs).toEqual({ feed_id: '"saved-feed-id"', max_items: '25' })
  })

  test(`media workflow editor preserves requests, bindings and subscription policies in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans,
      theme = language === 'en' ? 'light' : 'dark'
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await fixture(page)
    await page.addInitScript(({ language, theme }) => Object.assign(window.workflowFixture, { language, theme }), {
      language,
      theme,
    })
    await page.goto('/')
    await navigate(page, c.workflows)
    await page.getByRole('button', { name: c.newWorkflow, exact: true }).click()
    const editor = page.locator('dialog').filter({ has: page.locator('.workflow-editor-actions') })
    await editor.getByRole('textbox', { name: c.workflowName, exact: true }).fill('Media automation')
    const actions = editor.locator('.workflow-action-editor')
    const add = async (kind: string, name: string) => {
      await editor.getByRole('button', { name: c.workflowAddAction, exact: true }).click()
      const action = actions.nth((await actions.count()) - 1)
      await action.getByRole('combobox', { name: c.workflowAction, exact: true }).selectOption(kind)
      await action.getByRole('textbox', { name: c.workflowActionName, exact: true }).fill(name)
      return action
    }
    const fetch = await add('fetch_media', 'Catalog')
    await fetch.getByRole('combobox', { name: c.browseCategory, exact: true }).selectOption('similar')
    await fetch.getByRole('spinbutton', { name: c.workflowReferenceId, exact: true }).fill('42')
    await fetch.getByRole('combobox', { name: c.workflowMediaType, exact: true }).selectOption('tv')
    await expect(fetch.getByRole('combobox', { name: c.browseCategory, exact: true })).toHaveValue('trending')
    await expect(fetch.getByRole('spinbutton', { name: c.workflowReferenceId, exact: true })).toHaveCount(0)
    await fetch.getByRole('combobox', { name: c.browseCategory, exact: true }).selectOption('filtered')
    await fetch.getByRole('listbox', { name: c.browseGenres, exact: true }).selectOption('18')
    await fetch.getByRole('spinbutton', { name: c.browseYear, exact: true }).fill('2026')
    await fetch.getByRole('combobox', { name: c.browseSort, exact: true }).selectOption('rating')
    await fetch.getByRole('spinbutton', { name: c.workflowMaxPages, exact: true }).fill('3')
    await fetch.getByRole('spinbutton', { name: c.workflowMaxItems, exact: true }).fill('50')
    await fetch.getByRole('spinbutton', { name: c.workflowAttempts, exact: true }).fill('2')
    await fetch.getByRole('spinbutton', { name: c.workflowRetryDelay, exact: true }).fill('1')
    const filter = await add('filter_media', 'Selection')
    await filter.getByRole('textbox', { name: c.workflowMediaJson, exact: true }).fill('{}')
    await editor.getByRole('button', { name: c.workflowSave, exact: true }).click()
    await expect(editor.getByRole('alert')).toHaveText(c.workflowMediaJsonError)
    await filter.getByRole('combobox', { name: c.workflowMediaSource, exact: true }).selectOption({ label: 'Catalog' })
    await expect(filter.getByRole('textbox', { name: c.workflowMediaJson, exact: true })).toHaveCount(0)
    await filter.getByRole('spinbutton', { name: c.workflowMinRating, exact: true }).fill('7.5')
    await filter.getByRole('spinbutton', { name: c.browseYear, exact: true }).fill('2026')
    const create = await add('add_subscriptions', 'Subscribe')
    await create
      .getByRole('combobox', { name: c.workflowMediaSource, exact: true })
      .selectOption({ label: 'Selection' })
    await create.getByRole('spinbutton', { name: c.minSeeders, exact: true }).fill('2')
    await create.getByRole('combobox', { name: c.subscriptionSchedule, exact: true }).selectOption('custom')
    await create.getByRole('combobox', { name: c.subscriptionScheduleUnit, exact: true }).selectOption('minutes')
    await create.getByRole('spinbutton', { name: c.subscriptionScheduleValue, exact: true }).fill('90')
    await create.getByRole('textbox', { name: c.downloadDirectory, exact: true }).fill('/workflow/订阅')
    await create.getByRole('textbox', { name: c.recognitionWords, exact: true }).fill('Alias => Show')
    await create.getByRole('combobox', { name: c.releaseTextMode, exact: true }).selectOption('regex')
    await create.getByRole('textbox', { name: c.required, exact: true }).fill('HEVC')
    await create.getByRole('textbox', { name: c.excluded, exact: true }).fill('CAM')
    const priority = create.locator('.rule-group-selector')
    await priority.locator('summary').click()
    await priority.getByRole('combobox', { name: c.ruleAvailableGroups, exact: true }).selectOption('preferred')
    await priority.getByRole('button', { name: c.ruleAddGroup, exact: true }).click()
    await create.getByRole('combobox', { name: c.subscriptionSource, exact: true }).selectOption('both')
    await create
      .getByRole('combobox', { name: c.subscriptionCompletionPolicy, exact: true })
      .selectOption('archive_available')
    await create.getByRole('combobox', { name: c.episodePolicy, exact: true }).selectOption('metadata')
    await expect(create.getByRole('spinbutton', { name: c.endEpisode, exact: true })).toBeDisabled()
    await create.getByRole('spinbutton', { name: c.workflowTvSeason, exact: true }).fill('')
    await expect(create.getByRole('spinbutton', { name: c.endEpisode, exact: true })).toBeEnabled()
    await create.getByRole('spinbutton', { name: c.startEpisode, exact: true }).fill('2')
    await create.getByRole('spinbutton', { name: c.endEpisode, exact: true }).fill('9')
    await create.getByRole('combobox', { name: c.minResolution, exact: true }).selectOption('1080')
    await create.getByRole('combobox', { name: c.maxResolution, exact: true }).selectOption('2160')
    await create.getByRole('combobox', { name: c.upgradeCutoff, exact: true }).selectOption('2160')
    await create.getByRole('checkbox', { name: c.allowUpgrades, exact: true }).check()
    await create.getByRole('spinbutton', { name: c.workflowTvSeason, exact: true }).fill('1')
    await create.getByRole('checkbox', { name: c.fullSeasonUpgrades, exact: true }).check()
    await create.getByRole('checkbox', { name: c.searchPreferImdb, exact: true }).check()
    await create.getByRole('checkbox', { name: c.workflowNewSubscriptionsEnabled, exact: true }).uncheck()
    await create.getByRole('checkbox', { name: c.subscriptionAllSites, exact: true }).uncheck()
    await create.getByRole('checkbox', { name: 'Workflow tracker', exact: true }).check()
    await create.getByRole('checkbox', { name: c.subscriptionProwlarr, exact: true }).uncheck()
    await create.getByRole('checkbox', { name: c.subscriptionPartial, exact: true }).uncheck()
    await create.getByRole('checkbox', { name: c.subscriptionAllFeeds, exact: true }).uncheck()
    await create.getByRole('checkbox', { name: 'Workflow feed', exact: true }).check()
    await create.getByRole('checkbox', { name: c.releaseSource_remux, exact: true }).check()
    const later = await add('filter_media', 'Later')
    await later.getByRole('combobox', { name: c.workflowMediaSource, exact: true }).selectOption({ label: 'Selection' })
    expect(
      await filter
        .getByRole('combobox', { name: c.workflowMediaSource, exact: true })
        .locator('option')
        .allTextContents(),
    ).not.toContain('Later')
    // The unused malformed inline draft must not block a bound media list.
    await editor.getByRole('button', { name: c.workflowSave, exact: true }).click()
    await expect(editor).not.toBeVisible()
    const saved = await page.evaluate(() => window.workflowFixture.submissions.at(-1))
    if (!saved) throw new Error('Expected a saved workflow')
    if (
      saved.nodes[0].action.kind !== 'fetch_media' ||
      saved.nodes[1].action.kind !== 'filter_media' ||
      saved.nodes[2].action.kind !== 'add_subscriptions'
    )
      throw new Error('Saved workflow actions did not match the editor')
    expect(saved.nodes[0].action).toMatchObject({
      kind: 'fetch_media',
      max_pages: 3,
      max_items: 50,
      request: { kind: 'tv', source: 'filtered', genre_ids: [18], year: 2026, sort: 'rating', reference_id: null },
    })
    expect(saved.nodes[0]).toMatchObject({ max_attempts: 2, retry_delay_seconds: 1 })
    expect(saved.nodes[1].inputs.medias).toBe(`outputs[${JSON.stringify(saved.nodes[0].id)}].medias`)
    expect(saved.nodes[1].action.filter).toEqual({ kind: null, min_rating: 7.5, year: 2026 })
    expect(saved.nodes[2].action.policy).toEqual({
      downloader_id: null,
      search_imdb: true,
      category_id: null,
      min_seeders: 2,
      interval_minutes: 90,
      download_directory: '/workflow/订阅',
      custom_words: ['Alias => Show'],
      required: 'HEVC',
      excluded: 'CAM',
      text_match_mode: 'regex',
      source: 'both',
      source_policy: {
        site_ids: ['workflow-site'],
        include_prowlarr: false,
        allow_partial: false,
        rss_feed_ids: ['workflow-feed'],
      },
      season: 1,
      start_episode: 2,
      end_episode: 9,
      enabled: false,
      episode_policy: 'manual',
      completion_policy: 'archive_available',
      quality: {
        rule_groups: ['preferred'],
        min_resolution: 1080,
        max_resolution: 2160,
        upgrade_until: 2160,
        allow_upgrades: true,
        full_season_upgrades: true,
        sources: ['remux'],
      },
    })
    expect(saved.edges).toHaveLength(3)
    await page.getByRole('button', { name: c.workflowEdit, exact: true }).click()
    const reopened = page.getByRole('dialog', { name: c.workflowEdit, exact: true })
    await expect(create.getByRole('textbox', { name: c.downloadDirectory, exact: true })).toHaveValue('/workflow/订阅')
    await expect(create.getByRole('combobox', { name: c.releaseTextMode, exact: true })).toHaveValue('regex')
    await expect(create.getByRole('spinbutton', { name: c.workflowTvSeason, exact: true })).toHaveValue('1')
    await expect(create.getByRole('checkbox', { name: c.fullSeasonUpgrades, exact: true })).toBeChecked()
    await expect(create.getByRole('checkbox', { name: 'Workflow tracker', exact: true })).toBeChecked()
    await expect(create.getByRole('checkbox', { name: 'Workflow feed', exact: true })).toBeChecked()
    await expect(create.getByRole('checkbox', { name: c.releaseSource_remux, exact: true })).toBeChecked()
    await expect(create.getByRole('combobox', { name: c.subscriptionCompletionPolicy, exact: true })).toHaveValue(
      'archive_available',
    )
    await fetch.getByText(c.workflowData, { exact: true }).click()
    await fetch
      .getByRole('textbox', { name: c.workflowInputExpression, exact: true })
      .fill(JSON.stringify(saved.nodes[0].action.request).replaceAll(':null', ':none'))
    await expect(fetch.getByRole('combobox', { name: c.browseCategory, exact: true })).toBeDisabled()
    await filter.getByText(c.workflowData, { exact: true }).click()
    await filter
      .getByRole('textbox', { name: c.workflowInputBinding.replace('{name}', 'filter'), exact: true })
      .fill("{'kind': 'tv', 'min_rating': 8, 'year': none}")
    await expect(filter.getByRole('spinbutton', { name: c.workflowMinRating, exact: true })).toBeDisabled()
    await create.getByText(c.workflowData, { exact: true }).click()
    await create
      .getByRole('textbox', { name: c.workflowInputBinding.replace('{name}', 'policy'), exact: true })
      .fill(JSON.stringify(saved.nodes[2].action.policy).replaceAll(':null', ':none'))
    await expect(create.getByRole('checkbox', { name: c.workflowNewSubscriptionsEnabled, exact: true })).toBeDisabled()
    await expect(create.getByRole('checkbox', { name: c.searchPreferImdb, exact: true })).toBeDisabled()
    await expect(create.getByRole('checkbox', { name: c.subscriptionAllSites, exact: true })).toBeDisabled()
    await expect(create.getByRole('combobox', { name: c.releaseTextMode, exact: true })).toBeDisabled()
    await expect(create.getByRole('textbox', { name: c.required, exact: true })).toBeDisabled()
    await expect(create.getByRole('textbox', { name: c.downloadDirectory, exact: true })).toBeDisabled()
    await expect(priority.getByRole('button', { name: `${c.remove} preferred`, exact: true })).toBeDisabled()
    await create.scrollIntoViewIfNeeded()
    await page.screenshot({ path: `test-results/ui/workflow-media-${language}-${theme}.png`, animations: 'disabled' })
    await reopened.getByRole('button', { name: c.workflowSave, exact: true }).click()
    const bound = await page.evaluate(() => window.workflowFixture.submissions.at(-1))
    if (!bound) throw new Error('Expected a saved workflow with input bindings')
    expect(bound.nodes[0].inputs.request).toContain('"source":"filtered"')
    expect(bound.nodes[1].inputs.filter).toContain("'min_rating': 8")
    expect(bound.nodes[2].inputs.policy).toContain('"season":1')
    expect(errors).toEqual([])
  })
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`review and import a portable workflow share in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const theme = language === 'en' ? 'light' : 'dark'
    await fixture(page, true)
    await page.addInitScript(({ language, theme }) => Object.assign(window.workflowFixture, { language, theme }), {
      language,
      theme,
    })
    await page.goto('/')
    await navigate(page, c.workflows)
    const transfer = page.locator('.workflow-transfer')
    await transfer.getByText(c.workflowTransfer, { exact: true }).click()
    await transfer.getByRole('button', { name: c.workflowExport, exact: true }).click()
    const share = await transfer
      .getByRole('region', { name: c.workflowExport, exact: true })
      .getByRole('textbox', { name: c.workflowExportData, exact: true })
      .inputValue()
    expect(JSON.parse(share)).toMatchObject({ version: 1 })
    const download = page.waitForEvent('download')
    await transfer.getByRole('button', { name: c.workflowDownloadShare, exact: true }).click()
    expect((await download).suggestedFilename()).toBe('moviepilot-workflows.json')
    await transfer
      .getByLabel(c.workflowChooseShare, { exact: true })
      .setInputFiles({ name: 'workflows.json', mimeType: 'application/json', buffer: Buffer.from(share) })
    await transfer.getByRole('button', { name: c.workflowReviewImport, exact: true }).click()
    const review = transfer.getByRole('region', { name: c.workflowImportReview, exact: true })
    await expect(review).toContainText(c.workflowImportCounts.replace('{count}', '1').replace('{duplicates}', '0'))
    await expect(review.getByText(c.workflowShareNew, { exact: true })).toBeVisible()
    await expect(review).toContainText(c.workflowImportPaused)
    await review.screenshot({
      path: `test-results/ui/workflow-import-${language}-${theme}.png`,
      animations: 'disabled',
    })
    await transfer.getByRole('button', { name: c.workflowConfirmImport, exact: true }).click()
    await expect(transfer.getByRole('status')).toHaveText(
      c.workflowImportDone.replace('{count}', '1').replace('{duplicates}', '0'),
    )
    await expect(page.getByRole('heading', { name: 'Imported workflow', exact: true })).toBeVisible()
  })
}

test('edit graph actions, connections, cron and plugin parameters in both languages', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await fixture(page)
  await page.goto('/')
  await navigate(page, 'Workflows')
  await page.getByRole('button', { name: 'New workflow', exact: true }).click()
  const dialog = page.getByRole('dialog', { name: 'New workflow', exact: true })
  await dialog.getByRole('textbox', { name: 'Workflow name', exact: true }).fill('Nightly graph')
  await dialog.getByRole('combobox', { name: 'Trigger', exact: true }).selectOption('cron')
  await dialog.getByRole('textbox', { name: 'Cron expression', exact: true }).fill('0 3 * * *')
  await dialog.getByRole('button', { name: 'Add action', exact: true }).click()
  const actions = dialog.locator('.workflow-action-editor')
  await actions.nth(0).getByRole('textbox', { name: 'Notification text' }).fill('Start of run')
  await actions.nth(0).getByRole('textbox', { name: 'Action name (optional)' }).fill('Notify first')
  await dialog.getByRole('button', { name: 'Add action', exact: true }).click()
  await actions.nth(1).getByRole('combobox', { name: 'Action', exact: true }).selectOption('invoke_plugin')
  await actions.nth(1).getByRole('textbox', { name: 'Plugin parameters (JSON)' }).fill('{broken')
  await dialog.getByRole('button', { name: 'Add connection', exact: true }).click()
  await expect(dialog.getByRole('img', { name: 'Workflow graph' })).toBeVisible()
  await dialog.getByRole('button', { name: 'Save workflow', exact: true }).click()
  await expect(dialog.getByRole('alert')).toHaveText('Enter valid JSON for each plugin action.')
  await actions.nth(1).getByRole('textbox', { name: 'Plugin parameters (JSON)' }).fill('{"hello":"world"}')
  await dialog.getByRole('button', { name: 'Save workflow', exact: true }).click()
  await expect(dialog).not.toBeVisible()
  await expect(page.getByRole('heading', { name: 'Nightly graph', exact: true })).toBeVisible()
  const submitted = await page.evaluate(() => window.workflowFixture.submissions.at(-1))
  if (!submitted) throw new Error('Expected a saved workflow')
  expect(submitted.trigger).toEqual({ kind: 'cron', expression: '0 3 * * *' })
  expect(submitted.nodes[1].action).toEqual({
    kind: 'invoke_plugin',
    plugin_id: 'example',
    method: 'echo',
    params: { hello: 'world' },
  })
  expect(submitted.edges).toEqual([
    { source: submitted.nodes[0].id, target: submitted.nodes[1].id, condition: 'success' },
  ])
  await navigate(page, 'Appearance & language')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '工作流')
  await page.getByRole('button', { name: '编辑工作流', exact: true }).click()
  const editor = page.getByRole('dialog', { name: '编辑工作流', exact: true })
  await expect(editor).toHaveCSS('background-color', await resolvedToken(page, '--surface'))
  await editor.getByRole('combobox', { name: '触发方式', exact: true }).selectOption('event')
  await editor.getByRole('combobox', { name: '事件', exact: true }).selectOption('files_organized')
  await page.screenshot({ path: 'test-results/ui/workflow-editor-zh-Hans-dark.png', animations: 'disabled' })
  await editor.getByRole('button', { name: '保存工作流', exact: true }).click()
  expect(await page.evaluate(() => window.workflowFixture.submissions.at(-1)?.trigger)).toEqual({
    kind: 'event',
    event: 'files_organized',
  })
  expect(errors).toEqual([])
})

test('edit conditions and typed input expressions, then inspect saved JSON in both languages', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await fixture(page, true)
  await page.goto('/')
  await navigate(page, 'Workflows')
  await page.getByRole('button', { name: 'Edit workflow', exact: true }).click()
  const editor = page.locator('dialog').filter({ has: page.locator('.workflow-editor-actions') })
  const actions = editor.locator('.workflow-action-editor')
  const first = actions.nth(0),
    last = actions.nth(2)
  await first.getByText('Data and conditions', { exact: true }).click()
  await expect(first.locator('.workflow-data-editor code')).toHaveText('before')
  await first
    .getByRole('textbox', { name: 'Condition expression (optional)', exact: true })
    .fill("run.name == 'Morning automation'")
  await first.getByRole('textbox', { name: 'Input expression (optional)', exact: true }).fill("'动态消息'")
  await last.getByText('Data and conditions', { exact: true }).click()
  await last
    .getByRole('textbox', { name: 'Condition expression (optional)', exact: true })
    .fill('nodes.before.output_available')
  await last.getByRole('textbox', { name: 'Input expression (optional)', exact: true }).fill('outputs.before.message')
  await actions.nth(1).getByText('Data and conditions', { exact: true }).click()
  await expect(actions.nth(1).getByRole('textbox', { name: 'Input expression (optional)', exact: true })).toHaveCount(0)
  await editor.getByRole('button', { name: 'Save workflow', exact: true }).click()
  const submitted = await page.evaluate(() => window.workflowFixture.submissions.at(-1))
  if (!submitted) throw new Error('Expected a saved workflow')
  expect(submitted.nodes[0].inputs).toEqual({ message: "'动态消息'" })
  expect(submitted.nodes[2].when).toBe('nodes.before.output_available')
  expect(submitted.nodes[2].inputs).toEqual({ message: 'outputs.before.message' })

  await navigate(page, 'Appearance & language')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await navigate(page, '工作流')
  await page.getByRole('button', { name: '编辑工作流', exact: true }).click()
  await first.getByText('数据与条件', { exact: true }).click()
  await expect(first.getByRole('textbox', { name: '输入表达式（可选）', exact: true })).toHaveValue("'动态消息'")
  await first.getByRole('combobox', { name: '动作', exact: true }).selectOption('wait')
  await expect(first.getByRole('textbox', { name: '输入表达式（可选）', exact: true })).toHaveValue('')
  await first.getByRole('textbox', { name: '输入表达式（可选）', exact: true }).fill('1')
  await page.screenshot({ path: 'test-results/ui/workflow-data-zh-Hans-dark.png', animations: 'disabled' })
  await editor.getByRole('button', { name: '保存工作流', exact: true }).click()
  expect(await page.evaluate(() => window.workflowFixture.submissions.at(-1)?.nodes[0].inputs)).toEqual({
    seconds: '1',
  })

  await page.getByRole('button', { name: '立即运行', exact: true }).click()
  const details = page.getByRole('dialog', { name: '执行详情', exact: true })
  await expect(details).toBeVisible()
  await details.getByRole('button', { name: '关闭', exact: true }).click()
  await page.evaluate(() => {
    const run = window.workflowFixture.runs[0]
    run.nodes[0].output = { value: { message: '动态消息', count: 3, available: true, optional: null } }
    run.nodes[2].state = 'succeeded'
    run.nodes[2].output = { value: null }
  })
  await page.getByRole('button', { name: '查看执行', exact: true }).click()
  const outputs = details.locator('.workflow-output')
  await expect(outputs).toHaveCount(2)
  await outputs.nth(0).getByText('已保存的输出（JSON）', { exact: true }).click()
  expect(JSON.parse((await outputs.nth(0).locator('pre').textContent()) ?? 'null')).toEqual({
    message: '动态消息',
    count: 3,
    available: true,
    optional: null,
  })
  await outputs.nth(1).getByText('已保存的输出（JSON）', { exact: true }).click()
  await expect(outputs.nth(1).locator('pre')).toHaveText('null')
  await expect(outputs.nth(0).locator('pre')).toHaveCSS('background-color', await resolvedToken(page, '--surface-soft'))
  await page.screenshot({ path: 'test-results/ui/workflow-output-zh-Hans-dark.png', animations: 'disabled' })
  await details.getByRole('button', { name: '关闭', exact: true }).click()
  await navigate(page, '外观与语言')
  await page.getByRole('combobox', { name: '语言', exact: true }).selectOption('en')
  await page.getByRole('combobox', { name: 'Theme', exact: true }).selectOption('light')
  await navigate(page, 'Workflows')
  await page.getByRole('button', { name: 'View run', exact: true }).click()
  await expect(page.getByRole('dialog').getByText('Saved output (JSON)', { exact: true })).toHaveCount(2)
  expect(errors).toEqual([])
})

test('review a failed run, preserve completed actions, and retain localized execution history', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await fixture(page, true)
  await page.goto('/')
  await navigate(page, 'Workflows')
  await page.getByRole('button', { name: 'Run now', exact: true }).click()
  let dialog = page.getByRole('dialog', { name: 'Run details', exact: true })
  await expect(
    dialog
      .locator('.workflow-node-history > li > p')
      .filter({ hasText: 'The service rejected your credentials. Check Settings.' }),
  ).toBeVisible()
  await expect(dialog.getByRole('button', { name: 'Resume from checkpoints' })).toBeDisabled()
  await dialog.getByRole('combobox', { name: 'Recovery decision' }).selectOption('mark_succeeded')
  page.once('dialog', (dialog) => dialog.accept())
  await dialog.getByRole('button', { name: 'Resume from checkpoints' }).click()
  await expect(dialog.locator('.badge').filter({ hasText: 'Succeeded' })).toHaveCount(3)
  expect(await page.evaluate(() => window.workflowFixture.reviews[0])).toEqual([
    { node_id: 'refresh', resolution: 'mark_succeeded' },
  ])
  expect(await page.evaluate(() => window.workflowFixture.runs[0].nodes[0].attempts)).toBe(1)
  await dialog.getByRole('button', { name: 'Close', exact: true }).click()
  await page.getByRole('button', { name: 'Pause', exact: true }).click()
  await expect(page.getByText('Automatic triggers paused', { exact: true })).toBeVisible()
  await navigate(page, 'Appearance & language')
  await page.getByRole('combobox', { name: 'Language', exact: true }).selectOption('zh-Hans')
  await page.getByRole('combobox', { name: '主题', exact: true }).selectOption('dark')
  await page.getByRole('button', { name: '保存设置', exact: true }).click()
  await expect(page.getByRole('status').filter({ hasText: '设置已保存。' })).toBeVisible()
  await navigate(page, '工作流')
  await expect(page.getByText('自动触发已暂停', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: '查看执行', exact: true }).click()
  dialog = page.getByRole('dialog', { name: '执行详情', exact: true })
  await expect(dialog.locator('.badge').filter({ hasText: '已成功' })).toHaveCount(3)
  const refreshHistory = dialog.locator('.workflow-node-history > li').nth(1).locator('details')
  await refreshHistory.getByText('尝试记录', { exact: true }).click()
  await expect(refreshHistory.getByRole('cell', { name: '第 1 次尝试', exact: true })).toBeVisible()
  await expect(refreshHistory.getByRole('cell').filter({ hasText: '服务拒绝了凭据' })).toBeVisible()
  await expect(refreshHistory.getByRole('heading', { name: '恢复处理记录', exact: true })).toBeVisible()
  await expect(refreshHistory.getByText(/^已完成 ·/)).toBeVisible()
  await page.screenshot({ path: 'test-results/ui/workflow-history-zh-Hans-dark.png', animations: 'disabled' })
  await dialog.getByRole('button', { name: '关闭', exact: true }).click()
  expect(errors).toEqual([])
})

declare global {
  interface Window {
    workflowFixture: ReturnType<typeof initializeWorkflowFixture>
  }
}

function initializeWorkflowFixture(existing: boolean) {
  Object.defineProperty(window, 'isTauri', { value: true })
  const copy = <T>(value: T): T => JSON.parse(JSON.stringify(value))
  const node = (id: string, kind: 'notify' | 'refresh_media_server' = 'notify'): WorkflowNode => ({
    id,
    name: id,
    action: kind === 'notify' ? { kind, message: id } : { kind },
    join: 'all',
    max_attempts: 1,
    retry_delay_seconds: 0,
    when: '',
    inputs: {},
  })
  const saved: Workflow = {
    id: 'flow',
    name: 'Morning automation',
    steps: [],
    enabled: true,
    nodes: [node('before'), node('refresh', 'refresh_media_server'), node('after')],
    edges: [
      { source: 'before', target: 'refresh', condition: 'success' },
      { source: 'refresh', target: 'after', condition: 'success' },
    ],
    trigger: { kind: 'manual' },
    revision: 1,
  }
  const shared: Workflow = {
    ...saved,
    id: '',
    name: 'Imported workflow',
    enabled: false,
    revision: 0,
  }
  const state = {
    workflows: existing ? [saved] : [],
    runs: [] as WorkflowRun[],
    submissions: [] as Workflow[],
    reviews: [] as WorkflowDecision[][],
    language: 'en',
    theme: 'light',
    paused: false,
  }
  Object.assign(window, { workflowFixture: state })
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
            return {
              tmdb_url: 'https://api.themoviedb.org/3',
              prowlarr_url: '',
              qbittorrent_url: '',
              qbittorrent_username: '',
              library_path: '',
              path_mappings: [],
              language: state.language,
              theme: state.theme,
              media_server_url: '',
              media_server_kind: 'jellyfin',
            }
          case 'save_settings':
            state.language = args.settings.language
            state.theme = args.settings.theme
            return null
          case 'secret_status':
            return {}
          case 'sites':
            return [{ config: { id: 'workflow-site', name: 'Workflow tracker', enabled: true } }]
          case 'rss_feeds':
            return [{ id: 'workflow-feed', name: 'Workflow feed', enabled: true }]
          case 'release_rule_library':
            return {
              catalog: {
                revision: 'one',
                rules: [],
                groups: [{ id: 'preferred', name: 'Preferred', expression: 'H265 > H264', media_kind: null }],
              },
              builtins: [],
            }
          case 'genres':
            return [{ id: 18, name: state.language === 'en' ? 'Drama' : '剧情' }]
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'server_media_counts': {
            const counts = { movies: 0, shows: 0, episodes: null, music: 0 }
            return { totals: counts, monthly: counts, week: [] }
          }
          case 'system_activity':
            return { cpu_percent: 0, received_per_second: 0, sent_per_second: 0 }
          case 'workflows':
            return copy(state.workflows)
          case 'export_workflows':
            return JSON.stringify({
              version: 1,
              workflows: [{ name: shared.name, trigger: shared.trigger, nodes: shared.nodes, edges: shared.edges }],
            })
          case 'preview_workflow_import':
            return { entries: [{ workflow: copy(shared), duplicate: false }], new_count: 1, duplicate_count: 0 }
          case 'import_workflows':
            state.workflows = [...state.workflows, { ...copy(shared), id: 'imported', revision: 1 }]
            return { imported: 1, skipped: 0, total: 1 }
          case 'workflow_runtime':
            return state.workflows.map((workflow) => ({
              workflow_id: workflow.id,
              next_run_at: workflow.enabled && workflow.trigger.kind === 'cron' ? '2026-10-22T03:00:00Z' : null,
              event_cursor: 0,
              last_run_id: state.runs[0]?.id ?? null,
              active_state:
                state.runs.find(
                  (run) =>
                    run.workflow_id === workflow.id &&
                    ['queued', 'running', 'failed', 'interrupted'].includes(run.state),
                )?.state ?? null,
            }))
          case 'workflow_runs': {
            const runs = state.runs.filter((run) => !args.workflow_id || run.workflow_id === args.workflow_id)
            return { items: copy(runs), page: args.page, total: runs.length, pages: runs.length ? 1 : 0 }
          }
          case 'workflow_run':
            return copy(state.runs.find((run) => run.id === args.id))
          case 'plugins':
            return [
              {
                id: 'example',
                name: 'Example plugin',
                version: '1.0.0',
                sdk_version: 1,
                capabilities: ['echo'],
                executable: 'plugin.exe',
              },
            ]
          case 'save_workflow': {
            const workflow = copy({
              ...args.workflow,
              id: args.workflow.id || 'flow',
              revision: args.workflow.revision + 1,
            })
            state.submissions.push(workflow)
            state.workflows = [workflow]
            return copy(workflow)
          }
          case 'delete_workflow':
            state.workflows = []
            return null
          case 'start_workflow': {
            const workflow = copy(state.workflows.find((workflow) => workflow.id === args.id))
            if (!workflow) throw new Error('Workflow fixture is missing')
            const run: WorkflowRun = {
              id: 'run1',
              workflow_id: workflow.id,
              definition: workflow,
              state: 'failed',
              nodes: workflow.nodes.map(
                (node, index: number): WorkflowNodeRun => ({
                  node_id: node.id,
                  output: null,
                  state: index === 0 ? 'succeeded' : index === 1 ? 'failed' : 'skipped',
                  attempts: index < 2 ? 1 : 0,
                  started_at: '2026-10-21T00:00:00Z',
                  finished_at: '2026-10-21T00:00:01Z',
                  error_code: index === 1 ? 'authentication' : null,
                  history:
                    index < 2
                      ? [
                          {
                            attempt: 1,
                            state: index === 0 ? 'succeeded' : 'failed',
                            started_at: '2026-10-21T00:00:00Z',
                            finished_at: '2026-10-21T00:00:01Z',
                            error_code: index === 1 ? 'authentication' : null,
                          },
                        ]
                      : [],
                }),
              ),
              trigger: { kind: 'manual' },
              event: null,
              created_at: '2026-10-21T00:00:00Z',
              finished_at: '2026-10-21T00:00:01Z',
              resumes: 0,
              reviews: [],
            }
            state.runs.unshift(run)
            return copy(run)
          }
          case 'resume_workflow': {
            state.reviews.push(copy(args.decisions))
            const run = state.runs.find((run) => run.id === args.id)
            if (!run) throw new Error('Workflow run fixture is missing')
            run.state = 'completed'
            run.resumes++
            for (const decision of args.decisions)
              run.reviews.push({ ...decision, reviewed_at: '2026-10-21T00:01:00Z' })
            for (const node of run.nodes) {
              if (node.state === 'skipped') {
                node.attempts++
                node.history.push({
                  attempt: node.attempts,
                  state: 'succeeded',
                  started_at: '2026-10-21T00:01:00Z',
                  finished_at: '2026-10-21T00:01:01Z',
                  error_code: null,
                })
              }
              node.state = 'succeeded'
              node.error_code = null
            }
            return copy(run)
          }
          case 'abandon_workflow': {
            const run = state.runs.find((run) => run.id === args.id)
            if (!run) throw new Error('Workflow run fixture is missing')
            run.state = 'abandoned'
            return null
          }
          default:
            return []
        }
      },
    },
  })

  return state
}
