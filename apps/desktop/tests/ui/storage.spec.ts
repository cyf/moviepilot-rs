import { expect, type Page, test } from '@playwright/test'
import {
  DEFAULT_NAMING,
  DEFAULT_POSTPROCESSING,
  type Job,
  type Settings,
  type StorageConnection,
  type StorageEntry,
  type StorageExportChunk,
  type StorageExportManifest,
  type StorageRoot,
} from '../../src/shared/api/generated'
import { en, zhHans } from '../../src/shared/i18n'
import { navigate, resolvedToken } from './navigate'

type Call = { type: string; args?: Record<string, unknown> }
type Fixture = {
  calls: Call[]
  entries: Record<string, StorageEntry[]>
  jobs: Job[]
  failures: Record<string, string>
  holdPreviews: boolean
  pendingPreviews: Array<{ path: string; resolve: (failure?: string) => void }>
  exportManifest: StorageExportManifest | null
  exportChunks: StorageExportChunk[]
}
declare global {
  interface Window {
    storageFixture: Fixture
  }
}
const errors = new WeakMap<Page, string[]>()
test.beforeEach(({ page }) => {
  const list: string[] = []
  errors.set(page, list)
  page.on('pageerror', (error) => list.push(error.message))
  page.on('console', (message) => {
    if (/intlify|compilation/i.test(message.text())) list.push(message.text())
  })
})
test.afterEach(({ page }) => expect(errors.get(page)).toEqual([]))

