import type { Page } from '@playwright/test'
import type {
  AudioEvidence,
  AudioProperties,
  AudioTag,
  Job,
  MusicLibraryFile,
  MusicLibraryPage,
} from '../../src/shared/api/generated'

type Call = {
  type: string
  args?: {
    page?: number
    root?: string
    id?: string
    enabled?: boolean
    file_ids?: string[]
    policy?: string
  }
}
type Persisted = {
  root: string
  revision: number
  jobState: string
  jobId: string
  scanRoot: string
  watching: boolean
}
declare global {
  interface Window {
    musicLibraryFixture: Persisted & {
      calls: Call[]
      failLoad: boolean
      failScan: boolean
      failCancel: boolean
      failWatch: boolean
      failLyricsBatch: boolean
      hold: Record<string, boolean>
      pending: Record<string, () => void>
      finish: (state: string) => void
      persist: () => void
    }
  }
}

export async function installMusicLibraryFixture(page: Page, language: 'en' | 'zh-Hans') {
  await page.addInitScript((language) => {
    Object.defineProperty(window, 'isTauri', { value: true })
    const initial: Persisted = {
      root: '/Music/Saved',
      revision: 1,
      jobState: 'completed',
      jobId: 'scan-old',
      scanRoot: '/Music/Saved',
      watching: false,
    }
    const persisted = window.sessionStorage.getItem('music-library-state')
    const fixture = {
      ...initial,
      ...(persisted ? (JSON.parse(persisted) as Persisted) : {}),
      calls: [] as Call[],
      failLoad: false,
      failScan: false,
      failCancel: false,
      failWatch: false,
      failLyricsBatch: false,
      hold: {} as Record<string, boolean>,
      pending: {} as Record<string, () => void>,
      finish: (_state: string) => {},
      persist: () => {},
    }
    fixture.persist = () => {
      window.sessionStorage.setItem(
        'music-library-state',
        JSON.stringify({
          root: fixture.root,
          revision: fixture.revision,
          jobState: fixture.jobState,
          jobId: fixture.jobId,
          scanRoot: fixture.scanRoot,
          watching: fixture.watching,
        }),
      )
    }
    fixture.finish = (state: string) => {
      fixture.jobState = state
      if (state === 'completed') {
        fixture.root = fixture.scanRoot
        fixture.revision++
      }
      fixture.persist()
    }
    window.musicLibraryFixture = fixture
    const tag = (key: AudioTag['key'], values: string[], tagType = 'ID3v2'): AudioTag => ({
      key,
      values,
      source: 'tag',
      tag_type: tagType,
    })
    const properties = (overrides: Partial<AudioProperties> = {}): AudioProperties => ({
      source: 'stream',
      container: 'mpeg',
      codec: 'mp3',
      duration_ms: 185400,
      sample_rate: 44100,
      bit_depth: null,
      bitrate_bps: 192000,
      channels: 2,
      lossless: false,
      quality: 'lossy',
      ...overrides,
    })
    const evidence = (name: string, overrides: Partial<AudioEvidence> = {}): AudioEvidence => ({
      parser_version: 'fixture-audio-v1',
      status: 'read',
      tags: [],
      track: { numbers: [], totals: [] },
      disc: { numbers: [], totals: [] },
      identity: { recording_ids: [], release_track_ids: [], release_ids: [], release_group_ids: [] },
      properties: properties(),
      warnings: [],
      filename: { source: 'filename', name, directory: fixture.root },
      cue: null,
      ...overrides,
    })
    const file = (
      id: string,
      name: string,
      audio: Partial<AudioEvidence> = {},
      availability: MusicLibraryFile['availability'] = 'present',
    ): MusicLibraryFile => ({
      id,
      path: `${fixture.root}/${name}`,
      size: 4567890,
      signature: `signature-${id}`,
      availability,
      checked_at: '2026-10-25T04:00:00Z',
      evidence: evidence(name, audio),
    })
    const files = () => [
      file('conflict', '01 - Lossless 24bit 192kHz.flac', {
        status: 'partial',
        tags: [
          tag('title', ['Tagged title']),
          tag('title', ['Conflicting title'], 'APE'),
          tag('artists', ['Tagged Artist', 'Guest Artist']),
          tag('album', ['Tagged Album']),
          tag('track_number', ['3/7']),
          tag('track_number', ['5/7'], 'APE'),
          tag('disc_number', ['2/3']),
          tag('recording_id', ['11111111-1111-4111-8111-111111111111', 'invalid-id']),
          tag('release_track_id', ['22222222-2222-4222-8222-222222222222']),
          tag('release_id', ['33333333-3333-4333-8333-333333333333', '44444444-4444-4444-8444-444444444444']),
          tag('release_group_id', ['55555555-5555-4555-8555-555555555555']),
        ],
        track: { numbers: [3, 5], totals: [7] },
        disc: { numbers: [2], totals: [3] },
        identity: {
          recording_ids: ['11111111-1111-4111-8111-111111111111'],
          release_track_ids: ['22222222-2222-4222-8222-222222222222'],
          release_ids: ['33333333-3333-4333-8333-333333333333', '44444444-4444-4444-8444-444444444444'],
          release_group_ids: ['55555555-5555-4555-8555-555555555555'],
        },
        warnings: [
          { code: 'conflicting_tags', field: 'title' },
          { code: 'invalid_id', field: 'recording_id' },
          { code: 'extension_mismatch', field: null },
        ],
      }),
      file('hires', '02 - measured.flac', {
        tags: [tag('title', ['Measured Hi-Res'], 'Vorbis')],
        properties: properties({
          container: 'flac',
          codec: 'flac',
          sample_rate: 96000,
          bit_depth: 24,
          bitrate_bps: 2789000,
          lossless: true,
          quality: 'hires',
        }),
      }),
      file(
        'unknown',
        '03 - HiRes FLAC 24bit.m4a',
        {
          status: 'failed',
          properties: null,
          warnings: [
            { code: 'unrecognized_codec', field: null },
            { code: 'probe_timeout', field: null },
          ],
        },
        'unavailable',
      ),
      file('cue', '04 - complete album.cue', {
        status: 'partial',
        properties: null,
        warnings: [{ code: 'cue_logical_tracks', field: null }],
        cue: {
          kind: 'image',
          title: 'Fixture Album',
          performer: 'Fixture Artist',
          files: [{ name: 'complete album.flac', format: 'WAVE' }],
          tracks: [
            {
              number: 1,
              title: 'Opening',
              performer: null,
              file_index: 0,
              start_frames: 0,
              duration_frames: 14430,
              isrc: null,
            },
            {
              number: 2,
              title: 'Finale',
              performer: 'Guest',
              file_index: 0,
              start_frames: 14430,
              duration_frames: null,
              isrc: 'FIXTURE00001',
            },
          ],
        },
      }),
      file('missing', '05 - missing.mp3', { tags: [tag('title', ['Missing audio'])] }, 'missing'),
      file(
        'unchecked',
        '06 - unknown.m4a',
        {
          status: 'partial',
          properties: properties({
            container: 'mp4',
            codec: 'alac',
            duration_ms: null,
            bit_depth: 16,
            bitrate_bps: null,
            lossless: true,
            quality: 'lossless',
          }),
        },
        'unchecked',
      ),
    ]
    const job = (): Job => ({
      id: fixture.jobId,
      kind: 'music_scan',
      title: 'Local audio scan',
      state: fixture.jobState,
      detail: '',
      localized_detail:
        fixture.jobState === 'failed'
          ? { kind: 'error', code: 'filesystem', message: 'Private path' }
          : fixture.jobState === 'completed'
            ? { kind: 'completed' }
            : fixture.jobState === 'interrupted'
              ? { kind: 'interrupted' }
              : null,
      created_at: '2026-10-25T04:00:00Z',
      subscription_search: null,
    })
    const libraryPage = (page: number): MusicLibraryPage => ({
      root: fixture.root,
      watching: fixture.watching,
      files:
        page === 1
          ? files()
          : [file('page-two', '101 - second-page.mp3', { tags: [tag('title', ['Second page audio'])] })],
      last_scan: {
        revision: `snapshot-${fixture.revision}`,
        root: fixture.root,
        scanned_at: '2026-10-25T04:00:00Z',
        present: 99,
        missing: 1,
        unavailable: 1,
        read: 96,
        partial: 2,
        unsupported: 1,
        failed: 2,
        skipped_links: 3,
        visited: 104,
      },
      scan: job(),
      page,
      pages: 2,
      total: 101,
    })
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {
        transformCallback: () => 1,
        invoke: async (command: string, payload: { command: Call }) => {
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
          const request = JSON.parse(JSON.stringify(payload.command)) as Call
          fixture.calls.push(request)
          switch (request.type) {
            case 'get_settings':
              return {
                tmdb_url: '',
                musicbrainz_url: '',
                lrclib_url: '',
                amll_url: '',
                theaudiodb_url: '',
                prowlarr_url: '',
                qbittorrent_url: '',
                qbittorrent_username: '',
                library_path: '',
                path_mappings: [],
                language,
                theme: language === 'en' ? 'light' : 'dark',
                hue: language === 'en' ? 25 : 305,
                media_server_url: '',
                media_server_kind: 'jellyfin',
              }
            case 'secret_status':
              return {}
            case 'dashboard':
              return { subscriptions: 0, library_items: 0, active_jobs: 0, recent_jobs: [] }
            case 'music_explore':
              return { artists: [], albums: [], page: 1, pages: 1 }
            case 'music_subscription_runs':
            case 'music_subscription_history':
            case 'music_recording_subscription_runs':
            case 'music_recording_subscription_history':
              return { items: [], page: 1, pages: 1, total: 0 }
            case 'music_library': {
              if (fixture.failLoad) throw { code: 'timeout', message: 'Private path' }
              const page = request.args?.page ?? 1
              const response = libraryPage(page)
              if (fixture.hold[`page:${page}`])
                await new Promise<void>((resolve) => {
                  fixture.pending[`page:${page}`] = resolve
                })
              return response
            }
            case 'music_library_groups': {
              if (fixture.failLoad) throw { code: 'timeout', message: 'Private path' }
              return {
                revision: `snapshot-${fixture.revision}`,
                items: [
                  {
                    id: 'tag-group',
                    title: 'Tagged Album',
                    artists: ['Tagged Artist', 'Guest Artist'],
                    directory: fixture.root,
                    directories: 1,
                    basis: 'tags',
                    file_ids: ['conflict'],
                    total: 1,
                    readable: 1,
                    blocked: 0,
                    truncated: false,
                  },
                  {
                    id: 'directory-group',
                    title: null,
                    artists: [],
                    directory: fixture.root,
                    directories: 1,
                    basis: 'directory',
                    file_ids: ['hires', 'unchecked'],
                    total: 2,
                    readable: 2,
                    blocked: 0,
                    truncated: false,
                  },
                ],
                page: request.args?.page ?? 1,
                pages: 1,
                total: 2,
              }
            }
            case 'scan_music_library':
              if (fixture.failScan) throw { code: 'timeout', message: 'Private path' }
              fixture.scanRoot = request.args?.root ?? ''
              fixture.jobState = 'running'
              fixture.jobId = 'scan-new'
              fixture.persist()
              return job()
            case 'cancel_job':
              if (fixture.failCancel) throw { code: 'timeout', message: 'Private path' }
              fixture.finish('cancelled')
              return null
            case 'set_music_library_watching':
              if (fixture.failWatch) throw { code: 'timeout', message: 'Private path' }
              fixture.watching = request.args?.enabled === true
              fixture.persist()
              return libraryPage(request.args?.page ?? 1)
            case 'scrape_music_library_lyrics_batch': {
              if (fixture.failLyricsBatch) throw { code: 'lyrics_timeout', message: 'Private provider' }
              const fileIds = request.args?.file_ids ?? []
              const items = fileIds.map((fileId, index) =>
                index === 0
                  ? {
                      file_id: fileId,
                      status: 'saved',
                      path: `${fixture.root}/${fileId}.lrc`,
                      error_code: null,
                    }
                  : {
                      file_id: fileId,
                      status: 'timeout',
                      path: null,
                      error_code: 'lyrics_timeout',
                    },
              )
              return {
                items,
                saved: items.filter((item) => item.status === 'saved').length,
                failed: items.filter((item) => item.status === 'timeout').length,
              }
            }
            default:
              return []
          }
        },
      },
    })
  }, language)
}
