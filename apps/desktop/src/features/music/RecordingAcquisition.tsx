import { LoaderCircle, Music2, X } from 'lucide-react'
import { createElement } from 'react'
import { connections } from '@/features/downloads/connections'
import DownloadDirectory from '@/features/downloads/DownloadDirectory'
import DownloaderSelector from '@/features/downloads/DownloaderSelector'
import { api, errorMessage } from '@/shared/api/client'
import type {
  DownloadDestination,
  MusicAudioPolicy,
  MusicAudioPolicyReason,
  MusicDownloadSource,
  MusicRecordingAcquisition,
  MusicRecordingAcquisitionPage,
  MusicRecordingAcquisitionTarget,
  MusicRecordingResourceCandidate,
  MusicRecordingResourceSearch,
  MusicRecordingSubscription,
  MusicRecordingSubscriptionConfig,
  MusicResourceMatchReason,
} from '@/shared/api/generated'
import { forwardEvent } from '@/shared/form-controls'
import { localizedError } from '@/shared/i18n'
import { AcquireHistory } from './AcquireHistory'
import AcquireResultRows from './AcquireResultRows'
import AcquireReviewActions from './AcquireReviewActions'
import AcquireSearchFields from './AcquireSearchFields'
import MusicRecordingServerPresence from './MusicRecordingServerPresence'
import MusicResourcePolicy from './MusicResourcePolicy'
import RecordingSubscriptionEditor from './RecordingSubscriptionEditor'
import './RecordingAcquisition.css'
import {
  afterRender,
  component,
  derived,
  desktopStrings,
  elementRef,
  state as observableState,
} from '@/shared/controller'

const RecordingAcquisition = component<
  { recordingId: string | null; subscribe?: boolean } & { onClose?: (...args: []) => unknown } & {
    onSource?: (...args: [source: MusicDownloadSource]) => unknown
  } & { onSubscribed?: (...args: [subscription: MusicRecordingSubscription]) => unknown }
