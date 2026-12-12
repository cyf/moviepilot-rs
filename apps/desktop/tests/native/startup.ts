import assert from 'node:assert/strict'
import { type ChildProcess, execFile, spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { access, mkdtemp, readdir, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import { promisify } from 'node:util'
import { workspaceRoot } from '../../../../tools/workspace/paths.mjs'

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
const releaseDirectories = process.argv.slice(2)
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

function startDesktop() {
  spawnError = undefined
  const desktop = join(activeDirectory, `mpg${extension}`)
  const child = spawn(desktop, desktopArguments(activeDirectory), {
    env: {
      ...process.env,
      MOVIEPILOT_TEST_DATA_DIR: tempRoot,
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
}

async function waitForDaemon(): Promise<DaemonStatus> {
  const deadline = Date.now() + 45000
  while (Date.now() < deadline) {
    if (spawnError) throw spawnError
    assert(app?.exitCode === null && app.signalCode === null, `Desktop exited during startup. ${output}`)
    const status = await command<DaemonStatus>('daemon', 'status')
    if (status.state === 'running') return status
    await delay(200)
  }
  throw new Error('The desktop did not connect to a daemon within 45 seconds.')
}

async function stopDesktop() {
  if (!app?.pid || app.exitCode !== null || app.signalCode !== null) return
  assert(app.kill(), 'Could not stop the test desktop process.')
  await Promise.race([
    exit,
    delay(10000, undefined, { ref: false }).then(() => {
      throw new Error('The test desktop process did not exit.')
    }),
  ])
}

try {
  assert.equal((await command<DaemonStatus>('daemon', 'status')).state, 'stopped')
  startDesktop()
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
  startDesktop()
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
