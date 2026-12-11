import { createElement, Fragment } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  AliPanAuthorization,
  AliPanAuthorizationStatus,
  Job,
  StorageConnection,
  StorageConnectionConfig,
  StorageEntry,
  StorageExportChunk,
  StorageExportManifest,
  StorageFileDownload,
  StorageImagePreview,
  StoragePage,
  StorageRoot,
} from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { messageText, stateKeys } from '@/shared/i18n'
import { storageRootLabel, storageSize, storageTransferDestinations } from './format'
import { listStorage, remoteConnectionId } from './list'
import { StorageBrowser, StorageImage, type TranslateStorage } from './StorageBrowser'
import { StorageConnections } from './StorageConnections'
import StorageDialog from './StorageDialog'
import { StorageJob } from './StorageJob'
import TransferDialog from './TransferDialog'

const StoragePanel = component<{ revision: number }>((scope, props) => {
  const { t, locale } = desktopStrings()
  const roots = observableState<StorageRoot[]>([])
  const connections = observableState<StorageConnection[]>([])
  const rootId = observableState('')
  const page = observableState<StoragePage | null>(null)
  const attemptedPath = observableState('')
  const loading = observableState(false)
  const failure = observableState<unknown>(null)
  const showHidden = observableState(false)
  const query = observableState('')
  const pageIndex = observableState(1)
  const job = observableState<Job | null>(null)
  const jobFailure = observableState<unknown>(null)
  const cancelling = observableState(false)
  const cancellationRequested = observableState(false)
  const imagePreview = observableState<StorageImagePreview | null>(null)
  const previewingPath = observableState<string | null>(null)
  const downloadingPath = observableState<string | null>(null)
  const downloadingExport = observableState(false)
  const exportPath = observableState<string | null>(null)
  const exportManifest = observableState<StorageExportManifest | null>(null)
  const exportProgress = observableState<{ index: number; total: number } | null>(null)
  const connectionBusy = observableState(false)
  const connectionFailure = observableState<unknown>(null)
  const connectionDraft = observableState<StorageConnectionConfig>({
    id: '',
    revision: '',
    name: '',
    kind: 'webdav',
    url: '',
    base_path: '',
    enabled: true,
  })
  const connectionUsername = observableState('')
  const connectionPassword = observableState('')
  const isQrProvider = (kind: string) => kind === 'alipan' || kind === 'u115'
  const providerName = (kind: string) => (kind === 'u115' ? '115' : t('storageAliPan'))
  const usesPassword = derived(
    () => connectionDraft.value.kind !== 'rclone' && !isQrProvider(connectionDraft.value.kind),
  )
  const authorization = observableState<
    | (({ qr: AliPanAuthorization; browser?: never } | { browser: string; qr?: never }) & {
        connectionId: string
        kind: string
        status: AliPanAuthorizationStatus
      })
    | null
  >(null)
  const browserSetup = observableState<{ connectionId: string; brokerUrl: string } | null>(null)
  let authorizationTimer: ReturnType<typeof setTimeout> | undefined
  const editor = observableState<{
    kind: 'create' | 'rename' | 'delete'
    root: StorageRoot
    path: string
    entry: StorageEntry | null
  } | null>(null)
  let disposed = false
  let version = 0
  let previewVersion = 0
  let jobsVersion = 0
  let refreshQueued = false
  let timer: ReturnType<typeof setTimeout> | undefined
  const currentRoot = derived(() => roots.value.find((item) => item.id === rootId.value) ?? null)
  const transfer = observableState<{ entry: StorageEntry; additionalEntries?: StorageEntry[] } | null>(null)
  const selecting = observableState(false)
  const selectedPaths = observableState<string[]>([])
  const selectedEntries = derived(() => {
    const paths = new Set(selectedPaths.value)
    return (page.value?.entries ?? []).filter((entry) => paths.has(entry.path))
  })
  const transferDestinations = derived(() => storageTransferDestinations(roots.value))
  const activeJob = derived(() => !!job.value && ['queued', 'pending', 'running'].includes(job.value.state))
  const busy = derived(
    () =>
      loading.value ||
      !!editor.value ||
      !!transfer.value ||
      activeJob.value ||
      downloadingPath.value !== null ||
      downloadingExport.value,
  )
  const exportJob = derived(() => job.value?.kind === 'storage_export')
  const transferJob = derived(() => job.value?.kind === 'storage_transfer')
  const breadcrumbs = derived(() => {
    const parts = attemptedPath.value.split('/').filter(Boolean)
    return [
      { label: currentRoot.value?.path || t('storageRoot'), path: '' },
      ...parts.map((label, index) => ({ label, path: parts.slice(0, index + 1).join('/') })),
    ]
  })
  const filtered = derived(() =>
    (page.value?.entries ?? []).filter(
      (entry) =>
        (showHidden.value || !entry.hidden) &&
        entry.name.toLocaleLowerCase(locale.value).includes(query.value.trim().toLocaleLowerCase(locale.value)),
    ),
  )
  const pages = derived(() => Math.max(1, Math.ceil(filtered.value.length / 50)))
  const entries = derived(() => filtered.value.slice((pageIndex.value - 1) * 50, pageIndex.value * 50))
  const rootLabel = (root: StorageRoot) => storageRootLabel(root, t)
  const date = (value: string | null) => (value ? new Date(value).toLocaleString(locale.value) : '—')
  const mutable = (entry: StorageEntry) => !!entry.revision && ['directory', 'file'].includes(entry.kind)
  const readOnly = derived(() => currentRoot.value?.read_only === true)
  const previewable = (entry: StorageEntry) =>
    entry.kind === 'file' && /\.(?:jpe?g|png)$/i.test(entry.name) && !!entry.revision
  const inlineDownloadable = (entry: StorageEntry) => entry.size <= 16 * 1024 * 1024
  const jobDetail = derived(() => (job.value ? messageText(job.value.detail, job.value.localized_detail) : ''))

  function toggleSelection() {
    selecting.value = !selecting.value
    selectedPaths.value = []
  }

  function organizeSelection() {
    const [entry, ...additionalEntries] = selectedEntries.value
    if (entry && !busy.value) transfer.value = { entry, additionalEntries }
  }

  async function browse(path: string, operation = ++version) {
    const root = currentRoot.value
    if (!desktop || !root?.available || disposed) return
    closeImagePreview()
    loading.value = true
    failure.value = null
    page.value = null
    selecting.value = false
    selectedPaths.value = []
    attemptedPath.value = path
    query.value = ''
    pageIndex.value = 1
    try {
      const result = await listStorage(root, path, showHidden.value)
      if (!disposed && operation === version) page.value = result
    } catch (error) {
      if (!disposed && operation === version) failure.value = error
    } finally {
      if (!disposed && operation === version) loading.value = false
    }
  }
  async function refresh() {
    if (!desktop || disposed) return
    if (editor.value || transfer.value || activeJob.value || selecting.value) {
      refreshQueued = true
      return
    }
    const operation = ++version
    closeImagePreview()
    loading.value = true
    failure.value = null
    const previousRoot = rootId.value
    try {
      const [result, configured] = await Promise.all([
        api({ type: 'storage_roots' }),
        api({ type: 'storage_connections' }),
      ])
      if (disposed || operation !== version) return
      roots.value = result
      connections.value = configured
      rootId.value =
        result.find((root) => root.id === previousRoot && root.available)?.id ??
        result.find((root) => root.available)?.id ??
        ''
      if (rootId.value) await browse(rootId.value === previousRoot ? attemptedPath.value : '', operation)
      else {
        page.value = null
        attemptedPath.value = ''
      }
    } catch (error) {
      if (!disposed && operation === version) {
        failure.value = error
        page.value = null
      }
    } finally {
      if (!disposed && operation === version) loading.value = false
    }
  }
  function parent() {
    const parts = attemptedPath.value.split('/').filter(Boolean)
    parts.pop()
    void browse(parts.join('/'))
  }
  function edit(kind: 'create' | 'rename' | 'delete', entry: StorageEntry | null = null) {
    if (busy.value || readOnly.value || !page.value || (entry && !mutable(entry))) return
    editor.value = {
      kind,
      root: { ...page.value.root },
      path: entry?.path ?? page.value.path,
      entry: entry ? { ...entry } : null,
    }
  }
  function clearPoll() {
    if (timer !== undefined) clearTimeout(timer)
    timer = undefined
  }
  function schedulePoll() {
    clearPoll()
    if (!disposed && activeJob.value)
      timer = setTimeout(() => {
        if (document.hidden) schedulePoll()
        else void loadJob()
      }, 1000)
  }
  async function loadJob() {
    const current = ++jobsVersion
    try {
      const result = await api({ type: 'jobs' })
      if (disposed || current !== jobsVersion) return
      const wasActive = activeJob.value
      const previousKind = job.value?.kind
      const found =
        result.find(
          (item) =>
            ['storage_delete', 'storage_export', 'storage_transfer'].includes(item.kind) &&
            ['queued', 'pending', 'running'].includes(item.state),
        ) ??
        result.find((item) => item.id === job.value?.id) ??
        result.find((item) => item.kind === 'storage_export') ??
        result.find((item) => item.kind === 'storage_delete' || item.kind === 'storage_transfer')
      if (found) {
        if (found.id !== job.value?.id) cancellationRequested.value = false
        job.value = found
      }
      jobFailure.value = null
      if (wasActive && !activeJob.value) {
        if (previousKind === 'storage_delete' || previousKind === 'storage_transfer') await refresh()
        if (job.value?.kind === 'storage_export' && job.value.state === 'completed')
          await loadExportManifest(job.value.id)
      } else if (
        !wasActive &&
        job.value?.kind === 'storage_export' &&
        job.value.state === 'completed' &&
        !exportManifest.value
      ) {
        await loadExportManifest(job.value.id)
      }
    } catch (error) {
      if (!disposed && current === jobsVersion) jobFailure.value = error
    } finally {
      if (!disposed && current === jobsVersion) schedulePoll()
    }
  }
  async function saved(result: Job | null) {
    editor.value = null
    transfer.value = null
    selecting.value = false
    selectedPaths.value = []
    if (result) {
      jobsVersion++
      job.value = result
      cancellationRequested.value = false
      schedulePoll()
    } else await refresh()
  }
  async function cancelJob() {
    if (!job.value || !activeJob.value || cancelling.value || cancellationRequested.value) return
    cancelling.value = true
    jobFailure.value = null
    try {
      await api({ type: 'cancel_job', args: { id: job.value.id } })
      if (!disposed) cancellationRequested.value = true
    } catch (error) {
      if (!disposed) jobFailure.value = error
    } finally {
      if (!disposed) cancelling.value = false
    }
  }
  async function previewImage(entry: StorageEntry) {
    const root = currentRoot.value
    if (!root || !previewable(entry) || busy.value || previewingPath.value === entry.path) return
    closeImagePreview()
    const operation = ++previewVersion
    const view = version
    previewingPath.value = entry.path
    failure.value = null
    try {
      const result = await api({
        type: 'preview_storage_image',
        args: {
          request: {
            root_id: root.id,
            root_revision: root.revision,
            path: entry.path,
            revision: entry.revision,
          },
        },
      })
      if (disposed || operation !== previewVersion || view !== version) return
      imagePreview.value = result
    } catch (error) {
      if (!disposed && operation === previewVersion && view === version) failure.value = error
    } finally {
      if (!disposed && operation === previewVersion) previewingPath.value = null
    }
  }
  async function downloadFile(entry: StorageEntry) {
    if (!currentRoot.value || entry.kind !== 'file' || !entry.revision || busy.value) return
    downloadingPath.value = entry.path
    failure.value = null
    try {
      const result: StorageFileDownload =
        currentRoot.value.kind === 'remote'
          ? await api({
              type: 'download_storage_remote_file',
              args: {
                request: {
                  connection_id: remoteConnectionId(currentRoot.value.id),
                  path: entry.path,
                  revision: entry.revision,
                },
              },
            })
          : await api({
              type: 'download_storage_file',
              args: {
                request: {
                  root_id: currentRoot.value.id,
                  root_revision: currentRoot.value.revision,
                  path: entry.path,
                  revision: entry.revision,
                },
              },
            })
      const bytes = Uint8Array.from(atob(result.data), (value) => value.charCodeAt(0))
      const url = URL.createObjectURL(new Blob([bytes], { type: result.mime_type }))
      const anchor = document.createElement('a')
      anchor.href = url
      anchor.download = result.name
      anchor.click()
      URL.revokeObjectURL(url)
    } catch (error) {
      failure.value = error
    } finally {
      if (!disposed) downloadingPath.value = null
    }
  }

  async function startExport(entry: StorageEntry) {
    const root = currentRoot.value
    if (!root || entry.kind !== 'file' || !entry.revision || busy.value) return
    failure.value = null
    jobFailure.value = null
    exportProgress.value = null
    exportManifest.value = null
    try {
      const started =
        root.kind === 'remote'
          ? await api({
              type: 'start_storage_remote_file_export',
              args: {
                request: {
                  connection_id: remoteConnectionId(root.id),
                  path: entry.path,
                  revision: entry.revision,
                },
              },
            })
          : await api({
              type: 'start_storage_file_export',
              args: {
                request: {
                  root_id: root.id,
                  root_revision: root.revision,
                  path: entry.path,
                  revision: entry.revision,
                },
              },
            })
      if (disposed) return
      exportPath.value = entry.path
      job.value = started
      jobsVersion++
      cancellationRequested.value = false
      schedulePoll()
    } catch (error) {
      if (!disposed) failure.value = error
    }
  }

  async function loadExportManifest(jobId: string) {
    try {
      const manifest = await api({ type: 'storage_export_manifest', args: { job_id: jobId } })
      if (!disposed) {
        exportManifest.value = manifest
        jobFailure.value = null
      }
      return manifest
    } catch (error) {
      if (!disposed) jobFailure.value = error
      return null
    }
  }

  async function downloadExport() {
    if (job.value?.kind !== 'storage_export' || downloadingExport.value) return
    downloadingExport.value = true
    jobFailure.value = null
    try {
      const manifest = exportManifest.value ?? (await loadExportManifest(job.value.id))
      if (!manifest) return
      const parts: BlobPart[] = []
      exportProgress.value = { index: 0, total: manifest.chunk_count }
      for (let index = 0; index < manifest.chunk_count; index++) {
        const chunk: StorageExportChunk = await api({
          type: 'read_storage_export_chunk',
          args: { request: { job_id: manifest.job_id, index } },
        })
        if (
          chunk.job_id !== manifest.job_id ||
          chunk.index !== index ||
          chunk.total !== manifest.chunk_count ||
          chunk.name !== manifest.name ||
          chunk.mime_type !== manifest.mime_type
        ) {
          throw { code: 'storage_export', message: t('storageExportMismatch') }
        }
        const binary = atob(chunk.data)
        const bytes = new Uint8Array(binary.length)
        for (let offset = 0; offset < binary.length; offset++) bytes[offset] = binary.charCodeAt(offset)
        parts.push(bytes)
        exportProgress.value = { index: index + 1, total: manifest.chunk_count }
        if (chunk.complete !== (index + 1 === manifest.chunk_count)) {
          throw { code: 'storage_export', message: t('storageExportMismatch') }
        }
      }
      const url = URL.createObjectURL(new Blob(parts, { type: manifest.mime_type }))
      const anchor = document.createElement('a')
      anchor.href = url
      anchor.download = manifest.name
      anchor.click()
      setTimeout(() => URL.revokeObjectURL(url), 1000)
      exportManifest.value = null
      exportPath.value = null
      exportProgress.value = null
      job.value = null
    } catch (error) {
      if (!disposed) jobFailure.value = error
    } finally {
      if (!disposed) downloadingExport.value = false
    }
  }

  async function discardExport() {
    if (job.value?.kind !== 'storage_export' || busy.value) return
    jobFailure.value = null
    try {
      await api({ type: 'discard_storage_export', args: { job_id: job.value.id } })
      if (!disposed) {
        exportManifest.value = null
        exportPath.value = null
        exportProgress.value = null
        job.value = null
      }
    } catch (error) {
      if (!disposed) jobFailure.value = error
    }
  }

  function editConnection(connection?: StorageConnection) {
    closeAuthorization()
    connectionFailure.value = null
    if (connection) {
      connectionDraft.value = { ...connection.config }
      connectionUsername.value = ''
      connectionPassword.value = ''
    } else {
      connectionDraft.value = {
        id: '',
        revision: '',
        name: '',
        kind: 'webdav',
        url: '',
        base_path: '',
        enabled: true,
      }
      connectionUsername.value = ''
      connectionPassword.value = ''
    }
  }
  async function saveConnection() {
    connectionBusy.value = true
    connectionFailure.value = null
    try {
      const credentials =
        usesPassword.value && (connectionUsername.value || connectionPassword.value)
          ? { username: connectionUsername.value, password: connectionPassword.value }
          : null
      await api({
        type: 'save_storage_connection',
        args: { config: { ...connectionDraft.value }, credentials },
      })
      editConnection()
      await refresh()
    } catch (error) {
      connectionFailure.value = error
    } finally {
      connectionBusy.value = false
    }
  }
  async function testConnection(connection: StorageConnection) {
    connectionBusy.value = true
    connectionFailure.value = null
    try {
      await api({ type: 'test_storage_connection', args: { id: connection.config.id } })
    } catch (error) {
      connectionFailure.value = error
    } finally {
      connectionBusy.value = false
    }
  }
  function closeAuthorization() {
    clearTimeout(authorizationTimer)
    authorization.value = null
    browserSetup.value = null
  }
  function editBrowserSetup(connection: StorageConnection) {
    closeAuthorization()
    connectionFailure.value = null
    browserSetup.value = { connectionId: connection.config.id, brokerUrl: '' }
  }
  async function authorizeInBrowser() {
    const setup = browserSetup.value
    if (!setup) return
    connectionBusy.value = true
    connectionFailure.value = null
    try {
      const browser = await api({
        type: 'begin_u115_browser_authorization',
        args: { connection_id: setup.connectionId, broker_url: setup.brokerUrl.trim() },
      })
      if (disposed || browserSetup.value !== setup) return
      browserSetup.value = null
      authorization.value = { connectionId: setup.connectionId, kind: 'u115', browser, status: 'waiting' }
      authorizationTimer = setTimeout(pollAuthorization, 2000)
    } catch (error) {
      if (!disposed) connectionFailure.value = error
    } finally {
      connectionBusy.value = false
    }
  }
  async function authorizeStorage(connection: StorageConnection) {
    closeAuthorization()
    connectionBusy.value = true
    connectionFailure.value = null
    try {
      const connectionId = connection.config.id
      const kind = connection.config.kind
      const qr = await api({
        type: kind === 'u115' ? 'begin_u115_authorization' : 'begin_alipan_authorization',
        args: { connection_id: connectionId },
      })
      if (disposed) return
      authorization.value = { connectionId, kind, qr, status: 'waiting' }
      authorizationTimer = setTimeout(pollAuthorization, 2000)
    } catch (error) {
      if (!disposed) connectionFailure.value = error
    } finally {
      connectionBusy.value = false
    }
  }
  async function pollAuthorization() {
    const attempt = authorization.value
    if (!attempt) return
    try {
      const status = await api({
        type: attempt.kind === 'u115' ? 'poll_u115_authorization' : 'poll_alipan_authorization',
        args: { connection_id: attempt.connectionId },
      })
      if (disposed || authorization.value !== attempt) return
      attempt.status = status
      if (status === 'connected') await refresh()
      if (status === 'waiting' || status === 'scanned') authorizationTimer = setTimeout(pollAuthorization, 2000)
    } catch (error) {
      if (disposed || authorization.value !== attempt) return
      connectionFailure.value = error
      closeAuthorization()
    }
  }
  async function removeConnection(connection: StorageConnection) {
    connectionBusy.value = true
    connectionFailure.value = null
    try {
      await api({
        type: 'delete_storage_connection',
        args: { id: connection.config.id, revision: connection.config.revision },
      })
      if (rootId.value === `${connection.config.kind}:${connection.config.id}`) rootId.value = ''
      await refresh()
    } catch (error) {
      connectionFailure.value = error
    } finally {
      connectionBusy.value = false
    }
  }
  function closeImagePreview() {
    previewVersion++
    previewingPath.value = null
    imagePreview.value = null
  }
  scope.watch(query, () => {
    pageIndex.value = 1
  })
  scope.watch(showHidden, () => {
    pageIndex.value = 1
    selectedPaths.value = []
    if (!busy.value && currentRoot.value?.kind !== 'remote') void browse(attemptedPath.value)
  })
  scope.watch(
    () => props.revision,
    () => {
      if (desktop) void loadJob()
      void refresh()
    },
  )
  scope.watch([busy, selecting], ([isBusy, isSelecting]) => {
    if (!isBusy && !isSelecting && refreshQueued) {
      refreshQueued = false
      void refresh()
    }
  })
  scope.mount(() => {
    void refresh()
    if (desktop) void loadJob()
  })
  scope.dispose(() => {
    disposed = true
    version++
    previewVersion++
    jobsVersion++
    clearPoll()
    closeAuthorization()
  })
  const renderContent = () => {
    const language = locale.value
    const translate: TranslateStorage = (key, params = {}) => t(key, params, { locale: language })
    const snapshot = page.value
    const active = activeJob.value
    const isExport = exportJob.value
    const isTransfer = transferJob.value
    const running = job.value
    const manifest = exportManifest.value
    const progress = exportProgress.value
    const file =
      isExport && manifest
        ? {
            name: manifest.name,
            detail:
              storageSize(Number(manifest.size), language) +
              ' · ' +
              t('storageExportChunkCount', { count: manifest.chunk_count }),
            progress: progress
              ? t('storageExportDownloadProgress', { completed: progress.index, total: progress.total })
              : '',
            fraction: progress?.total ? progress.index / progress.total : undefined,
          }
        : null
    const status = createElement(StorageJob, {
      title: running ? t(isExport ? 'storageExportJob' : isTransfer ? 'storageTransferJob' : 'storageDeleteJob') : '',
      state: running ? t(stateKeys[running.state] ?? 'statusUnknown') : '',
      stateCode: running?.state ?? '',
      detail: active
        ? t(isExport ? 'storageExportProgress' : isTransfer ? 'storageTransferProgress' : 'storageDeleteProgress')
        : jobDetail.value,
      hint:
        running && !isTransfer && !active && running.state !== 'completed'
          ? t(isExport ? 'storageExportRetryHint' : 'storagePartialHint')
          : '',
      error: jobFailure.value ? errorMessage(jobFailure.value) : '',
      file,
      cancel: active
        ? {
            label: t(cancellationRequested.value ? 'storageCancelRequested' : 'cancelJob'),
            disabled: cancelling.value || cancellationRequested.value,
            action: cancelJob,
          }
        : null,
      download: file
        ? {
            label: t('storageExportDownload'),
            discardLabel: t('storageExportDiscard'),
            downloading: downloadingExport.value,
            inactive: downloadingExport.value || active,
            locked: busy.value,
            save: downloadExport,
            discard: discardExport,
          }
        : null,
    })
    return createElement(
      Fragment,
      null,
      createElement(StorageConnections, {
        connections: connections.value,
        draft: { ...connectionDraft.value },
        usesPassword: usesPassword.value,
        credentials: {
          username: connectionUsername.value,
          password: connectionPassword.value,
          setUser: (value) => {
            connectionUsername.value = value
          },
          setPassword: (value) => {
            connectionPassword.value = value
          },
        },
        browserSetup: browserSetup.value
          ? {
              url: browserSetup.value.brokerUrl,
              change: (value) => {
                if (browserSetup.value) browserSetup.value.brokerUrl = value
              },
            }
          : null,
        authorization: authorization.value ? { ...authorization.value } : null,
        busy: connectionBusy.value,
        error: connectionFailure.value ? errorMessage(connectionFailure.value) : '',
        isQrProvider,
        providerName,
        commands: {
          edit: editConnection,
          change: (values) => {
            connectionDraft.value = { ...connectionDraft.value, ...values }
          },
          save: saveConnection,
          test: testConnection,
          remove: removeConnection,
          authorize: authorizeStorage,
          browser: editBrowserSetup,
          signIn: authorizeInBrowser,
          closeAuthorization,
        },
        t: translate,
      }),
      createElement(StorageBrowser, {
        roots: roots.value.map((item) => ({ id: item.id, label: rootLabel(item), available: item.available })),
        root: rootId.value,
        currentPath: snapshot?.path ?? null,
        breadcrumbs: breadcrumbs.value,
        busy: busy.value,
        loading: loading.value,
        noRoot: !currentRoot.value?.available,
        hasPage: !!snapshot,
        readOnly: readOnly.value,
        showHidden: showHidden.value,
        query: query.value,
        selecting: selecting.value,
        count: selectedEntries.value.length,
        canTransfer: !!transferDestinations.value.length,
        rows: entries.value.map((entry) => ({
          entry,
          kind: t(
            entry.kind === 'directory'
              ? 'storageDirectory'
              : entry.kind === 'file'
                ? 'storageFile'
                : entry.kind === 'symlink'
                  ? 'storageLink'
                  : 'storageOther',
          ),
          size: entry.kind === 'file' ? storageSize(entry.size, language) : '—',
          date: date(entry.modified_at),
          mutable: mutable(entry),
          previewable: previewable(entry),
          download: inlineDownloadable(entry),
          selected: selectedPaths.value.includes(entry.path),
        })),
        page: pageIndex.value,
        pages: pages.value,
        total: filtered.value.length,
        truncated: !!snapshot?.truncated,
        trash: !!currentRoot.value?.id.startsWith('alipan:'),
        previewing: previewingPath.value,
        error: failure.value ? errorMessage(failure.value) : '',
        job: status,
        commands: {
          changeRoot: (id) => {
            rootId.value = id
            void browse('')
          },
          browse,
          refresh,
          parent,
          showHidden: (value) => {
            showHidden.value = value
          },
          filter: (value) => {
            query.value = value
          },
          toggleSelection,
          select: (path, value) => {
            selectedPaths.value = value
              ? [...selectedPaths.value, path]
              : selectedPaths.value.filter((item) => item !== path)
          },
          organize: organizeSelection,
          create: () => edit('create'),
          rename: (entry) => edit('rename', entry),
          remove: (entry) => edit('delete', entry),
          transfer: (entry) => {
            transfer.value = { entry }
          },
          preview: previewImage,
          download: downloadFile,
          export: startExport,
          page: (value) => {
            pageIndex.value = value
          },
        },
        t: translate,
      }),
      imagePreview.value &&
        createElement(StorageImage, {
          preview: imagePreview.value,
          close: closeImagePreview,
          t: translate,
        }),
    )
  }
  return () => {
    const renderedEditor = editor.value
    const renderedTransfer = transfer.value
    const renderedCurrentRoot = currentRoot.value
    const renderedTransferDestinations = transferDestinations.value
    return (
      <>
        <div>{renderContent()}</div>
        {renderedEditor ? (
          <StorageDialog
            {...renderedEditor}
            onClose={() => {
              editor.value = null
            }}
            onSaved={saved}
          />
        ) : null}
        {renderedTransfer && renderedCurrentRoot ? (
          <TransferDialog
            source={renderedCurrentRoot}
            {...renderedTransfer}
            destinations={renderedTransferDestinations}
            rootLabel={rootLabel}
            onClose={() => {
              transfer.value = null
            }}
            onSaved={saved}
          />
        ) : null}
      </>
    )
  }
})
export default StoragePanel
