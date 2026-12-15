import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { join } from 'node:path'
import { workspaceRoot } from '../../../../tools/workspace/paths.mjs'
import { runMpc, stopDaemon } from './interfaces.mjs'

export function writeFixture(profile, documents, claims = [], deletions = [], absent = [], events = []) {
  const executable = join(workspaceRoot, 'target/debug/examples/native_fixture.exe')
  const result = spawnSync(executable, [], {
    windowsHide: true,
    encoding: 'utf8',
    timeout: 30000,
    env: { ...process.env, MOVIEPILOT_NATIVE_FIXTURE_PROFILE: profile },
    input: JSON.stringify({ documents, claims, deletions, absent, events }),
  })
  assert.ifError(result.error)
  assert.equal(result.status, 0, result.stderr)
}

export async function updateFixture(page, profile, documents, claims = [], deletions = [], absent = [], events = []) {
  await stopDaemon(profile)
  writeFixture(profile, documents, claims, deletions, absent, events)
  const started = await runMpc(profile, ['daemon', 'start'])
  assert.equal(started.code, 0, started.stderr)
  const { data: daemon } = JSON.parse(started.stdout)
  const deadline = Date.now() + 20000
  while (Date.now() < deadline) {
    const connected = await page.evaluate(async () => {
      try {
        await window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command: { type: 'get_settings' },
        })
        return true
      } catch {
        return false
      }
    })
    if (connected) return daemon
    await new Promise((resolve) => setTimeout(resolve, 100))
  }
  throw new Error('Desktop did not reconnect to the restarted fixture daemon')
}
