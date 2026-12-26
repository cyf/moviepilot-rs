import assert from 'node:assert/strict'
import { type ChildProcess, execFile, spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { existsSync } from 'node:fs'
import { access, mkdtemp, readdir, readFile, rm, writeFile } from 'node:fs/promises'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import { promisify } from 'node:util'
import type { Page } from '@playwright/test'
import { workspaceRoot } from '../../../../tools/workspace/paths.mjs'
import { connectToCef, selectLocalServer } from './cef.mjs'

interface DaemonStatus {
  state: string
  pid?: number
}

interface ProfileSettings {
  language: string
  theme: string
}

interface WorkflowRun {
  id: string
  state: string
  nodes: Array<{ state: string }>
}

const extension = process.platform === 'win32' ? '.exe' : ''
const buildDirectory = join(workspaceRoot, 'target', 'debug')
const packaged = process.argv.includes('--packaged')
const releaseDirectories = process.argv.slice(2).filter((argument) => argument !== '--packaged')
assert(releaseDirectories.length === 0 || releaseDirectories.length === 2, 'Provide both release directories.')
const [firstDirectory, secondDirectory] = releaseDirectories.length
  ? releaseDirectories.map((directory) => resolve(directory))
  : [buildDirectory, buildDirectory]
for (const directory of new Set([firstDirectory, secondDirectory])) {
  await Promise.all(['mpc', 'mpd', 'mpg'].map((name) => access(join(directory, `${name}${extension}`))))
}
const run = promisify(execFile)
const tempRoot = await mkdtemp(join(tmpdir(), 'moviepilot-startup-'))
let activeDirectory = firstDirectory
let app: ChildProcess | undefined
let exit: Promise<unknown> | undefined
let spawnError: Error | undefined
let output = ''

async function command<T>(...args: string[]): Promise<T> {
  const cli = join(activeDirectory, `mpc${extension}`)
  const { stdout } = await run(cli, ['--profile', tempRoot, ...args], { timeout: 30000, windowsHide: true })
  const result = JSON.parse(stdout)
  assert.equal(result.ok, true, stdout)
  return result.data as T
}

async function call<T>(operation: string, args: Record<string, unknown>): Promise<T> {
  const inputPath = join(tempRoot, 'startup-request.json')
  await writeFile(inputPath, JSON.stringify(args))
  return command<T>('call', operation, '--input', inputPath)
}

async function completeWorkflow(): Promise<WorkflowRun> {
  const workflow = await call<{ id: string }>('save_workflow', {
    workflow: {
      id: 'native-startup',
      name: 'Startup fixture',
      enabled: false,
      steps: [],
      revision: 0,
      trigger: { kind: 'manual' },
      edges: [],
      nodes: [
        {
          id: 'wait',
          name: 'Wait',
          action: { kind: 'wait', seconds: 1 },
          join: 'all',
          max_attempts: 1,
          retry_delay_seconds: 0,
          when: '',
          inputs: {},
        },
      ],
    },
  })
  const started = await call<WorkflowRun>('start_workflow', { id: workflow.id })
  const deadline = Date.now() + 15000
  while (Date.now() < deadline) {
    const current = await call<WorkflowRun>('workflow_run', { id: started.id })
    if (current.state === 'completed') return current
    assert(['queued', 'running'].includes(current.state), JSON.stringify(current))
    await delay(200)
  }
  throw new Error('The fixture workflow did not complete within 15 seconds.')
}

function desktopArguments(directory: string): string[] {
  // CEF cannot derive its framework path from an executable outside a .app
  // bundle. Point it at the staged framework so icudtl.dat and the pak files
  // resolve from the framework's Resources directory.
  if (process.platform !== 'darwin') return []
  const framework = join(directory, '..', 'Frameworks', 'Chromium Embedded Framework.framework')
  return existsSync(framework) ? [`--framework-dir-path=${framework}`] : []
}

async function startDesktop() {
  const socket = createServer()
  await new Promise<void>((resolve) => socket.listen(0, '127.0.0.1', resolve))
  const address = socket.address()
  assert(address && typeof address !== 'string')
  const { port } = address
  await new Promise<void>((resolve, reject) => socket.close((error) => (error ? reject(error) : resolve())))
  spawnError = undefined
  const desktop = join(activeDirectory, `mpg${extension}`)
  const child = spawn(desktop, desktopArguments(activeDirectory), {
    env: {
      ...process.env,
      MOVIEPILOT_TEST_DATA_DIR: tempRoot,
      MOVIEPILOT_TEST_DEBUG_PORT: String(port),
    },
    stdio: ['ignore', 'pipe', 'pipe'],
    windowsHide: true,
  })
  child.on('error', (error) => {
    spawnError = error
  })
  app = child
  exit = new Promise((resolve) => child.once('exit', resolve))
  for (const stream of [child.stdout, child.stderr]) {
    stream.on('data', (chunk) => {
      output = `${output}${chunk}`.slice(-16384)
    })
  }
  if (packaged) {
    await delay(1500)
    if (spawnError) throw spawnError
    assert(child.exitCode === null && child.signalCode === null, 'Packaged desktop exited during startup.')
    await command<DaemonStatus>('daemon', 'start')
    return undefined
  }
  return connectToCef(port, () => {
    if (spawnError) throw spawnError
    assert(child.exitCode === null && child.signalCode === null, `Desktop exited during startup. ${output}`)
  })
}

async function waitForChooser(page: Page) {
  page.on('pageerror', (error) => console.error('Startup renderer error:', error.message))
  // CEF exposes its debugging target before the native window can receive input.
  await page.bringToFront()
  await page.waitForFunction(() => document.visibilityState === 'visible')
  const controls = page.locator('.startup-titlebar .window-controls')
  await controls.waitFor()
  assert.equal(await controls.getByRole('button').count(), 3)
  return page.locator('.startup')
}

async function waitForDaemon(): Promise<DaemonStatus> {
  const deadline = Date.now() + 90000
  while (Date.now() < deadline) {
    if (spawnError) throw spawnError
    assert(app?.exitCode === null && app.signalCode === null, `Desktop exited during startup. ${output}`)
    const status = await command<DaemonStatus>('daemon', 'status')
    if (status.state === 'running') return status
    await delay(200)
  }
  throw new Error('The desktop did not connect to a daemon within 90 seconds.')
}

async function stopDesktop() {
  if (!app?.pid || app.exitCode !== null || app.signalCode !== null) return
  assert(app.kill('SIGKILL'), 'Could not stop the test desktop process.')
  await Promise.race([
    exit,
    delay(10000, undefined, { ref: false }).then(() => {
      throw new Error('The test desktop process did not exit.')
    }),
  ])
}

try {
  if (packaged) {
    const fixture = process.env.MOVIEPILOT_PACKAGED_STARTUP_FIXTURE
    assert(fixture, 'Provide the native fixture executable path in MOVIEPILOT_PACKAGED_STARTUP_FIXTURE.')
    await run(resolve(fixture) + extension, ['--initialize'], {
      env: { ...process.env, MOVIEPILOT_NATIVE_FIXTURE_PROFILE: tempRoot },
      timeout: 30000,
      windowsHide: true,
    })
  }
  assert.equal((await command<DaemonStatus>('daemon', 'status')).state, 'stopped')
  const first = await startDesktop()
  if (first)
    try {
      const chooser = await waitForChooser(first.page)
      await chooser.getByRole('radio', { name: /^(Local|本地)$/ }).waitFor()
      assert.equal((await command<DaemonStatus>('daemon', 'status')).state, 'stopped')
      const remote = chooser.getByRole('radio', { name: /^(Remote|远程)$/ })
      await remote.check()
      await chooser.getByRole('textbox', { name: /^(Server URL|服务器 URL)$/ }).fill('http://127.0.0.1:1')
      await chooser.getByRole('textbox', { name: /^(Username|用户名)$/ }).fill('fixture-owner')
      await chooser.locator('input[type=password]').fill(randomBytes(32).toString('base64url'))
      await chooser.getByRole('button', { name: /^(Connect to server|连接到服务器)$/ }).click()
      await chooser.getByRole('alert').waitFor()
      assert(await remote.isChecked())
      assert.equal((await command<DaemonStatus>('daemon', 'status')).state, 'stopped')
      await selectLocalServer(first.page)
      await first.page.locator('.app-shell').waitFor()
    } finally {
      await first.browser.close()
    }
  const status = await waitForDaemon()
  assert(Number.isInteger(status.pid) && status.pid !== app?.pid)
  const settings = await command<ProfileSettings>('call', 'get_settings')
  const language = settings.language === 'zh-Hans' ? 'en' : 'zh-Hans'
  const theme = settings.theme === 'dark' ? 'light' : 'dark'
  await call('save_settings', { settings: { ...settings, language, theme } })
  const completed = await completeWorkflow()
  await stopDesktop()
  const after = await command<DaemonStatus>('daemon', 'status')
  assert.equal(after.state, 'running')
  assert.equal(after.pid, status.pid)
  assert.equal((await command<DaemonStatus>('daemon', 'stop')).state, 'stopped')
  activeDirectory = secondDirectory
  const second = await startDesktop()
  if (second)
    try {
      const chooser = await waitForChooser(second.page)
      const local = chooser.getByRole('radio', { name: /^(Local|本地)$/ })
      await local.waitFor()
      assert(await local.isChecked())
      assert.equal((await command<DaemonStatus>('daemon', 'status')).state, 'stopped')
      await selectLocalServer(second.page)
      await second.page.locator('.app-shell').waitFor()
    } finally {
      await second.browser.close()
    }
  const restarted = await waitForDaemon()
  assert(Number.isInteger(restarted.pid) && restarted.pid !== app?.pid)
  const restored = await command<ProfileSettings>('call', 'get_settings')
  assert.equal(restored.language, language)
  assert.equal(restored.theme, theme)
  const restoredRun = await call<WorkflowRun>('workflow_run', { id: completed.id })
  assert.equal(restoredRun.id, completed.id)
  assert.equal(restoredRun.state, 'completed')
  assert.deepEqual(restoredRun.nodes, completed.nodes)
  console.log('Desktop startup, daemon persistence after desktop exit, settings, and workflow history passed.')
} catch (error) {
  console.error(output)
  const logs = join(tempRoot, 'logs')
  for (const name of await readdir(logs).catch(() => [])) {
    console.error((await readFile(join(logs, name), 'utf8').catch(() => '')).slice(-16384))
  }
  throw error
} finally {
  await stopDesktop()
  assert.equal((await command<DaemonStatus>('daemon', 'stop')).state, 'stopped')
  await rm(tempRoot, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 })
}
