import type { UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow, type Window as TauriWindow } from '@tauri-apps/api/window'
import { desktop } from '@/shared/api/client'
import { type ComponentScope, state } from '@/shared/controller'

function currentWindow(): TauriWindow | null {
  if (!desktop) return null
  try {
    return getCurrentWindow()
  } catch {
    // Browser previews and engine-only fixtures have no native window metadata.
    return null
  }
}

export function useWindowChrome(scope: ComponentScope) {
  const window = currentWindow()
  const available = !!window
  const maximized = state(false)
  const busy = state(false)
  const failed = state(false)
  let disposed = false
  let stateVersion = 0
  let unlistenResize: UnlistenFn | undefined
  let resizeTimer: ReturnType<typeof setTimeout> | undefined

  async function refresh() {
    if (!window) return
    const version = ++stateVersion
    try {
      const value = await window.isMaximized()
      if (!disposed && version === stateVersion) maximized.value = value
    } catch (error) {
      if (!disposed && version === stateVersion) throw error
    }
  }
  const reportFailure = () => {
    if (!disposed) failed.value = true
  }
  async function run(action: (target: TauriWindow) => Promise<void>) {
    if (!window || busy.value || disposed) return
    busy.value = true
    failed.value = false
    try {
      await action(window)
    } catch {
      reportFailure()
    } finally {
      if (!disposed) busy.value = false
    }
  }
  const minimize = () => run((target) => target.minimize())
  const close = () => run((target) => target.close())
  const toggleMaximize = () =>
    run(async (target) => {
      await target.toggleMaximize()
      await refresh()
    })

  function drag(event: MouseEvent) {
    if (!window || disposed || busy.value || event.defaultPrevented || event.button !== 0 || event.detail > 2) return
    const target = event.target
    if (
      !(target instanceof Element) ||
      target.closest('button, a, input, select, textarea, label, [role="button"], .float-panel, [data-no-drag]')
    )
      return
    // The second native press toggles maximize; handling dblclick as well
    // would toggle twice. Starting from mousedown also preserves Wayland's
    // input serial for the compositor's interactive move operation.
    if (event.detail === 2) void toggleMaximize()
    else void window.startDragging().catch(reportFailure)
  }

  scope.mount(() => {
    if (!window) return
    const mac = navigator.userAgent.includes('Macintosh')
    let width = globalThis.innerWidth
    let height = globalThis.innerHeight
    void window
      .onResized(() => {
        if (disposed) return
        if (!mac) {
          void refresh().catch(reportFailure)
          return
        }
        // AppKit temporarily changes a borderless window's style during isMaximized().
        // Its resize events must not trigger another query for the same viewport.
        globalThis.clearTimeout(resizeTimer)
        resizeTimer = globalThis.setTimeout(() => {
          if (width === globalThis.innerWidth && height === globalThis.innerHeight) return
          width = globalThis.innerWidth
          height = globalThis.innerHeight
          void refresh().catch(reportFailure)
        }, 100)
      })
      .then((unlisten) => {
        if (disposed) unlisten()
        else unlistenResize = unlisten
      })
      .catch(reportFailure)
    void refresh().catch(reportFailure)
  })
  scope.dispose(() => {
    disposed = true
    stateVersion++
    globalThis.clearTimeout(resizeTimer)
    unlistenResize?.()
  })

  return { available, maximized, busy, failed, minimize, close, toggleMaximize, drag }
}