async function install(page: Page, language: 'en' | 'zh-Hans', includeArchive = false) {
  const settings: Settings = {
    memory_cache: true,
    recognition_words: [],
    download_directory: null,
    tmdb_url: 'https://api.themoviedb.org/3',
    metadata_provider: 'tmdb',
    bangumi_url: 'https://api.bgm.tv',
    anilist_url: 'https://graphql.anilist.co',
    douban_url: 'https://frodo.douban.com/api/v2',
    douban_music_url: 'https://music.douban.com',
    tvdb_url: 'https://api4.thetvdb.com/v4',
    imdb_suggestion_url: 'https://v2.sg.media-imdb.com/suggestion/x',
    imdb_graphql_url: 'https://caching.graphql.imdb.com/',
    musicbrainz_url: 'https://musicbrainz.org/ws/2',
    coverart_url: 'https://coverartarchive.org',
    listenbrainz_url: 'https://api.listenbrainz.org/1',
    lrclib_url: 'https://lrclib.net',
    amll_url: 'https://api.amll.dev',
    theaudiodb_url: 'https://www.theaudiodb.com/api/v1/json',
    music_catalog_sources: ['musicbrainz', 'theaudiodb', 'doubanmusic'],
    prowlarr_url: '',
    qbittorrent_url: '',
    qbittorrent_username: '',
    downloader_kind: 'qbittorrent',
    transmission_url: '',
    transmission_username: '',
    rtorrent_url: '',
    rtorrent_username: '',
    library_path: '/Library',
    library_watch_enabled: false,
    path_mappings: [],
    language,
    theme: language === 'en' ? 'light' : 'dark',
    hue: 280,
    subscription_search_interval_hours: 24,
    media_server_url: '',
    media_server_kind: 'jellyfin',
    media_server_sync_enabled: false,
    naming: DEFAULT_NAMING,
    postprocessing: DEFAULT_POSTPROCESSING,
    plugin_python_path: '',
    subtitle_default_language: '',
    fanart_enable: true,
    fanart_lang: 'zh,en',
    fanart_url: 'https://webservice.fanart.tv/v3',
  }
  await page.addInitScript(
    ({ settings, includeArchive }) => {
      const clone = <T>(value: T): T => JSON.parse(JSON.stringify(value))
      const roots: StorageRoot[] = [
        {
          id: 'library',
          kind: 'library',
          name: '',
          path: '/Library',
          available: true,
          revision: 'library-r1',
          read_only: false,
        },
        {
          id: 'download:a:0',
          kind: 'downloads',
          name: 'A',
          path: '/Downloads/A',
          available: true,
          revision: 'download-a-r1',
          read_only: false,
        },
        {
          id: 'download:b:0',
          kind: 'downloads',
          name: 'B',
          path: '/Downloads/B',
          available: true,
          revision: 'download-b-r1',
          read_only: false,
        },
        {
          id: 'webdav:remote',
          kind: 'remote',
          name: 'Cloud NAS',
          path: 'https://dav.example.test/media',
          available: true,
          revision: 'webdav-r1',
          read_only: false,
        },
      ]
      const connections: StorageConnection[] = [
        {
          config: {
            id: 'remote',
            revision: 'webdav-r1',
            name: 'Cloud NAS',
            kind: 'webdav',
            url: 'https://dav.example.test',
            base_path: 'media',
            enabled: true,
          },
          credential_saved: true,
        },
      ]
      if (includeArchive) {
        roots.push({
          id: 'webdav:archive',
          kind: 'remote',
          name: 'Archive NAS',
          path: 'https://archive.example.test/media',
          available: true,
          revision: 'archive-r1',
          read_only: false,
        })
      }
      const entry = (name: string, kind: StorageEntry['kind'] = 'file'): StorageEntry => ({
        path: name,
        name,
        kind,
        size: 2048,
        modified_at: '2026-10-29T01:00:00Z',
        hidden: name.startsWith('.'),
        revision: kind === 'symlink' ? '' : `${name}-r1`,
      })
      const fixture: Fixture = {
        calls: [],
        failures: {},
        jobs: [],
        holdPreviews: false,
        pendingPreviews: [],
        exportManifest: null,
        exportChunks: [],
        entries: {
          'library:': [
            entry('目录', 'directory'),
            entry('movie.mkv'),
            entry('cover.png'),
            entry('notes.txt'),
            entry('existing.mkv'),
            entry('.secret'),
            entry('link', 'symlink'),
            { ...entry('CON'), revision: '' },
          ],
          'library:目录': [{ ...entry('episode.mkv'), path: '目录/episode.mkv' }],
          'download:a:0:': [entry('A-file.mkv')],
          'download:b:0:': [entry('B-file.mkv')],
          'webdav:remote:': [entry('Remote folder', 'directory'), entry('remote.txt'), entry('.remote-secret')],
          'webdav:remote:Remote folder': [
            { ...entry('远程封面.png'), path: 'Remote folder/远程封面.png' },
            { ...entry('poster.jpg'), path: 'Remote folder/poster.jpg' },
            { ...entry('unsupported.gif'), path: 'Remote folder/unsupported.gif' },
          ],
        },
      }
      window.storageFixture = fixture
      Object.defineProperty(window, 'isTauri', { value: true })
      Object.defineProperty(window, '__TAURI_EVENT_PLUGIN_INTERNALS__', {
        value: { unregisterListener: () => undefined },
      })
      Object.defineProperty(window, '__TAURI_INTERNALS__', {
        value: {
          transformCallback: () => 1,
          invoke: async (command: string, payload?: { command: Call }) => {
            if (command === 'server_selection') {
              const bridge = Reflect.get(window, '__TAURI_INTERNALS__')
              const settings = await bridge.invoke('execute', { command: { type: 'get_settings' } })
              return {
                target: 'local',
                endpoint: null,
                session: { target: 'local', endpoint: null, generation: 1, settings },
              }
            }
            if (command === 'plugin:event|listen') return 1
            if (command === 'plugin:event|unlisten') return
            if (!payload) throw new Error('Expected invocation payload')
            const call = clone(payload.command)
            fixture.calls.push(call)
            const args = call.args ?? {}
            const request = (args.request ?? {}) as Record<string, unknown>
            if (fixture.failures[call.type])
              throw { code: fixture.failures[call.type], message: 'Fixture failure', retryable: false }
            const root = roots.find((root) => root.id === request.root_id)
            switch (call.type) {
              case 'get_settings':
                return clone(settings)
              case 'secret_status':
                return {}
              case 'dashboard':
                return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
              case 'server_media_counts': {
                const counts = { movies: 0, shows: 0, episodes: null, music: 0 }
                return { totals: counts, monthly: counts, week: [] }
              }
              case 'system_activity':
                return { cpu_percent: 0, received_per_second: 0, sent_per_second: 0 }
              case 'downloader_connections':
                return { instances: [], default_id: null }
              case 'media_server_connections':
                return []
              case 'jobs':
                return clone(fixture.jobs)
              case 'storage_roots':
                return clone(roots)
              case 'storage_connections':
                return clone(connections)
              case 'storage_remote_list': {
                const remote = roots.find(
                  (root) => root.kind === 'remote' && root.id.split(':')[1] === args.request?.connection_id,
                )
                if (!remote) throw new Error('Unknown remote root')
                const path = String(args.request?.path ?? '')
                return {
                  root: clone(remote),
                  path,
                  entries: clone(fixture.entries[`${remote.id}:${path}`] ?? []),
                  truncated: false,
                }
              }
              case 'storage_list': {
                if (!root) throw new Error('Unknown root')
                const path = String(request.path ?? '')
                const entries = fixture.entries[`${root.id}:${path}`] ?? []
                return {
                  root: clone(root),
                  path,
                  entries: clone(entries.filter((item) => request.show_hidden || !item.hidden)),
                  truncated: false,
                }
              }
              case 'preview_storage_image': {
                const path = String(request.path)
                const parent = path.split('/').slice(0, -1).join('/')
                const found = root && fixture.entries[`${root.id}:${parent}`]?.find((entry) => entry.path === path)
                if (
                  !root ||
                  request.root_revision !== root.revision ||
                  !found ||
                  request.revision !== found.revision ||
                  !/\.(?:png|jpe?g)$/i.test(found.name)
                )
                  throw { code: 'storage_changed' }
                if (fixture.holdPreviews)
                  await new Promise<void>((resolve, reject) => {
                    fixture.pendingPreviews.push({
                      path,
                      resolve: (failure) => {
                        if (failure) reject({ code: failure, message: 'Delayed fixture failure', retryable: false })
                        else resolve()
                      },
                    })
                  })
                const jpeg = /\.jpe?g$/i.test(found.name)
                const canvas = document.createElement('canvas')
                canvas.width = 1
                canvas.height = 1
                return {
                  mime_type: jpeg ? 'image/jpeg' : 'image/png',
                  data: jpeg
                    ? canvas.toDataURL('image/jpeg').split(',')[1]
                    : 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=',
                  revision: found.revision,
                  width: 1,
                  height: 1,
                }
              }
              case 'download_storage_file':
                if (
                  !root ||
                  request.root_revision !== root.revision ||
                  request.path !== 'notes.txt' ||
                  request.revision !== 'notes.txt-r1'
                )
                  throw { code: 'storage_changed' }
                return {
                  name: 'notes.txt',
                  mime_type: 'text/plain',
                  data: 'bWVkaWEgbm90ZXMK',
                  size: 12,
                  revision: 'notes.txt-r1',
                }
              case 'download_storage_remote_file':
                if (request.connection_id !== 'remote' || request.path !== 'remote.txt')
                  throw { code: 'storage_changed' }
                return {
                  name: 'remote.txt',
                  mime_type: 'text/plain',
                  data: 'cmVtb3RlIGZpbGUK',
                  size: 12,
                  revision: 'remote.txt-r1',
                }
              case 'start_storage_file_export': {
                if (
                  !root ||
                  request.root_revision !== root.revision ||
                  request.path !== 'notes.txt' ||
                  request.revision !== 'notes.txt-r1'
                )
                  throw { code: 'storage_changed' }
                const exportJob: Job = {
                  id: 'export-job',
                  kind: 'storage_export',
                  title: 'notes.txt',
                  state: 'running',
                  detail: '',
                  localized_detail: null,
                  created_at: '2026-10-29T01:00:00Z',
                  subscription_search: null,
                }
                fixture.jobs = [exportJob]
                fixture.exportManifest = null
                fixture.exportChunks = [
                  {
                    job_id: 'export-job',
                    index: 0,
                    total: 2,
                    offset: 0,
                    size: 8,
                    data: 'bWVkaWEgbm8=',
                    name: 'notes.txt',
                    mime_type: 'text/plain',
                    complete: false,
                  } as unknown as StorageExportChunk,
                  {
                    job_id: 'export-job',
                    index: 1,
                    total: 2,
                    offset: 8,
                    size: 4,
                    data: 'dGVzCg==',
                    name: 'notes.txt',
                    mime_type: 'text/plain',
                    complete: true,
                  } as unknown as StorageExportChunk,
                ]
                return clone(exportJob)
              }
              case 'start_storage_remote_file_export': {
                if (
                  request.connection_id !== 'remote' ||
                  request.path !== 'remote.txt' ||
                  request.revision !== 'remote.txt-r1'
                )
                  throw { code: 'storage_changed' }
                const exportJob: Job = {
                  id: 'remote-export-job',
                  kind: 'storage_export',
                  title: 'remote.txt',
                  state: 'running',
                  detail: '',
                  localized_detail: null,
                  created_at: '2026-10-29T01:00:00Z',
                  subscription_search: null,
                }
                fixture.jobs = [exportJob]
                fixture.exportManifest = null
                fixture.exportChunks = [
                  {
                    job_id: 'remote-export-job',
                    index: 0,
                    total: 1,
                    offset: 0,
                    size: 12,
                    data: 'cmVtb3RlIGZpbGUK',
                    name: 'remote.txt',
                    mime_type: 'text/plain',
                    complete: true,
                  } as unknown as StorageExportChunk,
                ]
                return clone(exportJob)
              }
              case 'storage_export_manifest': {
                const exportJob = fixture.jobs.find((item) => item.id === args.job_id)
                if (exportJob?.state !== 'completed' || !fixture.exportChunks.length) throw { code: 'storage_export' }
                const first = fixture.exportChunks[0]
                fixture.exportManifest = {
                  job_id: exportJob.id,
                  name: first.name,
                  mime_type: first.mime_type,
                  size: first.name === 'remote.txt' ? 12 : 12,
                  revision: first.name === 'remote.txt' ? 'remote.txt-r1' : 'notes.txt-r1',
                  chunk_size: 8,
                  chunk_count: fixture.exportChunks.length,
                  created_at: '2026-10-29T01:00:00Z',
                  source: first.name === 'remote.txt' ? 'webdav' : 'local',
                } as unknown as StorageExportManifest
                return clone(fixture.exportManifest)
              }
              case 'read_storage_export_chunk':
                if (request.job_id !== fixture.jobs[0]?.id) throw { code: 'storage_export' }
                return clone(fixture.exportChunks[Number(request.index)])
              case 'discard_storage_export':
                fixture.exportManifest = null
                fixture.exportChunks = []
                return null
              case 'save_storage_connection': {
                const config = clone(args.config) as StorageConnection['config']
                config.id = config.id || 'new-remote'
                config.revision = 'saved-remote'
                connections.push({ config, credential_saved: !!args.credentials })
                if (['alistgo', 'rclone', 'smb', 'alipan', 'u115'].includes(config.kind)) {
                  const id = `${config.kind}:${config.id}`
                  roots.push({
                    id,
                    kind: 'remote',
                    name: config.name,
                    path: config.url,
                    available: true,
                    revision: config.revision,
                    read_only: false,
                  })
                  fixture.entries[`${id}:`] = [entry('catalog.txt')]
                }
                return clone(connections.at(-1))
              }
              case 'begin_u115_authorization':
              case 'begin_alipan_authorization': {
                const canvas = document.createElement('canvas')
                canvas.width = canvas.height = 164
                const context = canvas.getContext('2d')
                if (!context) throw new Error('Canvas is unavailable')
                context.fillStyle = '#fff'
                context.fillRect(0, 0, 164, 164)
                context.fillStyle = '#000'
                let bits = 0x89abcdef
                for (let row = 0; row < 33; row++) {
                  for (let column = 0; column < 33; column++) {
                    bits = (Math.imul(bits, 1664525) + 1013904223) | 0
                    if (bits < 0) {
                      context.fillRect(16 + column * 4, 16 + row * 4, 4, 4)
                    }
                  }
                }
                return {
                  qr_url: 'https://example.test/qr.png',
                  image: {
                    mime_type: 'image/png',
                    data: canvas.toDataURL().split(',')[1],
                    width: 164,
                    height: 164,
                    revision: '',
                  },
                }
              }
              case 'begin_u115_browser_authorization':
                if (args.broker_url !== 'https://broker.example.test') throw new Error('Unexpected broker')
                return 'https://passportapi.115.com/open/authorize?state=fixture'
              case 'poll_u115_authorization':
              case 'poll_alipan_authorization': {
                const connection = connections.find((item) => item.config.id === args.connection_id)
                if (!connection) throw new Error('Unknown AliPan connection')
                connection.credential_saved = true
                return 'connected'
              }
              case 'test_storage_connection':
                return 'WebDAV connection succeeded.'
              case 'delete_storage_connection':
                return null
              case 'create_storage_directory': {
                if (!root || request.root_revision !== root.revision) throw { code: 'storage_changed' }
                const path = String(request.path ?? '')
                const created = entry(String(request.name), 'directory')
                created.path = path ? `${path}/${created.name}` : created.name
                fixture.entries[`${root.id}:${path}`].push(created)
                return null
              }
              case 'rename_storage_entry': {
                if (!root || request.root_revision !== root.revision) throw { code: 'storage_changed' }
                const path = String(request.path)
                const parent = path.split('/').slice(0, -1).join('/')
                const entries = fixture.entries[`${root.id}:${parent}`]
                if (entries.some((item) => item.name === request.name)) throw { code: 'storage_exists' }
                const found = entries.find((item) => item.path === path)
                if (!found || found.revision !== request.revision) throw { code: 'storage_changed' }
                found.name = String(request.name)
                found.path = parent ? `${parent}/${found.name}` : found.name
                return null
              }
              case 'preview_storage_transfer':
                return { request: clone(request), revision: 'transfer-review', size: 2048 }
              case 'discover':
                return args.kind === 'tv'
                  ? [{ id: 42, kind: 'tv', title: 'Reviewed Show', year: '2025' }]
                  : [{ id: 42, kind: 'movie', title: 'Reviewed Film', year: '2025' }]
              case 'media_episode_groups':
                return args.id === 42 ? [{ id: 'collection', name: 'Collection' }] : []
              case 'recommend_storage_episode_pattern':
                return 'Chapter {ep}.mkv'
              case 'review_storage_organization': {
                if (request.episodes) {
                  const mapping = request.episodes as { part?: string; range?: string }
                  return {
                    id: 'movie-review',
                    transfers: [
                      {
                        revision: 'episode-transfer',
                        request: {
                          source: { path: '目录/Chapter 12.mkv' },
                          target: {
                            directory:
                              (request.media as { episode_group?: string })?.episode_group === 'collection'
                                ? 'TV/Reviewed Show [collection]'
                                : 'TV/Reviewed Show',
                            name: mapping.part ? `S02E02-${mapping.part}.mkv` : 'S02E02.mkv',
                          },
                        },
                      },
                    ],
                    skipped_paths: mapping.range ? ['目录/Bonus.mkv', '目录/Chapter 13.mkv'] : ['目录/Bonus.mkv'],
                  }
                }
                const skipExisting = Number(request.minimum_size_mib) >= 1 || request.skip_previously_organized === true
                const directory = [
                  request.media_type_folder !== false && 'Movies',
                  request.category_folders === true && 'Cinema',
                ]
                  .filter(Boolean)
                  .join('/')
                return {
                  id: 'movie-review',
                  transfers: [
                    {
                      revision: 'movie-transfer',
                      request: {
                        source: request.source,
                        target: { directory, name: 'Reviewed Film.mkv' },
                      },
                    },
                    {
                      revision: 'subtitle-transfer',
                      request: {
                        source: { path: 'movie.en.srt' },
                        target: { directory, name: 'Reviewed Film.en.srt' },
                      },
                    },
                    ...(!skipExisting && Array.isArray(request.additional_sources) && request.additional_sources.length
                      ? [
                          {
                            revision: 'second-transfer',
                            request: {
                              source: { path: 'existing.mkv' },
                              target: { directory, name: 'Second Film.mkv' },
                            },
                          },
                        ]
                      : []),
                  ],
                  skipped_paths: skipExisting ? ['existing.mkv'] : [],
                }
              }
              case 'execute_storage_organization': {
                if (!args.confirmed || args.review_id !== 'movie-review') throw { code: 'storage_changed' }
                const job: Job = {
                  id: 'movie-organization-job',
                  kind: 'storage_transfer',
                  title: 'movie.mkv',
                  state: 'running',
                  detail: '',
                  localized_detail: null,
                  created_at: '2026-10-29T01:00:00Z',
                  subscription_search: null,
                }
                fixture.jobs = [job]
                return clone(job)
              }
              case 'execute_storage_transfer': {
                if (!args.confirmed || (args.review as { revision?: string }).revision !== 'transfer-review') {
                  throw { code: 'storage_changed' }
                }
                const job: Job = {
                  id: 'transfer-job',
                  kind: 'storage_transfer',
                  title: 'cover-copy.png',
                  state: 'running',
                  detail: '',
                  localized_detail: null,
                  created_at: '2026-10-29T01:00:00Z',
                  subscription_search: null,
                }
                fixture.jobs = [job]
                return clone(job)
              }
              case 'preview_storage_delete':
                if (!root) throw new Error('Unknown root')
                return {
                  root_id: root.id,
                  root_revision: root.revision,
                  path: request.path,
                  revision: 'tree-r1',
                  files: 1,
                  directories: 0,
                  bytes: 2048,
                  created_at: '2026-10-29T01:00:00Z',
                }
              case 'delete_storage_entry': {
                if (
                  !root ||
                  request.root_revision !== root.revision ||
                  request.revision !== 'tree-r1' ||
                  request.confirmed !== true
                )
                  throw { code: 'storage_changed' }
                const job: Job = {
                  id: 'delete-job',
                  kind: 'storage_delete',
                  title: String(request.path),
                  state: 'running',
                  detail: '',
                  localized_detail: null,
                  created_at: '2026-10-29T01:00:00Z',
                  subscription_search: null,
                }
                fixture.jobs = [job]
                return clone(job)
              }
              case 'cancel_job':
                fixture.jobs[0].state = 'cancelled'
                return null
              default:
                return []
            }
          },
        },
      })
    },
    { settings, includeArchive },
  )
  await page.goto('/')
  await navigate(page, language === 'en' ? en.storage : zhHans.storage)
  await expect(page.getByRole('button', { name: '目录', exact: true })).toBeVisible()
}

