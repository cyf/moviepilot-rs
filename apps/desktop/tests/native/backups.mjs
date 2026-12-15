import assert from 'node:assert/strict'
import { mkdir, readFile, rename, rmdir, symlink, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { runNativeSmoke } from './harness.mjs'
import { navigate } from './navigate.mjs'

// These snapshots and filesystem guards belong exclusively to the temporary smoke profile.
export async function smokeDatabaseBackups(page, root, waitForNative) {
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
  const original = await execute({ type: 'database_backup_state' })
  assert.equal(original.policy.enabled, false)
  assert.equal(original.policy.on_upgrade, true)
  assert.equal(original.policy.cron, '0 3 * * *')
  const source = join(root, 'backup-source.mkv')
  await writeFile(source, 'unchanged native media')
  const names = []
  try {
    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      await execute({
        type: 'save_settings',
        args: { settings: { ...settings, language, theme: english ? 'light' : 'dark' } },
      })
      await page.reload()
      await navigate(page, english ? 'System & backups' : '系统与备份')
      const panel = page.getByRole('region', { name: english ? 'Database backups' : '数据库备份', exact: true })
      const create = panel.getByRole('button', {
        name: english ? 'Create database backup' : '立即备份数据库',
        exact: true,
      })
      const previousJob = (await execute({ type: 'database_backup_state' })).last_job?.id
      await create.click()
      await waitForNative(async () => {
        const job = (await execute({ type: 'database_backup_state' })).last_job
        return job?.id !== previousJob && job?.state === 'completed'
      }, 'Native backup did not complete')
      const state = await execute({ type: 'database_backup_state' })
      const artifact = state.last_result.artifact
      assert(!names.includes(artifact.name))
      names.push(artifact.name)
      assert.equal(artifact.trigger, 'manual')
      assert.equal(state.error_code, null)
      const path = join(root, 'backups', artifact.name)
      const snapshot = await readFile(path)
      assert.deepEqual(snapshot.subarray(0, 4), Buffer.from([0x50, 0x4b, 0x03, 0x04]))
      assert.equal(snapshot.length, artifact.size)
      const verification = await execute({ type: 'verify_database_backup', args: { name: artifact.name } })
      assert.equal(verification.valid, true)
      assert.equal(verification.method, 'fjall_schema_check')
      assert(verification.schema_version > 0)
      await panel.getByRole('button', { name: english ? 'Refresh' : '刷新', exact: true }).click()
      const row = panel.locator('article').filter({ hasText: artifact.name })
      await row.getByRole('button', { name: english ? 'Verify integrity' : '校验完整性', exact: true }).click()
      await row.getByText(english ? 'Last check: integrity passed' : '上次校验：完整性通过', { exact: true }).waitFor()
      assert.equal(
        await rejected({ type: 'delete_database_backup', args: { name: artifact.name, confirmed: false } }),
        'backup_confirmation',
      )
      assert.equal(
        await rejected({ type: 'verify_database_backup', args: { name: `../${artifact.name}` } }),
        'backup_name',
      )
      if (!english) {
        await writeFile(path, 'corrupt fixture snapshot')
        await row.getByRole('button', { name: '校验完整性', exact: true }).click()
        await row.getByText('上次校验：快照无效或不受支持', { exact: true }).waitFor()
      }
      await panel
        .getByRole('button', { name: english ? 'Offline database recovery' : '离线数据库恢复', exact: true })
        .click()
      await panel.screenshot({
        path: `test-results/native/backups-${language}-${english ? 'light' : 'dark'}.png`,
        animations: 'disabled',
      })
      assert.equal(await readFile(source, 'utf8'), 'unchanged native media')

      const transferName = english ? 'Portable profile state' : '可移植配置状态'
      const transfer = panel.getByRole('region', { name: transferName, exact: true })
      await transfer.getByRole('button', { name: transferName, exact: true }).click()
      await transfer
        .getByRole('button', {
          name: english ? 'Export profile state' : '导出配置状态',
          exact: true,
        })
        .click()
      const exported = transfer.getByLabel(english ? 'Exported profile JSON' : '已导出的配置 JSON', {
        exact: true,
      })
      await exported.waitFor()
      const payload = await exported.inputValue()
      const beforeImport = await execute({ type: 'get_settings' })
      await transfer.getByLabel(english ? 'Profile JSON to review' : '待审核的配置 JSON', { exact: true }).fill(payload)
      await transfer
        .getByRole('button', {
          name: english ? 'Review profile import' : '预览配置导入',
          exact: true,
        })
        .click()
      const review = transfer.getByRole('region', {
        name: english ? 'Review profile replacement' : '核对配置替换',
        exact: true,
      })
      await review.waitFor()
      await execute({
        type: 'save_settings',
        args: {
          settings: {
            ...beforeImport,
            subtitle_default_language: `stale-${language}`,
          },
        },
      })
      await review.getByRole('checkbox').check()
      await review
        .getByRole('button', {
          name: english ? 'Apply reviewed profile import' : '应用已审核的配置导入',
          exact: true,
        })
        .click()
      await transfer
        .getByText(
          english
            ? 'Profile settings changed after this review. Review the current profile import again before applying it.'
            : '审核后配置已发生变化，请重新预览当前配置再应用。',
          { exact: true },
        )
        .waitFor()
      await transfer
        .getByRole('button', {
          name: english ? 'Review profile import' : '预览配置导入',
          exact: true,
        })
        .click()
      await review.getByRole('checkbox').check()
      await transfer.screenshot({
        path: `test-results/native/profile-transfer-${language}-${english ? 'light' : 'dark'}.png`,
        animations: 'disabled',
      })
      await review
        .getByRole('button', {
          name: english ? 'Apply reviewed profile import' : '应用已审核的配置导入',
          exact: true,
        })
        .click()
      await transfer
        .getByRole('status')
        .filter({ hasText: english ? 'Imported' : '已导入' })
        .waitFor()
      assert.equal(
        (await execute({ type: 'get_settings' })).subtitle_default_language,
        beforeImport.subtitle_default_language,
      )
    }
    let state = await execute({ type: 'database_backup_state' })
    await execute({
      type: 'save_database_backup_policy',
      args: {
        policy: { ...state.policy, enabled: true, cron: '', max_count: 0, retention_days: 0 },
        revision: state.revision,
      },
    })
    assert.equal(
      await rejected({ type: 'save_database_backup_policy', args: { policy: state.policy, revision: state.revision } }),
      'backup_conflict',
    )
    await page.reload()
    state = await execute({ type: 'database_backup_state' })
    assert.equal(state.policy.enabled, true)
    assert.equal(state.policy.max_count, 0)
    assert.equal(state.next_run, null)

    // Windows junctions must not redirect listing, integrity checks or deletion outside the manager.
    const directory = join(root, 'backups'),
      savedDirectory = join(root, 'backup-smoke-saved')
    const outside = join(root, 'backup-smoke-outside'),
      marker = join(outside, names[0])
    await mkdir(outside)
    await writeFile(marker, 'untouched outside file')
    await rename(directory, savedDirectory)
    let linked = false
    try {
      await symlink(outside, directory, 'junction')
      linked = true
      assert.equal(await rejected({ type: 'database_backups', args: { page: 1 } }), 'backup_directory')
      assert.equal(await rejected({ type: 'verify_database_backup', args: { name: names[0] } }), 'backup_directory')
      assert.equal(
        await rejected({ type: 'delete_database_backup', args: { name: names[0], confirmed: true } }),
        'backup_directory',
      )
      assert.equal(await readFile(marker, 'utf8'), 'untouched outside file')
    } finally {
      if (linked) await rmdir(directory)
      await rename(savedDirectory, directory)
    }
    for (const name of names) await execute({ type: 'delete_database_backup', args: { name, confirmed: true } })
    assert.equal((await execute({ type: 'database_backups', args: { page: 1 } })).total, 0)
    assert.equal((await execute({ type: 'get_settings' })).library_path, settings.library_path)
    console.log(
      'PASS: native Fjall snapshots, schema verification, bilingual integrity UI, portable profile export/import, corrupt snapshot rejection, deletion consent, policy persistence and Windows junction guards.',
    )
  } finally {
    const state = await execute({ type: 'database_backup_state' })
    await execute({ type: 'save_database_backup_policy', args: { policy: original.policy, revision: state.revision } })
    await execute({ type: 'save_settings', args: { settings } })
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  await runNativeSmoke((page, waitForNative, profile) => smokeDatabaseBackups(page, profile, waitForNative), {
    prefix: 'backups',
  })
