import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { createServer } from 'node:net'
import { isAbsolute, join } from 'node:path'
import { workspaceRoot } from '../../../../tools/workspace/paths.mjs'
import { connectToCef, selectLocalServer } from './cef.mjs'
import { smokeIntakeDaemonLifetime } from './intake.mjs'

process.env.MOVIEPILOT_VAULT_KEY ??= randomBytes(32).toString('hex')

// Every helper uses an explicit test profile. Lifecycle inspection/stop never starts a daemon.
export const cliExecutable = process.env.MOVIEPILOT_NATIVE_SMOKE_CLI ?? join(workspaceRoot, 'target/debug/mpc.exe')
const daemonExecutable = process.env.MOVIEPILOT_NATIVE_SMOKE_DAEMON ?? join(workspaceRoot, 'target/debug/mpd.exe')

export function runMpc(profile, args, input = '', timeoutMs = 15000) {
  return runCommand(cliExecutable, profile, args, input, timeoutMs)
}

export async function initializeVault(profile) {
  const result = await runMpd(profile, ['vault', 'init'])
  const response = JSON.parse(result.stdout)
  if (!response.ok && response.error?.code !== 'vault_exists') {
    throw new Error(response.error?.message ?? 'Could not initialize fixture Vault')
  }
}

export function runMpd(profile, args, input = '', timeoutMs = 15000) {
  return runCommand(daemonExecutable, profile, args, input, timeoutMs)
}

function runCommand(executable, profile, args, input, timeoutMs) {
  assert(isAbsolute(profile), 'Native checks require an explicit absolute isolated profile')
  assert(isAbsolute(executable), 'The executable must be an absolute path')
  return new Promise((resolve, reject) => {
    const child = spawn(executable, ['--profile', profile, ...args], { windowsHide: true, stdio: 'pipe' })
    let stdout = '',
      stderr = ''
    const timeout = setTimeout(() => {
      child.kill()
      reject(new Error(`${executable} timed out: ${args.join(' ')}; ${stderr} ${stdout}`))
    }, timeoutMs)
    child.stdout.on('data', (chunk) => {
      stdout += chunk
    })
    child.stderr.on('data', (chunk) => {
      stderr += chunk
    })
    child.on('error', (error) => {
      clearTimeout(timeout)
      reject(error)
    })
    child.on('close', (code) => {
      clearTimeout(timeout)
      resolve({ code, stdout, stderr })
    })
    // A short-lived command can exit before all stdin bytes are accepted.
    // Its close result below remains the authoritative protocol outcome.
    child.stdin.on('error', () => {})
    child.stdin.end(input)
  })
}

function data(result) {
  assert.equal(result.code, 0, result.stderr || result.stdout)
  const envelope = JSON.parse(result.stdout)
  assert.equal(envelope.ok, true, result.stdout)
  assert(Object.hasOwn(envelope, 'data'), result.stdout)
  return envelope.data
}

export async function callMpc(profile, operation, args = {}) {
  return data(await runMpc(profile, ['call', operation, '--input', '-'], JSON.stringify(args)))
}

export async function daemonStatus(profile) {
  return data(await runMpc(profile, ['daemon', 'status']))
}

export async function stopDaemon(profile) {
  const stopped = data(await runMpc(profile, ['daemon', 'stop'], '', 30000))
  assert.equal(stopped.state, 'stopped')
  assert.equal((await daemonStatus(profile)).state, 'stopped')
  return stopped
}

export async function terminateGui(app) {
  if (!app.pid || app.exitCode !== null || app.signalCode !== null) return
  let timer
  try {
    await Promise.race([
      new Promise((resolve, reject) => {
        app.once('exit', resolve)
        if (!app.kill()) reject(new Error(`Could not terminate native GUI fixture ${app.pid}`))
      }),
      new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error(`Native GUI fixture ${app.pid} did not exit`)), 10000)
      }),
    ])
  } finally {
    clearTimeout(timer)
  }
}

