import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { copyFile, cp, mkdir, readFile, rename, writeFile } from 'node:fs/promises'
import { createServer } from 'node:net'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { connectToCef, selectLocalServer } from './cef.mjs'
import { runNativeSmoke } from './harness.mjs'
import { cliExecutable, daemonStatus, runMpd, stopDaemon, terminateGui } from './interfaces.mjs'

// Recovery runs through mpd. All mutations
// below are restricted to this native smoke test's temporary profile tree.
export async function smokeOfflineRecovery(page, root, executable, stopOriginal, waitForNative) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const previousJob = (await execute({ type: 'database_backup_state' })).last_job?.id
  const job = await execute({ type: 'start_database_backup' })
  assert.notEqual(job.id, previousJob)
  await waitForNative(async () => {
    const state = await execute({ type: 'database_backup_state' })
    return state.last_job?.id === job.id && state.last_job.state === 'completed'
  }, 'Recovery fixture snapshot did not finish')
  const artifact = (await execute({ type: 'database_backup_state' })).last_result.artifact
  const profile = join(root, 'Recovery 电影'),
    active = join(profile, 'moviepilot.db')
  await mkdir(join(profile, 'backups'), { recursive: true })
  const snapshot = join(profile, 'backups', artifact.name)
  await copyFile(join(root, 'backups', artifact.name), snapshot)
  const media = join(profile, 'source.mkv')
  await writeFile(media, 'preserved recovery media')
  const hash = async (path) =>
    createHash('sha256')
      .update(await readFile(path))
      .digest('hex')
  const sourceHash = await hash(snapshot)
  const run = async (args, code = 0, target = profile) => {
    const result = await runMpd(target, ['recovery', ...args], '', 90000)
    assert.equal(result.code, code, `${args.join(' ')}: ${result.stderr} ${result.stdout}`)
    const response = JSON.parse(result.stdout.trim())
    assert.equal(response.ok, code === 0)
    return code === 0 ? response.data : response.error
  }
  const markerPath = join(active, 'fixture-marker')
  const edit = (value) => writeFile(markerPath, value)
  const marker = () => readFile(markerPath, 'utf8')
  const fingerprint = async () => (await run(['preview', artifact.name])).current.database
  assert.equal((await run(['status'], 2, root)).code, 'restore_busy')
  assert.equal((await run(['preview', artifact.name], 2, root)).code, 'restore_busy')
  await stopOriginal()
  assert.equal((await run(['list'])).total, 1)
  const verification = await run(['verify', artifact.name])
  assert.equal(verification.valid, true)
  const initial = await run(['preview', artifact.name])
  assert.equal((await run(['restore', initial.id, '--confirm-offline'])).state, 'restored')
  const publishedTree = join(profile, 'fixture-published.db')
  await cp(active, publishedTree, { recursive: true, force: false, errorOnExist: true })
  await edit('newer local state')
  const review = await run(['preview', artifact.name])
  assert.equal(review.schema_version, verification.schema_version)
  assert.equal(review.snapshot.sha256, sourceHash)
  assert.equal((await run(['restore', review.id], 2)).code, 'restore_confirmation')
  assert.deepEqual(await fingerprint(), review.current.database)
  const restored = await run(['restore', review.id, '--confirm-offline'])
  assert.equal(restored.state, 'restored')
  await assert.rejects(marker(), { code: 'ENOENT' })
  assert.equal(
    await readFile(join(restored.preserved_directory, 'before.db', 'fixture-marker'), 'utf8'),
    'newer local state',
  )
  assert.equal(await hash(snapshot), sourceHash)
  await edit('changed after completion')
  const afterCompletion = await fingerprint()
  assert.deepEqual(await run(['restore', review.id, '--confirm-offline']), restored)
  assert.deepEqual(await fingerprint(), afterCompletion)
  const stale = await run(['preview', artifact.name])
  await edit('changed after preview')
  assert.equal((await run(['restore', stale.id, '--confirm-offline'], 2)).code, 'restore_changed')
  assert.equal(await marker(), 'changed after preview')

  const pending = async () => {
    const review = await run(['preview', artifact.name])
    const operation = join(profile, 'recovery', review.id)
    await mkdir(operation)
    await cp(active, join(operation, 'before.db'), { recursive: true, force: false, errorOnExist: true })
    await writeFile(join(profile, 'recovery', 'pending.json'), JSON.stringify({ review, phase: 'publishing' }))
    return review
  }
  const interrupted = await pending()
  await edit('interrupted replacement bytes')

  // Reopen the restored profile in the CEF host and a separate daemon. The snapshot's own
  // running backup job must recover as interrupted, with no replayed backup.
  const socket = createServer()
  await new Promise((resolve) => socket.listen(0, '127.0.0.1', resolve))
  const port = socket.address().port
  await new Promise((resolve) => socket.close(resolve))
  const app = spawn(executable, [], {
    windowsHide: true,
    stdio: 'pipe',
    env: {
      ...process.env,
      MOVIEPILOT_TEST_DATA_DIR: profile,
      MOVIEPILOT_TEST_DEBUG_PORT: String(port),
    },
  })
  let browser,
    output = '',
    failure,
    spawnError
  app.stdout.on('data', (data) => (output += data))
  app.stderr.on('data', (data) => (output += data))
  app.on('error', (error) => {
    spawnError = error
    output += error.message
  })
  try {
    const connection = await connectToCef(port, () => {
      if (spawnError) throw spawnError
      if (app.exitCode !== null || app.signalCode !== null) throw Error(`Restored desktop exited: ${output}`)
    })
    browser = connection.browser
    const { page: restoredPage } = connection
    await selectLocalServer(restoredPage)
    const alert = restoredPage.locator('.startup').getByRole('alert')
    await alert.waitFor({ timeout: 10000 })
    assert.match(await alert.textContent(), /database recovery is incomplete|数据库恢复尚未完成/i)
    assert.equal(await restoredPage.locator('.app-shell').count(), 0)
    const startupFailure = JSON.parse(await readFile(join(profile, 'run', 'startup-failure.json'), 'utf8'))
    assert.equal(startupFailure.code, 'restore_pending')
    assert(Number.isInteger(startupFailure.pid) && startupFailure.pid > 0)
    assert.notEqual(startupFailure.pid, app.pid)
    assert.equal((await daemonStatus(profile)).state, 'stopped')
    assert.equal((await run(['status'])).pending.review.id, interrupted.id)
    assert.equal((await run(['recover', '--finish', '--confirm-offline'], 2)).code, 'restore_pending')
    assert.equal((await run(['recover', '--rollback'], 2)).code, 'restore_confirmation')
    const rolledBack = await run(['recover', '--rollback', '--confirm-offline'])
    assert.equal(rolledBack.state, 'rolled_back')
    assert.deepEqual(await fingerprint(), interrupted.current.database)
    assert.equal(await marker(), 'changed after preview')
    const published = await pending()
    await rename(active, join(profile, 'fixture-before-finish.db'))
    await cp(publishedTree, active, { recursive: true, force: false, errorOnExist: true })
    assert.equal((await run(['recover', '--finish', '--confirm-offline'])).state, 'restored')
    assert.equal((await run(['status'])).pending, null)
    assert.equal((await run(['restore', published.id, '--confirm-offline'])).state, 'restored')
    await assert.rejects(marker(), { code: 'ENOENT' })
    assert.equal(await readFile(media, 'utf8'), 'preserved recovery media')
    assert.equal(await hash(snapshot), sourceHash)
    await selectLocalServer(restoredPage)
    await restoredPage.locator('.app-shell').waitFor()
    const daemon = await daemonStatus(profile)
    assert.equal(daemon.state, 'running')
    assert.notEqual(daemon.pid, app.pid)
    const state = await restoredPage.evaluate(async () =>
      window.__TAURI_INTERNALS__.invoke('execute', {
        generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
        command: { type: 'database_backup_state' },
      }),
    )
    assert.equal(state.last_job.id, job.id)
    assert.equal(state.last_job.state, 'interrupted')
    assert.equal(
      (
        await restoredPage.evaluate(async () =>
          window.__TAURI_INTERNALS__.invoke('execute', {
            generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
            command: { type: 'database_backups', args: { page: 1 } },
          }),
        )
      ).total,
      1,
    )
    assert(
      await restoredPage.evaluate(async () =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'get_settings' },
        }),
      ),
    )
    console.log(
      'PASS: shipped recovery CLI JSON, real cross-process live-profile exclusion, Unicode profile paths, reviewed/confirmed restore, preserved originals, stale-review rejection, consumed-review idempotency, blocked interrupted startup, explicit finish/rollback and actual native restart without backup replay or OS-vault fixture writes.',
    )
  } catch (error) {
    failure = error
  } finally {
    await browser?.close().catch(() => {})
    try {
      await terminateGui(app)
    } catch (error) {
      console.error('Restored GUI cleanup failed:', error)
      failure ??= error
    }
    try {
      await stopDaemon(profile)
    } catch (error) {
      console.error('Restored isolated daemon cleanup failed:', error)
      failure ??= error
    }
  }
  if (failure) throw failure
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const executable = process.env.MOVIEPILOT_NATIVE_SMOKE_EXECUTABLE ?? join(cliExecutable, '..', 'mpg.exe')
  await runNativeSmoke(
    (page, waitForNative, profile, stopGui) =>
      smokeOfflineRecovery(
        page,
        profile,
        executable,
        async () => {
          await stopGui()
          await stopDaemon(profile)
        },
        waitForNative,
      ),
    { prefix: 'recovery' },
  )
}
