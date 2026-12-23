import { expect, type Page, test } from '@playwright/test'
import { en, zhHans } from '@/shared/i18n'
import type { CommandPayload, FixtureCommand } from './fixtures'
import { navigate } from './navigate'

async function setup(page: Page, language: 'en' | 'zh-Hans') {
  await page.addInitScript(initializeBackups, language)
  await page.goto('/')
  const c = language === 'en' ? en : zhHans
  const open = () => navigate(page, c.settingsSystem)
  await open()
  return { c, panel: page.getByRole('region', { name: c.databaseBackups, exact: true }), open }
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`backup policy defaults, independent save, conflicts and reload in ${language}`, async ({ page }) => {
    const { c, panel, open } = await setup(page, language)
    await expect(panel.getByText('C:/Profile/backups', { exact: true })).toBeVisible()
    const recovery = panel.getByRole('region', { name: c.backupRecoveryTitle, exact: true })
    const toggle = recovery.getByRole('button', { name: c.backupRecoveryTitle, exact: true })
    await toggle.click()
    await expect(panel.getByText(c.backupRecoveryQuit, { exact: true })).toBeVisible()
    await expect(panel.getByText(c.backupRecoveryInterrupted, { exact: true })).toBeVisible()
    await expect(
      panel.getByText('mpd --profile <profile> recovery restore <review-id> --confirm-offline', { exact: true }),
    ).toBeVisible()
    await recovery.screenshot({
      path: `test-results/ui/backup-recovery-${language}.png`,
      animations: 'disabled',
    })
    await toggle.click()
    await expect(panel.getByRole('checkbox', { name: c.backupEnabled, exact: true })).not.toBeChecked()
    await expect(panel.getByRole('checkbox', { name: c.backupOnUpgrade, exact: true })).toBeChecked()
    await expect(panel.getByRole('textbox', { name: c.backupCron, exact: true })).toHaveValue('0 3 * * *')
    await expect(panel.getByRole('spinbutton', { name: c.backupMaxCount, exact: true })).toHaveValue('30')
    await panel.getByRole('checkbox', { name: c.backupEnabled, exact: true }).check()
    await panel.getByRole('textbox', { name: c.backupCron, exact: true }).fill('')
    await panel.getByRole('spinbutton', { name: c.backupMaxCount, exact: true }).fill('0')
    await panel.getByRole('spinbutton', { name: c.backupRetentionDays, exact: true }).fill('0')
    await panel.getByRole('button', { name: c.backupSave, exact: true }).click()
    await expect(panel.getByRole('status')).toHaveText(c.backupPolicySaved)
    expect(
      await page.evaluate(
        () => window.backups.calls.filter((r) => r.type === 'save_database_backup_policy').at(-1).args.policy,
      ),
    ).toEqual({ enabled: true, on_upgrade: true, cron: '', retention_days: 0, max_count: 0 })
    expect(await page.evaluate(() => window.backups.calls.filter((r) => r.type === 'save_settings'))).toHaveLength(0)
    await panel.getByRole('spinbutton', { name: c.backupMaxCount, exact: true }).fill('9')
    await page.evaluate(() => {
      window.backups.state.revision = 'changed-elsewhere'
    })
    await panel.getByRole('button', { name: c.backupSave, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorBackupConflict)
    await panel.getByRole('button', { name: c.refresh, exact: true }).click()
    await expect(panel.getByRole('spinbutton', { name: c.backupMaxCount, exact: true })).toHaveValue('9')
    await page.evaluate(() => {
      window.backups.failState = true
    })
    await panel.getByRole('button', { name: c.backupReloadPolicy, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorBackupFailed)
    await expect(panel.getByRole('spinbutton', { name: c.backupMaxCount, exact: true })).toHaveValue('9')
    await page.evaluate(() => {
      window.backups.failState = false
    })
    await panel.getByRole('button', { name: c.backupReloadPolicy, exact: true }).click()
    await expect(panel.getByRole('spinbutton', { name: c.backupMaxCount, exact: true })).toHaveValue('0')
    await panel.screenshot({
      path: `test-results/ui/database-backups-${language}.png`,
      animations: 'disabled',
      style: '.fluent-topbar { visibility: hidden }',
    })
    await panel.getByRole('button', { name: c.backupSave, exact: true }).click()
    await expect(panel.getByRole('status')).toHaveText(c.backupPolicySaved)
    await page.reload()
    await open()
    await expect(panel.getByRole('checkbox', { name: c.backupEnabled, exact: true })).toBeChecked()
    await expect(panel.getByRole('spinbutton', { name: c.backupMaxCount, exact: true })).toHaveValue('0')
  })

  test(`backup creation, cancellation, verification, failure preservation and confirmed deletion in ${language}`, async ({
    page,
  }) => {
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    const { c, panel, open } = await setup(page, language)
    const create = panel.getByRole('button', { name: c.backupCreate, exact: true })
    await create.click()
    await expect(create).toBeDisabled()
    await expect(panel.getByRole('button', { name: c.backupSave, exact: true })).toBeDisabled()
    await panel.getByRole('button', { name: c.cancel, exact: true }).click()
    await expect(panel.getByText(c.backupNoArtifacts, { exact: true })).toBeVisible()
    await expect(create).toBeEnabled()
    await create.click()
    await page.evaluate(() => window.backups.finish())
    const record = panel.locator('article')
    await expect(record).toHaveCount(1)
    await record.getByRole('button', { name: c.backupVerify, exact: true }).click()
    await expect(record.getByText(c.backupLastValid, { exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.backups.valid = false
    })
    await record.getByRole('button', { name: c.backupVerify, exact: true }).click()
    await expect(record.getByText(c.backupLastInvalid, { exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.backups.failList = true
    })
    await panel.getByRole('button', { name: c.refresh, exact: true }).click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorBackupDirectory)
    await expect(record).toHaveCount(1)
    await page.evaluate(() => {
      window.backups.failList = false
      window.backups.failStart = true
    })
    await panel.getByRole('button', { name: c.refresh, exact: true }).click()
    await create.click()
    await expect(panel.getByRole('alert')).toHaveText(c.errorBackupFailed)
    await expect(record).toHaveCount(1)
    await page.reload()
    await open()
    await expect(record).toHaveCount(1)
    const deletion = page.getByRole('alertdialog', { name: c.backupDelete, exact: true })
    await record.getByRole('button', { name: c.backupDelete, exact: true }).click()
    await deletion.getByRole('button', { name: c.cancel, exact: true }).click()
    expect(
      await page.evaluate(() => window.backups.calls.filter((r) => r.type === 'delete_database_backup')),
    ).toHaveLength(0)
    await record.getByRole('button', { name: c.backupDelete, exact: true }).click()
    await deletion.getByRole('button', { name: c.backupDelete, exact: true }).click()
    await expect(record).toHaveCount(0)
    expect(
      await page.evaluate(() => window.backups.calls.find((r) => r.type === 'delete_database_backup').args.confirmed),
    ).toBe(true)
    expect(errors).toEqual([])
  })

  test(`portable profile export, reviewed import and stale confirmation in ${language}`, async ({ page }) => {
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    const { c, panel } = await setup(page, language)
    const transfer = panel.getByRole('region', { name: c.profileTransferTitle, exact: true })
    await transfer.getByRole('button', { name: c.profileTransferTitle, exact: true }).click()
    await expect(transfer.getByText(c.profilePrivacyHint, { exact: true })).toBeVisible()

    await transfer.getByRole('button', { name: c.profileExport, exact: true }).click()
    const exported = transfer.getByLabel(c.profileExportData, { exact: true })
    await expect(exported).toHaveValue(/moviepilot fixture export/)
    const download = page.waitForEvent('download')
    await transfer.getByRole('button', { name: c.profileDownload, exact: true }).click()
    expect((await download).suggestedFilename()).toBe('moviepilot-profile.json')

    const payload = await exported.inputValue()
    await transfer
      .getByLabel(c.profileChooseFile, { exact: true })
      .setInputFiles({ name: 'profile.json', mimeType: 'application/json', buffer: Buffer.from(payload) })
    await transfer.getByRole('button', { name: c.profileReview, exact: true }).click()
    const review = transfer.getByRole('region', { name: c.profileReviewTitle, exact: true })
    await expect(review).toContainText(c.profileNewCount)
    await expect(review).toContainText(c.profileReplaceCount)
    const confirmation = review.getByRole('checkbox', {
      name: c.profileConfirmOverwrite.replace('{count}', '1'),
      exact: true,
    })
    const apply = review.getByRole('button', { name: c.profileApply, exact: true })
    await expect(apply).toBeDisabled()
    await transfer.screenshot({
      path: `test-results/ui/profile-transfer-${language}.png`,
      animations: 'disabled',
      style: '.fluent-topbar { visibility: hidden }',
    })

    await confirmation.check()
    await transfer.getByLabel(c.profileChooseFile, { exact: true }).setInputFiles({
      name: 'oversized.json',
      mimeType: 'application/json',
      buffer: Buffer.alloc(8 * 1024 * 1024 + 1),
    })
    await expect(transfer.getByRole('alert')).toBeVisible()
    await expect(review).toHaveCount(0)
    await expect(transfer.getByLabel(c.profileImportData, { exact: true })).toHaveValue('')
    await transfer.getByLabel(c.profileImportData, { exact: true }).fill(`${payload}\n`)
    await expect(review).toHaveCount(0)
    await transfer.getByRole('button', { name: c.profileReview, exact: true }).click()
    await confirmation.check()
    await expect(apply).toBeEnabled()
    await page.evaluate(() => {
      window.backups.profileRevision = 'changed-after-review'
    })
    await apply.click()
    await expect(transfer.getByRole('alert')).toHaveText(c.errorProfileChanged)
    await page.evaluate(() => {
      window.backups.profileRevision = 'profile-review'
    })
    await apply.click()
    await expect(transfer.getByRole('status')).toContainText(
      c.profileImported.replace('{imported}', '1').replace('{replaced}', '1').replace('{total}', '2'),
    )
    const imported = await page.evaluate(() =>
      window.backups.calls.filter((call) => call.type === 'import_profile').at(-1),
    )
    expect(imported?.args).toMatchObject({ revision: 'profile-review', confirmed: true })
    expect(await page.evaluate(() => window.backups.calls.some((call) => call.type === 'get_settings'))).toBe(true)
    expect(errors).toEqual([])
  })
}

test('backup pages correct after deletion and stale state cannot replace a saved policy or remounted panel', async ({
  page,
}) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  const { c, panel, open } = await setup(page, 'en')
  await page.evaluate(() => {
    const f = window.backups
    f.items = Array.from({ length: 21 }, (_, n) => f.artifact(n))
  })
  await panel.getByRole('button', { name: c.refresh, exact: true }).click()
  await expect(panel.locator('article')).toHaveCount(20)
  await panel.getByRole('button', { name: c.nextPage, exact: true }).click()
  await expect(panel.locator('article')).toHaveCount(1)
  await panel.getByRole('button', { name: c.backupDelete, exact: true }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: c.backupDelete, exact: true }).click()
  await expect(panel.locator('article')).toHaveCount(20)
  await expect(panel.getByRole('button', { name: c.nextPage, exact: true })).toHaveCount(0)
  await page.evaluate(() => {
    window.backups.hold = true
  })
  await panel.getByRole('button', { name: c.refresh, exact: true }).click()
  await expect.poll(() => page.evaluate(() => window.backups.pending.length)).toBe(1)
  await panel.getByRole('spinbutton', { name: c.backupMaxCount, exact: true }).fill('7')
  await panel.getByRole('button', { name: c.backupSave, exact: true }).click()
  await expect(panel.getByRole('status')).toHaveText(c.backupPolicySaved)
  await page.evaluate(() => {
    const f = window.backups
    f.pending.splice(0).forEach((done: () => void) => {
      done()
    })
    f.hold = false
  })
  await expect(panel.getByRole('spinbutton', { name: c.backupMaxCount, exact: true })).toHaveValue('7')
  await page.evaluate(() => {
    window.backups.hold = true
  })
  await panel.getByRole('button', { name: c.refresh, exact: true }).click()
  await expect.poll(() => page.evaluate(() => window.backups.pending.length)).toBe(1)
  await navigate(page, c.discover)
  await page.evaluate(() => {
    const f = window.backups
    f.pending.splice(0).forEach((done: () => void) => {
      done()
    })
    f.hold = false
  })
  await open()
  await expect(panel.getByRole('spinbutton', { name: c.backupMaxCount, exact: true })).toHaveValue('7')
  expect(errors).toEqual([])
})