// GUI, short CLI processes and stdio MCP attach to the same persistent daemon.
export async function smokeInterfaces(page, profile, guiPid) {
  const run = (args, input = '') => runMpc(profile, args, input)
  const call = (operation, args = {}) => callMpc(profile, operation, args)
  const initial = await daemonStatus(profile)
  assert.equal(initial.state, 'running')
  assert(Number.isInteger(initial.pid) && initial.pid > 0)
  assert.equal(typeof initial.instance, 'string')
  assert(initial.instance.length > 0)
  assert.notEqual(initial.pid, guiPid, 'The GUI must not own the engine process')
  for (let attempt = 0; attempt < 2; attempt++) {
    const attached = data(await run(['daemon', 'start']))
    assert.equal(attached.state, 'running')
    assert.equal(attached.pid, initial.pid, 'Starting an already running daemon must attach')
    assert.equal(attached.instance, initial.instance)
  }
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  assert.deepEqual(await call('get_settings'), await execute({ type: 'get_settings' }))
  const second = await runMpd(profile, [])
  assert.equal(second.code, 2)
  assert.equal(JSON.parse(second.stdout).error.code, 'engine_running')
  await execute({
    type: 'save_subscription',
    args: {
      subscription: {
        id: '',
        media: {
          id: 900001,
          kind: 'movie',
          title: 'Native CLI fixture',
          original_title: 'Native CLI fixture',
          year: '2026',
          overview: '',
          poster: null,
          backdrop: null,
          rating: 0,
        },
        query: 'Native CLI fixture',
        min_seeders: 0,
        required: '',
        excluded: '',
        interval_minutes: 60,
        enabled: false,
        last_run: null,
      },
    },
  })
  const fixture = (await call('subscriptions')).find((item) => item.media.id === 900001)
  assert(fixture)
  let failure
  try {
    assert.equal(await call('save-subscription', { subscription: { ...fixture, query: 'Changed through mpc' } }), null)
    const current = (await execute({ type: 'subscriptions' })).find((item) => item.id === fixture.id)
    assert.equal(current.query, 'Changed through mpc')
    assert.equal(current.enabled, false)
    const messages = [
      {
        jsonrpc: '2.0',
        id: 1,
        method: 'initialize',
        params: { protocolVersion: '2025-11-25', capabilities: {}, clientInfo: { name: 'native smoke', version: '1' } },
      },
      { jsonrpc: '2.0', method: 'notifications/initialized' },
      { jsonrpc: '2.0', id: 2, method: 'tools/list', params: {} },
      {
        jsonrpc: '2.0',
        id: 3,
        method: 'tools/call',
        params: { name: 'mpc_delete_subscription', arguments: { id: fixture.id } },
      },
      { jsonrpc: '2.0', id: 4, method: 'tools/call', params: { name: 'mpc_save_subscription', arguments: {} } },
    ]
    const stdio = await runMpd(
      profile,
      ['mcp', '--allow', 'subscriptions,delete_subscription'],
      `${messages.map((message) => JSON.stringify(message)).join('\n')}\n`,
    )
    assert.equal(stdio.code, 0, stdio.stderr)
    const replies = stdio.stdout
      .trim()
      .split(/\r?\n/)
      .map((line) => JSON.parse(line))
    assert.equal(replies.length, 4)
    assert.equal(replies[0].result.serverInfo.name, 'MoviePilot')
    assert.deepEqual(
      replies[1].result.tools.map((tool) => tool.name),
      ['mpc_delete_subscription', 'mpc_subscriptions'],
    )
    assert.equal(replies[2].result.isError, false, JSON.stringify(replies[2]))
    assert.equal(replies[2].result.structuredContent.data, null)
    assert.equal(replies[3].error.code, -32602)
    assert(!(await execute({ type: 'subscriptions' })).some((item) => item.id === fixture.id))
    assert(
      (await execute({ type: 'service_tool_history' })).some(
        (call) => call.tool === 'mpc_delete_subscription' && call.state === 'completed',
      ),
    )
    console.log('Native GUI, short mpc CLI and stdio MCP share a separate persistent daemon: passed')
  } catch (error) {
    failure = error
  } finally {
    try {
      await execute({ type: 'delete_subscription', args: { id: fixture.id } })
    } catch (error) {
      console.error('Native interface fixture cleanup failed:', error)
      failure ??= error
    }
  }
  if (failure) throw failure
  const retained = await daemonStatus(profile)
  assert.equal(retained.pid, initial.pid)
  assert.equal(retained.instance, initial.instance)
  return initial
}

