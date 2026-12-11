import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { Job, RemoteLibraryFile, RemoteLibraryInventory, StorageRoot } from '@/shared/api/generated'
import { RemoteLibrary } from './RemoteLibrary'
export type RemoteLibraryPanelHandle = { applyIdentification: (file: RemoteLibraryFile) => void }

import type { Ref } from 'react'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'

const RemoteLibraryPanel = component<
  { jobs: Job[] } & { ref?: Ref<RemoteLibraryPanelHandle> } & {
    onIdentify?: (...args: [entry: RemoteLibraryFile]) => unknown
    onSubtitles: (entry: RemoteLibraryFile) => void
  }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const open = observableState(false)
  const roots = observableState<StorageRoot[]>([])
  const selected = observableState('')
  const inventory = observableState<RemoteLibraryInventory | null>(null)
  const watching = observableState(false)
  const busy = observableState(false)
  const error = observableState('')
  const scrapedPath = observableState('')
  const query = observableState('')
  const page = observableState(1)
  const files = derived(() =>
    (inventory.value?.files ?? []).filter((entry) =>
      `${entry.media?.title ?? entry.recognition.title} ${entry.file.path}`
        .toLocaleLowerCase()
        .includes(query.value.trim().toLocaleLowerCase()),
    ),
  )
  const pages = derived(() => Math.max(1, Math.ceil(files.value.length / 50)))
  const currentPage = derived(() => Math.min(page.value, pages.value))
  const visible = derived(() => files.value.slice((currentPage.value - 1) * 50, currentPage.value * 50))
  const latestScan = derived(() =>
    props.jobs.find((job) => job.kind === 'library_scan' && job.title === selected.value && job.state === 'completed'),
  )

  scope.watch([query, selected], () => {
    page.value = 1
  })
  scope.watch(selected, () => {
    scrapedPath.value = ''
  })
  scope.watch(
    () => latestScan.value?.id,
    (id) => {
      if (open.value && !busy.value && id) void run(loadInventory)
    },
  )

  async function run(action: () => Promise<void>) {
    if (busy.value) return
    busy.value = true
    error.value = ''
    try {
      await action()
    } catch (failure) {
      error.value = errorMessage(failure)
    } finally {
      busy.value = false
    }
  }

  async function loadRoots(value: boolean) {
    open.value = value
    if (!open.value) return
    await run(async () => {
      roots.value = (await api({ type: 'storage_roots' })).filter((root) => root.kind === 'remote' && root.available)
      if (!roots.value.some((root) => root.id === selected.value)) selected.value = roots.value[0]?.id ?? ''
      await loadInventory()
    })
  }

  async function loadInventory() {
    inventory.value = null
    watching.value = false
    if (selected.value) {
      const args = { root_id: selected.value }
      const [snapshot, enabled] = await Promise.all([
        api({ type: 'remote_library_inventory', args }),
        api({ type: 'remote_library_watch', args }),
      ])
      inventory.value = snapshot
      watching.value = enabled
    }
  }

  async function toggleWatch() {
    await run(async () => {
      const enabled = !watching.value
      await api({ type: 'set_remote_library_watch', args: { root_id: selected.value, enabled } })
      watching.value = enabled
    })
  }

  async function scan() {
    await run(async () => {
      inventory.value = await api({ type: 'scan_remote_library', args: { root_id: selected.value } })
    })
  }

  function applyIdentification(updated: RemoteLibraryFile) {
    const snapshot = inventory.value
    if (snapshot?.root_id !== updated.file.root_id || snapshot.root_revision !== updated.file.root_revision) return
    const index = snapshot.files.findIndex(
      ({ file }) => file.path === updated.file.path && file.revision === updated.file.revision,
    )
    if (index >= 0) snapshot.files[index] = updated
  }
  scope.expose({ applyIdentification })
  async function scrape(entry: RemoteLibraryFile) {
    await run(async () => {
      scrapedPath.value = ''
      await api({ type: 'scrape_remote_library_file', args: { file: entry.file } })
      scrapedPath.value = entry.file.path
    })
  }
  const renderContent = () => {
    const language = locale.value
    const snapshot = inventory.value
    return createElement(RemoteLibrary, {
      roots: roots.value,
      selected: selected.value,
      busy: busy.value,
      watching: watching.value,
      error: error.value,
      scanned: snapshot?.scanned_at ? new Date(snapshot.scanned_at).toLocaleString(language) : '',
      query: query.value,
      hasFiles: !!snapshot?.files.length,
      loaded: !!snapshot,
      files: visible.value,
      scrapedPath: scrapedPath.value,
      page: currentPage.value,
      pages: pages.value,
      commands: {
        open: loadRoots,
        select: (value) => {
          selected.value = value
          void run(loadInventory)
        },
        scan,
        watch: toggleWatch,
        filter: (value) => {
          query.value = value
        },
        identify: (entry) => props.onIdentify?.(entry),
        scrape,
        subtitles: (entry) => props.onSubtitles(entry),
        paginate: (value) => {
          page.value = value
        },
      },
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default RemoteLibraryPanel