declare global {
  interface Window {
    backups: ReturnType<typeof initializeBackups>
  }
}

function initializeBackups(language: 'en' | 'zh-Hans') {
  Object.defineProperty(window, 'isTauri', { value: true })
  const saved = JSON.parse(sessionStorage.getItem('backup-fixture') || 'null')
  const f = {
    state: saved?.state || {
      policy: { enabled: false, on_upgrade: true, cron: '0 3 * * *', retention_days: 30, max_count: 30 },
      revision: '',
      directory: 'C:\\Profile\\backups',
      next_run: null,
      last_job: null,
      last_result: null,
      error_code: null,
    },
    items: saved?.items || [],
    calls: [] as FixtureCommand[],
    sequence: 0,
    failState: false,
    failList: false,
    failStart: false,
    profileRevision: 'profile-review' as string,
    profileInvalid: false,
    profilePayload: JSON.stringify({
      version: 1,
      schema_version: 1,
      exported_at: '2026-11-01T00:00:00Z',
      documents: [
        { collection: 'settings', id: 'settings', body: { language } },
        { collection: 'rss', id: 'fixture', body: { name: 'moviepilot fixture export' } },
      ],
    }),
    valid: true,
    hold: false,
    pending: [] as Array<() => void>,
    persist() {
      sessionStorage.setItem('backup-fixture', JSON.stringify({ state: this.state, items: this.items }))
    },
    artifact(n: number) {
      return {
        name: `moviepilot-desktop-manual-20261024T010000000Z-00000000-0000-4000-8000-${String(n).padStart(12, '0')}.mpbak`,
        created_at: '2026-10-24T01:00:00Z',
        size: 8192,
        trigger: 'manual',
      }
    },
    finish() {
      const artifact = this.artifact(++this.sequence)
      this.items.unshift(artifact)
      this.state.last_job.state = 'completed'
      this.state.last_result = { artifact, pruned: 0, retention_error: null }
      this.persist()
    },
  }
  Object.assign(window, { backups: f })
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
        const request = structuredClone(payload.command)
        f.calls.push(request)
        const { type, args } = request
        switch (type) {
          case 'get_settings':
            return { language, theme: language === 'en' ? 'light' : 'dark', path_mappings: [] }
          case 'secret_status':
            return {}
          case 'dashboard':
            return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
          case 'database_backup_state': {
            if (f.failState) throw { code: 'backup_failed' }
            const result = structuredClone(f.state)
            if (f.hold) return new Promise((resolve) => f.pending.push(() => resolve(result)))
            return result
          }
          case 'database_backups': {
            if (f.failList) throw { code: 'backup_directory' }
            return {
              items: structuredClone(f.items.slice((args.page - 1) * 20, args.page * 20)),
              total: f.items.length,
              page: args.page,
            }
          }
          case 'save_database_backup_policy': {
            if (args.revision !== f.state.revision)
              throw { code: 'backup_conflict', message: 'Do not expose private details' }
            f.state.policy = args.policy
            f.state.revision = `revision-${++f.sequence}`
            f.state.next_run = args.policy.enabled && args.policy.cron ? '2026-10-25T03:00:00Z' : null
            f.persist()
            return structuredClone(f.state)
          }
          case 'start_database_backup': {
            if (f.failStart) throw { code: 'backup_failed' }
            f.state.last_job = { id: `job-${++f.sequence}`, kind: 'database_backup', state: 'running' }
            f.persist()
            return structuredClone(f.state.last_job)
          }
          case 'cancel_job': {
            if (args.id !== f.state.last_job.id) throw { code: 'not_cancellable' }
            f.state.last_job.state = 'cancelled'
            f.state.error_code = 'cancelled'
            f.persist()
            return null
          }
          case 'verify_database_backup':
            return { valid: f.valid, method: 'fjall_schema_check', schema_version: f.valid ? 1 : null }
          case 'delete_database_backup':
            f.items = f.items.filter((item) => item.name !== args.name)
            f.persist()
            return null
          case 'export_profile':
            return f.profilePayload
          case 'preview_profile_import': {
            let imported: { documents: unknown[] }
            try {
              imported = JSON.parse(args.payload)
            } catch {
              throw { code: 'profile_export', message: 'Private fixture detail' }
            }
            if (f.profileInvalid || !Array.isArray(imported.documents))
              throw { code: 'profile_export', message: 'Private fixture detail' }
            return {
              entries: imported.documents,
              new_count: 1,
              replace_count: 1,
              revision: f.profileRevision,
            }
          }
          case 'import_profile':
            if (!args.confirmed) throw { code: 'profile_confirmation', message: 'Confirmation required' }
            if (args.revision !== f.profileRevision) throw { code: 'profile_changed', message: 'Review is stale' }
            return { imported: 1, replaced: 1, total: 2 }
          default:
            return []
        }
      },
    },
  })

  return f
}