>((scope, props) => {
  const { t, te, locale } = desktopStrings()
  const dialog = elementRef<HTMLDialogElement | null>(null)
  const target = observableState<MusicRecordingAcquisitionTarget | null>(null)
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
  const policy = observableState(emptyPolicy())
  const appliedPolicy = observableState(emptyPolicy())
  const appliedQuery = observableState<string | null>(null)
  const attemptedSearch = observableState<{ query: string | null; policy: MusicAudioPolicy }>({
    query: null,
    policy: emptyPolicy(),
  })
  const invalidated = observableState(false)
  const result = observableState<MusicRecordingResourceSearch | null>(null)
  const searchBusy = observableState(false)
  const searchFailure = observableState<unknown>(null)
  const selected = observableState<MusicRecordingResourceCandidate | null>(null)
  const allowCandidate = observableState(false)
  const downloaderId = observableState<string | null>(null)
  const directory = observableState<string | null>(null)
  const destination = observableState<DownloadDestination | null>(null)
  const destinationKey = observableState('')
  const routeBusy = observableState(false)
  const routeFailure = observableState<unknown>(null)
  const submitting = observableState(false)
  const submitFailure = observableState<unknown>(null)
  const submitted = observableState(false)
  const history = observableState<MusicRecordingAcquisitionPage | null>(null)
  const historyBusy = observableState(false)
  const historyFailure = observableState<unknown>(null)
  const attemptedPage = observableState(1)
  const checking = observableState(false)
  const sourceBusy = observableState<string | null>(null)
  const sourceFailure = observableState<{ id: string; reason: unknown } | null>(null)
  const subscriptionDraft = observableState<Partial<MusicRecordingSubscriptionConfig> | null>(null)
  const subscriptionPending = observableState(false)
  let disposed = false
  let targetVersion = 0,
    searchVersion = 0,
    routeVersion = 0,
    historyVersion = 0,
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
      !!target.value &&
      result.value?.target.id === target.value.id &&
      !targetBusy.value &&
      !searchBusy.value &&
      !searchFailure.value &&
      !draftChanged.value &&
      !subscriptionPending.value &&
      !submitting.value,
  )
  const routeKey = derived(() =>
    JSON.stringify([
      target.value?.id,
      selected.value?.release.guid,
      downloaderId.value,
      directory.value,
      connections.value,
    ]),
  )
  const canSubmit = derived(
    () =>
      canSelect.value &&
      !!selected.value &&
      !!destination.value &&
      destinationKey.value === routeKey.value &&
      !routeBusy.value &&
      !routeFailure.value &&
      selected.value.matching.status !== 'rejected' &&
      selected.value.policy_evaluation.accepted &&
      (selected.value.matching.status === 'matched' || allowCandidate.value),
  )
  const selectable = (candidate: MusicRecordingResourceCandidate) =>
    canSelect.value &&
    !!result.value?.id &&
    result.value.candidates.includes(candidate) &&
    candidate.matching.status !== 'rejected' &&
    candidate.policy_evaluation.accepted
  const matchReason = (reason: MusicResourceMatchReason) => {
    const recordingKeys: Record<string, string> = {
      matched: 'recordingAcquisitionMatchReason',
      title_mismatch: 'recordingAcquisitionTitleMismatch',
      target_artist_missing: 'recordingAcquisitionArtistMissing',
      version_mismatch: 'recordingAcquisitionVersionMismatch',
      identity_conflict: 'recordingAcquisitionIdentityConflict',
      category_unverified: 'recordingAcquisitionCategoryUnknown',
      category_conflict: 'recordingAcquisitionCategoryConflict',
      recording_version_unverified: 'recordingAcquisitionVersionUnknown',
    }
    return recordingKeys[reason]
      ? t(recordingKeys[reason])
      : te(`musicResourceMatchReason_${reason}`)
        ? t(`musicResourceMatchReason_${reason}`)
        : t('musicResourceMatchUnknown')
  }
  const matchStatus = (status: string) =>
    t(status === 'matched' ? 'recordingAcquisitionMatched' : `musicResourceMatch_${status}`)
  const policyReason = (reason: MusicAudioPolicyReason) =>
    te(`musicResourcePolicyReason_${reason}`)
      ? t(`musicResourcePolicyReason_${reason}`)
      : t('musicResourcePolicyUnknown')
  const audioConflict = (field: string) =>
    te(`musicResourceAudioConflict_${field}`)
      ? t(`musicResourceAudioConflict_${field}`)
      : t('musicResourceAudioConflict')
  const unknown = () => t('musicAcquisitionUnknown')
  const size = (bytes: number) =>
    `${new Intl.NumberFormat(locale.value, { maximumFractionDigits: 2 }).format(bytes / 1024 ** 3)} GiB`
  const needsReview = (state: string) =>
    ['uncertain', 'unmatched', 'missing', 'connection_changed', 'outside_category', 'untracked', 'error'].includes(
      state,
    )
  function recordingFailure(reason: unknown) {
    const keys: Record<string, string> = {
      music_resource_membership: 'recordingAcquisitionMembership',
      music_resource_rejected: 'recordingAcquisitionRejected',
      music_resource_policy: 'recordingAcquisitionPolicy',
      music_resource_review: 'recordingAcquisitionConsent',
      music_resource_changed: 'recordingAcquisitionResourceChanged',
    }
    const code = reason && typeof reason === 'object' && 'code' in reason ? String(reason.code) : ''
    return keys[code] ? t(keys[code]) : errorMessage(reason)
  }

  function resetSelection() {
    selected.value = null
    allowCandidate.value = false
    submitFailure.value = null
    submitted.value = false
  }
  function adoptTarget(value: MusicRecordingAcquisitionTarget) {
    if (submitting.value || subscriptionPending.value) return
    subscriptionDraft.value = null
    targetVersion++
    targetBusy.value = false
    targetFailure.value = null
    sourceVersion++
    sourceBusy.value = null
    sourceFailure.value = null
    searchVersion++
    searchBusy.value = false
    searchFailure.value = null
    result.value = null
    query.value = ''
    policy.value = emptyPolicy()
    appliedPolicy.value = emptyPolicy()
    appliedQuery.value = null
    invalidated.value = false
    resetSelection()
    target.value = value
    dialog.value?.scrollTo({ top: 0, behavior: 'instant' })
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
  function subscriptionSaved(value: MusicRecordingSubscription) {
    subscriptionPending.value = false
    subscriptionDraft.value = null
    props.onSubscribed?.(value)
  }
  async function loadTarget() {
    if (!props.recordingId || submitting.value) return
    const current = ++targetVersion
    targetBusy.value = true
    targetFailure.value = null
    try {
      const response = await api({
        type: 'music_recording_acquisition_target',
        args: { recording_id: props.recordingId },
      })
      if (!disposed && current === targetVersion) {
        adoptTarget(response)
        if (props.subscribe) createSubscription()
      }
    } catch (reason) {
      if (!disposed && current === targetVersion) targetFailure.value = reason
    } finally {
      if (!disposed && current === targetVersion) targetBusy.value = false
    }
  }
  async function searchResources(searchQuery = query.value.trim() || null, searchPolicy = policy.value) {
    if (!target.value || submitting.value || targetBusy.value) return
    const targetId = target.value.id
    const current = ++searchVersion
    const frozenPolicy = copyPolicy(searchPolicy)
    attemptedSearch.value = { query: searchQuery, policy: frozenPolicy }
    searchBusy.value = true
    searchFailure.value = null
    resetSelection()
    try {
      const response = await api({
        type: 'search_recording_resources',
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
  function selectResource(candidate: MusicRecordingResourceCandidate) {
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
    destinationKey.value = ''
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
      if (!disposed && current === routeVersion && key === routeKey.value) {
        destination.value = response
        destinationKey.value = key
      }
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
      await api({ type: 'submit_recording_resource', args })
      if (!disposed) {
        submitted.value = true
        selected.value = null
      }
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
      const response = await api({ type: 'music_recording_acquisitions', args: { page } })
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
    historyVersion++
    historyBusy.value = false
    clearHistoryPoll()
    try {
      await api({ type: 'reconcile_downloads' })
      if (!disposed) await loadHistory(history.value?.page ?? 1)
    } catch (reason) {
      if (!disposed) historyFailure.value = reason
    } finally {
      if (!disposed) checking.value = false
    }
  }
  async function openSource(taskId: string) {
    if (sourceBusy.value || submitting.value) return
    const current = ++sourceVersion
    sourceBusy.value = taskId
    sourceFailure.value = null
    try {
      const response = await api({ type: 'music_download_source', args: { task_id: taskId } })
      if (!disposed && current === sourceVersion) {
        props.onSource?.(response)
        close()
      }
    } catch (reason) {
      if (!disposed && current === sourceVersion) sourceFailure.value = { id: taskId, reason }
    } finally {
      if (!disposed && current === sourceVersion) sourceBusy.value = null
    }
  }
  function close() {
    if (submitting.value || subscriptionPending.value) return
    dialog.value?.close()
    props.onClose?.()
  }
  scope.watch(routeKey, () => void loadDestination(), { flush: 'sync' })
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
    sourceVersion++
    clearHistoryPoll()
    dialog.value?.close()
  })
  const renderContent = () => {
    const language = locale.value
    const source = sourceFailure.value
    return createElement(AcquireHistory<MusicRecordingAcquisition>, {
      recording: true,
      history: history.value,
      loading: historyBusy.value,
      checking: checking.value,
      submitting: submitting.value,
      targetBusy: targetBusy.value,
      sourceBusy: !!sourceBusy.value,
      error: historyFailure.value ? recordingFailure(historyFailure.value) : '',
      sourceError: source ? { id: source.id, message: recordingFailure(source.reason) } : null,
      locale: language,
      load: loadHistory,
      retry: () => void loadHistory(attemptedPage.value),
      check: checkDownloads,
      adopt: (entry) => adoptTarget(entry.target),
      openSource,
      needsReview,
      matchReason,
      policyReason,
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    const renderedSubmitting = submitting.value
    const renderedSubscriptionPending = subscriptionPending.value
    const renderedTargetBusy = targetBusy.value
    const renderedTargetFailure = targetFailure.value
    const renderedTarget = target.value
    const renderedSubscriptionDraft = subscriptionDraft.value
    const renderedSearchBusy = searchBusy.value
    const renderedQuery = query.value
    const renderedPolicy = policy.value
    const renderedSearchFailure = searchFailure.value
    const renderedAttemptedSearch = attemptedSearch.value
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
    return (
      <dialog
        ref={dialog.attach}
        aria-label={t('recordingAcquisition')}
        onCancel={($event) => {
          $event.preventDefault()
          forwardEvent(close, $event)
        }}
        className={'modal recording-acquisition-dialog'}
        data-screen-recording-acquisition={''}
      >
        <button
          type={'button'}
          disabled={renderedSubmitting || renderedSubscriptionPending}
          aria-label={t('close')}
          onClick={($event) => {
            forwardEvent(close, $event)
          }}
          className={'icon-button modal-close'}
          data-screen-recording-acquisition={''}
        >
          <X size={20} />
        </button>
        <h2 data-screen-recording-acquisition={''}>{t('recordingAcquisition')}</h2>
        <p className={'helper'} data-screen-recording-acquisition={''}>
          {t('recordingAcquisitionHint')}
        </p>
        {renderedTargetBusy ? (
          <p role={'status'} className={'loading-line'} data-screen-recording-acquisition={''}>
            <LoaderCircle size={15} className={'spin'} />
            {t('loading')}
          </p>
        ) : null}
        {renderedTargetFailure ? (
          <div role={'alert'} className={'error-banner'} data-screen-recording-acquisition={''}>
            <p data-screen-recording-acquisition={''}>{recordingFailure(renderedTargetFailure)}</p>
            <button
              type={'button'}
              onClick={($event) => {
                forwardEvent(loadTarget, $event)
              }}
              className={'text-button'}
              data-screen-recording-acquisition={''}
            >
              {t('browseRetry')}
            </button>
          </div>
        ) : null}
        {renderedTarget ? (
          <>
            <section
              aria-label={t('recordingAcquisitionTarget')}
              data-target-id={renderedTarget.id}
              className={'recording-acquisition-target music-acquire-section'}
              data-screen-recording-acquisition={''}
            >
              <Music2 size={28} />
              <div data-screen-recording-acquisition={''}>
                <h3 data-screen-recording-acquisition={''}>{renderedTarget.recording.title}</h3>
                <p data-screen-recording-acquisition={''}>{renderedTarget.recording.artist_name || unknown()}</p>
                {renderedTarget.recording.disambiguation ? (
                  <p className={'helper'} data-screen-recording-acquisition={''}>
                    {renderedTarget.recording.disambiguation}
                  </p>
                ) : null}
                <small className={'recording-identity'} data-screen-recording-acquisition={''}>
                  {renderedTarget.recording.id}
                </small>
              </div>
            </section>
            <MusicRecordingServerPresence key={renderedTarget.id} targetId={renderedTarget.id} />
            <button
              type={'button'}
              disabled={
                renderedTargetBusy || renderedSubmitting || renderedSubscriptionPending || !!renderedSubscriptionDraft
              }
              onClick={($event) => {
                forwardEvent(createSubscription, $event)
              }}
              className={'button secondary'}
              data-screen-recording-acquisition={''}
            >
              {t('recordingSubscriptionCreate')}
            </button>
            {renderedSubscriptionDraft ? (
              <RecordingSubscriptionEditor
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
            <form
              onSubmit={($event) => {
                $event.preventDefault()
                searchResources()
              }}
              className={'music-acquire-search'}
              data-screen-recording-acquisition={''}
            >
              <AcquireSearchFields
                recording={true}
                busy={renderedSearchBusy}
                disabled={renderedTargetBusy || renderedSubmitting}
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
            {renderedSearchBusy ? (
              <p role={'status'} className={'loading-line'} data-screen-recording-acquisition={''}>
                <LoaderCircle size={15} className={'spin'} />
                {t('loading')}
              </p>
            ) : null}
            {renderedSearchFailure ? (
              <div role={'alert'} className={'error-banner'} data-screen-recording-acquisition={''}>
                <p data-screen-recording-acquisition={''}>{recordingFailure(renderedSearchFailure)}</p>
                <button
                  type={'button'}
                  onClick={() => {
                    searchResources(renderedAttemptedSearch.query, renderedAttemptedSearch.policy)
                  }}
                  className={'text-button'}
                  data-screen-recording-acquisition={''}
                >
                  {t('browseRetry')}
                </button>
              </div>
            ) : null}
            {renderedDraftChanged ? (
              <p className={'info-note'} data-screen-recording-acquisition={''}>
                {t('musicAcquisitionDraftChanged')}
              </p>
            ) : null}
            {renderedResult ? (
              <section
                aria-label={t('musicAcquisitionResource')}
                className={'recording-resource-results'}
                data-screen-recording-acquisition={''}
              >
                <h3 data-screen-recording-acquisition={''}>
                  {t('musicAcquisitionResults', { query: renderedResult.query })}
                </h3>
                {renderedResult.failures.length ? (
                  <p className={'info-note'} data-screen-recording-acquisition={''}>
                    {t('musicAcquisitionFailures')}
                  </p>
                ) : null}
                {renderedResult.failures.length ? (
                  <ul className={'recording-diagnostics'} data-screen-recording-acquisition={''}>
                    {renderedResult.failures.map((issue, index) => (
                      <li key={index} data-screen-recording-acquisition={''}>
                        {issue.name}
                        {': '}
                        {localizedError(issue.code, t('actionFailed'))}
                      </li>
                    ))}
                  </ul>
                ) : null}
                {renderedResult.truncated.length ? (
                  <p className={'info-note'} data-screen-recording-acquisition={''}>
                    {t('musicAcquisitionTruncated', { sources: renderedResult.truncated.join(' · ') })}
                  </p>
                ) : null}
                <AcquireResultRows
                  candidates={renderedResult.candidates}
                  selectable={selectable}
                  size={size}
                  matchStatus={matchStatus}
                  matchReason={matchReason}
                  policyReason={policyReason}
                  audioConflict={audioConflict}
                  onSelect={selectResource}
                />
                {!renderedResult.candidates.length && !renderedSearchBusy ? (
                  <p className={'helper'} data-screen-recording-acquisition={''}>
                    {t('musicAcquisitionNoResults')}
                  </p>
                ) : null}
              </section>
            ) : !renderedSearchBusy ? (
              <p className={'helper'} data-screen-recording-acquisition={''}>
                {t('recordingAcquisitionSearchFirst')}
              </p>
            ) : null}
            {renderedSelected ? (
              <section
                aria-label={t('recordingAcquisitionReview')}
                className={'recording-download-review music-acquire-section'}
                data-screen-recording-acquisition={''}
              >
                <h3 data-screen-recording-acquisition={''}>{t('recordingAcquisitionReview')}</h3>
                <strong data-screen-recording-acquisition={''}>{renderedSelected.release.title}</strong>
                <p className={'info-note'} data-screen-recording-acquisition={''}>
                  {t('recordingAcquisitionIdentityHint')}
                </p>
                <ul className={'recording-diagnostics'} data-screen-recording-acquisition={''}>
                  {renderedSelected.matching.reasons.map((reason) => (
                    <li key={reason} data-screen-recording-acquisition={''}>
                      {matchReason(reason)}
                    </li>
                  ))}
                </ul>
                <fieldset disabled={renderedSubmitting} data-screen-recording-acquisition={''}>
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
                    <p role={'status'} className={'loading-line'} data-screen-recording-acquisition={''}>
                      {t('loading')}
                    </p>
                  ) : null}
                  {renderedRouteFailure ? (
                    <div role={'alert'} className={'error-banner'} data-screen-recording-acquisition={''}>
                      <p data-screen-recording-acquisition={''}>{recordingFailure(renderedRouteFailure)}</p>
                      <button
                        type={'button'}
                        onClick={($event) => {
                          forwardEvent(loadDestination, $event)
                        }}
                        className={'text-button'}
                        data-screen-recording-acquisition={''}
                      >
                        {t('musicAcquisitionRouteRetry')}
                      </button>
                    </div>
                  ) : null}
                  {renderedDestination ? (
                    <dl className={'recording-route'} data-screen-recording-acquisition={''}>
                      <div data-screen-recording-acquisition={''}>
                        <dt data-screen-recording-acquisition={''}>{t('musicAcquisitionRoute')}</dt>
                        <dd data-screen-recording-acquisition={''}>
                          {renderedDestination.name || t('downloaderLegacy')}
                        </dd>
                      </div>
                      <div data-screen-recording-acquisition={''}>
                        <dt data-screen-recording-acquisition={''}>{t('musicAcquisitionDirectory')}</dt>
                        <dd data-screen-recording-acquisition={''}>
                          {renderedDestination.requested_directory ||
                            renderedDestination.default_directory ||
                            t('downloadDirectoryProviderDefault')}
                        </dd>
                      </div>
                    </dl>
                  ) : null}
                  <AcquireReviewActions
                    recording={true}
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
                  <div role={'alert'} className={'error-banner'} data-screen-recording-acquisition={''}>
                    <p data-screen-recording-acquisition={''}>{recordingFailure(renderedSubmitFailure)}</p>
                    <button
                      type={'button'}
                      onClick={($event) => {
                        forwardEvent(loadDestination, $event)
                      }}
                      className={'text-button'}
                      data-screen-recording-acquisition={''}
                    >
                      {t('musicAcquisitionRouteRetry')}
                    </button>
                  </div>
                ) : null}
              </section>
            ) : null}
            {renderedSubmitted ? (
              <p role={'status'} className={'info-note'} data-screen-recording-acquisition={''}>
                {t('recordingAcquisitionSubmitted')}
              </p>
            ) : null}
          </>
        ) : null}
        <div className={'shell-component'} data-screen-recording-acquisition={''}>
          {renderContent()}
        </div>
      </dialog>
    )
  }
})
export default RecordingAcquisition