for (const language of ['en', 'zh-Hans'] as const) {
  const m = language === 'en' ? en : zhHans
  const storageText = (text: string, provider: string) => text.replace('{provider}', provider)
  test(`${language}: organize selected movies in one review`, async ({ page }) => {
    await install(page, language)
    await page.getByRole('button', { name: m.storageSelectEntries }).click()
    await page.getByRole('checkbox', { name: m.storageSelectEntry.replace('{name}', 'movie.mkv'), exact: true }).check()
    await page
      .getByRole('checkbox', { name: m.storageSelectEntry.replace('{name}', 'existing.mkv'), exact: true })
      .check()
    const title = m.storageOrganizeSelected.replace('{count}', '2')
    await page.locator('.storage-panel').screenshot({
      path: `test-results/ui/storage-select-movies-${language}.png`,
      animations: 'disabled',
    })
    await page.getByRole('button', { name: title, exact: true }).click()
    const dialog = page.getByRole('dialog', { name: title })
    const scrape = dialog.getByRole('checkbox', { name: m.storageOrganizeScrape, exact: true })
    await expect(scrape).not.toBeChecked()
    await scrape.check()
    await dialog.getByRole('combobox', { name: m.storageTransferMode, exact: true }).selectOption('move')
    await dialog.getByRole('button', { name: m.storageOrganizeReview }).click()
    await expect(dialog.getByRole('status')).toContainText('existing.mkv → Movies / Second Film.mkv')
    await expect(dialog.getByRole('status')).toContainText('movie.mkv → Movies / Reviewed Film.mkv')
    const mediaTypeFolder = dialog.getByRole('combobox', { name: m.storageOrganizeMediaTypeFolder, exact: true })
    await expect(mediaTypeFolder).toHaveValue('settings')
    await mediaTypeFolder.selectOption('omit')
    const previewButton = dialog.getByRole('button', { name: m.storageOrganizeReview })
    await expect(previewButton).toBeEnabled()
    const categoryFolders = dialog.getByRole('combobox', { name: m.storageOrganizeCategoryFolders, exact: true })
    await expect(categoryFolders).toHaveValue('settings')
    await categoryFolders.selectOption('include')
    const skipOrganized = dialog.getByRole('checkbox', { name: m.storageOrganizeSkipOrganized, exact: true })
    await expect(skipOrganized).not.toBeChecked()
    await skipOrganized.check()
    await previewButton.click()
    await expect(dialog.getByRole('status')).toContainText('movie.mkv → Cinema / Reviewed Film.mkv')
    await expect(dialog.getByRole('status')).not.toContainText('existing.mkv →')
    const minimumSize = dialog.getByRole('spinbutton', { name: m.organizeMinimumSize })
    await minimumSize.fill('-1')
    await expect(previewButton).toBeDisabled()
    await minimumSize.fill('1')
    await previewButton.click()
    await expect(dialog.getByRole('status')).not.toContainText('existing.mkv →')
    await dialog.getByText(m.storageOrganizeSkipped.replace('{count}', '1'), { exact: true }).click()
    await expect(dialog.getByText('existing.mkv', { exact: true })).toBeVisible()
    await dialog.screenshot({
      path: `test-results/ui/storage-organize-selected-${language}.png`,
      animations: 'disabled',
    })
    await dialog.getByRole('button', { name: m.storageTransferMove, exact: true }).click()
    await expect(page.getByText(m.storageTransferProgress)).toBeVisible()
    const calls = await page.evaluate(() => window.storageFixture.calls)
    const preview = calls.filter((call) => call.type === 'review_storage_organization').at(-1)
    expect(preview?.args?.request).toMatchObject({
      scrape: true,
      mode: 'move',
      minimum_size_mib: 1,
      media_type_folder: false,
      category_folders: true,
      skip_previously_organized: true,
    })
    const request = preview?.args?.request as {
      source: { path: string }
      additional_sources: Array<{ source: { path: string }; directory: boolean }>
    }
    expect([request.source.path, ...request.additional_sources.map(({ source }) => source.path)].sort()).toEqual([
      'existing.mkv',
      'movie.mkv',
    ])
    expect(calls.filter((call) => call.type === 'execute_storage_organization')).toHaveLength(1)
  })
  test(`${language}: organize a movie using a chosen TMDB title`, async ({ page }) => {
    await install(page, language)
    const row = page.getByRole('row').filter({ has: page.getByText('movie.mkv', { exact: true }) })
    await row.getByRole('button', { name: m.storageTransfer }).click()
    const dialog = page.getByRole('dialog', { name: m.storageTransfer })
    await dialog.getByRole('checkbox', { name: m.storageOrganizeMedia }).check()
    await dialog.getByRole('checkbox', { name: m.storageOrganizeChooseTitle }).check()
    const preview = dialog.getByRole('button', { name: m.storageOrganizeReview })
    await expect(preview).toBeDisabled()
    await dialog.getByRole('searchbox', { name: m.searchMedia }).fill('Reviewed Film')
    await dialog.getByRole('button', { name: m.searchAction, exact: true }).click()
    await dialog.getByRole('combobox', { name: m.storageOrganizeTitle, exact: true }).selectOption({
      label: 'Reviewed Film (2025)',
    })
    await preview.click()
    await expect(dialog.getByRole('status')).toContainText('movie.mkv → Movies / Reviewed Film.mkv')
    await expect(dialog.getByRole('status')).toContainText('movie.en.srt → Movies / Reviewed Film.en.srt')
    await dialog.screenshot({ path: `test-results/ui/storage-organize-title-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: m.storageOrganizeCopy }).click()
    await expect(page.getByText(m.storageTransferProgress)).toBeVisible()
    const calls = await page.evaluate(() => window.storageFixture.calls)
    expect(calls.find((call) => call.type === 'review_storage_organization')?.args).toMatchObject({
      request: { source: { path: 'movie.mkv', revision: 'movie.mkv-r1' }, media: { id: 42, kind: 'movie' } },
    })
  })
  test(`${language}: preview a folder with corrected episode numbers`, async ({ page }) => {
    await install(page, language)
    const row = page.getByRole('row').filter({ hasText: '目录' })
    await row.getByRole('button', { name: m.storageTransferFolder }).click()
    const dialog = page.getByRole('dialog', { name: m.storageTransferFolder })
    await dialog.getByRole('checkbox', { name: m.storageOrganizeMedia }).check()
    await dialog.getByRole('checkbox', { name: m.storageOrganizeChooseTitle }).check()
    await dialog.getByRole('combobox', { name: m.workflowMediaType, exact: true }).selectOption('tv')
    await dialog.getByRole('combobox', { name: m.storageOrganizeMediaTypeFolder, exact: true }).selectOption('include')
    await dialog.getByRole('searchbox', { name: m.searchMedia }).fill('Reviewed Show')
    await dialog.getByRole('button', { name: m.searchAction, exact: true }).click()
    await dialog.getByRole('combobox', { name: m.storageOrganizeTitle, exact: true }).selectOption({
      label: 'Reviewed Show (2025)',
    })
    const season = dialog.getByRole('spinbutton', { name: m.season, exact: true })
    const preview = dialog.getByRole('button', { name: m.storageOrganizeReview })
    await season.fill('1000')
    await expect(preview).toBeDisabled()
    await season.fill('2')
    await dialog.getByRole('button', { name: m.storageEpisodeSuggestPattern, exact: true }).click()
    await expect(dialog.getByRole('textbox', { name: m.storageEpisodePattern })).toHaveValue('Chapter {ep}.mkv')
    await dialog.getByRole('textbox', { name: m.storageEpisodeOffset }).fill('EP-10')
    await preview.click()
    await expect(dialog.getByRole('status')).toContainText('Chapter 12.mkv → TV/Reviewed Show / S02E02.mkv')
    const order = dialog.getByRole('combobox', { name: m.episodeOrder, exact: true })
    await expect(order).toHaveValue('')
    await order.selectOption('collection')
    await expect(preview).toBeEnabled()
    await preview.click()
    await expect(dialog.getByRole('status')).toContainText(
      'Chapter 12.mkv → TV/Reviewed Show [collection] / S02E02.mkv',
    )
    await dialog.getByRole('textbox', { name: m.storageEpisodeRange }).fill('11,12')
    await dialog.getByRole('textbox', { name: m.storageEpisodePart }).fill('pt1')
    await preview.click()
    await expect(dialog.getByRole('status')).toContainText(
      'Chapter 12.mkv → TV/Reviewed Show [collection] / S02E02-pt1.mkv',
    )
    await dialog.getByText(m.storageOrganizeSkipped.replace('{count}', '2'), { exact: true }).click()
    await expect(dialog.getByText('目录/Bonus.mkv', { exact: true })).toBeVisible()
    await expect(dialog.getByText('目录/Chapter 13.mkv', { exact: true })).toBeVisible()
    await dialog.getByText('目录/Bonus.mkv', { exact: true }).scrollIntoViewIfNeeded()
    await dialog.screenshot({ path: `test-results/ui/storage-episode-mapping-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: m.storageOrganizeCopy }).click()
    await expect(page.getByText(m.storageTransferProgress)).toBeVisible()
    const calls = await page.evaluate(() => window.storageFixture.calls)
    expect(calls.find((call) => call.type === 'recommend_storage_episode_pattern')?.args).toMatchObject({
      sources: [{ source: { path: '目录' }, directory: true }],
    })
    expect(calls.filter((call) => call.type === 'review_storage_organization').at(-1)?.args).toMatchObject({
      request: {
        media: { id: 42, kind: 'tv', episode_group: 'collection' },
        media_type_folder: true,
        episodes: { season: 2, pattern: 'Chapter {ep}.mkv', offset: 'EP-10', range: '11,12', part: 'pt1' },
      },
    })
  })
  test(`${language}: local folder transfer reviews a copy and offers WebDAV destinations`, async ({ page }) => {
    await install(page, language)
    const row = page.getByRole('row').filter({ hasText: '目录' })
    await row.getByRole('button', { name: m.storageTransferFolder }).click()
    const dialog = page.getByRole('dialog', { name: m.storageTransferFolder })
    await expect(dialog.getByLabel(m.storageTransferTarget).locator('option[value="webdav:remote"]')).toHaveCount(1)
    await expect(dialog.getByLabel(m.storageTransferFolderName)).toHaveValue('目录')
    await dialog.getByLabel(m.storageTransferFolderName).fill('Folder copy')
    await dialog.getByRole('button', { name: m.storageTransferReview }).click()
    await expect(dialog.getByRole('status')).toContainText('Folder copy')
    await dialog.screenshot({ path: `test-results/ui/storage-folder-transfer-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: m.storageTransferCopy, exact: true }).click()
    await expect(page.getByText(m.storageTransferProgress)).toBeVisible()
  })
  test(`${language}: file transfer reviews the destination and starts a job`, async ({ page }) => {
    await install(page, language)
    const row = page.getByRole('row').filter({ hasText: 'cover.png' })
    await row.getByRole('button', { name: m.storageTransfer }).click()
    const dialog = page.getByRole('dialog', { name: m.storageTransfer })
    await expect(dialog.getByLabel(m.storageTransferTarget).locator('option:checked')).toHaveText(
      `${m.storageLibrary} · /Library`,
    )
    await dialog.getByLabel(m.storageTransferName).fill('cover-copy.png')
    await dialog.getByRole('button', { name: m.storageBrowseFolders }).click()
    await expect(dialog.getByRole('button', { name: m.storageTransferReview })).toBeDisabled()
    await dialog.getByLabel(m.storageOpenFolder, { exact: true }).selectOption('目录')
    await dialog.getByRole('button', { name: m.storageParentFolder }).click()
    await dialog.getByLabel(m.storageOpenFolder, { exact: true }).selectOption('目录')
    await expect(dialog.getByText(m.storageNoSubfolders, { exact: true })).toBeVisible()
    await dialog.screenshot({
      path: `test-results/ui/storage-destination-local-${language}.png`,
      animations: 'disabled',
    })
    await dialog.getByRole('button', { name: m.storageUseFolder, exact: true }).click()
    await expect(dialog.getByLabel(m.storageTransferDirectory, { exact: true })).toHaveValue('目录')
    await dialog.getByRole('button', { name: m.storageTransferReview }).click()
    await expect(dialog.getByRole('status')).toContainText('目录 / cover-copy.png')
    await dialog.screenshot({ path: `test-results/ui/storage-transfer-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: m.storageTransferCopy, exact: true }).click()
    await expect(page.getByText(m.storageTransferProgress)).toBeVisible()
  })
  test(`${language}: local files can be copied to WebDAV`, async ({ page }) => {
    await install(page, language)
    const row = page.getByRole('row').filter({ hasText: 'cover.png' })
    await row.getByRole('button', { name: m.storageTransfer }).click()
    const dialog = page.getByRole('dialog', { name: m.storageTransfer })
    const action = dialog.getByLabel(m.storageTransferMode)
    await action.selectOption('move')
    await dialog.getByLabel(m.storageTransferTarget).selectOption('webdav:remote')
    await expect(action.locator('option[value="move"]')).toHaveCount(1)
    await action.selectOption('copy')
    await dialog.getByRole('button', { name: m.storageTransferReview }).click()
    await expect(dialog.getByRole('status')).toContainText('https://dav.example.test/media / cover.png')
    await dialog.screenshot({ path: `test-results/ui/storage-webdav-upload-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: m.storageTransferCopy, exact: true }).click()
    await expect(page.getByText(m.storageTransferProgress)).toBeVisible()
  })
  test(`${language}: WebDAV transfer copies to another connection`, async ({ page }) => {
    await install(page, language, true)
    await page.getByLabel(m.storageRoot, { exact: true }).selectOption('webdav:remote')
    const row = page.getByRole('row').filter({ hasText: 'remote.txt' })
    await row.getByRole('button', { name: m.storageTransfer }).click()
    const dialog = page.getByRole('dialog', { name: m.storageTransfer })
    const target = dialog.getByLabel(m.storageTransferTarget)
    const action = dialog.getByLabel(m.storageTransferMode)
    await target.selectOption('webdav:remote')
    await action.selectOption('move')
    await target.selectOption('webdav:archive')
    await expect(action).toHaveCount(0)
    await dialog.getByRole('button', { name: m.storageTransferReview }).click()
    await expect(dialog.getByRole('status')).toContainText('https://archive.example.test/media / remote.txt')
    await dialog.screenshot({
      path: `test-results/ui/storage-webdav-cross-copy-${language}.png`,
      animations: 'disabled',
    })
    await dialog.getByRole('button', { name: m.storageTransferCopy, exact: true }).click()
    await expect(page.getByText(m.storageTransferProgress)).toBeVisible()
  })
  test(`${language}: WebDAV transfer offers Move within its connection`, async ({ page }) => {
    await install(page, language)
    await page.getByLabel(m.storageRoot, { exact: true }).selectOption('webdav:remote')
    const row = page.getByRole('row').filter({ hasText: 'remote.txt' })
    await row.getByRole('button', { name: m.storageTransfer }).click()
    const dialog = page.getByRole('dialog', { name: m.storageTransfer })
    const target = dialog.getByLabel(m.storageTransferTarget)
    const action = dialog.getByLabel(m.storageTransferMode)
    await expect(action).toHaveValue('copy')
    await target.selectOption('webdav:remote')
    await action.selectOption('move')
    await target.selectOption('library')
    await expect(action).toHaveValue('move')
    await target.selectOption('webdav:remote')
    await page.evaluate(() => {
      window.storageFixture.failures.storage_remote_list = 'storage_changed'
    })
    await dialog.getByRole('button', { name: m.storageBrowseFolders }).click()
    await expect(dialog.getByRole('alert')).toContainText(m.storageErrorChanged)
    await page.evaluate(() => {
      delete window.storageFixture.failures.storage_remote_list
    })
    await dialog.getByRole('button', { name: m.browseRetry, exact: true }).click()
    await dialog.getByLabel(m.storageOpenFolder, { exact: true }).selectOption('Remote folder')
    await expect(dialog.getByText(m.storageNoSubfolders, { exact: true })).toBeVisible()
    await dialog.screenshot({
      path: `test-results/ui/storage-destination-webdav-${language}.png`,
      animations: 'disabled',
    })
    await dialog.getByRole('button', { name: m.storageUseFolder, exact: true }).click()
    await expect(dialog.getByLabel(m.storageTransferDirectory, { exact: true })).toHaveValue('Remote folder')
    await dialog.getByRole('button', { name: m.storageTransferReview }).click()
    await expect(dialog.getByRole('status')).toContainText('Remote folder / remote.txt')
    await dialog.screenshot({ path: `test-results/ui/storage-webdav-transfer-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: m.storageTransferMove, exact: true }).click()
    await expect(page.getByText(m.storageTransferProgress)).toBeVisible()
  })
  test(`${language}: local roots, hidden entries, navigation and theme`, async ({ page }) => {
    await install(page, language)
    const table = page.locator('.storage-table')
    await expect(table.getByText('.secret', { exact: true })).toHaveCount(0)
    await page.getByLabel(m.storageShowHidden).check()
    await expect(table.getByText('.secret', { exact: true })).toBeVisible()
    await page.getByRole('button', { name: '目录', exact: true }).click()
    await expect(table.getByText('episode.mkv')).toBeVisible()
    await page.getByRole('button', { name: m.storageParent, exact: true }).click()
    await expect(table.getByText('.secret', { exact: true })).toBeVisible()
    for (const name of ['link', 'CON']) {
      const row = table.getByRole('row').filter({ has: page.getByText(name, { exact: true }) })
      await expect(row.getByRole('button', { name: m.storageRename })).toBeDisabled()
      await expect(row.getByRole('button', { name: m.storageDelete })).toBeDisabled()
    }
    await page.getByLabel(m.storageRoot, { exact: true }).selectOption('download:b:0')
    await expect(table.getByText('B-file.mkv')).toBeVisible()
    await expect(table.getByText('A-file.mkv')).toHaveCount(0)
    await expect(page.locator('.storage-panel')).toHaveCSS('background-color', await resolvedToken(page, '--surface'))
  })

  test(`${language}: SMB uses a share URL and the saved root`, async ({ page }) => {
    await install(page, language)
    await page.getByRole('button', { name: m.storageRemoteNew, exact: true }).click()
    const form = page.locator('.storage-remote-form')
    await form.getByLabel(m.storageRemoteProvider).selectOption('smb')
    await form.getByLabel(m.storageRemoteName).fill('Media NAS')
    await form.getByLabel(m.storageSmbShare).fill('smb://nas/media')
    await form.getByLabel(m.storageRemotePath, { exact: true }).fill('Movies')
    await expect(form.getByLabel(m.storageRemoteUsername)).toBeVisible()
    await expect(form.getByLabel(m.storageRemotePassword)).toBeVisible()
    await page
      .locator('.storage-remote-config')
      .screenshot({ path: `test-results/ui/storage-smb-${language}.png`, animations: 'disabled' })
    await form.getByRole('button', { name: m.storageRemoteSave }).click()
    await page.getByLabel(m.storageRoot).selectOption('smb:new-remote')
    const row = page.getByRole('row').filter({ hasText: 'catalog.txt' })
    await row.getByRole('button', { name: m.storageTransfer }).click()
    const dialog = page.getByRole('dialog', { name: m.storageTransfer })
    await dialog.getByLabel(m.storageTransferTarget).selectOption('smb:new-remote')
    await expect(dialog.getByLabel(m.storageTransferMode).locator('option[value="move"]')).toHaveCount(1)
    await dialog.getByLabel(m.storageTransferName).fill('catalog-copy.txt')
    await dialog.getByRole('button', { name: m.storageTransferReview }).click()
    await expect(dialog.getByRole('status')).toContainText('catalog-copy.txt')
    await dialog.screenshot({ path: `test-results/ui/storage-smb-copy-${language}.png`, animations: 'disabled' })
    await dialog.getByRole('button', { name: m.storageTransferCopy, exact: true }).click()
    await expect(page.getByText(m.storageTransferProgress)).toBeVisible()
  })

  test(`${language}: AliPan authorizes by QR code and reviews a move to the Recycle Bin`, async ({ page }) => {
    await install(page, language)
    const panel = page.locator('.storage-remote-config')
    const form = panel.locator('form')
    await form.getByLabel(m.storageRemoteProvider).selectOption('alipan')
    await form.getByLabel(m.storageRemoteName).fill('Cloud library')
    await form.getByLabel(storageText(m.storageQrAppId, m.storageAliPan)).fill('application-id')
    await expect(form.getByLabel(m.storageRemoteUsername)).toHaveCount(0)
    await expect(form.getByLabel(m.storageRemotePassword)).toHaveCount(0)
    await panel.screenshot({ path: `test-results/ui/storage-alipan-setup-${language}.png`, animations: 'disabled' })
    await form.getByRole('button', { name: m.storageRemoteSave }).click()
    await panel.getByRole('button', { name: storageText(m.storageQrConnect, m.storageAliPan), exact: true }).click()
    await expect(panel.getByRole('img', { name: storageText(m.storageQrCode, m.storageAliPan) })).toBeVisible()
    await panel.screenshot({ path: `test-results/ui/storage-alipan-qr-${language}.png`, animations: 'disabled' })
    await expect(panel.getByText(storageText(m.storageQrConnected, m.storageAliPan), { exact: true })).toBeVisible()
    await expect(
      panel.getByRole('button', { name: storageText(m.storageQrReconnect, m.storageAliPan), exact: true }),
    ).toBeVisible()
    await page.getByLabel(m.storageRoot).selectOption('alipan:new-remote')
    const file = page.getByRole('row').filter({ hasText: 'catalog.txt' })
    await expect(file).toBeVisible()
    await expect(page.getByRole('button', { name: m.storageNewFolder })).toBeEnabled()
    await file.getByRole('button', { name: m.storageTrash }).click()
    const dialog = page.getByRole('dialog', { name: m.storageTrash })
    await expect(dialog.getByRole('checkbox', { name: m.storageTrashConfirm })).toBeVisible()
    await expect(dialog.getByRole('button', { name: m.storageTrash, exact: true })).toBeDisabled()
    await dialog.screenshot({ path: `test-results/ui/storage-alipan-trash-${language}.png`, animations: 'disabled' })
  })

  test(`${language}: 115 authorizes by QR code and browses files`, async ({ page }) => {
    await install(page, language)
    const panel = page.locator('.storage-remote-config')
    const form = panel.locator('form')
    await form.getByLabel(m.storageRemoteProvider).selectOption('u115')
    await form.getByLabel(m.storageRemoteName).fill('115 library')
    await form.getByLabel(storageText(m.storageQrAppId, '115')).fill('12345678')
    await expect(form.getByLabel(m.storageRemoteUsername)).toHaveCount(0)
    await expect(form.getByLabel(m.storageRemotePassword)).toHaveCount(0)
    await panel.screenshot({ path: `test-results/ui/storage-u115-setup-${language}.png`, animations: 'disabled' })
    await form.getByRole('button', { name: m.storageRemoteSave }).click()
    await panel.getByRole('button', { name: storageText(m.storageQrConnect, '115'), exact: true }).click()
    await expect(panel.getByRole('img', { name: storageText(m.storageQrCode, '115') })).toBeVisible()
    await panel.screenshot({ path: `test-results/ui/storage-u115-qr-${language}.png`, animations: 'disabled' })
    await expect(panel.getByText(storageText(m.storageQrConnected, '115'), { exact: true })).toBeVisible()
    await page.getByLabel(m.storageRoot).selectOption('u115:new-remote')
    await expect(page.getByRole('row').filter({ hasText: 'catalog.txt' })).toBeVisible()
    await expect(page.getByRole('button', { name: m.storageNewFolder })).toBeEnabled()
  })

  test(`${language}: 115 starts browser authorization through the supplied server`, async ({ page }) => {
    await install(page, language)
    const panel = page.locator('.storage-remote-config')
    const form = panel.locator('form')
    await form.getByLabel(m.storageRemoteProvider).selectOption('u115')
    await form.getByLabel(m.storageRemoteName).fill('115 library')
    await form.getByLabel(storageText(m.storageQrAppId, '115')).fill('12345678')
    await form.getByRole('button', { name: m.storageRemoteSave }).click()
    await panel.getByRole('button', { name: m.storageBrowserConnect }).click()
    await form.getByLabel(m.storageBrokerUrl).fill('https://broker.example.test')
    await panel.screenshot({
      path: `test-results/ui/storage-u115-browser-setup-${language}.png`,
      animations: 'disabled',
    })
    await form.getByRole('button', { name: m.storageBrowserConnect }).click()
    const signIn = panel.getByRole('link', { name: m.storageBrowserLink })
    await expect(signIn).toHaveAttribute('href', /^https:\/\/passportapi\.115\.com\//)
    await expect(signIn).toHaveAttribute('rel', 'noopener noreferrer')
    await panel.screenshot({ path: `test-results/ui/storage-u115-browser-${language}.png`, animations: 'disabled' })
    await expect(panel.getByText(storageText(m.storageQrConnected, '115'), { exact: true })).toBeVisible()
  })

  test(`${language}: rclone uses a configured remote name and browses the saved root`, async ({ page }) => {
    await install(page, language)
    await page.getByRole('button', { name: m.storageRemoteNew, exact: true }).click()
    const form = page.locator('.storage-remote-form')
    await form.getByLabel(m.storageRemoteProvider).selectOption('rclone')
    await form.getByLabel(m.storageRemoteName).fill('Cloud archive')
    await form.getByLabel(m.storageRcloneRemote).fill('archive:')
    await form.getByLabel(m.storageRemotePath, { exact: true }).fill('Movies')
    await expect(form.getByLabel(m.storageRemoteUsername)).toHaveCount(0)
    await expect(form.getByLabel(m.storageRemotePassword)).toHaveCount(0)
    await page
      .locator('.storage-remote-config')
      .screenshot({ path: `test-results/ui/storage-rclone-${language}.png`, animations: 'disabled' })
    await form.getByRole('button', { name: m.storageRemoteSave }).click()
    await page.getByLabel(m.storageRoot).selectOption('rclone:new-remote')
    await expect(page.getByRole('row').filter({ hasText: 'catalog.txt' })).toBeVisible()
  })

  test(`${language}: AListGo connections browse with remote file controls`, async ({ page }) => {
    await install(page, language)
    await page.getByRole('button', { name: m.storageRemoteNew, exact: true }).click()
    const form = page.locator('.storage-remote-form')
    await form.getByLabel(m.storageRemoteProvider).selectOption('alistgo')
    await form.getByLabel(m.storageRemoteName).fill('NAS 电影')
    await form.getByLabel(m.storageRemoteUrl).fill('https://nas.example.test')
    await form.getByLabel(m.storageRemotePath, { exact: true }).fill('Movies')
    await page
      .locator('.storage-remote-config')
      .screenshot({ path: `test-results/ui/storage-alistgo-${language}.png`, animations: 'disabled' })
    await form.getByRole('button', { name: m.storageRemoteSave }).click()
    await page.getByLabel(m.storageRoot).selectOption('alistgo:new-remote')
    const row = page.getByRole('row').filter({ hasText: 'catalog.txt' })
    await expect(row).toBeVisible()
    await expect(row.getByRole('button', { name: m.storageDownload })).toBeEnabled()
    await expect(row.getByRole('button', { name: m.storageRename })).toBeEnabled()
    await expect(row.getByRole('button', { name: m.storageDelete })).toBeEnabled()
    await expect(page.getByRole('button', { name: m.storageNewFolder, exact: true })).toBeEnabled()
    const saved = await page.evaluate(() =>
      window.storageFixture.calls.find((call) => call.type === 'save_storage_connection'),
    )
    expect(saved?.args?.config).toMatchObject({ kind: 'alistgo', base_path: 'Movies' })
  })

  test(`${language}: WebDAV roots are browseable and support reviewed writes`, async ({ page }) => {
    await install(page, language)
    await page.getByLabel(m.storageRoot, { exact: true }).selectOption('webdav:remote')
    const table = page.locator('.storage-table')
    await expect(table.getByText('remote.txt', { exact: true })).toBeVisible()
    await expect(table.getByText('.remote-secret', { exact: true })).toHaveCount(0)
    await page.getByLabel(m.storageShowHidden).check()
    await expect(table.getByText('.remote-secret', { exact: true })).toBeVisible()
    await page.getByLabel(m.storageShowHidden).uncheck()
    await expect(table.getByText('.remote-secret', { exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: m.storageNewFolder, exact: true })).toBeEnabled()
    const row = table.getByRole('row').filter({ has: page.getByText('remote.txt', { exact: true }) })
    await expect(row.getByRole('button', { name: m.storageRename })).toBeEnabled()
    await expect(row.getByRole('button', { name: m.storageDelete })).toBeEnabled()
    await expect(row.getByRole('button', { name: m.storagePreview })).toBeDisabled()
    await row.getByRole('button', { name: m.storageDownload }).click()
    await expect
      .poll(() =>
        page.evaluate(
          () => window.storageFixture.calls.filter((call) => call.type === 'download_storage_remote_file').length,
        ),
      )
      .toBe(1)
    await page.getByRole('button', { name: m.storageNewFolder, exact: true }).click()
    const create = page.getByRole('dialog', { name: m.storageNewFolder })
    await create.getByLabel(m.storageNewFolderPrompt).fill('Shows')
    await create.getByRole('button', { name: m.save, exact: true }).click()
    await expect
      .poll(() =>
        page.evaluate(() =>
          window.storageFixture.calls.filter((call) => call.type === 'create_storage_directory').at(-1),
        ),
      )
      .toMatchObject({
        type: 'create_storage_directory',
        args: {
          request: {
            root_id: 'webdav:remote',
            root_revision: 'webdav-r1',
            path: '',
            name: 'Shows',
          },
        },
      })
    await page.getByRole('button', { name: 'Remote folder', exact: true }).click()
    await expect(table.getByText('远程封面.png', { exact: true })).toBeVisible()
    await page.getByRole('button', { name: m.storageParent, exact: true }).click()
    await expect(table.getByText('remote.txt', { exact: true })).toBeVisible()
  })

  test(`${language}: WebDAV JPEG and PNG previews preserve remote root, path and entry revisions`, async ({ page }) => {
    await install(page, language)
    await page.getByLabel(m.storageRoot, { exact: true }).selectOption('webdav:remote')
    await page.getByRole('button', { name: 'Remote folder', exact: true }).click()
    await expect(page.getByText(m.storagePreviewHint, { exact: true })).toBeVisible()
    const table = page.locator('.storage-table')
    const unsupported = table.getByRole('row').filter({ has: page.getByText('unsupported.gif', { exact: true }) })
    await expect(unsupported.getByRole('button', { name: m.storagePreview })).toBeDisabled()
    for (const [name, mime] of [
      ['远程封面.png', 'image/png'],
      ['poster.jpg', 'image/jpeg'],
    ] as const) {
      const row = table.getByRole('row').filter({ has: page.getByText(name, { exact: true }) })
      await expect(row.getByRole('button', { name: m.storageRename })).toBeEnabled()
      await expect(row.getByRole('button', { name: m.storageDelete })).toBeEnabled()
      await row.getByRole('button', { name: m.storagePreview }).click()
      const dialog = page.getByRole('dialog', { name: m.storagePreviewTitle })
      await expect(dialog).toBeVisible()
      await expect(dialog.locator('img')).toHaveAttribute('src', new RegExp(`^data:${mime};base64,`))
      await expect.poll(() => dialog.locator('img').evaluate((image: HTMLImageElement) => image.naturalWidth)).toBe(1)
      await expect(dialog).toContainText('1 × 1')
      await dialog.getByRole('button', { name: m.close, exact: true }).click()
      await expect(dialog).toBeHidden()
    }
    const requests = await page.evaluate(() =>
      window.storageFixture.calls.filter((call) => call.type === 'preview_storage_image'),
    )
    expect(requests.map((call) => call.args?.request)).toEqual(
      ['远程封面.png', 'poster.jpg'].map((name) => ({
        root_id: 'webdav:remote',
        root_revision: 'webdav-r1',
        path: `Remote folder/${name}`,
        revision: `${name}-r1`,
      })),
    )
  })

  test(`${language}: WebDAV preview errors stay localized and can be retried`, async ({ page }) => {
    await install(page, language)
    await page.getByLabel(m.storageRoot, { exact: true }).selectOption('webdav:remote')
    await page.getByRole('button', { name: 'Remote folder', exact: true }).click()
    const row = page
      .locator('.storage-table')
      .getByRole('row')
      .filter({ has: page.getByText('poster.jpg', { exact: true }) })
    for (const [code, message] of [
      ['storage_changed', m.storageErrorChanged],
      ['storage_remote', m.storageErrorRemote],
      ['storage_remote_limit', m.storageErrorRemote],
    ]) {
      await page.evaluate((code) => {
        window.storageFixture.failures.preview_storage_image = code
      }, code)
      await row.getByRole('button', { name: m.storagePreview }).click()
      await expect(page.getByRole('alert')).toHaveText(message)
      await expect(page.getByRole('dialog', { name: m.storagePreviewTitle })).toBeHidden()
      await expect(row.getByRole('button', { name: m.storagePreview })).toBeEnabled()
    }
    await page.evaluate(() => {
      delete window.storageFixture.failures.preview_storage_image
    })
    await row.getByRole('button', { name: m.storagePreview }).click()
    await expect(page.getByRole('dialog', { name: m.storagePreviewTitle })).toBeVisible()
    await expect(page.getByRole('alert')).toHaveCount(0)
  })

  test(`${language}: navigation discards delayed WebDAV preview results and errors`, async ({ page }) => {
    await install(page, language)
    await page.evaluate(() => {
      window.storageFixture.holdPreviews = true
    })
    for (const error of ['', 'storage_remote']) {
      await page.getByLabel(m.storageRoot, { exact: true }).selectOption('webdav:remote')
      await page.getByRole('button', { name: 'Remote folder', exact: true }).click()
      const row = page
        .locator('.storage-table')
        .getByRole('row')
        .filter({ has: page.getByText('poster.jpg', { exact: true }) })
      await row.getByRole('button', { name: m.storagePreview }).click()
      await expect.poll(() => page.evaluate(() => window.storageFixture.pendingPreviews.length)).toBe(1)
      await expect(row.getByRole('button', { name: m.storagePreview })).toHaveAttribute('aria-busy', 'true')
      await page.getByLabel(m.storageRoot, { exact: true }).selectOption('library')
      await expect(page.locator('.storage-table').getByText('movie.mkv', { exact: true })).toBeVisible()
      await page.evaluate((error) => {
        const pending = window.storageFixture.pendingPreviews.shift()
        if (!pending) throw new Error('Expected a pending preview')
        pending.resolve(error || undefined)
      }, error)
      await expect(page.getByRole('dialog', { name: m.storagePreviewTitle })).toBeHidden()
      await expect(page.getByRole('alert')).toHaveCount(0)
    }
  })

  test(`${language}: a newer WebDAV preview wins over a late earlier response`, async ({ page }) => {
    await install(page, language)
    await page.evaluate(() => {
      window.storageFixture.holdPreviews = true
    })
    await page.getByLabel(m.storageRoot, { exact: true }).selectOption('webdav:remote')
    await page.getByRole('button', { name: 'Remote folder', exact: true }).click()
    for (const name of ['远程封面.png', 'poster.jpg']) {
      const row = page
        .locator('.storage-table')
        .getByRole('row')
        .filter({ has: page.getByText(name, { exact: true }) })
      await row.getByRole('button', { name: m.storagePreview }).click()
    }
    await expect.poll(() => page.evaluate(() => window.storageFixture.pendingPreviews.length)).toBe(2)
    await page.evaluate(() => {
      const latest = window.storageFixture.pendingPreviews.pop()
      if (!latest) throw new Error('Expected the latest preview')
      latest.resolve()
    })
    const dialog = page.getByRole('dialog', { name: m.storagePreviewTitle })
    await expect(dialog.locator('img')).toHaveAttribute('src', /^data:image\/jpeg;base64,/)
    await dialog.getByRole('button', { name: m.close, exact: true }).click()
    await page.evaluate(() => {
      const earlier = window.storageFixture.pendingPreviews.pop()
      if (!earlier) throw new Error('Expected the earlier preview')
      earlier.resolve()
    })
    await expect(dialog).toBeHidden()
    await expect(page.getByRole('alert')).toHaveCount(0)
  })

  test(`${language}: directory and rename dialogs preserve revisions and show collisions`, async ({ page }) => {
    await install(page, language)
    await page.getByRole('button', { name: m.storageNewFolder, exact: true }).click()
    const dialog = page.getByRole('dialog')
    await dialog.getByLabel(m.storageNewFolderPrompt).fill('新目录')
    await dialog.getByRole('button', { name: m.save, exact: true }).click()
    await expect(page.locator('.storage-table').getByText('新目录', { exact: true })).toBeVisible()
    const row = page
      .locator('.storage-table')
      .getByRole('row')
      .filter({ has: page.getByText('movie.mkv', { exact: true }) })
    await row.getByRole('button', { name: m.storageRename }).click()
    await dialog.getByLabel(m.storageRenamePrompt).fill('existing.mkv')
    await dialog.getByRole('button', { name: m.save, exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveText(m.storageErrorExists)
    await dialog.getByLabel(m.storageRenamePrompt).fill('renamed.mkv')
    await dialog.getByRole('button', { name: m.save, exact: true }).click()
    await expect(page.locator('.storage-table').getByText('renamed.mkv', { exact: true })).toBeVisible()
    const requests = await page.evaluate(() =>
      window.storageFixture.calls.filter((call) => call.type === 'rename_storage_entry'),
    )
    expect(requests).toHaveLength(2)
    for (const call of requests)
      expect(call.args?.request).toMatchObject({ root_revision: 'library-r1', revision: 'movie.mkv-r1' })
  })

  test(`${language}: image preview uses the reviewed entry revision`, async ({ page }) => {
    await install(page, language)
    const row = page
      .locator('.storage-table')
      .getByRole('row')
      .filter({ has: page.getByText('cover.png', { exact: true }) })
    await row.getByRole('button', { name: m.storagePreview }).click()
    const dialog = page.getByRole('dialog', { name: m.storagePreviewTitle })
    await expect(dialog).toBeVisible()
    await expect(dialog.locator('img')).toHaveAttribute('src', /^data:image\/png;base64,/)
    await expect(dialog).toContainText('1 × 1')
    const requests = await page.evaluate(() =>
      window.storageFixture.calls.filter((call) => call.type === 'preview_storage_image'),
    )
    expect(requests).toMatchObject([
      {
        args: {
          request: { root_id: 'library', root_revision: 'library-r1', path: 'cover.png', revision: 'cover.png-r1' },
        },
      },
    ])
    await dialog.getByRole('button', { name: m.close, exact: true }).click()
    await expect(dialog).toBeHidden()
  })

  test(`${language}: file download uses the reviewed entry revision`, async ({ page }) => {
    await install(page, language)
    const row = page
      .locator('.storage-table')
      .getByRole('row')
      .filter({ has: page.getByText('notes.txt', { exact: true }) })
    const download = page.waitForEvent('download')
    await row.getByRole('button', { name: m.storageDownload }).click()
    expect((await download).suggestedFilename()).toBe('notes.txt')
    const requests = await page.evaluate(() =>
      window.storageFixture.calls.filter((call) => call.type === 'download_storage_file'),
    )
    expect(requests).toMatchObject([
      {
        args: {
          request: { root_id: 'library', root_revision: 'library-r1', path: 'notes.txt', revision: 'notes.txt-r1' },
        },
      },
    ])
  })

  test(`${language}: chunked export cancels, retries and downloads the staged file`, async ({ page }) => {
    await install(page, language)
    const row = page
      .locator('.storage-table')
      .getByRole('row')
      .filter({ has: page.getByText('notes.txt', { exact: true }) })
    const exportButton = row.getByRole('button', {
      name: m.storageExportFile.replace('{name}', 'notes.txt'),
      exact: true,
    })
    await exportButton.click()
    const job = page.locator('.storage-job')
    await expect(job).toContainText(m.storageExportJob)
    await expect(job).toContainText(m.storageExportProgress)
    await job.getByRole('button', { name: m.cancelJob, exact: true }).click()
    await expect(job).toContainText(m.statusCancelled)
    await expect(job).toContainText(m.storageExportRetryHint)

    await exportButton.click()
    await page.evaluate(() => {
      window.storageFixture.jobs[0].state = 'completed'
    })
    const downloadButton = job.getByRole('button', { name: m.storageExportDownload, exact: true })
    await expect(downloadButton).toBeVisible()
    await expect(job).toContainText('notes.txt')
    await expect(job).toContainText(m.storageExportChunkCount.replace('{count}', '2'))
    await job.screenshot({
      path: `test-results/ui/storage-export-${language}.png`,
      animations: 'disabled',
    })
    const download = page.waitForEvent('download')
    await downloadButton.click()
    expect((await download).suggestedFilename()).toBe('notes.txt')
    expect(
      await page.evaluate(() => ({
        starts: window.storageFixture.calls.filter((call) => call.type === 'start_storage_file_export').length,
        chunks: window.storageFixture.calls.filter((call) => call.type === 'read_storage_export_chunk').length,
      })),
    ).toEqual({ starts: 2, chunks: 2 })
    await expect(job).toHaveCount(0)
  })

  test(`${language}: delete requires review and confirmation, then tracks durable job`, async ({ page }) => {
    await install(page, language)
    const row = () =>
      page
        .locator('.storage-table')
        .getByRole('row')
        .filter({ has: page.getByText('movie.mkv', { exact: true }) })
    await row().getByRole('button', { name: m.storageDelete }).click()
    const dialog = page.getByRole('dialog')
    await expect(
      dialog.getByText(language === 'en' ? '1 file, 0 directories · 2 KiB' : '1 个文件，0 个目录 · 2 KiB', {
        exact: true,
      }),
    ).toBeVisible()
    await expect(dialog.getByRole('button', { name: m.storageDelete, exact: true })).toBeDisabled()
    await dialog.getByRole('button', { name: m.cancel, exact: true }).click()
    expect(
      await page.evaluate(() => window.storageFixture.calls.some((call) => call.type === 'delete_storage_entry')),
    ).toBe(false)
    await row().getByRole('button', { name: m.storageDelete }).click()
    await dialog.getByLabel(m.storageDeleteConfirm).check()
    await dialog.getByRole('button', { name: m.storageDelete, exact: true }).click()
    await expect(page.getByRole('button', { name: m.cancelJob, exact: true })).toBeVisible()
    await page.evaluate(() => {
      window.storageFixture.entries['library:'] = window.storageFixture.entries['library:'].filter(
        (entry) => entry.name !== 'movie.mkv',
      )
      window.storageFixture.jobs[0].state = 'completed'
    })
    await expect(page.locator('.storage-job')).toContainText(m.statusCompleted)
    await expect(row()).toHaveCount(0)
  })

  test(`${language}: stale reviews fail safely and running deletion can be cancelled`, async ({ page }) => {
    await install(page, language)
    const row = page
      .locator('.storage-table')
      .getByRole('row')
      .filter({ has: page.getByText('movie.mkv', { exact: true }) })
    await row.getByRole('button', { name: m.storageDelete }).click()
    const dialog = page.getByRole('dialog')
    await dialog.getByLabel(m.storageDeleteConfirm).check()
    await page.evaluate(() => {
      window.storageFixture.failures.delete_storage_entry = 'storage_changed'
    })
    await dialog.getByRole('button', { name: m.storageDelete, exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveText(m.storageErrorChanged)
    await expect(dialog.getByRole('button', { name: m.storageDelete, exact: true })).toBeDisabled()
    await page.evaluate(() => {
      delete window.storageFixture.failures.delete_storage_entry
    })
    await dialog.getByRole('button', { name: m.storageReviewAgain }).click()
    await dialog.getByLabel(m.storageDeleteConfirm).check()
    await dialog.getByRole('button', { name: m.storageDelete, exact: true }).click()
    await page.getByRole('button', { name: m.cancelJob, exact: true }).click()
    await expect(page.locator('.storage-job')).toContainText(m.statusCancelled)
    await expect(row.getByText('movie.mkv', { exact: true })).toBeVisible()
    await expect(page.getByText(m.storagePartialHint)).toBeVisible()
  })

  test(`${language}: large directories paginate and filtering resets the page`, async ({ page }) => {
    await install(page, language)
    await page.evaluate(() => {
      const sample = window.storageFixture.entries['library:'].find((entry) => entry.name === 'movie.mkv')
      if (!sample) throw new Error('Missing fixture entry')
      window.storageFixture.entries['library:'] = Array.from({ length: 121 }, (_, index) => ({
        ...sample,
        name: `video-${String(index).padStart(3, '0')}.mkv`,
        path: `video-${String(index).padStart(3, '0')}.mkv`,
        revision: `video-${index}-r1`,
      }))
    })
    await page.locator('.storage-toolbar').getByRole('button', { name: m.refresh, exact: true }).click()
    await expect(page.locator('.storage-table tbody tr')).toHaveCount(50)
    await expect(page.getByRole('button', { name: m.storagePrevious })).toBeDisabled()
    await page.getByRole('button', { name: m.storageNext }).click()
    await page.getByRole('button', { name: m.storageNext }).click()
    await expect(page.locator('.storage-table tbody tr')).toHaveCount(21)
    await expect(page.getByRole('button', { name: m.storageNext })).toBeDisabled()
    await page.getByLabel(m.storageFilter).fill('video-000')
    await expect(page.locator('.storage-table tbody tr')).toHaveCount(1)
    await expect(page.getByRole('button', { name: m.storagePrevious })).toBeDisabled()
    await expect(page.locator('.storage-table')).toContainText('video-000.mkv')
  })
}

test('remote chunked export and large-file direct-download boundary', async ({ page }) => {
  await install(page, 'en')
  await page.getByLabel(en.storageRoot, { exact: true }).selectOption('webdav:remote')
  const remoteRow = page
    .locator('.storage-table')
    .getByRole('row')
    .filter({ has: page.getByText('remote.txt', { exact: true }) })
  await remoteRow
    .getByRole('button', { name: en.storageExportFile.replace('{name}', 'remote.txt'), exact: true })
    .click()
  const job = page.locator('.storage-job')
  await page.evaluate(() => {
    window.storageFixture.jobs[0].state = 'completed'
  })
  await expect(job.getByRole('button', { name: en.storageExportDownload, exact: true })).toBeVisible()
  const download = page.waitForEvent('download')
  await job.getByRole('button', { name: en.storageExportDownload, exact: true }).click()
  expect((await download).suggestedFilename()).toBe('remote.txt')
  expect(
    await page.evaluate(() => ({
      starts: window.storageFixture.calls.filter((call) => call.type === 'start_storage_remote_file_export').length,
      chunks: window.storageFixture.calls.filter((call) => call.type === 'read_storage_export_chunk').length,
    })),
  ).toEqual({ starts: 1, chunks: 1 })

  await page.evaluate(() => {
    const sample = window.storageFixture.entries['library:'].find((entry) => entry.name === 'notes.txt')
    if (!sample) throw new Error('Missing fixture entry')
    window.storageFixture.entries['library:'].push({
      ...sample,
      name: 'large.bin',
      path: 'large.bin',
      size: 17 * 1024 * 1024,
      revision: 'large.bin-r1',
    })
  })
  await page.getByLabel(en.storageRoot, { exact: true }).selectOption('library')
  await page.locator('.storage-toolbar').getByRole('button', { name: en.refresh, exact: true }).click()
  const largeRow = page
    .locator('.storage-table')
    .getByRole('row')
    .filter({ has: page.getByText('large.bin', { exact: true }) })
  await expect(largeRow.getByRole('button', { name: en.storageDownload, exact: true })).toHaveCount(0)
  await expect(
    largeRow.getByRole('button', { name: en.storageExportFile.replace('{name}', 'large.bin'), exact: true }),
  ).toBeEnabled()
})
