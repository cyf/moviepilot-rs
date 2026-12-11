import type { Locator, Page } from '@playwright/test'

/**
 * Resolve a theme token to a concrete `rgb(...)` string.
 *
 * The palette is generated from `--hue`, so specs must not pin literal colors.
 * Assigning the token to `color` on a throwaway element makes the browser
 * evaluate it (including `light-dark()`) and report a comparable value, so an
 * assertion can tie an element to its token without hardcoding the palette.
 */
export function resolvedToken(page: Page, token: string, scope: Locator = page.locator('body')): Promise<string> {
  return scope.evaluate((container, name) => {
    const probe = document.createElement('div')
    probe.style.color = `var(${name})`
    container.append(probe)
    const value = getComputedStyle(probe).color
    probe.remove()
    return value
  }, token)
}

/**
 * Open a page in the two-level shell.
 *
 * Level 1 sections live in the topbar and level 2 pages live in the sidebar.
 * Only the active section's group is visible, so a label that belongs to another
 * section first needs its level-1 tab opened. Every group stays in the DOM and is
 * hidden rather than unmounted, so the owning section is read from the target
 * button's own `data-section` instead of duplicating the app's navigation table
 * here, where it could drift.
 *
 * When the item is already visible this is a single click, which keeps the
 * existing "no request before I navigate" assertions honest.
 */
export async function navigate(page: Page, label: string): Promise<void> {
  // The shell mounts only after saved settings arrive, and this helper's own
  // pre-checks bypass click's auto-waiting, so wait for the shell root. Waiting
  // on a `.nav-item` would hang: the first one in the DOM belongs to whichever
  // group is hidden whenever the active section is not workspace.
  await page.locator('.app-shell').waitFor()
  const item = page.getByRole('navigation').getByRole('button', { name: label, exact: true })
  if (await item.count()) {
    await item.click()
    return
  }
  const section = await page.locator('.nav-item').evaluateAll(
    (elements, wanted) =>
      // Runs in the browser: `data-section` is only reachable as `dataset.section`.
      elements.find((element) => element.getAttribute('aria-label') === wanted)?.dataset.section ?? null,
    label,
  )
  if (!section) throw new Error(`No navigation item labelled "${label}"`)
  await page.locator(`.section-tab[data-section="${section}"]`).click()
  await item.click()
}
