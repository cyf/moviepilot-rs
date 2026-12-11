import { Disc3, LoaderCircle, RefreshCw, X } from 'lucide-react'
import { createElement } from 'react'
import { connections } from '@/features/downloads/connections'
import DownloadDirectory from '@/features/downloads/DownloadDirectory'
import DownloaderSelector from '@/features/downloads/DownloaderSelector'
import { api, errorMessage } from '@/shared/api/client'
import type {
  DownloadDestination,
  MusicAcquisition,
  MusicAcquisitionPage,
  MusicAcquisitionTarget,
  MusicAlbumCoverage,
  MusicAudioPolicy,
  MusicAudioPolicyReason,
  MusicDownloadSource,
  MusicResourceCandidate,
  MusicResourceMatchReason,
  MusicResourceSearch,
  MusicSubscription,
  MusicSubscriptionConfig,
} from '@/shared/api/generated'
import { forwardEvent } from '@/shared/form-controls'
import { localizedError } from '@/shared/i18n'
import { AcquireHistory } from './AcquireHistory'
import AcquireResultRows from './AcquireResultRows'
import AcquireReviewActions from './AcquireReviewActions'
import AcquireSearchFields from './AcquireSearchFields'
import MusicResourcePolicy from './MusicResourcePolicy'
import MusicServerPresence from './MusicServerPresence'
import MusicSubscriptionEditor from './MusicSubscriptionEditor'
import './MusicAcquisition.css'
import {
  afterRender,
  component,
  derived,
  desktopStrings,
  elementRef,
  state as observableState,
} from '@/shared/controller'

const MusicAcquisitionPanel = component<
  { albumId: string | null; releaseId: string | null } & { onClose?: (...args: []) => unknown } & {
    onSource?: (...args: [source: MusicDownloadSource]) => unknown
  } & { onSubscribed?: (...args: [subscription: MusicSubscription]) => unknown }
