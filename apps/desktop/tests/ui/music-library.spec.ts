import { expect, type Page, test } from '@playwright/test'
import { en, zhHans } from '../../src/shared/i18n'
import { installMusicLibraryFixture } from './music-library-fixture'
import { navigate } from './navigate'

async function enterLibrary(page: Page, c: Record<keyof typeof en, string>) {
  await navigate(page, c.music)
  await page.getByRole('tab', { name: c.musicLocalLibrary, exact: true }).click()
  return page.getByRole('region', { name: c.musicLocalLibrary, exact: true })
}
async function commandArgs(page: Page, type: string) {
  return page.evaluate(
    (type) => window.musicLibraryFixture.calls.filter((call) => call.type === type).at(-1)?.args,
    type,
  )
}
async function releasePage(page: Page, key: string) {
  await page.evaluate((key) => {
    const fixture = window.musicLibraryFixture
    delete fixture.hold[key]
    fixture.pending[key]()
    delete fixture.pending[key]
  }, key)
  await page.evaluate(
    () => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))),
  )
}

for (const language of ['en', 'zh-Hans'] as const) {
  test(`local audio evidence, provenance and unknowns in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    const errors: string[] = []
    page.on('pageerror', (error) => {
      errors.push(error.message)
    })
    page.on('console', (message) => {
      if (message.text().includes('[intlify]')) errors.push(message.text())
    })
    await installMusicLibraryFixture(page, language)
    await page.goto('/')
    const library = await enterLibrary(page, c)
    await expect(library.getByRole('textbox', { name: c.musicLibraryRoot, exact: true })).toHaveValue('/Music/Saved')
    const watch = library.getByRole('checkbox', { name: c.musicLibraryWatch, exact: true })
    await expect(watch).not.toBeChecked()
    await watch.check()
    expect(await commandArgs(page, 'set_music_library_watching')).toEqual({ enabled: true })
    await expect(watch).toBeChecked()
    await page.evaluate(() => window.scrollTo(0, 0))
    await page.screenshot({
      path: `test-results/ui/music-library-watch-${language}.png`,
      animations: 'disabled',
    })
    await page.evaluate(() => {
      window.musicLibraryFixture.failWatch = true
    })
    await watch.click()
    await expect(library.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(watch).toBeChecked()
    await page.evaluate(() => {
      window.musicLibraryFixture.failWatch = false
    })
    await library.getByRole('button', { name: c.browseRetry, exact: true }).click()
    expect(await commandArgs(page, 'set_music_library_watching')).toEqual({ enabled: false })
    await expect(watch).not.toBeChecked()
    const candidates = library.getByRole('region', { name: c.musicLibraryGroupsHeading, exact: true })
    const tagGroup = candidates.locator('[data-group-id="tag-group"]')
    const directoryGroup = candidates.locator('[data-group-id="directory-group"]')
    await expect(tagGroup).toContainText('Tagged Album')
    await expect(tagGroup).toContainText(c.musicLibraryGroupTagsBasis)
    await expect(directoryGroup).toContainText(c.musicLibraryGroupUnknown)
    await expect(directoryGroup).toContainText(c.musicLibraryGroupDirectoryBasis)
    await candidates.screenshot({
      path: `test-results/ui/music-library-groups-${language}.png`,
      animations: 'disabled',
    })
    await tagGroup
      .getByRole('button', {
        name: c.musicLibraryGroupSelect.replace('{count}', '1'),
        exact: true,
      })
      .click()
    await expect(library).toContainText(c.musicOrganizationSelected.replace('{count}', '1'))
    await directoryGroup
      .getByRole('button', {
        name: c.musicLibraryGroupSelect.replace('{count}', '2'),
        exact: true,
      })
      .click()
    await expect(library).toContainText(c.musicOrganizationSelected.replace('{count}', '2'))
    const table = library.getByRole('table', { name: c.musicLibraryInventory, exact: true })
    const inspect = table.getByRole('button', {
      name: c.musicLibraryOpenFile.replace('{name}', '01 - Lossless 24bit 192kHz.flac'),
      exact: true,
    })
    const conflict = table.getByRole('row').filter({
      has: page.getByRole('button', {
        name: c.musicLibraryOpenFile.replace('{name}', '01 - Lossless 24bit 192kHz.flac'),
        exact: true,
      }),
    })
    await expect(conflict.getByText('Tagged title · Conflicting title', { exact: true })).toBeVisible()
    await expect(conflict.getByText('MP3', { exact: true })).toBeVisible()
    await expect(conflict.getByText(c.musicAudioQuality_lossy, { exact: true })).toBeVisible()
    const sampleAndDepth = conflict.getByRole('cell').nth(5)
    await expect(sampleAndDepth).toContainText('44.1 kHz')
    await expect(sampleAndDepth.getByText(c.musicUnknown, { exact: true })).toBeVisible()
    const bitrateAndDuration = conflict.getByRole('cell').nth(6)
    await expect(bitrateAndDuration).toContainText('192 kbps')
    await expect(bitrateAndDuration.getByText('3:05', { exact: true })).toBeVisible()
    await expect(conflict.getByText(c.musicAudioQuality_hires, { exact: true })).toHaveCount(0)
    await expect(conflict.getByText(c.musicUnknown, { exact: true })).toBeVisible()
    await expect(conflict.getByText(c.musicAudioStatus_partial, { exact: true })).toBeVisible()
    await inspect.focus()
    await page.keyboard.press('Enter')
    const details = page.getByRole('dialog', { name: c.musicLibraryDetails, exact: true })
    await expect(details.getByRole('button', { name: c.close, exact: true })).toBeFocused()
    const identities = details.getByRole('region', { name: c.musicLibraryIdentity, exact: true })
    for (const label of [
      c.musicLibraryRecordingIds,
      c.musicLibraryReleaseTrackIds,
      c.musicLibraryReleaseIds,
      c.musicLibraryReleaseGroupIds,
    ])
      await expect(identities.getByText(label, { exact: true })).toBeVisible()
    for (const id of [
      '11111111-1111-4111-8111-111111111111',
      '22222222-2222-4222-8222-222222222222',
      '33333333-3333-4333-8333-333333333333',
      '44444444-4444-4444-8444-444444444444',
      '55555555-5555-4555-8555-555555555555',
    ])
      await expect(identities.getByText(id, { exact: true })).toBeVisible()
    await expect(identities.getByText('invalid-id', { exact: true })).toHaveCount(0)
    const tags = details.getByRole('table', { name: c.musicLibraryTagEvidence, exact: true })
    await expect(tags.getByRole('cell', { name: '3/7', exact: true })).toBeVisible()
    await expect(tags.getByRole('cell', { name: '5/7', exact: true })).toBeVisible()
    await expect(tags.getByText('invalid-id', { exact: true })).toBeVisible()
    await expect(tags.getByRole('cell', { name: c.musicAudioSource_tag, exact: true }).first()).toBeVisible()
    await expect(tags.getByRole('cell', { name: 'APE', exact: true }).first()).toBeVisible()
    await expect(details.getByText(c.musicAudioWarning_conflicting_tags, { exact: false })).toBeVisible()
    await expect(details.getByText(c.musicAudioWarning_extension_mismatch, { exact: false })).toBeVisible()
    const stream = details.getByRole('region', { name: c.musicLibraryStreamEvidence, exact: true })
    await expect(stream.getByText(c.musicAudioSource_stream, { exact: true })).toBeVisible()
    await expect(
      details
        .getByRole('region', { name: c.musicLibraryFilenameEvidence, exact: true })
        .getByText(c.musicLibraryFilenameHint, { exact: true }),
    ).toBeVisible()
    await details.screenshot({ path: `test-results/ui/music-audio-evidence-${language}.png`, animations: 'disabled' })
    const facts = details.locator(':scope > .evidence-facts')
    const pairedStatusAndDate = () =>
      facts
        .locator('dt')
        .evaluateAll((labels) => labels[1]?.getBoundingClientRect().top === labels[2]?.getBoundingClientRect().top)
    expect(await pairedStatusAndDate()).toBe(true)
    await page.setViewportSize({ width: 360, height: 720 })
    expect(await pairedStatusAndDate()).toBe(false)
    expect(await details.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true)
    await details.screenshot({
      path: `test-results/ui/music-audio-evidence-360-${language}.png`,
      animations: 'disabled',
    })
    await page.setViewportSize({ width: 1440, height: 1000 })
    await page.keyboard.press('Escape')
    await expect(inspect).toBeFocused()
    const unavailable = table.getByRole('row').filter({
      has: page.getByRole('button', {
        name: c.musicLibraryOpenFile.replace('{name}', '03 - HiRes FLAC 24bit.m4a'),
        exact: true,
      }),
    })
    await expect(unavailable.getByText(c.musicAudioAvailability_unavailable, { exact: true })).toBeVisible()
    await expect(unavailable.getByText(c.musicAudioStatus_failed, { exact: true })).toBeVisible()
    await expect(unavailable.getByRole('cell').nth(4).getByText(c.musicUnknown, { exact: true })).toHaveCount(2)
    await unavailable
      .getByRole('button', {
        name: c.musicLibraryOpenFile.replace('{name}', '03 - HiRes FLAC 24bit.m4a'),
        exact: true,
      })
      .click()
    await expect(details.getByText(c.musicLibraryNoStream, { exact: true })).toBeVisible()
    await expect(details.getByText(c.musicAudioWarning_probe_timeout, { exact: false })).toBeVisible()
    await page.keyboard.press('Escape')
    await table
      .getByRole('button', { name: c.musicLibraryOpenFile.replace('{name}', '04 - complete album.cue'), exact: true })
      .click()
    await expect(details.getByText(c.musicAudioWarning_cue_logical_tracks, { exact: false })).toBeVisible()
    await expect(
      details.getByText(`${c.musicAudioAvailability_present} · ${c.musicAudioStatus_partial}`, { exact: true }),
    ).toBeVisible()
    const cue = details.getByRole('region', { name: c.musicCueEvidence, exact: true })
    await expect(cue).toContainText(c.musicCueImage)
    await expect(cue).toContainText('Fixture Album')
    await expect(cue).toContainText('Opening')
    await expect(cue).toContainText('Finale')
    await expect(cue).toContainText(c.musicCueAutomationBlocked)
    await details.screenshot({
      path: `test-results/ui/music-cue-${language}.png`,
      animations: 'disabled',
    })
    await expect(details.getByText(c.musicLibraryNoTags, { exact: true })).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(table.getByText(c.musicAudioAvailability_missing, { exact: true })).toBeVisible()
    await expect(table.getByText(c.musicAudioAvailability_unchecked, { exact: true })).toBeVisible()
    await library.getByRole('button', { name: c.nextPage, exact: true }).click()
    await expect(
      table.getByRole('button', {
        name: c.musicLibraryOpenFile.replace('{name}', '101 - second-page.mp3'),
        exact: true,
      }),
    ).toBeVisible()
    expect(await commandArgs(page, 'music_library')).toEqual({ page: 2 })
    await library.getByRole('button', { name: c.previousPage, exact: true }).click()
    await expect(inspect).toBeVisible()
    await page.evaluate(() => {
      window.musicLibraryFixture.failLoad = true
    })
    await library.getByRole('button', { name: c.musicLibraryRefresh, exact: true }).click()
    await expect(library.getByRole('alert')).toContainText(c.errorTimeout)
    await expect(inspect).toBeVisible()
    await page.evaluate(() => {
      window.musicLibraryFixture.failLoad = false
    })
    await library.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(library.getByRole('alert')).toHaveCount(0)
    const libraryTab = page.getByRole('tab', { name: c.musicLocalLibrary, exact: true })
    await libraryTab.focus()
    await page.keyboard.press('ArrowLeft')
    await expect(page.getByRole('tab', { name: c.musicCatalog, exact: true })).toBeFocused()
    await expect(library).not.toBeVisible()
    await page.keyboard.press('End')
    const recordingTab = page.getByRole('tab', { name: c.recordingSubscriptions, exact: true })
    await expect(recordingTab).toBeFocused()
    await expect(recordingTab).toHaveAttribute('aria-selected', 'true')
    await expect(recordingTab).toHaveAttribute('tabindex', '0')
    await expect(page.getByRole('tabpanel', { name: c.recordingSubscriptions, exact: true })).toBeVisible()
    await expect(library).not.toBeVisible()
    await page.keyboard.press('ArrowLeft')
    const albumTab = page.getByRole('tab', { name: c.musicSubscriptions, exact: true })
    await expect(albumTab).toBeFocused()
    await expect(albumTab).toHaveAttribute('aria-selected', 'true')
    await expect(recordingTab).toHaveAttribute('aria-selected', 'false')
    await expect(recordingTab).toHaveAttribute('tabindex', '-1')
    await expect(library).not.toBeVisible()
    await page.keyboard.press('ArrowLeft')
    const lyricsTab = page.getByRole('tab', { name: c.musicLyrics, exact: true })
    await expect(lyricsTab).toBeFocused()
    await expect(lyricsTab).toHaveAttribute('aria-selected', 'true')
    await expect(page.getByRole('tabpanel', { name: c.musicLyrics, exact: true })).toBeVisible()
    await expect(albumTab).toHaveAttribute('aria-selected', 'false')
    await page.keyboard.press('ArrowLeft')
    await expect(libraryTab).toBeFocused()
    await expect(libraryTab).toHaveAttribute('aria-selected', 'true')
    await expect(albumTab).toHaveAttribute('aria-selected', 'false')
    await expect(library).toBeVisible()
    expect(errors).toEqual([])
  })

  test(`local audio scans retain successful snapshot through failures, cancel and restart in ${language}`, async ({
    page,
  }) => {
    const c = language === 'en' ? en : zhHans
    await page.clock.install()
    await installMusicLibraryFixture(page, language)
    await page.goto('/')
    const library = await enterLibrary(page, c)
    const root = library.getByRole('textbox', { name: c.musicLibraryRoot, exact: true })
    const scan = library.getByRole('button', { name: c.musicLibraryScan, exact: true })
    const savedRoot = c.musicLibrarySavedRoot.replace('{root}', '/Music/Saved')
    await expect(root).toHaveValue('/Music/Saved')
    await root.fill('relative/music')
    await scan.click()
    await expect(library.getByRole('alert')).toContainText(c.musicLibraryAbsoluteRoot)
    expect(await commandArgs(page, 'scan_music_library')).toBeUndefined()
    await root.fill('/Music/Attempted')
    await page.evaluate(() => {
      window.musicLibraryFixture.failScan = true
    })
    await scan.click()
    await expect(library.getByRole('alert')).toContainText(c.errorTimeout)
    await root.fill('/Music/New draft')
    await page.evaluate(() => {
      window.musicLibraryFixture.failScan = false
    })
    await library.getByRole('button', { name: c.browseRetry, exact: true }).click()
    expect(await commandArgs(page, 'scan_music_library')).toEqual({ root: '/Music/Attempted' })
    await expect(library.getByRole('button', { name: c.musicLibraryCancel, exact: true })).toBeVisible()
    await expect(root).toHaveValue('/Music/New draft')
    await expect(library.getByText(savedRoot, { exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.musicLibraryFixture.finish('failed')
    })
    await page.clock.fastForward(1600)
    await expect(library.getByText(c.musicLibrarySnapshotRetained, { exact: true })).toBeVisible()
    await expect(library.getByText(c.musicLibraryScanUnavailable, { exact: true })).toBeVisible()
    await expect(library.getByText(savedRoot, { exact: true })).toBeVisible()
    await expect(root).toHaveValue('/Music/New draft')
    await expect(library.getByRole('table', { name: c.musicLibraryInventory, exact: true })).toBeVisible()
    await root.fill('/Music/Cancelled')
    await scan.click()
    await expect(library.getByRole('button', { name: c.musicLibraryCancel, exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.musicLibraryFixture.failCancel = true
    })
    await library.getByRole('button', { name: c.musicLibraryCancel, exact: true }).click()
    await expect(library.getByRole('alert')).toContainText(c.errorTimeout)
    await page.evaluate(() => {
      window.musicLibraryFixture.failCancel = false
    })
    await library.getByRole('button', { name: c.browseRetry, exact: true }).click()
    expect(await commandArgs(page, 'cancel_job')).toEqual({ id: 'scan-new' })
    await expect(library.getByText(c.musicLibrarySnapshotRetained, { exact: true })).toBeVisible()
    await expect(library.getByText(savedRoot, { exact: true })).toBeVisible()
    await root.fill('/Music/After restart')
    await scan.click()
    await expect(library.getByRole('button', { name: c.musicLibraryCancel, exact: true })).toBeVisible()
    await page.reload()
    const resumed = await enterLibrary(page, c)
    await expect(resumed.getByRole('button', { name: c.musicLibraryCancel, exact: true })).toBeVisible()
    await expect(resumed.getByRole('textbox', { name: c.musicLibraryRoot, exact: true })).toHaveValue('/Music/Saved')
    await page.evaluate(() => {
      window.musicLibraryFixture.finish('interrupted')
    })
    await page.clock.fastForward(1600)
    await expect(resumed.getByText(c.musicLibrarySnapshotRetained, { exact: true })).toBeVisible()
    await expect(resumed.getByText(savedRoot, { exact: true })).toBeVisible()
    await resumed.getByRole('textbox', { name: c.musicLibraryRoot, exact: true }).fill('/Music/Success')
    await resumed.getByRole('button', { name: c.musicLibraryScan, exact: true }).click()
    await expect(resumed.getByRole('button', { name: c.musicLibraryCancel, exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.musicLibraryFixture.failLoad = true
    })
    await page.clock.fastForward(1600)
    await expect(resumed.getByRole('alert')).toContainText(c.musicLibraryPollStopped)
    await expect(resumed.getByRole('table', { name: c.musicLibraryInventory, exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.musicLibraryFixture.failLoad = false
      window.musicLibraryFixture.finish('completed')
    })
    await resumed.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(
      resumed.getByText(c.musicLibrarySavedRoot.replace('{root}', '/Music/Success'), { exact: true }),
    ).toBeVisible()
    await expect(resumed.getByRole('button', { name: c.musicLibraryCancel, exact: true })).toHaveCount(0)
    await page.reload()
    const completed = await enterLibrary(page, c)
    await expect(completed.getByRole('textbox', { name: c.musicLibraryRoot, exact: true })).toHaveValue(
      '/Music/Success',
    )
    await expect(completed.getByText(c.musicLibrarySnapshotRetained, { exact: true })).toHaveCount(0)
  })

  test(`local audio paging ignores late hidden requests in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installMusicLibraryFixture(page, language)
    await page.goto('/')
    const library = await enterLibrary(page, c)
    await expect(library.getByRole('textbox', { name: c.musicLibraryRoot, exact: true })).toHaveValue('/Music/Saved')
    await page.evaluate(() => {
      window.musicLibraryFixture.hold['page:2'] = true
    })
    await library.getByRole('button', { name: c.nextPage, exact: true }).click()
    await page.waitForFunction(() => Boolean(window.musicLibraryFixture.pending['page:2']))
    await page.getByRole('tab', { name: c.musicCatalog, exact: true }).click()
    await page.getByRole('tab', { name: c.musicLocalLibrary, exact: true }).click()
    const table = library.getByRole('table', { name: c.musicLibraryInventory, exact: true })
    await expect(
      table.getByRole('button', {
        name: c.musicLibraryOpenFile.replace('{name}', '01 - Lossless 24bit 192kHz.flac'),
        exact: true,
      }),
    ).toBeVisible()
    await releasePage(page, 'page:2')
    await expect(table.getByText('Second page audio', { exact: true })).toHaveCount(0)
    await expect(library.getByRole('navigation', { name: c.musicLibraryPages, exact: true })).toContainText(
      c.browsePage.replace('{page}', '1').replace('{pages}', '2'),
    )
    await table
      .getByRole('button', { name: c.musicLibraryOpenFile.replace('{name}', '02 - measured.flac'), exact: true })
      .click()
    const details = page.getByRole('dialog', { name: c.musicLibraryDetails, exact: true })
    await expect(details).toBeVisible()
    // A native close event must clear the selected evidence before returning.
    await page.evaluate(() => {
      document.querySelector<HTMLDialogElement>('.library-evidence-dialog')?.close()
    })
    await expect(details).not.toBeVisible()
    await page.getByRole('tab', { name: c.musicCatalog, exact: true }).click()
    await page.getByRole('tab', { name: c.musicLocalLibrary, exact: true }).click()
    await expect(details).not.toBeVisible()
    await page.clock.install()
    await library.getByRole('button', { name: c.musicLibraryScan, exact: true }).click()
    await expect(library.getByRole('button', { name: c.musicLibraryCancel, exact: true })).toBeVisible()
    await expect(library.getByRole('button', { name: c.musicLibraryRefresh, exact: true })).toBeEnabled()
    await page.getByRole('tab', { name: c.musicCatalog, exact: true }).click()
    const requests = await page.evaluate(
      () => window.musicLibraryFixture.calls.filter((call) => call.type === 'music_library').length,
    )
    await page.clock.fastForward(5000)
    expect(
      await page.evaluate(
        () => window.musicLibraryFixture.calls.filter((call) => call.type === 'music_library').length,
      ),
    ).toBe(requests)
    await page.getByRole('tab', { name: c.musicLocalLibrary, exact: true }).click()
    await expect(library.getByRole('button', { name: c.musicLibraryCancel, exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.musicLibraryFixture.finish('completed')
    })
    await page.clock.fastForward(1600)
    await expect(library.getByRole('button', { name: c.musicLibraryCancel, exact: true })).toHaveCount(0)
  })

  test(`batch local lyrics uses explicit files and preserves partial outcomes in ${language}`, async ({ page }) => {
    const c = language === 'en' ? en : zhHans
    await installMusicLibraryFixture(page, language)
    await page.goto('/')
    const library = await enterLibrary(page, c)
    const table = library.getByRole('table', { name: c.musicLibraryInventory, exact: true })
    await table
      .getByRole('checkbox', {
        name: c.musicOrganizationSelect.replace('{name}', '01 - Lossless 24bit 192kHz.flac'),
        exact: true,
      })
      .check()
    await table
      .getByRole('checkbox', {
        name: c.musicOrganizationSelect.replace('{name}', '02 - measured.flac'),
        exact: true,
      })
      .check()
    await library.getByRole('button', { name: c.musicLyricsBatchOpen, exact: true }).click()
    const dialog = page.getByRole('dialog', { name: c.musicLyricsBatchTitle, exact: true })
    await expect(dialog).toBeVisible()
    await expect(dialog.getByText(c.musicLyricsBatchSelected.replace('{count}', '2'), { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.musicLyricsBatchLimit, { exact: true })).toBeVisible()
    await dialog.getByRole('combobox', { name: c.musicLyricsScrapePolicy, exact: true }).selectOption('missing_only')
    await page.evaluate(() => {
      window.musicLibraryFixture.failLyricsBatch = true
    })
    page.once('dialog', (prompt) => void prompt.accept())
    await dialog.getByRole('button', { name: c.musicLyricsBatchRun, exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText(c.errorTimeout)
    await page.evaluate(() => {
      window.musicLibraryFixture.failLyricsBatch = false
    })
    page.once('dialog', (prompt) => void prompt.accept())
    await dialog.getByRole('button', { name: c.browseRetry, exact: true }).click()
    await expect(dialog.getByText(c.musicLyricsBatchSelected.replace('{count}', '2'), { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.musicLyricsBatchStatus_saved, { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.musicLyricsBatchStatus_timeout, { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.musicLyricsBatchState_saved, { exact: true })).toBeVisible()
    await expect(dialog.getByText(c.musicLyricsBatchState_timeout, { exact: true })).toBeVisible()
    expect(await commandArgs(page, 'scrape_music_library_lyrics_batch')).toEqual({
      file_ids: ['conflict', 'hires'],
      policy: 'missing_only',
    })
    await dialog.screenshot({
      path: `test-results/ui/music-lyrics-batch-${language}.png`,
      animations: 'disabled',
    })
    await dialog.getByRole('button', { name: c.close, exact: true }).click()
    await expect(dialog).not.toBeVisible()
  })
}
