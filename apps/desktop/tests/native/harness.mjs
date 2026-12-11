import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { mkdir, mkdtemp, rm } from 'node:fs/promises'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { isAbsolute, join } from 'node:path'
import { chromium } from '@playwright/test'
import { workspaceRoot } from '../../../../tools/workspace/paths.mjs'
import { stopDaemon, terminateGui } from './interfaces.mjs'

// Focused native drivers share the full harness's isolated GUI/daemon lifecycle.
// All clients and the persistent daemon must stop before their profile is removed.
export async function runNativeSmoke(check, { prefix, prepare }) {
  assert.equal(process.platform, 'win32', 'This smoke driver requires Windows.')
  assert.match(prefix, /^[a-z][a-z0-9-]+$/)
  const executable = process.env.MOVIEPILOT_NATIVE_SMOKE_EXECUTABLE ?? join(workspaceRoot, 'target/debug/mpg.exe')
  assert(isAbsolute(executable), 'MOVIEPILOT_NATIVE_SMOKE_EXECUTABLE must be an absolute path.')
  const explicitProfile = process.env.MOVIEPILOT_NATIVE_PROFILE
  if (explicitProfile) assert(isAbsolute(explicitProfile), 'MOVIEPILOT_NATIVE_PROFILE must be absolute')
  const profile = explicitProfile ?? (await mkdtemp(join(tmpdir(), `moviepilot-${prefix}-profile-`)))
  await prepare?.(profile)
  const socket = createServer()
  await new Promise((resolve) => socket.listen(0, '127.0.0.1', resolve))
  const port = socket.address().port
  await new Promise((resolve) => socket.close(resolve))
  await mkdir('test-results/native', { recursive: true })
  const app = spawn(executable, [], {
    windowsHide: true,
    stdio: 'pipe',
    env: {
      ...process.env,
      MOVIEPILOT_TEST_DATA_DIR: profile,
      MOVIEPILOT_TEST_DEBUG_PORT: String(port),
    },
  })
  let browser, failure, spawnError
  let guiStopped = false
  let output = ''
  app.stdout.on('data', (chunk) => (output += chunk))
  app.stderr.on('data', (chunk) => (output += chunk))
  app.on('error', (error) => {
    spawnError = error
  })
  const waitForNative = async (predicate, description, timeout = 20000) => {
    const deadline = Date.now() + timeout
    while (Date.now() < deadline) {
      if (spawnError) throw spawnError
      if (!guiStopped && (app.exitCode !== null || app.signalCode !== null))
        throw new Error(`Desktop exited: ${output}`)
      if (await predicate()) return
      await new Promise((resolve) => setTimeout(resolve, 50))
    }
    throw new Error(description)
  }
  try {
    await waitForNative(
      async () => {
        try {
          browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`, { timeout: 500 })
          return true
        } catch {
          return false
        }
      },
      'CEF debugging endpoint did not start',
      30000,
    )
    const context = browser.contexts()[0]
    const page = context.pages()[0] ?? (await context.waitForEvent('page', { timeout: 10000 }))
    const errors = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.locator('.app-shell').waitFor()
    await check(page, waitForNative, profile, async () => {
      guiStopped = true
      await browser.close()
      await terminateGui(app)
    })
    assert.deepEqual(errors, [])
  } catch (error) {
    console.error(`Native ${prefix} failure:`, { exitCode: app.exitCode, signalCode: app.signalCode }, output)
    console.error(`Native ${prefix} profile: ${profile}`)
    failure = error
  } finally {
    const cleanupFailures = []
    for (const cleanup of [() => browser?.close(), () => terminateGui(app), () => stopDaemon(profile)]) {
      try {
        await cleanup()
      } catch (error) {
        cleanupFailures.push(error)
      }
    }
    const keepProfile = process.env.MOVIEPILOT_KEEP_NATIVE_PROFILE === '1'
    if (!explicitProfile && !keepProfile)
      await rm(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 })
    else console.error(`Native ${prefix} profile retained: ${profile}`)
    if (cleanupFailures.length) {
      console.error(`Native ${prefix} profile retained for cleanup: ${profile}`)
      failure = new AggregateError([...(failure ? [failure] : []), ...cleanupFailures], 'Native smoke cleanup failed')
    }
  }
  if (failure) throw failure
}