>((scope, props) => {
  const { t, te, locale } = desktopStrings()
  const dialog = elementRef<HTMLDialogElement | null>(null)
  const target = observableState<MusicAcquisitionTarget | null>(null)
  const targetBusy = observableState(false)
  const targetFailure = observableState<unknown>(null)
  const query = observableState('')
  const emptyPolicy = (): MusicAudioPolicy => ({
    qualities: [],
    format_pattern: null,
    min_bitrate_bps: null,
    min_bit_depth: null,
    min_sample_rate_hz: null,
  })
  const copyPolicy = (value: MusicAudioPolicy): MusicAudioPolicy => ({ ...value, qualities: [...value.qualities] })
  const policy = observableState<MusicAudioPolicy>(emptyPolicy())
  const appliedPolicy = observableState<MusicAudioPolicy>(emptyPolicy())
  const attemptedPolicy = observableState<MusicAudioPolicy>(emptyPolicy())
  const invalidated = observableState(false)
  const allowCandidate = observableState(false)
  const result = observableState<MusicResourceSearch | null>(null)
  const appliedQuery = observableState<string | null>(null)
  const searchBusy = observableState(false)
  const searchFailure = observableState<unknown>(null)
  const attemptedQuery = observableState<string | null>(null)
  const selected = observableState<MusicResourceCandidate | null>(null)
  const downloaderId = observableState<string | null>(null)
  const directory = observableState<string | null>(null)
  const destination = observableState<DownloadDestination | null>(null)
  const routeBusy = observableState(false)
  const routeFailure = observableState<unknown>(null)
  const submitting = observableState(false)
  const submitFailure = observableState<unknown>(null)
  const submitted = observableState(false)
  const history = observableState<MusicAcquisitionPage | null>(null)
  const historyBusy = observableState(false)
  const historyFailure = observableState<unknown>(null)
  const attemptedPage = observableState(1)
  const checking = observableState(false)
  const coverage = observableState<MusicAlbumCoverage | null>(null)
  const coverageBusy = observableState(false)
  const coverageFailure = observableState<unknown>(null)
  const sourceBusy = observableState<string | null>(null)
  const sourceFailure = observableState<{ id: string; reason: unknown } | null>(null)
  const subscriptionDraft = observableState<Partial<MusicSubscriptionConfig> | null>(null)
  const subscriptionPending = observableState(false)
  let disposed = false
  let targetVersion = 0,
    searchVersion = 0,
    routeVersion = 0,
    historyVersion = 0,
    coverageVersion = 0,
    sourceVersion = 0
  let historyTimer: ReturnType<typeof setTimeout> | undefined
  const policyKey = (value: MusicAudioPolicy) => JSON.stringify({ ...value, qualities: [...value.qualities].sort() })
  const draftKey = derived(() => JSON.stringify([query.value, policyKey(policy.value)]))
  const draftChanged = derived(
    () =>
      result.value != null &&
      (invalidated.value ||
        (query.value.trim() || null) !== appliedQuery.value ||
        policyKey(policy.value) !== policyKey(appliedPolicy.value)),
  )
  const canSelect = derived(
    () =>
      result.value?.target.id === target.value?.id &&
      !searchBusy.value &&
      !searchFailure.value &&
      !draftChanged.value &&
      !subscriptionPending.value &&
      !submitting.value,
  )
  const canSubmit = derived(
    () =>
      !!target.value &&
      !!selected.value &&
      !!destination.value &&
      selected.value.matching.status !== 'rejected' &&
      selected.value.policy_evaluation.accepted &&
      (selected.value.matching.status === 'matched' || allowCandidate.value) &&
      canSelect.value &&
      !routeBusy.value &&
      !routeFailure.value &&
      !submitting.value,
  )
  const routeKey = derived(() =>
    JSON.stringify({
      target: target.value?.id,
      resource: selected.value?.release.guid,
      downloader: downloaderId.value,
      directory: directory.value,
      connections: connections.value,
    }),
  )
  const reasonText = errorMessage
  const matchReason = (reason: MusicResourceMatchReason) =>
    te(`musicResourceMatchReason_${reason}`) ? t(`musicResourceMatchReason_${reason}`) : t('musicResourceMatchUnknown')
  const policyReason = (reason: MusicAudioPolicyReason) =>
    te(`musicResourcePolicyReason_${reason}`)
      ? t(`musicResourcePolicyReason_${reason}`)
      : t('musicResourcePolicyUnknown')
  const audioConflict = (field: string) =>
    te(`musicResourceAudioConflict_${field}`)
      ? t(`musicResourceAudioConflict_${field}`)
      : t('musicResourceAudioConflict')
  const selectable = (candidate: MusicResourceCandidate) =>
    canSelect.value &&
    !!result.value?.id &&
    result.value.candidates.includes(candidate) &&
    candidate.matching.status !== 'rejected' &&
    candidate.policy_evaluation.accepted
  const unknown = () => t('musicAcquisitionUnknown')
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  const size = (bytes: number) =>
    `${new Intl.NumberFormat(locale.value, { maximumFractionDigits: 2 }).format(bytes / 1024 ** 3)} GiB`
  const reviewStates = [
    'uncertain',
    'unmatched',
    'missing',
    'connection_changed',
    'outside_category',
    'untracked',
    'error',
  ]
  const warningText = (warning: string) =>
    te(`musicAcquisitionWarning_${warning}`)
      ? t(`musicAcquisitionWarning_${warning}`)
      : t('musicAcquisitionWarningUnknown')

  function resetSelection() {
    selected.value = null
    allowCandidate.value = false
    submitFailure.value = null
    submitted.value = false
  }
  function adoptTarget(value: MusicAcquisitionTarget) {
    if (subscriptionPending.value) return
    subscriptionDraft.value = null
    targetVersion++
    targetBusy.value = false
    targetFailure.value = null
    searchVersion++
    sourceVersion++
    sourceBusy.value = null
    sourceFailure.value = null
    searchBusy.value = false
    searchFailure.value = null
    query.value = ''
    policy.value = emptyPolicy()
    appliedPolicy.value = emptyPolicy()
    attemptedPolicy.value = emptyPolicy()
    invalidated.value = false
    appliedQuery.value = null
    result.value = null
    resetSelection()
    target.value = value
    coverage.value = null
    coverageFailure.value = null
    void loadCoverage()
  }
  function createSubscription() {
    if (!target.value || targetBusy.value || submitting.value || subscriptionPending.value) return
    subscriptionDraft.value = {
      enabled: false,
      query: query.value.trim(),
      audio_policy: copyPolicy(policy.value),
      downloader_id: downloaderId.value,
      download_directory: directory.value,
    }
  }
  function subscriptionSaved(value: MusicSubscription) {
    subscriptionPending.value = false
    subscriptionDraft.value = null
    props.onSubscribed?.(value)
  }
  async function loadTarget() {
    if (!props.albumId || !props.releaseId) return
    const current = ++targetVersion
    targetBusy.value = true
    targetFailure.value = null
    try {
      const response = await api({
        type: 'music_acquisition_target',
        args: { album_id: props.albumId, release_id: props.releaseId },
      })
      if (disposed || current !== targetVersion) return
      adoptTarget(response)
    } catch (reason) {
      if (!disposed && current === targetVersion) targetFailure.value = reason
    } finally {
      if (!disposed && current === targetVersion) targetBusy.value = false
    }
  }
  async function searchResources(searchQuery = query.value.trim() || null, searchPolicy = policy.value) {
    if (!target.value || submitting.value) return
    const targetId = target.value.id
    const current = ++searchVersion
    attemptedQuery.value = searchQuery
    const frozenPolicy = copyPolicy(searchPolicy)
    attemptedPolicy.value = frozenPolicy
    searchBusy.value = true
    searchFailure.value = null
    resetSelection()
    try {
      const response = await api({
        type: 'search_music_resources',
        args: { target_id: targetId, query: searchQuery, policy: frozenPolicy },
      })
      if (disposed || current !== searchVersion || target.value?.id !== targetId) return
      result.value = response
      appliedQuery.value = searchQuery
      appliedPolicy.value = copyPolicy(frozenPolicy)
      invalidated.value =
        (query.value.trim() || null) !== searchQuery || policyKey(policy.value) !== policyKey(frozenPolicy)
    } catch (reason) {
      if (!disposed && current === searchVersion && target.value?.id === targetId) searchFailure.value = reason
    } finally {
      if (!disposed && current === searchVersion) searchBusy.value = false
    }
  }
  function selectResource(candidate: MusicResourceCandidate) {
    if (!selectable(candidate)) return
    allowCandidate.value = false
    selected.value = candidate
    downloaderId.value = null
    directory.value = null
    submitFailure.value = null
    submitted.value = false
  }
  async function loadDestination() {
    const current = ++routeVersion
    const key = routeKey.value
    destination.value = null
    routeFailure.value = null
    routeBusy.value = false
    if (!selected.value) return
    routeBusy.value = true
    try {
      const response = await api({
        type: 'download_destination',
        args: {
          release_id: selected.value.release.guid,
          downloader_id: downloaderId.value,
          download_directory: directory.value,
        },
      })
      if (!disposed && current === routeVersion && key === routeKey.value) destination.value = response
    } catch (reason) {
      if (!disposed && current === routeVersion && key === routeKey.value) routeFailure.value = reason
    } finally {
      if (!disposed && current === routeVersion) routeBusy.value = false
    }
  }
  async function submit() {
    if (!canSubmit.value || !target.value || !selected.value || !destination.value || !result.value) return
    const args = {
      target_id: target.value.id,
      release_id: selected.value.release.guid,
      directory: directory.value,
      downloader_id: downloaderId.value,
      expected_destination: destination.value.fingerprint,
      expected_search: result.value.id,
      allow_candidate: allowCandidate.value,
    }
    submitting.value = true
    submitFailure.value = null
    try {
      await api({ type: 'submit_music_resource', args })
      if (disposed) return
      submitted.value = true
      selected.value = null
    } catch (reason) {
      if (!disposed) {
        submitFailure.value = reason
        destination.value = null
      }
    } finally {
      if (!disposed) {
        submitting.value = false
        void loadHistory(history.value?.page ?? 1)
      }
    }
  }
  function clearHistoryPoll() {
    if (historyTimer) clearTimeout(historyTimer)
    historyTimer = undefined
  }
  function scheduleHistoryPoll() {
    clearHistoryPoll()
    if (
      !disposed &&
      !historyFailure.value &&
      history.value?.items.some((item) =>
        ['submitting', 'awaiting', 'downloading', 'checking', 'moving'].includes(item.task.state),
      )
    )
      historyTimer = setTimeout(() => void loadHistory(history.value?.page ?? 1), 5000)
  }
  async function loadHistory(page = 1) {
    clearHistoryPoll()
    const current = ++historyVersion
    attemptedPage.value = page
    historyBusy.value = true
    historyFailure.value = null
    try {
      const response = await api({ type: 'music_acquisitions', args: { page } })
      if (!disposed && current === historyVersion) history.value = response
    } catch (reason) {
      if (!disposed && current === historyVersion) historyFailure.value = reason
    } finally {
      if (!disposed && current === historyVersion) {
        historyBusy.value = false
        scheduleHistoryPoll()
      }
    }
  }
  async function checkDownloads() {
    if (checking.value || submitting.value) return
    checking.value = true
    historyFailure.value = null
    clearHistoryPoll()
    historyVersion++
    historyBusy.value = false
    try {
      await api({ type: 'reconcile_downloads' })
      if (!disposed) await loadHistory(history.value?.page ?? 1)
    } catch (reason) {
      if (!disposed) historyFailure.value = reason
    } finally {
      if (!disposed) checking.value = false
    }
  }
  async function loadCoverage() {
    const current = ++coverageVersion
    const targetId = target.value?.id
    if (!targetId) return
    coverageBusy.value = true
    coverageFailure.value = null
    try {
      const response = await api({ type: 'music_album_coverage', args: { target_id: targetId } })
      if (!disposed && current === coverageVersion && target.value?.id === targetId) coverage.value = response
    } catch (reason) {
      if (!disposed && current === coverageVersion && target.value?.id === targetId) coverageFailure.value = reason
    } finally {
      if (!disposed && current === coverageVersion) coverageBusy.value = false
    }
  }
  async function openSource(taskId: string) {
    if (sourceBusy.value) return
    const current = ++sourceVersion
    sourceBusy.value = taskId
    sourceFailure.value = null
    try {
      const response = await api({ type: 'music_download_source', args: { task_id: taskId } })
      if (disposed || current !== sourceVersion) return
      props.onSource?.(response)
      close()
    } catch (reason) {
      if (!disposed && current === sourceVersion) sourceFailure.value = { id: taskId, reason }
    } finally {
      if (!disposed && current === sourceVersion) sourceBusy.value = null
    }
  }
  function close() {
    if (subscriptionPending.value) return
    dialog.value?.close()
    props.onClose?.()
  }
  scope.watch(routeKey, () => void loadDestination())
  scope.watch(
    draftKey,
    () => {
      searchVersion++
      searchBusy.value = false
      invalidated.value = true
      resetSelection()
    },
    { flush: 'sync' },
  )
  scope.mount(async () => {
    await afterRender()
    if (disposed) return
    dialog.value?.showModal()
    void loadTarget()
    void loadHistory()
  })
  scope.dispose(() => {
    disposed = true
    targetVersion++
    searchVersion++
    routeVersion++
    historyVersion++
    coverageVersion++
    sourceVersion++
    clearHistoryPoll()
    dialog.value?.close()
  })
  const renderContent = () => {
    const language = locale.value
    const source = sourceFailure.value
    return createElement(AcquireHistory<MusicAcquisition>, {
      history: history.value,
      loading: historyBusy.value,
      checking: checking.value,
      submitting: submitting.value,
      targetBusy: targetBusy.value,
      sourceBusy: !!sourceBusy.value,
      error: historyFailure.value ? reasonText(historyFailure.value) : '',
      sourceError: source ? { id: source.id, message: reasonText(source.reason) } : null,
      locale: language,
      load: loadHistory,
      retry: () => void loadHistory(attemptedPage.value),
      check: checkDownloads,
      adopt: (entry) => adoptTarget(entry.target),
      openSource,
      needsReview: (state) => reviewStates.includes(state),
      matchReason,
      policyReason,
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    const renderedSubscriptionPending = subscriptionPending.value
    const renderedTargetBusy = targetBusy.value
    const renderedTargetFailure = targetFailure.value
    const renderedTarget = target.value
    const renderedSearchBusy = searchBusy.value
    const renderedSubmitting = submitting.value
    const renderedQuery = query.value
    const renderedPolicy = policy.value
    const renderedSubscriptionDraft = subscriptionDraft.value
    const renderedSearchFailure = searchFailure.value
    const renderedAttemptedQuery = attemptedQuery.value
    const renderedAttemptedPolicy = attemptedPolicy.value
    const renderedDraftChanged = draftChanged.value
    const renderedResult = result.value
    const renderedSelected = selected.value
    const renderedDownloaderId = downloaderId.value
    const renderedDestination = destination.value
    const renderedDirectory = directory.value
    const renderedRouteBusy = routeBusy.value
    const renderedRouteFailure = routeFailure.value
    const renderedCanSubmit = canSubmit.value
    const renderedAllowCandidate = allowCandidate.value
    const renderedSubmitFailure = submitFailure.value
    const renderedSubmitted = submitted.value
    const renderedCoverageBusy = coverageBusy.value
    const renderedCoverageFailure = coverageFailure.value
    const renderedCoverage = coverage.value
    return (
      <dialog
        ref={dialog.attach}
        aria-label={t('musicAcquisition')}
        onCancel={($event) => {
          $event.preventDefault()
          forwardEvent(close, $event)
        }}
        className={'modal acquisition-dialog'}
        data-screen-music-acquisition={''}
      >
        <button
          type={'button'}
          disabled={renderedSubscriptionPending}
          aria-label={t('close')}
          onClick={($event) => {
            forwardEvent(close, $event)
          }}
          className={'icon-button modal-close'}
          data-screen-music-acquisition={''}
        >
          <X size={20} />
        </button>
        <h2 data-screen-music-acquisition={''}>{t('musicAcquisition')}</h2>
        <p className={'helper'} data-screen-music-acquisition={''}>
          {t('musicAcquisitionHint')}
        </p>
        {renderedTargetBusy ? (
          <p role={'status'} className={'loading-line'} data-screen-music-acquisition={''}>
            <LoaderCircle size={15} className={'spin'} />
            {t('loading')}
          </p>
        ) : null}
        {renderedTargetFailure ? (
          <div role={'alert'} className={'error-banner'} data-screen-music-acquisition={''}>
            <p data-screen-music-acquisition={''}>{reasonText(renderedTargetFailure)}</p>
            <button
              type={'button'}
              onClick={($event) => {
                forwardEvent(loadTarget, $event)
              }}
              className={'text-button'}
              data-screen-music-acquisition={''}
            >
              {t('browseRetry')}
            </button>
          </div>
        ) : null}
        {renderedTarget ? (
          <>
            <section
              aria-label={t('musicAcquisitionTarget')}
              data-target-id={renderedTarget.id}
              className={'acquisition-target music-acquire-section'}
              data-screen-music-acquisition={''}
            >
              <Disc3 size={30} />
              <div data-screen-music-acquisition={''}>
                <h3 data-screen-music-acquisition={''}>{renderedTarget.release.title}</h3>
                <p data-screen-music-acquisition={''}>
                  {renderedTarget.release.artist_name || renderedTarget.album.artist_name}
                </p>
                <p className={'helper'} data-screen-music-acquisition={''}>
                  {[renderedTarget.release.date, renderedTarget.release.country, ...renderedTarget.release.formats]
                    .filter(Boolean)
                    .join(' · ') || unknown()}
                </p>
              </div>
              <dl className={'acquisition-facts'} data-screen-music-acquisition={''}>
                <div data-screen-music-acquisition={''}>
                  <dt data-screen-music-acquisition={''}>{t('musicLibraryReleaseGroupIds')}</dt>
                  <dd data-screen-music-acquisition={''}>{renderedTarget.album.id}</dd>
                </div>
                <div data-screen-music-acquisition={''}>
                  <dt data-screen-music-acquisition={''}>{t('musicEditionId')}</dt>
                  <dd data-screen-music-acquisition={''}>{renderedTarget.release.id}</dd>
                </div>
              </dl>
              <details data-screen-music-acquisition={''}>
                <summary data-screen-music-acquisition={''}>{t('musicAcquisitionTracks')}</summary>
                {!renderedTarget.tracks_complete ? (
                  <p className={'info-note'} data-screen-music-acquisition={''}>
                    {t('musicPartialTracks')}
                  </p>
                ) : null}
                <ol className={'acquisition-tracks'} data-screen-music-acquisition={''}>
                  {renderedTarget.tracks.map((track) => (
                    <li key={track.id} data-screen-music-acquisition={''}>
                      <strong data-screen-music-acquisition={''}>
                        {t('musicDisc', { number: track.disc_number })}
                        {' · '}
                        {track.number}
                        {' · '}
                        {track.title}
                      </strong>
                      <p className={'helper'} data-screen-music-acquisition={''}>
                        {track.artist_name}
                      </p>
                      <small data-screen-music-acquisition={''}>
                        {t('musicLibraryReleaseTrackIds')}
                        {': '}
                        {track.id}
                      </small>
                      {track.recording_id ? (
                        <small data-screen-music-acquisition={''}>
                          {t('musicLibraryRecordingIds')}
                          {': '}
                          {track.recording_id}
                        </small>
                      ) : null}
                    </li>
                  ))}
                </ol>
              </details>
            </section>
            <form
              onSubmit={($event) => {
                $event.preventDefault()
                searchResources()
              }}
              className={'music-acquire-search'}
              data-screen-music-acquisition={''}
            >
              <AcquireSearchFields
                busy={renderedSearchBusy}
                disabled={renderedSubmitting}
                modelValue={renderedQuery}
                onModelValueChange={(value) => {
                  query.value = value as typeof query.value
                }}
              />
              <MusicResourcePolicy
                disabled={renderedSubmitting}
                modelValue={renderedPolicy}
                onModelValueChange={(value) => {
                  policy.value = value as typeof policy.value
                }}
              />
            </form>
            <MusicServerPresence key={renderedTarget.id} targetId={renderedTarget.id} />
            <button
              type={'button'}
              disabled={
                renderedTargetBusy || renderedSubmitting || renderedSubscriptionPending || !!renderedSubscriptionDraft
              }
              onClick={($event) => {
                forwardEvent(createSubscription, $event)
              }}
              className={'button secondary'}
              data-screen-music-acquisition={''}
            >
              {t('musicSubscriptionCreate')}
            </button>
            {renderedSubscriptionDraft ? (
              <MusicSubscriptionEditor
                key={renderedTarget.id}
                target={renderedTarget}
                initialConfig={renderedSubscriptionDraft}
                onPending={($event) => {
                  subscriptionPending.value = $event
                }}
                onSaved={subscriptionSaved}
                onCancel={() => {
                  subscriptionDraft.value = null
                }}
              />
            ) : null}
            {renderedSearchBusy ? (
              <p role={'status'} className={'loading-line'} data-screen-music-acquisition={''}>
                <LoaderCircle size={15} className={'spin'} />
                {t('loading')}
              </p>
            ) : null}
            {renderedSearchFailure ? (
              <div role={'alert'} className={'error-banner'} data-screen-music-acquisition={''}>
                <p data-screen-music-acquisition={''}>{reasonText(renderedSearchFailure)}</p>
                <button
                  type={'button'}
                  disabled={renderedSearchBusy || renderedSubmitting}
                  onClick={() => {
                    searchResources(renderedAttemptedQuery, renderedAttemptedPolicy)
                  }}
                  className={'text-button'}
                  data-screen-music-acquisition={''}
                >
                  {t('browseRetry')}
                </button>
              </div>
            ) : null}
            {renderedDraftChanged ? (
              <p className={'info-note'} data-screen-music-acquisition={''}>
                {t('musicAcquisitionDraftChanged')}
              </p>
            ) : null}
            {renderedResult ? (
              <section
                data-search-id={renderedResult.id}
                aria-label={t('musicAcquisitionResults', { query: renderedResult.query })}
                data-screen-music-acquisition={''}
              >
                <h3 data-screen-music-acquisition={''}>
                  {t('musicAcquisitionResults', { query: renderedResult.query })}
                </h3>
                {renderedResult.failures.length ? (
                  <div role={'alert'} className={'error-banner'} data-screen-music-acquisition={''}>
                    <div data-screen-music-acquisition={''}>
                      <strong data-screen-music-acquisition={''}>{t('musicAcquisitionFailures')}</strong>
                      {renderedResult.failures.map((issue, index) => (
                        <p key={index} data-screen-music-acquisition={''}>
                          {issue.name}
                          {': '}
                          {localizedError(issue.code, t('actionFailed'))}
                        </p>
                      ))}
                    </div>
                  </div>
                ) : null}
                {renderedResult.truncated.length ? (
                  <p className={'info-note'} data-screen-music-acquisition={''}>
                    {t('musicAcquisitionTruncated', { sources: renderedResult.truncated.join(' · ') })}
                  </p>
                ) : null}
                <MusicResourcePolicy modelValue={renderedResult.policy} readonly={true} />
                <AcquireResultRows
                  candidates={renderedResult.candidates}
                  selectable={selectable}
                  size={size}
                  matchStatus={(status) => t(`musicResourceMatch_${status}`)}
                  matchReason={matchReason}
                  policyReason={policyReason}
                  audioConflict={audioConflict}
                  onSelect={selectResource}
                />
                {!renderedResult.candidates.length && !renderedSearchBusy ? (
                  <p className={'helper'} data-screen-music-acquisition={''}>
                    {t('musicAcquisitionNoResults')}
                  </p>
                ) : null}
              </section>
            ) : !renderedSearchBusy ? (
              <p className={'helper'} data-screen-music-acquisition={''}>
                {t('musicAcquisitionSearchFirst')}
              </p>
            ) : null}
            {renderedSelected ? (
              <section
                aria-label={t('musicAcquisitionDownloadReview')}
                className={'acquisition-download music-acquire-section'}
                data-screen-music-acquisition={''}
              >
                <h3 data-screen-music-acquisition={''}>{t('musicAcquisitionDownloadReview')}</h3>
                <strong data-screen-music-acquisition={''}>{renderedSelected.release.title}</strong>
                <p className={'info-note'} data-screen-music-acquisition={''}>
                  {t(
                    renderedSelected.edition === 'exact'
                      ? 'musicAcquisitionEditionExact'
                      : 'musicAcquisitionEditionUnproven',
                  )}
                </p>
                {renderedSelected.matching.status === 'candidate' ? (
                  <p className={'helper'} data-screen-music-acquisition={''}>
                    {t('musicResourceCandidateHint')}
                  </p>
                ) : null}
                <ul className={'acquisition-diagnostics'} data-screen-music-acquisition={''}>
                  {renderedSelected.matching.reasons.map((reason) => (
                    <li key={reason} data-screen-music-acquisition={''}>
                      {matchReason(reason)}
                    </li>
                  ))}
                </ul>
                <fieldset disabled={renderedSubmitting} data-screen-music-acquisition={''}>
                  <DownloaderSelector
                    siteRouting={true}
                    modelValue={renderedDownloaderId}
                    onModelValueChange={(value) => {
                      downloaderId.value = value as typeof downloaderId.value
                    }}
                  />
                  <DownloadDirectory
                    inherited={renderedDestination?.default_directory}
                    modelValue={renderedDirectory}
                    onModelValueChange={(value) => {
                      directory.value = value as typeof directory.value
                    }}
                  />
                  {renderedRouteBusy ? (
                    <p role={'status'} className={'loading-line'} data-screen-music-acquisition={''}>
                      {t('loading')}
                    </p>
                  ) : null}
                  {renderedRouteFailure ? (
                    <div role={'alert'} className={'error-banner'} data-screen-music-acquisition={''}>
                      <p data-screen-music-acquisition={''}>{reasonText(renderedRouteFailure)}</p>
                      <button
                        type={'button'}
                        onClick={($event) => {
                          forwardEvent(loadDestination, $event)
                        }}
                        className={'text-button'}
                        data-screen-music-acquisition={''}
                      >
                        {t('musicAcquisitionRouteRetry')}
                      </button>
                    </div>
                  ) : null}
                  {renderedDestination ? (
                    <dl className={'acquisition-facts'} data-screen-music-acquisition={''}>
                      <div data-screen-music-acquisition={''}>
                        <dt data-screen-music-acquisition={''}>{t('musicAcquisitionRoute')}</dt>
                        <dd data-screen-music-acquisition={''}>{renderedDestination.name || t('downloaderLegacy')}</dd>
                      </div>
                      <div data-screen-music-acquisition={''}>
                        <dt data-screen-music-acquisition={''}>{t('musicAcquisitionDirectory')}</dt>
                        <dd data-screen-music-acquisition={''}>
                          {renderedDestination.requested_directory ||
                            renderedDestination.default_directory ||
                            t('downloadDirectoryProviderDefault')}
                        </dd>
                      </div>
                    </dl>
                  ) : null}
                  <AcquireReviewActions
                    needsConsent={renderedSelected.matching.status === 'candidate'}
                    busy={renderedSubmitting}
                    canSubmit={renderedCanSubmit}
                    onSubmit={submit}
                    modelValue={renderedAllowCandidate}
                    onModelValueChange={(value) => {
                      allowCandidate.value = value as typeof allowCandidate.value
                    }}
                  />
                </fieldset>
                {renderedSubmitFailure ? (
                  <div role={'alert'} className={'error-banner'} data-screen-music-acquisition={''}>
                    <p data-screen-music-acquisition={''}>{reasonText(renderedSubmitFailure)}</p>
                    <button
                      type={'button'}
                      onClick={($event) => {
                        forwardEvent(loadDestination, $event)
                      }}
                      className={'text-button'}
                      data-screen-music-acquisition={''}
                    >
                      {t('musicAcquisitionRouteRetry')}
                    </button>
                  </div>
                ) : null}
              </section>
            ) : null}
            {renderedSubmitted ? (
              <p role={'status'} className={'info-note'} data-screen-music-acquisition={''}>
                {t('musicAcquisitionSubmitted')}
              </p>
            ) : null}
            <section
              aria-label={t('musicAcquisitionCoverage')}
              className={'acquisition-coverage'}
              data-screen-music-acquisition={''}
            >
              <div className={'section-heading'} data-screen-music-acquisition={''}>
                <h3 data-screen-music-acquisition={''}>{t('musicAcquisitionCoverage')}</h3>
                <button
                  type={'button'}
                  disabled={renderedCoverageBusy}
                  onClick={($event) => {
                    forwardEvent(loadCoverage, $event)
                  }}
                  className={'button secondary small-button'}
                  data-screen-music-acquisition={''}
                >
                  <RefreshCw size={14} />
                  {t('musicAcquisitionCoverageRefresh')}
                </button>
              </div>
              <p className={'helper'} data-screen-music-acquisition={''}>
                {t('musicAcquisitionCoverageHint')}
              </p>
              {renderedCoverageBusy ? (
                <p role={'status'} className={'loading-line'} data-screen-music-acquisition={''}>
                  {t('loading')}
                </p>
              ) : null}
              {renderedCoverageFailure ? (
                <div role={'alert'} className={'error-banner'} data-screen-music-acquisition={''}>
                  <p data-screen-music-acquisition={''}>{reasonText(renderedCoverageFailure)}</p>
                  <button
                    type={'button'}
                    onClick={($event) => {
                      forwardEvent(loadCoverage, $event)
                    }}
                    className={'text-button'}
                    data-screen-music-acquisition={''}
                  >
                    {t('browseRetry')}
                  </button>
                </div>
              ) : null}
              {renderedCoverage ? (
                <>
                  <p className={'info-note'} data-screen-music-acquisition={''}>
                    {t(
                      renderedCoverage.complete
                        ? 'musicAcquisitionCoverageComplete'
                        : 'musicAcquisitionCoverageIncomplete',
                    )}
                  </p>
                  <p data-screen-music-acquisition={''}>
                    {t('musicAcquisitionCoverageCounts', {
                      present: renderedCoverage.present_tracks,
                      missing: renderedCoverage.missing_tracks,
                    })}
                  </p>
                  {!renderedCoverage.catalog_complete ? (
                    <p className={'helper'} data-screen-music-acquisition={''}>
                      {t('musicAcquisitionCoverageUnknown')}
                    </p>
                  ) : null}
                  {renderedCoverage.warnings.length ? (
                    <ul className={'acquisition-warnings'} data-screen-music-acquisition={''}>
                      {renderedCoverage.warnings.map((warning, index) => (
                        <li key={index} data-screen-music-acquisition={''}>
                          {warningText(warning)}
                        </li>
                      ))}
                    </ul>
                  ) : null}
                  <p className={'helper'} data-screen-music-acquisition={''}>
                    {t('musicAcquisitionCoverageChecked', { date: date(renderedCoverage.checked_at) })}
                  </p>
                  <ul className={'acquisition-tracks'} data-screen-music-acquisition={''}>
                    {renderedCoverage.tracks.map((track) => (
                      <li key={track.track_id} data-track-id={track.track_id} data-screen-music-acquisition={''}>
                        <strong data-screen-music-acquisition={''}>
                          {t('musicDisc', { number: track.disc_number })}
                          {' · '}
                          {track.position}
                          {' · '}
                          {track.title}
                        </strong>
                        <p data-screen-music-acquisition={''}>
                          {t(track.present ? 'musicAcquisitionCoveragePresent' : 'musicAcquisitionCoverageMissing')}
                        </p>
                        {track.destinations.map((destination) => (
                          <small key={destination.destination_id} data-screen-music-acquisition={''}>
                            {destination.path}
                          </small>
                        ))}
                      </li>
                    ))}
                  </ul>
                </>
              ) : null}
            </section>
          </>
        ) : null}
        <div className={'shell-component'} data-screen-music-acquisition={''}>
          {renderContent()}
        </div>
      </dialog>
    )
  }
})
export default MusicAcquisitionPanel
