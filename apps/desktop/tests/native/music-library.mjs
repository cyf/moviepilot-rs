import assert from 'node:assert/strict'
import { statSync } from 'node:fs'
import { mkdtemp, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { workspaceRoot } from '../../../../tools/workspace/paths.mjs'
import { navigate } from './navigate.mjs'

const fileIdentity = (value) => {
  const stats = statSync(value)
  return `${stats.dev}:${stats.ino}`
}

// Native IPC, SQLite and real generated audio, without a decoder runtime or
// fixture secrets. These audio bytes contain only synthetic digital silence.
export async function smokeMusicLibrary(page, waitForNative) {
  const execute = (command) =>
    page.evaluate(
      async (command) =>
        window.__TAURI_INTERNALS__.invoke('execute', {
          generation: (await window.__TAURI_INTERNALS__.invoke('server_selection')).session.generation,
          command,
        }),
      command,
    )
  const settings = await execute({ type: 'get_settings' })
  const secrets = await execute({ type: 'secret_status' })
  const root = await mkdtemp(join(tmpdir(), 'moviepilot-audio-夜曲-'))
  const fixtures = join(workspaceRoot, 'packages/core/tests/fixtures/audio')
  const flac = await readFile(join(fixtures, 'flac-24-96000.flac'))
  const mp3 = await readFile(join(fixtures, 'mp3-cbr.mp3'))
  const flacPath = join(root, 'Native 夜曲.flac')
  const mp3Path = join(root, 'Claim.Lossless.24bit.192kHz.flac')
  await writeFile(flacPath, flac)
  await writeFile(mp3Path, mp3)
  await writeFile(join(root, 'broken.flac'), flac.subarray(0, 12))
  await writeFile(
    join(root, 'unsupported.mid'),
    Buffer.from('MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x04\0\xff\x2f\0', 'binary'),
  )
  await writeFile(
    join(root, 'album.cue'),
    'PERFORMER "Native Artist"\nTITLE "Native Album"\nFILE "Native 夜曲.flac" WAVE\n  TRACK 01 AUDIO\n    TITLE "Opening"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE "Finale"\n    INDEX 01 00:00:37\n',
  )
  try {
    for (const language of ['en', 'zh-Hans']) {
      const en = language === 'en'
      // Local evidence must work without a configured online metadata source.
      await execute({
        type: 'save_settings',
        args: {
          settings: {
            ...settings,
            musicbrainz_url: '',
            lrclib_url: '',
            amll_url: '',
            theaudiodb_url: '',
            language,
            theme: en ? 'light' : 'dark',
          },
        },
      })
      await page.reload()
      await navigate(page, en ? 'Music' : '音乐')
      await page.getByRole('tab', { name: en ? 'Local library' : '本地音乐库', exact: true }).click()
      const library = page.getByRole('region', { name: en ? 'Local library' : '本地音乐库', exact: true })
      const directory = library.getByRole('textbox', { name: en ? 'Music directory' : '音乐目录', exact: true })
      const previous = (await execute({ type: 'music_library', args: { page: 1 } })).last_scan
      if (en) await directory.fill(root)
      else {
        const savedDirectory = previous.root.replace('\\\\?\\', '').replaceAll('\\', '/')
        await waitForNative(
          () => directory.inputValue().then((value) => value === savedDirectory),
          'Saved audio directory did not load for the second scan',
        )
      }
      await library.getByRole('button', { name: en ? 'Scan directory' : '扫描目录', exact: true }).click()
      await waitForNative(async () => {
        const state = await execute({ type: 'music_library', args: { page: 1 } })
        const error = library.getByRole('alert').first()
        if (await error.isVisible()) assert.fail(`Native audio scan failed: ${await error.innerText()}`)
        return (
          state.scan?.state === 'completed' && state.last_scan?.revision !== previous?.revision && state.total === 5
        )
      }, 'Native audio scan did not publish its inventory')
      const groups = await execute({ type: 'music_library_groups', args: { page: 1 } })
      assert(groups.total > 0)
      assert(groups.items.every((group) => group.file_ids.length === 0))
      const groupPanel = library.getByRole('region', {
        name: en ? 'Album candidates from file evidence' : '根据文件证据发现的专辑候选',
        exact: true,
      })
      await groupPanel.waitFor()
      await waitForNative(
        () =>
          groupPanel
            .locator('[data-group-id]')
            .count()
            .then((count) => count === groups.items.length),
        'Group candidates did not adopt the latest inventory revision',
      )
      assert.equal(
        await groupPanel
          .getByRole('button', {
            name: en ? 'Identify this group' : '识别此分组',
            exact: true,
          })
          .count(),
        0,
        'CUE evidence must block group identification',
      )
      await groupPanel.screenshot({
        path: `test-results/native/music-library-groups-${language}.png`,
        animations: 'disabled',
      })
      const inspect = library.getByRole('button', {
        name: en ? 'Inspect audio: Native 夜曲.flac' : '查看音频：Native 夜曲.flac',
        exact: true,
      })
      await inspect.waitFor()
      const snapshot = await execute({ type: 'music_library', args: { page: 1 } })
      assert.equal(fileIdentity(snapshot.root), fileIdentity(root))
      assert.equal(snapshot.last_scan.present, 5)
      assert.equal(snapshot.last_scan.read, 0)
      assert.equal(snapshot.last_scan.partial, 3)
      assert.equal(snapshot.last_scan.failed, 1)
      assert.equal(snapshot.last_scan.unsupported, 1)
      const audio = snapshot.files.find((file) => file.evidence.filename.name === 'Native 夜曲.flac')
      assert.equal(audio.evidence.properties.codec, 'flac')
      assert.equal(audio.evidence.properties.sample_rate, 96000)
      assert.equal(audio.evidence.properties.bit_depth, 24)
      assert.equal(audio.evidence.properties.quality, 'hires')
      assert.deepEqual(audio.evidence.identity.recording_ids, ['11111111-1111-4111-8111-111111111111'])
      assert.deepEqual(audio.evidence.identity.release_track_ids, ['44444444-4444-4444-8444-444444444444'])
      assert.equal(audio.evidence.cue.kind, 'image')
      assert(audio.evidence.warnings.some((warning) => warning.code === 'cue_logical_tracks'))
      const claim = snapshot.files.find((file) => file.evidence.filename.name.startsWith('Claim.'))
      assert.equal(claim.evidence.properties.codec, 'mp3')
      assert.equal(claim.evidence.properties.lossless, false)
      assert.equal(claim.evidence.properties.quality, 'lossy')
      assert(claim.evidence.warnings.some((warning) => warning.code === 'extension_mismatch'))
      const cue = snapshot.files.find((file) => file.evidence.filename.name === 'album.cue')
      assert.equal(cue.evidence.cue.kind, 'image')
      assert.equal(cue.evidence.cue.tracks.length, 2)
      assert.equal(cue.evidence.cue.tracks[0].title, 'Opening')
      assert(cue.evidence.warnings.some((warning) => warning.code === 'cue_logical_tracks'))
      assert(!(await library.textContent()).includes('\\\\?\\'), 'The CEF view exposed a verbatim Windows path')
      const watch = library.getByRole('checkbox', {
        name: en ? 'Watch folder changes' : '监听目录变更',
        exact: true,
      })
      const beforeWatchScan = snapshot.last_scan.revision
      if (!snapshot.watching) await watch.click()
      await waitForNative(async () => {
        const state = await execute({ type: 'music_library', args: { page: 1 } })
        return (
          state.watching === true &&
          (snapshot.watching || state.last_scan.revision !== beforeWatchScan) &&
          !['queued', 'running'].includes(state.scan?.state)
        )
      }, 'Native music watcher did not persist and reconcile its enabled state')
      await waitForNative(() => watch.isChecked(), 'Native music watcher did not show its saved state')
      const watchedSnapshot = await execute({ type: 'music_library', args: { page: 1 } })
      await library.screenshot({ path: `test-results/native/music-library-${language}.png`, animations: 'disabled' })
      await inspect.click()
      const dialog = page.getByRole('dialog', { name: en ? 'Audio evidence' : '音频证据', exact: true })
      await dialog.getByText('11111111-1111-4111-8111-111111111111', { exact: true }).first().waitFor()
      await dialog.getByText('44444444-4444-4444-8444-444444444444', { exact: true }).first().waitFor()
      await dialog.screenshot({ path: `test-results/native/music-evidence-${language}.png`, animations: 'disabled' })
      await page.keyboard.press('Escape')
      await library
        .getByRole('button', {
          name: en ? 'Inspect audio: album.cue' : '查看音频：album.cue',
          exact: true,
        })
        .click()
      await dialog
        .getByRole('region', {
          name: en ? 'CUE track evidence' : 'CUE 曲目证据',
          exact: true,
        })
        .waitFor()
      await dialog.getByText(en ? 'Image CUE' : '整轨 CUE', { exact: false }).waitFor()
      await dialog.getByText('Opening', { exact: true }).waitFor()
      await dialog.getByText('Finale', { exact: true }).waitFor()
      await dialog
        .getByText(en ? 'These logical tracks are read-only evidence.' : '这些逻辑曲目仅作为只读证据。', {
          exact: false,
        })
        .waitFor()
      await dialog.screenshot({
        path: `test-results/native/music-cue-${language}-${en ? 'light' : 'dark'}.png`,
        animations: 'disabled',
      })
      await page.keyboard.press('Escape')
      await page.reload()
      await navigate(page, en ? 'Music' : '音乐')
      await page.getByRole('tab', { name: en ? 'Local library' : '本地音乐库', exact: true }).click()
      await waitForNative(
        () =>
          directory.inputValue().then((value) => value === snapshot.root.replace('\\\\?\\', '').replaceAll('\\', '/')),
        'Saved audio directory did not reload',
      )
      const persisted = await execute({ type: 'music_library', args: { page: 1 } })
      assert.equal(persisted.last_scan.revision, watchedSnapshot.last_scan.revision)
      assert.equal(persisted.total, 5)
      assert.equal(persisted.watching, true)
    }
    assert.equal((await execute({ type: 'set_music_library_watching', args: { enabled: false } })).watching, false)
    assert.deepEqual(await readFile(flacPath), flac)
    assert.deepEqual(await readFile(mp3Path), mp3)
    assert.deepEqual(await execute({ type: 'secret_status' }), secrets)
    console.log(
      'PASS: native bilingual local audio scans, measured FLAC/MP3 facts independent of filename claims, distinct recording/release-track IDs, parsed image-CUE tracks with automation blocking, persisted watch state, unsupported/corrupt status, SQLite report/root reload and preserved source bytes without external metadata or OS-vault fixture writes.',
    )
  } finally {
    await execute({ type: 'save_settings', args: { settings } })
    const cleanupRoot = await realpath(root)
    assert.equal(dirname(cleanupRoot).toLowerCase(), (await realpath(tmpdir())).toLowerCase())
    assert(basename(cleanupRoot).startsWith('moviepilot-audio-夜曲-'))
    await rm(cleanupRoot, { recursive: true, force: true })
  }
}
