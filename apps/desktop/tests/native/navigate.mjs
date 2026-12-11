// Same two-level navigation helper as tests/ui/navigate.ts, kept in plain JS
// for the native Node.js drivers.
// Level 2 items always exist in the DOM and inactive groups are hidden, so the
// owning section is read from the target button rather than a copied table.
// Resolve a theme token to a concrete rgb() string. The palette is generated
// from --hue, so native assertions tie elements to tokens rather than pinning
// literal colors. See tests/ui/navigate.ts for the TypeScript equivalent.
export function resolvedToken(page, token) {
  return page.evaluate((name) => {
    const probe = document.createElement('div')
    probe.style.color = `var(${name})`
    document.body.append(probe)
    const value = getComputedStyle(probe).color
    probe.remove()
    return value
  }, token)
}

export async function navigate(page, label) {
  // Wait for the shell root, not a `.nav-item`: the first item in the DOM sits in
  // the hidden group whenever the active section is not workspace, and waitFor
  // defaults to visible. See tests/ui/navigate.ts for the same reasoning.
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
  const tab = page.locator(`.section-tab[data-section="${section}"]`)
  if ((await tab.getAttribute('aria-current')) !== 'page') await tab.press('Enter')
  await item.click()
}