// Called only after the original GUI has exited. No persistent test client keeps
// the daemon alive while durable work runs or while the next GUI is being launched.
export async function smokeDaemonClientLifetime(profile, executable, original, waitForNative) {
  let app,
    browser,
    output = '',
    failure,
    spawnError,
    workflow
  const sameDaemon = async () => {
    const status = await daemonStatus(profile)
    assert.equal(status.state, 'running')
    assert.equal(status.pid, original.pid)
    assert.equal(status.instance, original.instance)
  }
  try {
    await sameDaemon()
    await new Promise((resolve) => setTimeout(resolve, 250))
    await sameDaemon()
    await smokeIntakeDaemonLifetime((operation, args) => callMpc(profile, operation, args))
    const waitSeconds = 5
    workflow = await callMpc(profile, 'save_workflow', {
      workflow: {
        id: 'native-daemon-client-lifetime',
        name: 'Native daemon client lifetime',
        enabled: false,
        steps: [],
        revision: 0,
        trigger: { kind: 'manual' },
        edges: [],
        nodes: [
          {
            id: 'wait',
            name: 'Finish after the submitting client exits',
            action: { kind: 'wait', seconds: waitSeconds },
            join: 'all',
            max_attempts: 1,
            retry_delay_seconds: 0,
            when: '',
            inputs: {},
          },
        ],
      },
    })
    const run = await callMpc(profile, 'start_workflow', { id: workflow.id })
    assert(['queued', 'running'].includes(run.state), `Expected an accepted workflow: ${JSON.stringify(run)}`)
    let active
    await waitForNative(
      async () => {
        active = await callMpc(profile, 'workflow_run', { id: run.id })
        assert(
          ['queued', 'running'].includes(active.state),
          `Workflow finished before client exit: ${JSON.stringify(active)}`,
        )
        return active.nodes[0].state === 'running'
      },
      'Detached workflow did not enter its wait action',
      10000,
    )
    assert.equal(active.nodes[0].attempts, 1)
    assert.equal(active.resumes, 0)
    // Every CLI child has exited. Keep all clients absent longer than the
    // action's full duration so its completion cannot depend on another request.
    await new Promise((resolve) => setTimeout(resolve, (waitSeconds + 1) * 1000))
    const completed = await callMpc(profile, 'workflow_run', { id: run.id })
    assert.equal(completed.state, 'completed')
    assert.equal(completed.nodes[0].state, 'succeeded')
    assert.equal(completed.nodes[0].attempts, 1)
    assert.equal(completed.nodes[0].history.length, 1)
    assert.equal(completed.nodes[0].history[0].state, 'succeeded')
    assert.equal(completed.resumes, 0)
    await sameDaemon()
    const job = await callMpc(profile, 'start_database_backup')
    assert(['queued', 'running'].includes(job.state), `Expected an accepted backup job: ${JSON.stringify(job)}`)
    // The submitting CLI has exited; leave a gap with no GUI or CLI connection.
    await new Promise((resolve) => setTimeout(resolve, 250))
    await waitForNative(
      async () => {
        const state = await callMpc(profile, 'database_backup_state')
        if (state.last_job?.id !== job.id) return false
        if (state.last_job.state === 'failed') throw new Error(`Detached backup failed: ${JSON.stringify(state)}`)
        return state.last_job.state === 'completed'
      },
      'Daemon backup did not complete after every GUI/CLI client exited',
      30000,
    )
    await sameDaemon()
    const settings = await callMpc(profile, 'get_settings')
    const socket = createServer()
    await new Promise((resolve) => socket.listen(0, '127.0.0.1', resolve))
    const port = socket.address().port
    await new Promise((resolve) => socket.close(resolve))
    app = spawn(executable, [], {
      windowsHide: true,
      stdio: 'pipe',
      env: {
        ...process.env,
        MOVIEPILOT_TEST_DATA_DIR: profile,
        MOVIEPILOT_TEST_DEBUG_PORT: String(port),
      },
    })
    app.stdout.on('data', (chunk) => (output += chunk))
    app.stderr.on('data', (chunk) => (output += chunk))
    app.on('error', (error) => {
      spawnError = error
      output += error.message
    })
    const connection = await connectToCef(port, () => {
      if (spawnError) throw spawnError
      if (app.exitCode !== null || app.signalCode !== null) throw new Error(`Reconnecting GUI exited: ${output}`)
    })
    browser = connection.browser
    assert.notEqual(app.pid, original.pid)
    const { page } = connection
    await selectLocalServer(page)
    await page.waitForFunction(() => window.__TAURI_INTERNALS__?.invoke && document.querySelector('.app-shell'))
    const restored = await page.evaluate(async (runId) => {
      const invoke = window.__TAURI_INTERNALS__.invoke
      return {
        settings: await invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'get_settings' },
        }),
        backup: await invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'database_backup_state' },
        }),
        workflow: await invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'workflow_run', args: { id: runId } },
        }),
      }
    }, run.id)
    assert.deepEqual(restored.settings, settings)
    assert.equal(restored.backup.last_job.id, job.id)
    assert.equal(restored.backup.last_job.state, 'completed', 'GUI attachment must not run engine recovery')
    assert.deepEqual(restored.workflow, completed, 'GUI attachment must preserve the single completed workflow attempt')
    await sameDaemon()
  } catch (error) {
    failure = error
  } finally {
    await browser?.close().catch(() => {})
    if (app) {
      try {
        await terminateGui(app)
        await sameDaemon()
      } catch (error) {
        console.error('Native daemon reconnect cleanup failed:', error)
        failure ??= error
      }
    }
    if (workflow) {
      try {
        if ((await daemonStatus(profile)).state === 'running')
          await callMpc(profile, 'delete_workflow', { id: workflow.id })
      } catch (error) {
        console.error('Native daemon workflow fixture cleanup failed:', error)
        failure ??= error
      }
    }
    try {
      await stopDaemon(profile)
    } catch (error) {
      console.error('Native isolated daemon shutdown failed:', error)
      failure ??= error
    }
  }
  if (failure) throw failure
  console.log(
    'PASS: separate daemon PID survives GUI/CLI/MCP exit, completes a durable wait workflow with no connected clients and one attempt, completes backup, accepts a new GUI without recovery, and stops explicitly.',
  )
}
