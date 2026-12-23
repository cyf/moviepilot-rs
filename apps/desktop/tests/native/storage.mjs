import assert from 'node:assert/strict'
import { access, mkdir, mkdtemp, readFile, realpath, rm, rmdir, stat, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { smokeArtwork } from './artwork.mjs'
import { runNativeSmoke } from './harness.mjs'
import { navigate } from './navigate.mjs'

// Uses real IPC and disposable files outside the engine profile. No provider
// credentials or existing media are changed. Both entry points restore settings.
export async function smokeStorage(page, waitForNative) {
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
  const previous = await execute({ type: 'get_settings' })
  const scope = await realpath(await mkdtemp(join(tmpdir(), 'moviepilot-storage-native-')))
  const library = join(scope, '媒体库')
  const downloads = join(scope, 'downloads')
  const missing = join(scope, 'missing')
  const outside = join(scope, 'outside')
  const link = join(library, 'outside-link')
  const jobs = []
  let linked = false
  try {
    await mkdir(library)
    await mkdir(downloads)
    await mkdir(outside)
    await writeFile(join(outside, 'sentinel.txt'), 'outside link target preserved')
    await writeFile(join(downloads, 'mapped.txt'), 'mapped local download')
    await writeFile(join(library, '.hidden.txt'), 'hidden file preserved')
    await symlink(outside, link, process.platform === 'win32' ? 'junction' : 'dir')
    linked = true
    for (const language of ['en', 'zh-Hans']) {
      const english = language === 'en'
      const labels = english
        ? {
            storage: 'Library & storage',
            root: 'Storage root',
            create: 'New folder',
            folder: 'Folder name',
            rename: 'Rename',
            newName: 'New name',
            save: 'Save changes',
            remove: 'Delete',
            confirm: 'Permanently delete these reviewed entries',
            cancel: 'Cancel',
            exists: 'That name already exists. Choose another name.',
            hidden: 'Show hidden',
            completed: 'Completed',
            transfer: 'Transfer file',
            target: 'Destination root',
            fileName: 'Destination file name',
            reviewTransfer: 'Review transfer',
            copy: 'Copy',
            library: 'Library',
          }
        : {
            storage: '媒体库与存储',
            root: '存储根目录',
            create: '新建文件夹',
            folder: '文件夹名称',
            rename: '重命名',
            newName: '新名称',
            save: '保存设置',
            remove: '删除',
            confirm: '永久删除已审核的条目',
            cancel: '取消',
            exists: '此名称已存在，请选择其他名称。',
            hidden: '显示隐藏文件',
            completed: '已完成',
            transfer: '传输文件',
            target: '目标存储位置',
            fileName: '目标文件名',
            reviewTransfer: '审核传输',
            copy: '复制',
            library: '媒体库',
          }
      const sourceName = `${language}-source.mkv`
      const destinationName = `${language}-existing.mkv`
      const renamedName = `${language}-renamed.mkv`
      const folderName = `${language}-新建目录`
      await writeFile(join(library, sourceName), 'original source bytes')
      await writeFile(join(library, destinationName), 'existing destination bytes')
      await execute({
        type: 'save_settings',
        args: {
          settings: {
            ...previous,
            language,
            theme: english ? 'light' : 'dark',
            library_path: library,
            download_directory: '/native-remote-only',
            path_mappings: [
              { remote: '/native-downloads', local: downloads },
              { remote: '/missing-downloads', local: missing },
            ],
          },
        },
      })
      await page.reload()
      await navigate(page, labels.storage)
      assert.equal(await page.locator('html').getAttribute('data-theme'), english ? 'light' : 'dark')
      assert.equal(await page.locator('html').getAttribute('lang'), language)
      const roots = await execute({ type: 'storage_roots' })
      const root = roots.find((item) => item.id === 'library')
      assert(root?.available)
      assert(roots.some((item) => item.path === downloads && item.available))
      assert(roots.some((item) => item.path === missing && !item.available))
      assert(!roots.some((item) => item.path === '/native-remote-only'))
      const selector = page.getByRole('combobox', { name: labels.root, exact: true })
      assert.equal(await selector.locator('option[value="download:legacy:1"]').isDisabled(), true)
      await selector.selectOption('download:legacy:0')
      await page.locator('.storage-table').getByText('mapped.txt', { exact: true }).waitFor()
      await selector.selectOption(root.id)
      const table = page.locator('.storage-table')
      const row = (name) => table.getByRole('row').filter({ has: page.getByText(name, { exact: true }) })
      await row(sourceName).waitFor()
      assert.equal(await row('.hidden.txt').count(), 0)
      await page.getByLabel(labels.hidden, { exact: true }).check()
      await row('.hidden.txt').waitFor()
      assert.equal(
        await row('outside-link').getByRole('button', { name: labels.rename, exact: true }).isEnabled(),
        false,
      )
      assert.equal(
        await row('outside-link').getByRole('button', { name: labels.remove, exact: true }).isEnabled(),
        false,
      )
      assert.equal(
        await rejected({ type: 'storage_list', args: { request: { root_id: root.id, path: 'outside-link' } } }),
        'storage_link',
      )
      assert.equal(
        await rejected({ type: 'storage_list', args: { request: { root_id: 'download:legacy:1' } } }),
        'storage_unavailable',
      )
      await page.getByRole('button', { name: labels.create, exact: true }).click()
      let dialog = page.getByRole('dialog')
      await dialog.getByLabel(labels.folder, { exact: true }).fill(folderName)
      await dialog.getByRole('button', { name: labels.save, exact: true }).click()
      await row(folderName).waitFor()
      assert((await stat(join(library, folderName))).isDirectory())
      await row(sourceName).getByRole('button', { name: labels.rename, exact: true }).click()
      dialog = page.getByRole('dialog')
      await dialog.getByLabel(labels.newName, { exact: true }).fill(destinationName)
      await dialog.getByRole('button', { name: labels.save, exact: true }).click()
      await dialog.getByRole('alert').getByText(labels.exists, { exact: true }).waitFor()
      assert.equal(await readFile(join(library, sourceName), 'utf8'), 'original source bytes')
      assert.equal(await readFile(join(library, destinationName), 'utf8'), 'existing destination bytes')
      await dialog.getByLabel(labels.newName, { exact: true }).fill(renamedName)
      await dialog.getByRole('button', { name: labels.save, exact: true }).click()
      await row(renamedName).waitFor()
      assert.equal(await readFile(join(library, renamedName), 'utf8'), 'original source bytes')
      await assert.rejects(access(join(library, sourceName)), { code: 'ENOENT' })

      const copyName = `${language}-copied.mkv`
      const jobsBeforeTransfer = new Set((await execute({ type: 'jobs' })).map((job) => job.id))
      await row(renamedName).getByRole('button', { name: labels.transfer, exact: true }).click()
      dialog = page.getByRole('dialog', { name: labels.transfer })
      const target = dialog.getByRole('combobox', { name: labels.target, exact: true })
      assert.equal(
        (await target.locator('option[value="library"]').textContent()).trim(),
        `${labels.library} · ${root.path.replaceAll('\\', '/')}`,
      )
      await target.selectOption('download:legacy:0')
      await dialog.getByLabel(labels.fileName, { exact: true }).fill(copyName)
      await dialog.getByRole('button', { name: labels.reviewTransfer, exact: true }).click()
      await dialog.getByRole('status').filter({ hasText: copyName }).waitFor()
      await dialog.getByRole('button', { name: labels.copy, exact: true }).click()
      let transfer
      await waitForNative(async () => {
        transfer = (await execute({ type: 'jobs' })).find(
          (job) => job.kind === 'storage_transfer' && !jobsBeforeTransfer.has(job.id),
        )
        if (transfer && ['failed', 'cancelled', 'interrupted'].includes(transfer.state))
          throw new Error(JSON.stringify(transfer))
        return transfer?.state === 'completed'
      }, 'Native reviewed file transfer did not complete')
      jobs.push(transfer.id)
      assert.equal(await readFile(join(downloads, copyName), 'utf8'), 'original source bytes')
      assert.equal(await readFile(join(library, renamedName), 'utf8'), 'original source bytes')

      if (english) {
        const runAction = async (name, action) => {
          const workflow = await execute({
            type: 'save_workflow',
            args: {
              workflow: {
                id: '',
                name,
                enabled: true,
                trigger: { kind: 'manual' },
                edges: [],
                nodes: [{ id: 'action', name, action, join: 'all', max_attempts: 1, retry_delay_seconds: 0 }],
              },
            },
          })
          const started = await execute({ type: 'start_workflow', args: { id: workflow.id } })
          let finished
          await waitForNative(async () => {
            finished = await execute({ type: 'workflow_run', args: { id: started.id } })
            if (['queued', 'running'].includes(finished.state)) return false
            assert.equal(finished.state, 'completed', JSON.stringify(finished))
            return true
          }, name)
          return finished.nodes[0].output.value
        }
        const scan = await runAction('Find files in native storage', {
          kind: 'scan_storage',
          request: { root_id: root.id },
        })
        const source = scan.files.find((file) => file.path === renamedName)
        assert(source?.revision)
        const targetRoot = roots.find((item) => item.id === 'download:legacy:0')
        const workflowCopy = 'native-workflow-copy.mkv'
        const review = await execute({
          type: 'preview_storage_transfer',
          args: {
            request: {
              source,
              target: { root_id: targetRoot.id, root_revision: targetRoot.revision, directory: '', name: workflowCopy },
              mode: 'copy',
            },
          },
        })
        const copy = await runAction('Copy reviewed file through workflow', { kind: 'transfer_storage', review })
        jobs.push(copy.job_id)
        assert.equal(await readFile(join(downloads, workflowCopy), 'utf8'), 'original source bytes')
        assert.equal(await readFile(join(library, renamedName), 'utf8'), 'original source bytes')
      }

      const nested = join(library, folderName, 'nested')
      await mkdir(nested)
      await writeFile(join(nested, 'reviewed.txt'), 'reviewed deletion bytes')
      await page.reload()
      await navigate(page, labels.storage)
      await selector.selectOption(root.id)
      const folderTransferLabel = language === 'en' ? 'Transfer folder' : '传输文件夹'
      const folderCopy = `${language}-copied-folder`
      await row(folderName).getByRole('button', { name: folderTransferLabel, exact: true }).click()
      dialog = page.getByRole('dialog', { name: folderTransferLabel })
      await dialog.getByRole('combobox', { name: labels.target, exact: true }).selectOption('download:legacy:0')
      await dialog
        .getByLabel(language === 'en' ? 'Destination folder name' : '目标文件夹名称', { exact: true })
        .fill(folderCopy)
      await dialog.getByRole('button', { name: labels.reviewTransfer, exact: true }).click()
      await dialog.getByRole('status').filter({ hasText: folderCopy }).waitFor()
      await dialog.getByRole('button', { name: labels.copy, exact: true }).click()
      let folderJob
      await waitForNative(async () => {
        folderJob = (await execute({ type: 'jobs' })).find(
          (job) => job.kind === 'storage_transfer' && job.title === folderCopy,
        )
        if (folderJob && ['failed', 'cancelled', 'interrupted'].includes(folderJob.state))
          throw new Error(JSON.stringify(folderJob))
        return folderJob?.state === 'completed'
      }, 'Native reviewed folder transfer did not complete')
      jobs.push(folderJob.id)
      assert.equal(
        await readFile(join(downloads, folderCopy, 'nested', 'reviewed.txt'), 'utf8'),
        'reviewed deletion bytes',
      )
      const review = await execute({
        type: 'preview_storage_delete',
        args: { request: { root_id: root.id, path: folderName } },
      })
      assert.equal(review.files, 1)
      assert.equal(review.directories, 2)
      assert.equal(review.bytes, Buffer.byteLength('reviewed deletion bytes'))
      assert.equal(
        await rejected({
          type: 'delete_storage_entry',
          args: {
            request: {
              root_id: review.root_id,
              root_revision: review.root_revision,
              path: review.path,
              revision: review.revision,
              confirmed: false,
            },
          },
        }),
        'storage_confirmation',
      )
      await row(folderName).getByRole('button', { name: labels.remove, exact: true }).click()
      dialog = page.locator('.storage-operation-dialog')
      await dialog.getByText(labels.confirm, { exact: true }).waitFor()
      const submitDeletion = dialog.locator('button[type="submit"]')
      assert.equal(await submitDeletion.isEnabled(), false)
      await dialog.getByText(labels.cancel, { exact: true }).click()
      assert.equal(await readFile(join(nested, 'reviewed.txt'), 'utf8'), 'reviewed deletion bytes')
      const before = (await execute({ type: 'jobs' })).map((job) => job.id)
      await row(folderName).getByRole('button', { name: labels.remove, exact: true }).click()
      await dialog.getByText(labels.confirm, { exact: true }).click()
      await submitDeletion.click()
      let deletion
      await waitForNative(async () => {
        deletion = (await execute({ type: 'jobs' })).find(
          (job) => job.kind === 'storage_delete' && !before.includes(job.id),
        )
        if (deletion && ['failed', 'cancelled', 'interrupted'].includes(deletion.state))
          throw new Error(JSON.stringify(deletion))
        return deletion?.state === 'completed'
      }, 'Native reviewed file deletion did not complete')
      jobs.push(deletion.id)
      await assert.rejects(access(join(library, folderName)), { code: 'ENOENT' })
      await page.locator('.storage-job').getByText(labels.completed, { exact: true }).waitFor()
      await row(renamedName).waitFor()
      assert.equal(await row(folderName).count(), 0)
      assert.equal(await readFile(join(library, destinationName), 'utf8'), 'existing destination bytes')
      assert.equal(await readFile(join(outside, 'sentinel.txt'), 'utf8'), 'outside link target preserved')
      await page.screenshot({
        path: `test-results/native/storage-${language}-${english ? 'light' : 'dark'}.png`,
        animations: 'disabled',
      })
    }
    await page.reload()
    await navigate(page, '媒体库与存储')
    const persisted = await execute({ type: 'jobs' })
    for (const id of jobs) assert.equal(persisted.find((job) => job.id === id)?.state, 'completed')
    console.log(
      'PASS: native storage roots and missing mappings, hidden files, blocked junction traversal, real folder creation, rename collision preservation, confirmed recursive deletion, durable jobs and bilingual light/dark UI.',
    )
  } finally {
    try {
      await execute({ type: 'save_settings', args: { settings: previous } })
    } finally {
      // Remove the known junction itself before recursively cleaning our fixture.
      if (linked) await rmdir(link)
      await rm(scope, { recursive: true, force: true })
    }
  }
}

// Run directly for a focused check with the same isolated process lifecycle as
// the full native harness: node tests/native/storage.mjs (from apps/desktop).
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  await runNativeSmoke(
    async (page, waitForNative) => {
      await smokeStorage(page, waitForNative)
      await smokeArtwork(page)
    },
    { prefix: 'storage' },
  )
