import assert from 'node:assert/strict'
import { mkdir, mkdtemp, readdir, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { navigate } from './navigate.mjs'

// Native drivers run directly in node. These checks never open or write a
// provider credential: online identity/transfer contracts use Rust memory vaults.
export async function smokeIntake(page, waitForNative) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const previous = await execute({ type: 'get_settings' })
  const scope = await mkdtemp(join(tmpdir(), 'moviepilot-intake-native-'))
  const incoming = join(scope, 'incoming')
  const destination = join(scope, 'destination')
  let source
  await mkdir(incoming)
  await mkdir(destination)
  await writeFile(join(incoming, 'Native.Intake.2026.mkv'), 'preserved local intake bytes')
  await writeFile(join(incoming, 'Unfinished.mkv.part'), 'growing temporary bytes')
  const entries = () => execute({ type: 'intake_entries', args: { request: { source_id: source.id } } })
  const scan = async () => {
    const job = await execute({
      type: 'start_intake_scan',
      args: { request: { source_id: source.id, import_existing: true } },
    })
    await waitForNative(async () => {
      const current = (await execute({ type: 'jobs' })).find((item) => item.id === job.id)
      if (current?.state === 'failed') throw Error(JSON.stringify(current))
      return current?.state === 'completed'
    }, 'Native intake scan did not complete')
  }
  try {
    await execute({ type: 'save_settings', args: { settings: { ...previous, language: 'en', theme: 'light' } } })
    await page.locator('.nav-item[data-page="intake"][aria-label="Local intake"]').waitFor({ state: 'attached' })
    await navigate(page, 'Local intake')
    await page.getByRole('button', { name: 'Add intake folder', exact: true }).click()
    const editor = page.getByRole('region', { name: 'Add intake folder', exact: true })
    await editor.getByLabel('Folder name', { exact: true }).fill('Native local intake')
    await editor.getByLabel('Approved source root', { exact: true }).fill(incoming)
    await editor.getByLabel('Destination root', { exact: true }).fill(destination)
    await editor.getByLabel('Minimum stable interval (seconds)', { exact: true }).fill('1')
    const automatic = editor.getByLabel('Automatically organize matched files', { exact: true })
    await automatic.check()
    assert.equal(await editor.getByRole('button', { name: 'Save intake folder', exact: true }).isEnabled(), false)
    await automatic.uncheck()
    await editor.getByRole('button', { name: 'Save intake folder', exact: true }).click()
    await waitForNative(async () => {
      source = (await execute({ type: 'intake_sources' })).find((item) => item.name === 'Native local intake')
      return !!source
    }, 'Native intake source was not persisted')
    assert.equal(source.auto_organize, false)
    assert.equal(source.monitoring_enabled, false)
    assert.equal(source.import_existing, false)
    const card = page.locator(`[data-source-id="${source.id}"]`)
    await card.getByRole('button', { name: 'Scan folder now', exact: true }).click()
    await waitForNative(async () => {
      const observed = (await entries()).items[0]?.state === 'baseline'
      const active = (await execute({ type: 'jobs' })).some(
        (job) => job.kind === 'intake_scan' && job.state === 'running',
      )
      return observed && !active
    }, 'Existing file was not excluded')
    await scan()
    const observed = (await entries()).items
    assert.equal(observed.length, 1)
    assert.equal(observed[0].state, 'review')
    assert.equal(observed[0].organization, null)
    assert.deepEqual(await readdir(destination), [])
    assert.equal(await readFile(join(incoming, 'Native.Intake.2026.mkv'), 'utf8'), 'preserved local intake bytes')
    await page.getByRole('button', { name: 'Refresh intake', exact: true }).click()
    await page.locator(`[data-entry-id="${observed[0].id}"][data-state="review"]`).waitFor()
    await page.screenshot({ path: 'test-results/native/intake-en-light.png', animations: 'disabled' })
    await execute({ type: 'save_settings', args: { settings: { ...previous, language: 'zh-Hans', theme: 'dark' } } })
    await page.getByRole('heading', { name: '本地入库', exact: true }).waitFor()
    await page.screenshot({ path: 'test-results/native/intake-zh-Hans-dark.png', animations: 'disabled' })
    await page.reload()
    await page.locator('.app-shell').waitFor()
    await navigate(page, '本地入库')
    await page.locator(`[data-entry-id="${observed[0].id}"][data-state="review"]`).waitFor()
    assert.equal((await entries()).items[0].id, observed[0].id)
    console.log(
      'PASS: native intake source consent, excluded baseline, stable manual admission, temporary-file filtering, preserved sources, bilingual themes and persistent history.',
    )
  } finally {
    try {
      if (source) await execute({ type: 'delete_intake_source', args: { id: source.id, revision: source.revision } })
    } finally {
      await execute({ type: 'save_settings', args: { settings: previous } })
      await rm(scope, { recursive: true, force: true })
    }
  }
}

// The caller has terminated the GUI. Every call resolves after its CLI exits;
// filesystem changes and complete monitor intervals happen with no clients.
export async function smokeIntakeDaemonLifetime(call) {
  const scope = await mkdtemp(join(tmpdir(), 'moviepilot-intake-detached-'))
  const incoming = join(scope, 'incoming')
  const destination = join(scope, 'destination')
  let source
  await mkdir(incoming)
  await mkdir(destination)
  try {
    source = await call('save_intake_source', {
      source: {
        name: 'Client-free native observation',
        source_path: incoming,
        destination_path: destination,
        monitoring_enabled: true,
        auto_organize: false,
        import_existing: false,
        settle_seconds: 1,
      },
    })
    await new Promise((resolve) => setTimeout(resolve, 6000))
    await writeFile(join(incoming, 'Client.Free.Intake.2026.mkv'), 'observed without a GUI or CLI')
    await new Promise((resolve) => setTimeout(resolve, 12000))
    const observed = await call('intake_entries', { request: { source_id: source.id } })
    assert.equal(observed.items.length, 1)
    assert.equal(observed.items[0].state, 'review')
    assert.equal(observed.items[0].organization, null)
    assert.deepEqual(await readdir(destination), [])
    await new Promise((resolve) => setTimeout(resolve, 5500))
    const retained = await call('intake_entries', { request: { source_id: source.id } })
    assert.equal(retained.items.length, 1)
    assert.equal(retained.items[0].id, observed.items[0].id)
    assert.equal(
      retained.items[0].revision,
      observed.items[0].revision,
      'Unchanged scans must preserve a review revision',
    )
    console.log(
      'PASS: daemon observes and settles a newly created file without GUI/CLI/MCP clients; monitoring alone never authorizes writes and unchanged rescans preserve reviews.',
    )
  } finally {
    if (source) await call('delete_intake_source', { id: source.id, revision: source.revision })
    await rm(scope, { recursive: true, force: true })
  }
}
