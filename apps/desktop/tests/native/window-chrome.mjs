import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'

const run = promisify(execFile)

export async function smokeWindowChrome(page, pid, waitForNative) {
  const query = (type) =>
    page.evaluate((type) => window.__TAURI_INTERNALS__.invoke(`plugin:window|${type}`, { label: 'main' }), type)
  assert.equal(await query('is_decorated'), false, 'The system titlebar must be removed')
  assert.equal(await query('is_resizable'), true, 'Borderless windows must remain resizable')
  const controls = page.locator('.window-controls')
  await controls.waitFor()
  assert.equal(await controls.getByRole('button').count(), 3)
  const bounds = await controls.boundingBox()
  const viewport = await page.evaluate(() => ({
    width: window.innerWidth,
    height: window.innerHeight,
    client: document.documentElement.clientWidth,
  }))
  console.log('Native titlebar geometry:', { bounds, viewport })
  await page.screenshot({ path: 'test-results/native/window-titlebar-initial.png' })
  assert(Math.abs(bounds.x + bounds.width - viewport.width) <= 1, 'Window controls must occupy the right edge')
  await page.keyboard.press('F11')
  await waitForNative(() => query('is_fullscreen'), 'F11 did not enter fullscreen')
  await page.locator('.window-edges').waitFor({ state: 'detached' })
  await page.keyboard.press('F11')
  await waitForNative(async () => !(await query('is_fullscreen')), 'F11 did not leave fullscreen')
  await page.locator('.window-edges').waitFor({ state: 'attached' })
  const maximize = controls.getByRole('button', { name: 'Maximize window', exact: true })
  await maximize.click()
  await waitForNative(() => query('is_maximized'), 'Native maximize button did not maximize the window')
  const restore = controls.getByRole('button', { name: 'Restore window', exact: true })
  await restore.waitFor()
  await restore.click()
  await waitForNative(async () => !(await query('is_maximized')), 'Native restore button did not restore the window')
  await maximize.waitFor()
  // Exercise the second-press handler without starting an OS modal move from
  // a CDP-synthesized first press (it has no native pointer capture).
  await page.locator('.topbar').dispatchEvent('mousedown', { button: 0, detail: 2 })
  await waitForNative(() => query('is_maximized'), 'Topbar double press did not maximize')
  await restore.click()
  await waitForNative(async () => !(await query('is_maximized')), 'Restore after double press failed')
  await page.evaluate(() => {
    const dialog = document.createElement('dialog')
    dialog.id = 'native-window-controls-review'
    dialog.className = 'modal'
    dialog.innerHTML = '<h2>Window control test</h2><button type="button">Close test dialog</button>'
    dialog.querySelector('button').addEventListener('click', () => dialog.close())
    document.body.append(dialog)
    dialog.showModal()
  })
  const modal = page.locator('#native-window-controls-review')
  await modal.locator('.window-controls').waitFor({ state: 'visible' })
  await maximize.click()
  await waitForNative(() => query('is_maximized'), 'An open modal blocked native maximize')
  assert.equal(await modal.evaluate((dialog) => dialog.open), true)
  await page.screenshot({ path: 'test-results/native/window-titlebar-dialog.png' })
  await restore.click()
  await waitForNative(async () => !(await query('is_maximized')), 'Native restore through an open modal failed')
  await modal.getByRole('button', { name: 'Close test dialog', exact: true }).click()
  await page.locator('.topbar .window-controls').waitFor({ state: 'visible' })
  await modal.evaluate((dialog) => dialog.remove())
  const modalIds = ['first-window-review', 'middle-window-review', 'last-window-review']
  await page.evaluate((ids) => {
    for (const id of ids) {
      const dialog = document.createElement('dialog')
      dialog.id = id
      dialog.className = 'modal'
      dialog.innerHTML = `<h2>Nested window control test</h2><button type="button">Close ${id}</button>`
      dialog.querySelector('button').addEventListener('click', () => dialog.close())
      document.body.append(dialog)
    }
    for (const id of [...ids].reverse()) document.getElementById(id).showModal()
  }, modalIds)
  for (const [index, id] of modalIds.entries()) {
    await page.locator(`#${id} .window-controls`).waitFor({ state: 'visible' })
    assert.equal(await controls.count(), 1)
    await (index % 2 ? restore : maximize).click()
    await waitForNative(
      async () => (await query('is_maximized')) === (index % 2 === 0),
      `Nested modal ${id} blocked native window controls`,
    )
    await page
      .locator(`#${id}`)
      .getByRole('button', { name: `Close ${id}`, exact: true })
      .click()
  }
  await page.locator('.topbar .window-controls').waitFor({ state: 'visible' })
  await restore.click()
  await waitForNative(async () => !(await query('is_maximized')), 'Restore after nested modals failed')
  await page.evaluate((ids) => {
    for (const id of ids) document.getElementById(id).remove()
  }, modalIds)
  await controls.getByRole('button', { name: 'Minimize window', exact: true }).click()
  await waitForNative(() => query('is_minimized'), 'Native minimize button did not minimize the window')
  // Restore only this spawned fixture through Win32. Production capabilities
  // do not need an otherwise-unused frontend unminimize permission for tests.
  assert(Number.isSafeInteger(pid) && pid > 0)
  await run(
    'powershell.exe',
    [
      '-NoProfile',
      '-NonInteractive',
      '-WindowStyle',
      'Hidden',
      '-Command',
      `
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class MoviePilotSmokeWindow {
  private delegate bool EnumWindowsCallback(IntPtr window, IntPtr parameter);
  [DllImport("user32.dll")] private static extern bool EnumWindows(EnumWindowsCallback callback, IntPtr parameter);
  [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
  [DllImport("user32.dll")] private static extern bool IsIconic(IntPtr window);
  [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr window, int command);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
  public static IntPtr FindMinimizedWindow(uint processId) {
    IntPtr result = IntPtr.Zero;
    EnumWindows((window, parameter) => {
      uint owner;
      GetWindowThreadProcessId(window, out owner);
      if (owner != processId || !IsIconic(window)) return true;
      result = window;
      return false;
    }, IntPtr.Zero);
    return result;
  }
}
'@
$taskWindow = [MoviePilotSmokeWindow]::FindMinimizedWindow(${pid})
if ($taskWindow -eq [IntPtr]::Zero) { throw 'Minimized native smoke window is missing' }
[MoviePilotSmokeWindow]::ShowWindowAsync($taskWindow, 9) | Out-Null
[MoviePilotSmokeWindow]::SetForegroundWindow($taskWindow) | Out-Null
`,
    ],
    { windowsHide: true },
  )
  await waitForNative(async () => !(await query('is_minimized')), 'Fixture restore after minimize failed')
  await maximize.waitFor()
  await page.screenshot({ path: 'test-results/native/window-titlebar.png' })
  // Keep the restored viewport for business scenarios if Windows minimizes the CEF surface.
  await page.setViewportSize({ width: viewport.width, height: viewport.height })
  console.log(
    'PASS: native resizable window, F11 fullscreen, right-aligned controls, minimize, maximize/restore, topbar double press and controls through single and nested modals.',
  )
}
