import assert from 'node:assert/strict'
import { mkdir, readFile, realpath, stat } from 'node:fs/promises'
import { join } from 'node:path'
import { smokeMusicSubscriptionHistory } from './music-subscription-history.mjs'
import { navigate } from './navigate.mjs'

// The surrounding organization fixture supplies actual completed Transmission
// downloads and an anonymous MusicBrainz catalog. This exercises the automatic
// path through native Rust/SQLite without writing fixture secrets to the OS vault.
export async function smokeMusicProcessing(page, waitForNative, { root, sourceRoot, acquisition, sources }) {
  const execute = (command) =>
    page.evaluate(async (command) => {
      try {
        return await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        })
      } catch (error) {
        throw Error(`${command.type}: ${JSON.stringify(error)}`)
      }
    }, command)
  const settings = await execute({ type: 'get_settings' })
  const secrets = await execute({ type: 'secret_status' })
  const previous = await execute({ type: 'music_processing_policy' })
  assert.equal(previous.policy.enabled, false)
  const destination = join(root, 'Automatic music library')
  await mkdir(destination)
  try {
    await execute({ type: 'save_settings', args: { settings: { ...settings, language: 'en', theme: 'light' } } })
    await page.reload()
    await navigate(page, 'Automation rules')
    const editor = page.getByRole('region', { name: 'Automatic music processing', exact: true })
    await editor.getByRole('checkbox', { name: 'Enable automatic music processing', exact: true }).check()
    await editor.getByRole('textbox', { name: 'Allowed source roots', exact: true }).fill(sourceRoot)
    await editor.getByRole('textbox', { name: 'Music destination root', exact: true }).fill(destination)
    await editor.getByRole('combobox', { name: 'Automatic audio tag policy', exact: true }).selectOption('overwrite')
    await editor
      .getByRole('checkbox', { name: 'Refresh configured media servers after organization', exact: true })
      .uncheck()
    const save = editor.getByRole('button', { name: 'Save music processing policy', exact: true })
    assert.equal(await save.isDisabled(), true, 'Enabling requires the displayed directory authorization')
    await editor
      .getByRole('checkbox', {
        name: 'I authorize automatic processing of existing and future completed music downloads.',
        exact: true,
      })
      .check()
    await save.click()
    await editor.getByRole('status').filter({ hasText: 'Music processing policy saved.' }).waitFor()
    const policy = await execute({ type: 'music_processing_policy' })
    assert.equal(policy.policy.enabled, true)
    assert.equal(policy.policy.tag_policy, 'overwrite')
    assert.equal(await realpath(policy.policy.destination_root), await realpath(destination))
    await editor.screenshot({ path: 'test-results/native/music-processing-policy-en.png', animations: 'disabled' })

    await navigate(page, 'Downloads')
    let panel = page.getByRole('region', { name: 'Music processing history', exact: true })
    await panel.getByRole('button', { name: 'Process completed music downloads', exact: true }).click()
    let nextSchedule = Date.now() + 1000
    let lastState = 'pending'
    await waitForNative(
      async () => {
        const task = await execute({ type: 'music_processing_task', args: { task_id: acquisition.task.id } }).catch(
          (error) => {
            if (!error.message.includes('"code":"music_processing_not_found"')) throw error
            return null
          },
        )
        lastState = task ? `${task.state}/${task.phase}` : 'missing'
        if (task?.state === 'review') throw Error(`Automatic music processing needs review: ${task.error_code}`)
        if ((!task || task.state === 'queued') && Date.now() >= nextSchedule) {
          await execute({ type: 'run_music_processing' })
          nextSchedule = Date.now() + 1000
        }
        return task?.state === 'completed'
      },
      'Automatic music organization did not complete',
      30000,
    ).catch((error) => {
      throw new Error(`${error.message} (${lastState})`, { cause: error })
    })
    const processed = await execute({ type: 'music_processing_task', args: { task_id: acquisition.task.id } })
    assert.equal(processed.phase, 'complete')
    assert.equal(processed.target_id, acquisition.target.id)
    assert.equal(processed.destination_ids.length, 2)
    assert.equal(processed.tagging_plan_ids.length, 1)
    const organization = await execute({
      type: 'music_organization_plan',
      args: { id: processed.organization_plan_id },
    })
    assert.equal(organization.state, 'completed')
    const tags = await execute({ type: 'music_tagging_plan', args: { plan_id: processed.tagging_plan_ids[0] } })
    assert.equal(tags.state, 'completed')
    assert(
      tags.entries.some((entry) => entry.requires_write),
      'The automatic policy must exercise actual tag writing',
    )
    for (const entry of organization.entries) {
      assert.equal(entry.state, 'completed')
      assert((await stat(entry.destination)).isFile())
    }
    for (const [path, bytes] of sources) assert.deepEqual(await readFile(path), bytes)
    const download = (await execute({ type: 'music_acquisitions', args: { page: 1 } })).items.find(
      (item) => item.id === acquisition.task.id,
    ).task
    assert(download.organized_at)
    assert.deepEqual(download.library_item_ids, [])
    await acquisition.checkCoverage(2)
    await execute({ type: 'run_music_processing' })
    assert.equal(
      (await execute({ type: 'music_processing_task', args: { task_id: acquisition.task.id } })).revision,
      processed.revision,
    )

    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      const current = await execute({ type: 'get_settings' })
      await execute({
        type: 'save_settings',
        args: { settings: { ...current, language, theme: english ? 'light' : 'dark' } },
      })
      await page.reload()
      await navigate(page, english ? 'Downloads' : '下载')
      panel = page.getByRole('region', { name: english ? 'Music processing history' : '音乐处理记录', exact: true })
      const row = panel.locator('.music-processing-row').filter({ hasText: processed.title })
      await row.getByText(english ? 'Completed' : '已完成', { exact: true }).waitFor()
      await row
        .getByRole('button', { name: english ? 'Inspect music processing' : '检查音乐处理', exact: true })
        .click()
      const dialog = page.getByRole('dialog', {
        name: english ? 'Music processing attempt' : '音乐处理任务',
        exact: true,
      })
      const sourceFacts = dialog.locator('.music-processing-facts').first().locator('dd')
      await sourceFacts.first().waitFor()
      assert.equal(
        await sourceFacts.nth(0).textContent(),
        processed.source.path.replace('\\\\?\\', '').replaceAll('\\', '/'),
      )
      assert.equal(
        await sourceFacts.nth(1).textContent(),
        processed.source.scan_root.replace('\\\\?\\', '').replaceAll('\\', '/'),
      )
      await dialog.getByText(processed.organization_plan_id, { exact: true }).waitFor()
      await dialog.screenshot({ path: `test-results/native/music-processing-${language}.png`, animations: 'disabled' })
      await page.keyboard.press('Escape')
      assert.deepEqual(
        await execute({ type: 'music_processing_task', args: { task_id: acquisition.task.id } }),
        processed,
      )
    }
    await smokeMusicSubscriptionHistory(page, waitForNative, { acquisition, sources, organization })
    assert.deepEqual(await execute({ type: 'secret_status' }), secrets)
    console.log(
      'PASS: native automatic music policy authorization, completed-download recognition, journaled source-preserving organization/tagging, real receipts, deduplication and bilingual persisted history.',
    )
  } finally {
    const current = await execute({ type: 'music_processing_policy' })
    await execute({
      type: 'save_music_processing_policy',
      args: { policy: previous.policy, expected_revision: current.revision },
    })
    await execute({ type: 'save_settings', args: { settings } })
  }
}
