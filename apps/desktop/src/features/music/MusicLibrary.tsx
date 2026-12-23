import { FileCheck2, FileText, FolderSearch, LoaderCircle, Search, X } from 'lucide-react'
import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { AudioTagKey, Job, MusicDownloadSource, MusicLibraryFile, MusicLibraryPage } from '@/shared/api/generated'
import { forwardEvent, joinClasses } from '@/shared/form-controls'
import { stateKeys } from '@/shared/i18n'
import { displayPath } from '@/shared/path'
import { LibraryControls } from './LibraryControls'
import MusicBatchRecognition from './MusicBatchRecognition'
import MusicCueEvidence from './MusicCueEvidence'
import MusicLibraryGroupCandidates from './MusicLibraryGroupCandidates'
import MusicLyricsBatch from './MusicLyricsBatch'
import MusicOrganization from './MusicOrganization'
import MusicRecognition from './MusicRecognition'
import MusicRecognitionCache from './MusicRecognitionCache'
import MusicTagging from './MusicTagging'
import './MusicLibrary.css'
import {
  afterRender,
  component,
  derived,
  desktopStrings,
  elementRef,
  state as observableState,
} from '@/shared/controller'

const MusicLibrary = component<{ active: boolean; downloadSource?: MusicDownloadSource | null }>((scope, props) => {
  const { t, locale } = desktopStrings()
  const root = observableState('')
  const snapshot = observableState<MusicLibraryPage | null>(null)
  const scanJob = observableState<Job | null>(null)
  const loading = observableState(false)
  const acting = observableState(false)
  const cancelRequested = observableState(false)
  const loadFailure = observableState<unknown>(null)
  const actionFailure = observableState<{
    reason: unknown
    kind: 'scan' | 'cancel' | 'download_scan' | 'watch'
    recognize?: boolean
    organize?: boolean
    root: string
    jobId: string
    taskId?: string
    enabled?: boolean
  } | null>(null)
  const attemptedPage = observableState(1)
  const selected = observableState<MusicLibraryFile | null>(null)
  const recognitionFile = observableState<MusicLibraryFile | null>(null)
  const organizationSelection = observableState<Record<string, string>>({})
  const organizationRequest = observableState<string[] | null>(null)
  const taggingOpen = observableState(false)
  const cacheOpen = observableState(false)
  const batchRequest = observableState<string[] | null>(null)
  const lyricsRequest = observableState<{ id: string; name: string }[] | null>(null)
  const organizationIds = derived(() => Object.keys(organizationSelection.value))
  const dialog = elementRef<HTMLDialogElement | null>(null)
  const currentPage = derived(() => snapshot.value?.page ?? 1)
  const running = derived(() => scanJob.value != null && ['queued', 'running'].includes(scanJob.value.state))
  const watching = derived(() => snapshot.value?.watching ?? false)
  const unsuccessful = derived(
    () => scanJob.value != null && ['failed', 'cancelled', 'interrupted'].includes(scanJob.value.state),
  )
  const jobError = derived(() =>
    scanJob.value?.localized_detail?.kind === 'error' ? libraryError(scanJob.value.localized_detail) : '',
  )
  let requestVersion = 0
  let actionVersion = 0
  let detailVersion = 0
  let disposed = false
  let pollTimer: ReturnType<typeof setTimeout> | undefined

  const number = (value: number, digits = 1) =>
    new Intl.NumberFormat(locale.value, { maximumFractionDigits: digits }).format(value)
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  const unknown = () => t('musicUnknown')
  const values = (file: MusicLibraryFile, key: AudioTagKey) =>
    file.evidence.tags.filter((tag) => tag.key === key).flatMap((tag) => tag.values)
  const tagText = (file: MusicLibraryFile, key: AudioTagKey) => [...new Set(values(file, key))].join(' · ') || unknown()
  const duration = (value: number | null | undefined) => {
    if (value == null) return unknown()
    const seconds = Math.floor(value / 1000)
    return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
  }
  const sampleRate = (value: number | null | undefined) =>
    value == null ? unknown() : `${number(value / 1000, 3)} kHz`
  const bitDepth = (value: number | null | undefined) => (value == null ? unknown() : `${number(value, 0)} bit`)
  const bitrate = (value: number | null | undefined) => (value == null ? unknown() : `${number(value / 1000)} kbps`)
  const warningCodes = new Set([
    'invalid_id',
    'conflicting_tags',
    'tag_limit',
    'extension_mismatch',
    'cue_not_supported',
    'cue_invalid',
    'cue_limit',
    'cue_logical_tracks',
    'cue_unmatched',
    'unrecognized_codec',
    'unsupported_tag',
    'invalid_number',
    'probe_limit',
    'probe_timeout',
  ])
  const warning = (code: string) =>
    warningCodes.has(code) ? t(`musicAudioWarning_${code}`) : t('musicAudioWarningUnknown', { code })
  function libraryError(reason: unknown): string {
    const code = reason && typeof reason === 'object' && 'code' in reason ? String(reason.code) : ''
    if (code === 'configuration') return t('musicLibraryRootHint')
    if (code === 'filesystem') return t('musicLibraryScanUnavailable')
    if (code === 'busy') return t('musicLibraryScanBusy')
    return errorMessage(reason)
  }
  function clearPoll() {
    if (pollTimer !== undefined) clearTimeout(pollTimer)
    pollTimer = undefined
  }
  function schedulePoll() {
    clearPoll()
    if (!disposed && props.active && running.value && !loadFailure.value && !acting.value) {
      pollTimer = setTimeout(() => {
        void load(currentPage.value)
      }, 1500)
    }
  }
  async function load(page = 1) {
    if (!desktop || !props.active || disposed) return
    clearPoll()
    const current = ++requestVersion
    attemptedPage.value = page
    loading.value = true
    loadFailure.value = null
    try {
      const response = await api({ type: 'music_library', args: { page } })
      if (disposed || current !== requestVersion) return
      // A refresh must not replace an edited directory with the old saved root.
      if (displayPath(root.value) === displayPath(snapshot.value?.root ?? '')) root.value = response.root ?? ''
      if (snapshot.value?.root && snapshot.value.root !== response.root) organizationSelection.value = {}
      snapshot.value = response
      scanJob.value = response.scan
      if (!running.value) {
        cancelRequested.value = false
        if (actionFailure.value?.kind === 'cancel') actionFailure.value = null
      }
    } catch (reason) {
      if (!disposed && current === requestVersion) loadFailure.value = reason
    } finally {
      if (!disposed && current === requestVersion) {
        loading.value = false
        schedulePoll()
      }
    }
  }
  function prepareAction() {
    clearPoll()
    requestVersion++
    loading.value = false
    acting.value = true
    actionFailure.value = null
    return ++actionVersion
  }
  async function scan(scanRoot = root.value.trim()) {
    if (!desktop || acting.value || running.value) return
    if (!/^(?:[a-z]:[\\/]|\\\\[^\\]+\\[^\\]+(?:\\|$)|\/)/i.test(scanRoot)) {
      actionFailure.value = {
        reason: { message: t('musicLibraryAbsoluteRoot') },
        kind: 'scan',
        root: scanRoot,
        jobId: '',
      }
      return
    }
    const current = prepareAction()
    try {
      const job = await api({ type: 'scan_music_library', args: { root: scanRoot } })
      if (disposed || current !== actionVersion) return
      scanJob.value = job
      cancelRequested.value = false
      if (props.active) await load(currentPage.value)
    } catch (reason) {
      if (!disposed && current === actionVersion)
        actionFailure.value = { reason, kind: 'scan', root: scanRoot, jobId: '' }
    } finally {
      if (!disposed && current === actionVersion) {
        acting.value = false
        schedulePoll()
      }
    }
  }
  async function cancel(jobId = scanJob.value?.id) {
    if (!jobId || acting.value || !running.value) return
    const current = prepareAction()
    try {
      await api({ type: 'cancel_job', args: { id: jobId } })
      if (disposed || current !== actionVersion) return
      cancelRequested.value = true
      if (props.active) await load(currentPage.value)
    } catch (reason) {
      if (!disposed && current === actionVersion) actionFailure.value = { reason, kind: 'cancel', root: '', jobId }
    } finally {
      if (!disposed && current === actionVersion) {
        acting.value = false
        schedulePoll()
      }
    }
  }
  async function scanDownload(taskId = props.downloadSource?.task_id) {
    if (!desktop || !taskId || acting.value || running.value) return
    const current = prepareAction()
    try {
      const job = await api({ type: 'scan_music_download', args: { task_id: taskId } })
      if (disposed || current !== actionVersion) return
      scanJob.value = job
      root.value = job.title
      cancelRequested.value = false
      if (props.active) await load(1)
    } catch (reason) {
      if (!disposed && current === actionVersion)
        actionFailure.value = { reason, kind: 'download_scan', root: '', jobId: '', taskId }
    } finally {
      if (!disposed && current === actionVersion) {
        acting.value = false
        schedulePoll()
      }
    }
  }
  async function setWatching(enabled: boolean, recognize?: boolean, organize?: boolean) {
    if (!desktop || acting.value || running.value || !snapshot.value?.root) return
    const current = prepareAction()
    try {
      const page = await api({ type: 'set_music_library_watching', args: { enabled, recognize, organize } })
      if (disposed || current !== actionVersion) return
      snapshot.value = page
      scanJob.value = page.scan
    } catch (reason) {
      if (!disposed && current === actionVersion)
        actionFailure.value = { reason, kind: 'watch', root: '', jobId: '', enabled, recognize, organize }
    } finally {
      if (!disposed && current === actionVersion) {
        acting.value = false
        schedulePoll()
      }
    }
  }
  function retryAction() {
    const attempted = actionFailure.value
    if (attempted?.kind === 'scan') void scan(attempted.root)
    else if (attempted?.kind === 'download_scan') void scanDownload(attempted.taskId)
    else if (attempted?.kind === 'watch')
      void setWatching(attempted.enabled ?? false, attempted.recognize, attempted.organize)
    else if (attempted) void cancel(attempted.jobId)
  }
  async function openDetails(file: MusicLibraryFile) {
    const current = ++detailVersion
    selected.value = file
    await afterRender()
    if (!disposed && props.active && current === detailVersion && !dialog.value?.open) dialog.value?.showModal()
  }
  function closeDetails() {
    detailVersion++
    selected.value = null
    dialog.value?.close()
  }
  function onDetailsClosed() {
    if (!dialog.value?.open) closeDetails()
  }
  function canSelectForOrganization(file: MusicLibraryFile) {
    const image = file.evidence.cue?.kind === 'image'
    return (
      file.availability === 'present' &&
      ['read', 'partial'].includes(file.evidence.status) &&
      file.evidence.properties != null &&
      !file.evidence.warnings.some(
        (item) =>
          ['cue_not_supported', 'cue_invalid', 'cue_limit', 'cue_unmatched'].includes(item.code) ||
          (item.code === 'cue_logical_tracks' && !image),
      )
    )
  }
  function toggleOrganization(file: MusicLibraryFile, event: { target: EventTarget | null }) {
    const checked = (event.target as HTMLInputElement).checked
    if (checked && canSelectForOrganization(file) && organizationIds.value.length < 100)
      organizationSelection.value = { ...organizationSelection.value, [file.id]: file.evidence.filename.name }
    else if (!checked) {
      const next = { ...organizationSelection.value }
      delete next[file.id]
      organizationSelection.value = next
    }
  }
  function reviewBatchFile(file: MusicLibraryFile) {
    batchRequest.value = null
    recognitionFile.value = file
  }
  function selectGroup(fileIds: string[]) {
    organizationSelection.value = Object.fromEntries(fileIds.map((fileId) => [fileId, fileId]))
  }
  function identifyGroup(fileIds: string[]) {
    selectGroup(fileIds)
    batchRequest.value = [...fileIds]
  }
  scope.watch(
    () => props.downloadSource,
    (source) => {
      if (source) root.value = source.scan_root
    },
    { immediate: true },
  )
  scope.watch(
    () => props.active,
    (active) => {
      if (active) void load(currentPage.value)
      else {
        requestVersion++
        loading.value = false
        clearPoll()
        closeDetails()
        recognitionFile.value = null
        organizationRequest.value = null
        taggingOpen.value = false
        cacheOpen.value = false
        batchRequest.value = null
        lyricsRequest.value = null
      }
    },
    { immediate: true },
  )
  scope.dispose(() => {
    disposed = true
    requestVersion++
    actionVersion++
    clearPoll()
    closeDetails()
  })

  const renderContent = () => {
    const language = locale.value
    return createElement(LibraryControls, {
      directory: root.value,
      savedDirectory: snapshot.value?.root ? displayPath(snapshot.value.root) : '',
      scanning: running.value,
      disabled: !desktop,
      working: acting.value,
      loading: loading.value,
      cancelRequested: cancelRequested.value,
      watching: watching.value,
      recognize: snapshot.value?.recognize_watched ?? false,
      organize: snapshot.value?.organize_watched ?? false,
      setDirectory: (value) => {
        root.value = value
      },
      setWatching,
      scan: () => void scan(),
      cancel: () => void cancel(),
      refresh: () => void load(currentPage.value),
      tags: () => {
        taggingOpen.value = true
      },
      cache: () => {
        cacheOpen.value = true
      },
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    const renderedDownloadSource = props.downloadSource
    const renderedActing = acting.value
    const renderedRunning = running.value
    const renderedActionFailure = actionFailure.value
    const renderedLoadFailure = loadFailure.value
    const renderedAttemptedPage = attemptedPage.value
    const renderedLoading = loading.value
    const renderedScanJob = scanJob.value
    const renderedCancelRequested = cancelRequested.value
    const renderedJobError = jobError.value
    const renderedUnsuccessful = unsuccessful.value
    const renderedSnapshot = snapshot.value
    const renderedActive = props.active
    const renderedOrganizationIds = organizationIds.value
    const renderedOrganizationSelection = organizationSelection.value
    const renderedSelected = selected.value
    const renderedBatchRequest = batchRequest.value
    const renderedCurrentPage = currentPage.value
    const renderedLyricsRequest = lyricsRequest.value
    const renderedOrganizationRequest = organizationRequest.value
    const renderedRecognitionFile = recognitionFile.value
    const renderedTaggingOpen = taggingOpen.value
    const renderedCacheOpen = cacheOpen.value
    return (
      <section aria-label={t('musicLocalLibrary')} className={'music-library'} data-screen-music-library={''}>
        {renderedDownloadSource ? (
          <section
            aria-label={t('musicAcquisitionDownloadedFiles')}
            className={'library-directory'}
            data-screen-music-library={''}
          >
            <h3 data-screen-music-library={''}>{t('musicAcquisitionDownloadedFiles')}</h3>
            <p className={'helper saved-root'} data-screen-music-library={''}>
              {displayPath(renderedDownloadSource.path)}
            </p>
            <p className={'helper'} data-screen-music-library={''}>
              {t(renderedDownloadSource.is_directory ? 'musicAcquisitionScanDirectory' : 'musicAcquisitionScanParent', {
                path: displayPath(renderedDownloadSource.scan_root),
              })}
            </p>
            <div className={'library-actions'} data-screen-music-library={''}>
              <button
                type={'button'}
                disabled={!desktop || renderedActing || renderedRunning}
                onClick={() => {
                  scanDownload()
                }}
                className={'button primary'}
                data-screen-music-library={''}
              >
                <FolderSearch size={16} />
                {t('musicAcquisitionScanDownload')}
              </button>
            </div>
          </section>
        ) : null}
        <div className={'shell-component'} data-screen-music-library={''}>
          {renderContent()}
        </div>
        {renderedActionFailure ? (
          <div role={'alert'} className={'error-banner'} data-screen-music-library={''}>
            <p data-screen-music-library={''}>{libraryError(renderedActionFailure.reason)}</p>
            <button
              type={'button'}
              disabled={renderedActing}
              onClick={($event) => {
                forwardEvent(retryAction, $event)
              }}
              className={'text-button'}
              data-screen-music-library={''}
            >
              {t('browseRetry')}
            </button>
          </div>
        ) : null}
        {renderedLoadFailure ? (
          <div role={'alert'} className={'error-banner'} data-screen-music-library={''}>
            <div data-screen-music-library={''}>
              <p data-screen-music-library={''}>{libraryError(renderedLoadFailure)}</p>
              {renderedRunning ? <p data-screen-music-library={''}>{t('musicLibraryPollStopped')}</p> : null}
            </div>
            <button
              type={'button'}
              onClick={() => {
                load(renderedAttemptedPage)
              }}
              className={'text-button'}
              data-screen-music-library={''}
            >
              {t('browseRetry')}
            </button>
          </div>
        ) : null}
        {renderedLoading ? (
          <p role={'status'} className={'loading-line'} data-screen-music-library={''}>
            <LoaderCircle size={15} className={'spin'} />
            {t('loading')}
          </p>
        ) : null}
        {renderedScanJob ? (
          <section aria-label={t('musicLibraryScan')} className={'library-job'} data-screen-music-library={''}>
            <p role={'status'} data-screen-music-library={''}>
              {renderedRunning ? <LoaderCircle size={15} className={'spin'} /> : null}{' '}
              {t('musicLibraryScanState', { state: t(stateKeys[renderedScanJob.state] || 'statusUnknown') })}
            </p>
            {renderedRunning ? (
              <p className={'helper'} data-screen-music-library={''}>
                {renderedCancelRequested ? t('musicLibraryCancelling') : t('musicLibraryScanning')}
              </p>
            ) : null}
            {renderedJobError ? (
              <p className={'library-job-error'} data-screen-music-library={''}>
                {renderedJobError}
              </p>
            ) : null}
            {renderedUnsuccessful ? (
              <p className={'info-note'} data-screen-music-library={''}>
                {renderedSnapshot?.last_scan ? t('musicLibrarySnapshotRetained') : t('musicLibraryNoPublishedSnapshot')}
              </p>
            ) : null}
          </section>
        ) : null}
        {renderedSnapshot?.last_scan ? (
          <section aria-label={t('musicLibrarySummary')} className={'library-summary'} data-screen-music-library={''}>
            <p data-screen-music-library={''}>
              {t('musicLibraryLastScan', { date: date(renderedSnapshot.last_scan.scanned_at) })}
            </p>
            <p className={'helper'} data-screen-music-library={''}>
              {t('musicLibrarySnapshotCounts', renderedSnapshot.last_scan)}
            </p>
            {renderedSnapshot.last_scan.skipped_links ? (
              <p className={'helper'} data-screen-music-library={''}>
                {t('musicLibrarySkippedLinks', { count: renderedSnapshot.last_scan.skipped_links })}
              </p>
            ) : null}
          </section>
        ) : null}
        {renderedSnapshot?.last_scan ? (
          <MusicLibraryGroupCandidates
            active={renderedActive}
            revision={renderedSnapshot.last_scan.revision ?? ''}
            onSelect={selectGroup}
            onIdentify={identifyGroup}
          />
        ) : null}
        <section
          aria-label={t('musicBatchSelection')}
          className={'library-organization-selection'}
          data-screen-music-library={''}
        >
          <p data-screen-music-library={''}>
            {t('musicOrganizationSelected', { count: renderedOrganizationIds.length })}
          </p>
          <div className={'library-actions'} data-screen-music-library={''}>
            <button
              type={'button'}
              disabled={!desktop || !renderedOrganizationIds.length}
              onClick={() => {
                batchRequest.value = [...renderedOrganizationIds]
              }}
              className={'button primary'}
              data-screen-music-library={''}
            >
              {t('musicBatchRecognition')}
            </button>
            <button
              type={'button'}
              disabled={!desktop || !renderedOrganizationIds.length || renderedOrganizationIds.length > 50}
              onClick={() => {
                lyricsRequest.value = renderedOrganizationIds.map((id) => ({
                  id,
                  name: renderedOrganizationSelection[id] ?? id,
                }))
              }}
              className={'button secondary'}
              data-screen-music-library={''}
            >
              <FileText size={15} />
              {t('musicLyricsBatchOpen')}
            </button>
            <button
              type={'button'}
              disabled={!desktop}
              onClick={() => {
                batchRequest.value = []
              }}
              className={'button secondary'}
              data-screen-music-library={''}
            >
              {t('musicBatchHistory')}
            </button>
            <button
              type={'button'}
              disabled={!desktop || !renderedOrganizationIds.length}
              onClick={() => {
                organizationRequest.value = [...renderedOrganizationIds]
              }}
              className={'button primary'}
              data-screen-music-library={''}
            >
              {t('musicOrganizationOpen')}
            </button>
            <button
              type={'button'}
              disabled={!renderedOrganizationIds.length}
              onClick={() => {
                organizationSelection.value = {}
              }}
              className={'button secondary'}
              data-screen-music-library={''}
            >
              {t('musicOrganizationClear')}
            </button>
            <button
              type={'button'}
              disabled={!desktop}
              onClick={() => {
                organizationRequest.value = []
              }}
              className={'button secondary'}
              data-screen-music-library={''}
            >
              {t('musicOrganizationHistory')}
            </button>
          </div>
        </section>

        {renderedSnapshot?.files.length ? (
          <section
            aria-label={t('musicLibraryInventory')}
            className={'panel library-table-scroll'}
            data-screen-music-library={''}
          >
            <table aria-label={t('musicLibraryInventory')} className={'library-table'} data-screen-music-library={''}>
              <thead data-screen-music-library={''}>
                <tr data-screen-music-library={''}>
                  <th scope={'col'} data-screen-music-library={''}>
                    {t('musicLibraryFile')}
                  </th>
                  <th scope={'col'} data-screen-music-library={''}>
                    {t('musicLibraryArtist')}
                  </th>
                  <th scope={'col'} data-screen-music-library={''}>
                    {t('musicLibraryAlbum')}
                  </th>
                  <th scope={'col'} data-screen-music-library={''}>
                    {t('musicLibraryStatus')}
                  </th>
                  <th scope={'col'} data-screen-music-library={''}>
                    {t('musicLibraryMeasured')}
                  </th>
                  <th scope={'col'} data-screen-music-library={''}>
                    {t('musicLibrarySampleDepth')}
                  </th>
                  <th scope={'col'} data-screen-music-library={''}>
                    {t('musicLibraryBitrateDuration')}
                  </th>
                  <th scope={'col'} data-screen-music-library={''}>
                    {t('musicRecognitionCurrent')}
                  </th>
                </tr>
              </thead>
              <tbody data-screen-music-library={''}>
                {renderedSnapshot.files.map((file) => (
                  <tr key={file.id} data-screen-music-library={''}>
                    <td data-screen-music-library={''}>
                      <span className={'library-selection'} data-screen-music-library={''}>
                        <input
                          type={'checkbox'}
                          checked={!!renderedOrganizationSelection[file.id]}
                          aria-label={t('musicOrganizationSelect', { name: file.evidence.filename.name })}
                          disabled={
                            !renderedOrganizationSelection[file.id] &&
                            (!canSelectForOrganization(file) || renderedOrganizationIds.length >= 100)
                          }
                          onChange={($event) => {
                            toggleOrganization(file, $event)
                          }}
                          data-screen-music-library={''}
                        />
                      </span>
                      <button
                        type={'button'}
                        aria-label={t('musicLibraryOpenFile', { name: file.evidence.filename.name })}
                        onClick={() => {
                          openDetails(file)
                        }}
                        className={'text-button library-file-button'}
                        data-screen-music-library={''}
                      >
                        <Search size={14} />
                        {tagText(file, 'title')}
                      </button>
                      <small className={'library-filename'} data-screen-music-library={''}>
                        {file.evidence.filename.name}
                      </small>
                      {file.evidence.warnings.length ? (
                        <small className={'library-warning-count'} data-screen-music-library={''}>
                          {t('musicLibraryWarningCount', { count: file.evidence.warnings.length })}
                        </small>
                      ) : null}
                    </td>
                    <td data-screen-music-library={''}>{tagText(file, 'artists')}</td>
                    <td data-screen-music-library={''}>{tagText(file, 'album')}</td>
                    <td data-screen-music-library={''}>
                      <span className={'library-status'} data-screen-music-library={''}>
                        {t(`musicAudioAvailability_${file.availability}`)}
                      </span>
                      <span
                        className={joinClasses('library-status', {
                          'library-read-warning': file.evidence.status !== 'read',
                        })}
                        data-screen-music-library={''}
                      >
                        {t(`musicAudioStatus_${file.evidence.status}`)}
                      </span>
                    </td>
                    <td data-screen-music-library={''}>
                      <strong data-screen-music-library={''}>
                        {file.evidence.properties?.codec.toUpperCase() || t('musicUnknown')}
                      </strong>
                      <small data-screen-music-library={''}>
                        {file.evidence.properties?.quality
                          ? t(`musicAudioQuality_${file.evidence.properties.quality}`)
                          : t('musicUnknown')}
                      </small>
                    </td>
                    <td data-screen-music-library={''}>
                      {sampleRate(file.evidence.properties?.sample_rate)}
                      <small data-screen-music-library={''}>{bitDepth(file.evidence.properties?.bit_depth)}</small>
                    </td>
                    <td data-screen-music-library={''}>
                      {bitrate(file.evidence.properties?.bitrate_bps)}
                      <small data-screen-music-library={''}>{duration(file.evidence.properties?.duration_ms)}</small>
                    </td>
                    <td data-screen-music-library={''}>
                      <button
                        type={'button'}
                        disabled={!desktop}
                        aria-label={t('musicIdentifyFile', { name: file.evidence.filename.name })}
                        onClick={() => {
                          recognitionFile.value = file
                        }}
                        className={'button secondary small-button'}
                        data-screen-music-library={''}
                      >
                        <FileCheck2 size={14} />
                        {t('musicRecognition')}
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </section>
        ) : !renderedLoading && !renderedLoadFailure ? (
          <div className={'panel empty-state'} data-screen-music-library={''}>
            <span className={'empty-icon'} data-screen-music-library={''}>
              <FolderSearch size={34} />
            </span>
            <h3 data-screen-music-library={''}>
              {renderedSnapshot?.last_scan ? t('musicLibraryScanEmpty') : t('musicLibraryEmpty')}
            </h3>
            <p data-screen-music-library={''}>
              {!desktop
                ? t('previewNotice')
                : renderedSnapshot?.last_scan
                  ? t('musicLibraryScanEmptyHint')
                  : t('musicLibraryEmptyHint')}
            </p>
          </div>
        ) : null}
        {renderedSnapshot && renderedSnapshot.pages > 1 ? (
          <nav aria-label={t('musicLibraryPages')} className={'library-pagination'} data-screen-music-library={''}>
            <button
              type={'button'}
              disabled={renderedLoading || renderedActing || renderedSnapshot.page <= 1}
              onClick={() => {
                load(renderedSnapshot.page - 1)
              }}
              className={'button secondary'}
              data-screen-music-library={''}
            >
              {t('previousPage')}
            </button>
            <span data-screen-music-library={''}>
              {t('browsePage', { page: renderedSnapshot.page, pages: renderedSnapshot.pages })}
            </span>
            <button
              type={'button'}
              disabled={renderedLoading || renderedActing || renderedSnapshot.page >= renderedSnapshot.pages}
              onClick={() => {
                load(renderedSnapshot.page + 1)
              }}
              className={'button secondary'}
              data-screen-music-library={''}
            >
              {t('nextPage')}
            </button>
          </nav>
        ) : null}
        <dialog
          ref={dialog.attach}
          aria-label={t('musicLibraryDetails')}
          onCancel={($event) => {
            $event.preventDefault()
            forwardEvent(closeDetails, $event)
          }}
          onClose={($event) => {
            forwardEvent(onDetailsClosed, $event)
          }}
          className={'modal library-evidence-dialog'}
          data-screen-music-library={''}
        >
          <button
            type={'button'}
            aria-label={t('close')}
            onClick={($event) => {
              forwardEvent(closeDetails, $event)
            }}
            className={'icon-button modal-close'}
            data-screen-music-library={''}
          >
            <X size={20} />
          </button>
          {renderedSelected ? (
            <>
              <h2 data-screen-music-library={''}>{renderedSelected.evidence.filename.name}</h2>
              <dl className={'evidence-facts'} data-screen-music-library={''}>
                <div data-screen-music-library={''}>
                  <dt data-screen-music-library={''}>{t('musicLibraryPath')}</dt>
                  <dd data-screen-music-library={''}>{displayPath(renderedSelected.path)}</dd>
                </div>
                <div data-screen-music-library={''}>
                  <dt data-screen-music-library={''}>{t('musicLibraryStatus')}</dt>
                  <dd data-screen-music-library={''}>
                    {t(`musicAudioAvailability_${renderedSelected.availability}`)}
                    {' · '}
                    {t(`musicAudioStatus_${renderedSelected.evidence.status}`)}
                  </dd>
                </div>
                <div data-screen-music-library={''}>
                  <dt data-screen-music-library={''}>{t('musicLibraryChecked')}</dt>
                  <dd data-screen-music-library={''}>{date(renderedSelected.checked_at)}</dd>
                </div>
                <div data-screen-music-library={''}>
                  <dt data-screen-music-library={''}>{t('musicLibrarySize')}</dt>
                  <dd data-screen-music-library={''}>
                    {t('musicLibraryBytes', { count: number(renderedSelected.size, 0) })}
                  </dd>
                </div>
                <div data-screen-music-library={''}>
                  <dt data-screen-music-library={''}>{t('musicLibraryParser')}</dt>
                  <dd data-screen-music-library={''}>{renderedSelected.evidence.parser_version}</dd>
                </div>
              </dl>
              <section aria-label={t('musicLibraryWarnings')} data-screen-music-library={''}>
                <h3 data-screen-music-library={''}>{t('musicLibraryWarnings')}</h3>
                {renderedSelected.evidence.warnings.length ? (
                  <ul className={'evidence-warnings'} data-screen-music-library={''}>
                    {renderedSelected.evidence.warnings.map((item, index) => (
                      <li key={index} data-screen-music-library={''}>
                        {warning(item.code)}
                        {item.field ? (
                          <small data-screen-music-library={''}>{t(`musicAudioTag_${item.field}`)}</small>
                        ) : null}
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p className={'helper'} data-screen-music-library={''}>
                    {t('musicLibraryNoWarnings')}
                  </p>
                )}
              </section>
              {renderedSelected.evidence.cue ? <MusicCueEvidence cue={renderedSelected.evidence.cue} /> : null}
              <section aria-label={t('musicLibraryIdentity')} data-screen-music-library={''}>
                <h3 data-screen-music-library={''}>{t('musicLibraryIdentity')}</h3>
                <p className={'helper'} data-screen-music-library={''}>
                  {t('musicLibraryIdentityHint')}
                </p>
                <dl className={'evidence-facts evidence-identities'} data-screen-music-library={''}>
                  <div data-screen-music-library={''}>
                    <dt data-screen-music-library={''}>{t('musicLibraryRecordingIds')}</dt>
                    <dd data-screen-music-library={''}>
                      {renderedSelected.evidence.identity.recording_ids.map((id) => (
                        <span key={id} data-screen-music-library={''}>
                          {id}
                        </span>
                      ))}
                      {!renderedSelected.evidence.identity.recording_ids.length ? (
                        <span data-screen-music-library={''}>{t('musicUnknown')}</span>
                      ) : null}
                    </dd>
                  </div>
                  <div data-screen-music-library={''}>
                    <dt data-screen-music-library={''}>{t('musicLibraryReleaseTrackIds')}</dt>
                    <dd data-screen-music-library={''}>
                      {renderedSelected.evidence.identity.release_track_ids.map((id) => (
                        <span key={id} data-screen-music-library={''}>
                          {id}
                        </span>
                      ))}
                      {!renderedSelected.evidence.identity.release_track_ids.length ? (
                        <span data-screen-music-library={''}>{t('musicUnknown')}</span>
                      ) : null}
                    </dd>
                  </div>
                  <div data-screen-music-library={''}>
                    <dt data-screen-music-library={''}>{t('musicLibraryReleaseIds')}</dt>
                    <dd data-screen-music-library={''}>
                      {renderedSelected.evidence.identity.release_ids.map((id) => (
                        <span key={id} data-screen-music-library={''}>
                          {id}
                        </span>
                      ))}
                      {!renderedSelected.evidence.identity.release_ids.length ? (
                        <span data-screen-music-library={''}>{t('musicUnknown')}</span>
                      ) : null}
                    </dd>
                  </div>
                  <div data-screen-music-library={''}>
                    <dt data-screen-music-library={''}>{t('musicLibraryReleaseGroupIds')}</dt>
                    <dd data-screen-music-library={''}>
                      {renderedSelected.evidence.identity.release_group_ids.map((id) => (
                        <span key={id} data-screen-music-library={''}>
                          {id}
                        </span>
                      ))}
                      {!renderedSelected.evidence.identity.release_group_ids.length ? (
                        <span data-screen-music-library={''}>{t('musicUnknown')}</span>
                      ) : null}
                    </dd>
                  </div>
                </dl>
              </section>
              <section aria-label={t('musicLibraryStreamEvidence')} data-screen-music-library={''}>
                <h3 data-screen-music-library={''}>{t('musicLibraryStreamEvidence')}</h3>
                {!renderedSelected.evidence.properties ? (
                  <p className={'helper'} data-screen-music-library={''}>
                    {t('musicLibraryNoStream')}
                  </p>
                ) : (
                  <dl className={'evidence-facts evidence-properties'} data-screen-music-library={''}>
                    <div data-screen-music-library={''}>
                      <dt data-screen-music-library={''}>{t('musicLibrarySource')}</dt>
                      <dd data-screen-music-library={''}>
                        {t(`musicAudioSource_${renderedSelected.evidence.properties.source}`)}
                      </dd>
                    </div>
                    <div data-screen-music-library={''}>
                      <dt data-screen-music-library={''}>{t('musicLibraryContainer')}</dt>
                      <dd data-screen-music-library={''}>
                        {renderedSelected.evidence.properties.container.toUpperCase()}
                      </dd>
                    </div>
                    <div data-screen-music-library={''}>
                      <dt data-screen-music-library={''}>{t('musicLibraryCodec')}</dt>
                      <dd data-screen-music-library={''}>{renderedSelected.evidence.properties.codec.toUpperCase()}</dd>
                    </div>
                    <div data-screen-music-library={''}>
                      <dt data-screen-music-library={''}>{t('musicLibraryQuality')}</dt>
                      <dd data-screen-music-library={''}>
                        {renderedSelected.evidence.properties.quality
                          ? t(`musicAudioQuality_${renderedSelected.evidence.properties.quality}`)
                          : t('musicUnknown')}
                      </dd>
                    </div>
                    <div data-screen-music-library={''}>
                      <dt data-screen-music-library={''}>{t('musicLibrarySampleRate')}</dt>
                      <dd data-screen-music-library={''}>
                        {sampleRate(renderedSelected.evidence.properties.sample_rate)}
                      </dd>
                    </div>
                    <div data-screen-music-library={''}>
                      <dt data-screen-music-library={''}>{t('musicLibraryBitDepth')}</dt>
                      <dd data-screen-music-library={''}>{bitDepth(renderedSelected.evidence.properties.bit_depth)}</dd>
                    </div>
                    <div data-screen-music-library={''}>
                      <dt data-screen-music-library={''}>{t('musicLibraryBitrate')}</dt>
                      <dd data-screen-music-library={''}>
                        {bitrate(renderedSelected.evidence.properties.bitrate_bps)}
                      </dd>
                    </div>
                    <div data-screen-music-library={''}>
                      <dt data-screen-music-library={''}>{t('musicLibraryDuration')}</dt>
                      <dd data-screen-music-library={''}>
                        {duration(renderedSelected.evidence.properties.duration_ms)}
                      </dd>
                    </div>
                    <div data-screen-music-library={''}>
                      <dt data-screen-music-library={''}>{t('musicLibraryChannels')}</dt>
                      <dd data-screen-music-library={''}>
                        {renderedSelected.evidence.properties.channels ?? t('musicUnknown')}
                      </dd>
                    </div>
                  </dl>
                )}
              </section>
              <section aria-label={t('musicLibraryTagEvidence')} data-screen-music-library={''}>
                <h3 data-screen-music-library={''}>{t('musicLibraryTagEvidence')}</h3>
                {renderedSelected.evidence.tags.length ? (
                  <div className={'library-table-scroll'} data-screen-music-library={''}>
                    <table
                      aria-label={t('musicLibraryTagEvidence')}
                      className={'library-tag-table'}
                      data-screen-music-library={''}
                    >
                      <thead data-screen-music-library={''}>
                        <tr data-screen-music-library={''}>
                          <th scope={'col'} data-screen-music-library={''}>
                            {t('musicLibraryTagField')}
                          </th>
                          <th scope={'col'} data-screen-music-library={''}>
                            {t('musicLibraryTagValues')}
                          </th>
                          <th scope={'col'} data-screen-music-library={''}>
                            {t('musicLibrarySource')}
                          </th>
                          <th scope={'col'} data-screen-music-library={''}>
                            {t('musicLibraryTagFormat')}
                          </th>
                        </tr>
                      </thead>
                      <tbody data-screen-music-library={''}>
                        {renderedSelected.evidence.tags.map((tag, index) => (
                          <tr key={index} data-screen-music-library={''}>
                            <th scope={'row'} data-screen-music-library={''}>
                              {t(`musicAudioTag_${tag.key}`)}
                            </th>
                            <td data-screen-music-library={''}>
                              {tag.values.map((value, valueIndex) => (
                                <span key={valueIndex} data-screen-music-library={''}>
                                  {value}
                                </span>
                              ))}
                            </td>
                            <td data-screen-music-library={''}>{t(`musicAudioSource_${tag.source}`)}</td>
                            <td data-screen-music-library={''}>{tag.tag_type}</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  </div>
                ) : (
                  <p className={'helper'} data-screen-music-library={''}>
                    {t('musicLibraryNoTags')}
                  </p>
                )}
                <dl className={'evidence-facts'} data-screen-music-library={''}>
                  <div data-screen-music-library={''}>
                    <dt data-screen-music-library={''}>{t('musicLibraryTrackPosition')}</dt>
                    <dd data-screen-music-library={''}>
                      {t('musicLibraryPosition', {
                        numbers: renderedSelected.evidence.track.numbers.join(', ') || t('musicUnknown'),
                        totals: renderedSelected.evidence.track.totals.join(', ') || t('musicUnknown'),
                      })}
                    </dd>
                  </div>
                  <div data-screen-music-library={''}>
                    <dt data-screen-music-library={''}>{t('musicLibraryDiscPosition')}</dt>
                    <dd data-screen-music-library={''}>
                      {t('musicLibraryPosition', {
                        numbers: renderedSelected.evidence.disc.numbers.join(', ') || t('musicUnknown'),
                        totals: renderedSelected.evidence.disc.totals.join(', ') || t('musicUnknown'),
                      })}
                    </dd>
                  </div>
                </dl>
              </section>
              <section aria-label={t('musicLibraryFilenameEvidence')} data-screen-music-library={''}>
                <h3 data-screen-music-library={''}>{t('musicLibraryFilenameEvidence')}</h3>
                <p className={'helper'} data-screen-music-library={''}>
                  {t('musicLibraryFilenameHint')}
                </p>
                <dl className={'evidence-facts'} data-screen-music-library={''}>
                  <div data-screen-music-library={''}>
                    <dt data-screen-music-library={''}>{t('musicLibrarySource')}</dt>
                    <dd data-screen-music-library={''}>
                      {t(`musicAudioSource_${renderedSelected.evidence.filename.source}`)}
                    </dd>
                  </div>
                  <div data-screen-music-library={''}>
                    <dt data-screen-music-library={''}>{t('musicLibraryFilename')}</dt>
                    <dd data-screen-music-library={''}>{renderedSelected.evidence.filename.name}</dd>
                  </div>
                  <div data-screen-music-library={''}>
                    <dt data-screen-music-library={''}>{t('musicLibraryDirectory')}</dt>
                    <dd data-screen-music-library={''}>{displayPath(renderedSelected.evidence.filename.directory)}</dd>
                  </div>
                </dl>
              </section>
            </>
          ) : null}
        </dialog>
        {renderedBatchRequest ? (
          <MusicBatchRecognition
            fileIds={renderedBatchRequest}
            onClose={() => {
              batchRequest.value = null
            }}
            onChanged={() => {
              load(renderedCurrentPage)
            }}
            onReview={reviewBatchFile}
          />
        ) : null}
        {renderedLyricsRequest ? (
          <MusicLyricsBatch
            files={renderedLyricsRequest}
            onClose={() => {
              lyricsRequest.value = null
            }}
          />
        ) : null}
        {renderedOrganizationRequest ? (
          <MusicOrganization
            fileIds={renderedOrganizationRequest}
            onClose={() => {
              organizationRequest.value = null
            }}
            onChanged={() => {
              load(renderedCurrentPage)
            }}
          />
        ) : null}
        {renderedRecognitionFile ? (
          <MusicRecognition
            key={renderedRecognitionFile.id}
            file={renderedRecognitionFile}
            onClose={() => {
              recognitionFile.value = null
            }}
            onChanged={() => {
              load(renderedCurrentPage)
            }}
          />
        ) : null}
        {renderedTaggingOpen ? (
          <MusicTagging
            onClose={() => {
              taggingOpen.value = false
            }}
          />
        ) : null}
        {renderedCacheOpen ? (
          <MusicRecognitionCache
            onClose={() => {
              cacheOpen.value = false
            }}
          />
        ) : null}
      </section>
    )
  }
})
export default MusicLibrary
