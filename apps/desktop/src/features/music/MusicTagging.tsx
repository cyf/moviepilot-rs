import { LoaderCircle, RefreshCw, Square, X } from 'lucide-react'
import { api, errorMessage } from '@/shared/api/client'
import type {
  MusicTaggingCoverSource,
  MusicTaggingDestination,
  MusicTaggingDestinationPage,
  MusicTaggingPage,
  MusicTaggingPlan,
  MusicTagPolicy,
} from '@/shared/api/generated'
import { forwardEvent } from '@/shared/form-controls'
import { messageText } from '@/shared/i18n'
import MusicIdentity from './MusicIdentity'
import PlanApproval from './PlanApprovalPanel'
import TaggingPolicy from './TaggingPolicyPanel'
import './MusicTagging.css'
import {
  afterRender,
  component,
  derived,
  desktopStrings,
  elementRef,
  state as observableState,
} from '@/shared/controller'

const MusicTagging = component<{ onClose?: (...args: []) => unknown } & { onChanged?: (...args: []) => unknown }>(
  (scope, props) => {
    const { t, te, locale } = desktopStrings()
    const dialog = elementRef<HTMLDialogElement | null>(null)
    const destinations = observableState<MusicTaggingDestinationPage | null>(null)
    const destinationBusy = observableState(false)
    const destinationFailure = observableState<unknown>(null)
    const attemptedDestinationPage = observableState(1)
    const selected = observableState<Record<string, MusicTaggingDestination>>({})
    const textPolicy = observableState<MusicTagPolicy>('missing_only')
    const coverPolicy = observableState<MusicTagPolicy>('missing_only')
    const coverSource = observableState<MusicTaggingCoverSource>('local')
    const coverPath = observableState('')
    const creating = observableState(true)
    const history = observableState<MusicTaggingPage | null>(null)
    const historyBusy = observableState(false)
    const historyFailure = observableState<unknown>(null)
    const attemptedHistoryPage = observableState(1)
    const plan = observableState<MusicTaggingPlan | null>(null)
    const planBusy = observableState(false)
    const planFailure = observableState<unknown>(null)
    const attemptedPlan = observableState<string | null>(null)
    const previewBusy = observableState(false)
    const previewFailure = observableState<unknown>(null)
    const previewKey = observableState<string | null>(null)
    const invalidated = observableState(false)
    const approved = observableState(false)
    const discardApproved = observableState(false)
    const discarded = observableState(false)
    const acting = observableState(false)
    const cancelRequested = observableState(false)
    type Action =
      | { kind: 'execute'; id: string; revision: string }
      | { kind: 'cancel'; id: string }
      | { kind: 'discard'; id: string; revision: string }
    const actionFailure = observableState<{ reason: unknown; action: Action } | null>(null)
    const selectionIds = derived(() => Object.keys(selected.value))
    const draftKey = derived(() =>
      JSON.stringify({
        destinations: selectionIds.value.map((id) => ({
          id,
          generation: selected.value[id].generation,
          binding_revision: selected.value[id].binding_revision,
          path: selected.value[id].path,
        })),
        text_policy: textPolicy.value,
        cover_policy: coverPolicy.value,
        cover_source: coverSource.value,
        cover_path: coverPath.value.trim() || null,
      }),
    )
    const absolutePath = (value: string) => /^(?:[a-z]:[\\/]|\\\\[^\\]+\\[^\\]+(?:\\|$)|\/)/i.test(value)
    const selectedReleases = derived(() => new Set(Object.values(selected.value).map((item) => item.release_id)))
    const selectedCoverUrl = derived(() => {
      const items = Object.values(selected.value)
      return items.length > 0 && selectedReleases.value.size === 1 ? items[0].cover_url : null
    })
    const coverValid = derived(() => {
      if (coverPolicy.value === 'skip') return true
      if (coverSource.value === 'release') return !!selectedCoverUrl.value
      return !coverPath.value.trim() || absolutePath(coverPath.value.trim())
    })
    const running = derived(() => plan.value?.state === 'running')
    const resumable = derived(() => ['review_required', 'failed', 'cancelled'].includes(plan.value?.state ?? ''))
    const draftChanged = derived(
      () => creating.value && previewKey.value != null && previewKey.value !== draftKey.value,
    )
    const canPreview = derived(
      () =>
        selectionIds.value.length > 0 &&
        selectionIds.value.length <= 20 &&
        coverValid.value &&
        !previewBusy.value &&
        !acting.value &&
        !running.value,
    )
    const canExecute = derived(
      () =>
        plan.value?.can_execute &&
        !running.value &&
        !invalidated.value &&
        !draftChanged.value &&
        !planBusy.value &&
        !planFailure.value &&
        !previewBusy.value &&
        !previewFailure.value &&
        !acting.value &&
        approved.value,
    )
    const canDiscard = derived(
      () =>
        plan.value != null &&
        !['running', 'completed', 'discarded'].includes(plan.value.state) &&
        !acting.value &&
        !planBusy.value &&
        discardApproved.value,
    )
    const finished = derived(
      () => plan.value?.entries.filter((entry) => ['completed', 'noop'].includes(entry.state)).length ?? 0,
    )
    let destinationVersion = 0,
      historyVersion = 0,
      planVersion = 0,
      previewVersion = 0,
      observationVersion = 0
    const observedPlans = new Map<string, { version: number; value: MusicTaggingPlan }>()
    let disposed = false
    let pollTimer: ReturnType<typeof setTimeout> | undefined
    const date = (value: string) => new Date(value).toLocaleString(locale.value)
    const values = (items: string[]) => (items.length ? items.join(' · ') : t('musicTaggingNoValue'))
    const fieldName = (name: string) => (te(`musicTaggingField_${name}`) ? t(`musicTaggingField_${name}`) : name)
    const errorKeys: Record<string, string> = {
      music_tagging_selection: 'musicTaggingSelectionError',
      music_tagging_changed: 'musicTaggingStale',
      music_tagging_stale: 'musicTaggingStale',
      music_tagging_state: 'musicTaggingStateError',
      music_tagging_confirmation: 'musicTaggingConfirm',
      music_tagging_not_found: 'musicTaggingMissing',
      music_tagging_journal: 'musicTaggingJournalError',
      music_tagging_unsupported: 'musicTaggingUnavailable',
      music_tagging_limit: 'musicTaggingLimit',
      music_tagging_metadata: 'musicTaggingMetadataError',
      music_tagging_cover: 'musicTaggingCoverError',
      music_tagging_artwork: 'musicTaggingCoverError',
      music_tagging_cover_release: 'musicTaggingCoverReleaseError',
      music_tagging_cover_missing: 'musicTaggingCoverMissing',
      music_tagging_cover_unavailable: 'musicTaggingCoverUnavailable',
      music_tagging_format: 'musicTaggingFormatError',
      music_tagging_legacy: 'musicTaggingLegacyError',
      music_tagging_recovery: 'musicTaggingRecoveryError',
      music_tagging_preservation: 'musicTaggingPreservationError',
      music_tagging_publish: 'musicTaggingPublishError',
      cancelled: 'musicTaggingCancelling',
    }
    const warningText = (warning: string) =>
      te(`musicTaggingWarning_${warning}`)
        ? t(`musicTaggingWarning_${warning}`)
        : t('musicTaggingWarningUnknown', { warning })
    function reasonText(reason: unknown) {
      const code = reason && typeof reason === 'object' && 'code' in reason ? String(reason.code) : ''
      return errorKeys[code] ? t(errorKeys[code]) : errorMessage(reason)
    }
    function clearPoll() {
      if (pollTimer !== undefined) clearTimeout(pollTimer)
      pollTimer = undefined
    }
    function schedulePoll() {
      clearPoll()
      if (!disposed && running.value && !planFailure.value && !acting.value && plan.value)
        pollTimer = setTimeout(() => {
          if (plan.value) void loadPlan(plan.value.id, true)
        }, 1500)
    }
    function observePlan(value: MusicTaggingPlan) {
      observedPlans.set(value.id, { version: ++observationVersion, value })
      if (history.value)
        history.value = {
          ...history.value,
          items: history.value.items.map((item) => (item.id === value.id ? value : item)),
        }
    }
    function setPlan(value: MusicTaggingPlan) {
      if (plan.value?.id !== value.id || plan.value.revision !== value.revision || plan.value.state !== value.state) {
        approved.value = false
        discardApproved.value = false
      }
      plan.value = value
      observePlan(value)
      invalidated.value = false
      if (!running.value) cancelRequested.value = false
    }
    async function loadDestinations(page = 1) {
      const current = ++destinationVersion
      attemptedDestinationPage.value = page
      destinationBusy.value = true
      destinationFailure.value = null
      try {
        const response = await api({ type: 'music_tagging_destinations', args: { page } })
        if (disposed || current !== destinationVersion) return
        destinations.value = response
        const refreshed = { ...selected.value }
        for (const item of response.items) if (refreshed[item.id]) refreshed[item.id] = item
        selected.value = refreshed
      } catch (reason) {
        if (!disposed && current === destinationVersion) destinationFailure.value = reason
      } finally {
        if (!disposed && current === destinationVersion) destinationBusy.value = false
      }
    }
    async function loadHistory(page = 1) {
      const current = ++historyVersion
      const observedAtStart = observationVersion
      attemptedHistoryPage.value = page
      historyBusy.value = true
      historyFailure.value = null
      try {
        const response = await api({ type: 'music_tagging_plans', args: { page } })
        if (disposed || current !== historyVersion) return
        history.value = {
          ...response,
          items: response.items.map((item) => {
            const observed = observedPlans.get(item.id)
            return observed && observed.version > observedAtStart ? observed.value : item
          }),
        }
      } catch (reason) {
        if (!disposed && current === historyVersion) historyFailure.value = reason
      } finally {
        if (!disposed && current === historyVersion) historyBusy.value = false
      }
    }
    async function loadPlan(id: string, polling = false) {
      if (acting.value || disposed) return
      clearPoll()
      const current = ++planVersion
      attemptedPlan.value = id
      planBusy.value = true
      planFailure.value = null
      if (!polling) {
        approved.value = false
        discardApproved.value = false
      }
      try {
        const response = await api({ type: 'music_tagging_plan', args: { plan_id: id } })
        if (disposed || current !== planVersion) return
        setPlan(response)
      } catch (reason) {
        if (!disposed && current === planVersion) planFailure.value = reason
      } finally {
        if (!disposed && current === planVersion) {
          planBusy.value = false
          schedulePoll()
        }
      }
    }
    function toggleDestination(item: MusicTaggingDestination, event: { target: EventTarget | null }) {
      if ((event.target as HTMLInputElement).checked && selectionIds.value.length < 20)
        selected.value = { ...selected.value, [item.id]: item }
      else {
        const next = { ...selected.value }
        delete next[item.id]
        selected.value = next
      }
    }
    function openPlan(id: string) {
      if (acting.value) return
      previewVersion++
      previewBusy.value = false
      previewFailure.value = null
      previewKey.value = null
      creating.value = false
      discarded.value = false
      actionFailure.value = null
      void loadPlan(id)
    }
    function newPreview() {
      clearPoll()
      planVersion++
      planBusy.value = false
      planFailure.value = null
      plan.value = null
      previewKey.value = null
      approved.value = false
      discardApproved.value = false
      creating.value = true
      discarded.value = false
      actionFailure.value = null
    }
    async function preview() {
      if (!canPreview.value) return
      clearPoll()
      planVersion++
      planBusy.value = false
      planFailure.value = null
      approved.value = false
      discardApproved.value = false
      actionFailure.value = null
      previewFailure.value = null
      invalidated.value = true
      const key = draftKey.value
      const current = ++previewVersion
      previewBusy.value = true
      try {
        const response = await api({
          type: 'preview_music_tagging',
          args: {
            destination_ids: [...selectionIds.value],
            text_policy: textPolicy.value,
            cover_policy: coverPolicy.value,
            cover_source: coverSource.value,
            cover_path: coverPath.value.trim() || null,
          },
        })
        if (disposed || current !== previewVersion || key !== draftKey.value) return
        setPlan(response)
        previewKey.value = key
        void loadHistory(history.value?.page ?? 1)
      } catch (reason) {
        if (!disposed && current === previewVersion && key === draftKey.value) previewFailure.value = reason
      } finally {
        if (!disposed && current === previewVersion) previewBusy.value = false
      }
    }
    async function act(action: Action) {
      if (acting.value || !plan.value) return
      const planId = plan.value.id
      if (
        action.kind === 'execute' &&
        (!canExecute.value || action.id !== planId || action.revision !== plan.value.revision)
      )
        return
      if (
        action.kind === 'discard' &&
        (!canDiscard.value || action.id !== planId || action.revision !== plan.value.revision)
      )
        return
      if (action.kind === 'cancel' && (!running.value || action.id !== plan.value.job?.id)) return
      clearPoll()
      planVersion++
      planBusy.value = false
      acting.value = true
      actionFailure.value = null
      try {
        if (action.kind === 'execute') {
          const job = await api({
            type: 'execute_music_tagging',
            args: { plan_id: action.id, revision: action.revision, confirmed: true },
          })
          if (disposed || plan.value?.id !== planId) return
          setPlan({ ...plan.value, state: 'running', can_execute: false, job })
        } else if (action.kind === 'cancel') {
          await api({ type: 'cancel_job', args: { id: action.id } })
          if (disposed || plan.value?.id !== planId) return
          cancelRequested.value = true
        } else {
          await api({
            type: 'discard_music_tagging',
            args: { plan_id: action.id, revision: action.revision, confirmed: true },
          })
          if (disposed || plan.value?.id !== planId) return
          observePlan({ ...plan.value, state: 'discarded', can_execute: false })
          plan.value = null
          discarded.value = true
          approved.value = false
          discardApproved.value = false
        }
        if (!disposed) {
          props.onChanged?.()
          void loadHistory(history.value?.page ?? 1)
        }
      } catch (reason) {
        if (!disposed) {
          actionFailure.value = { reason, action }
          const code = reason && typeof reason === 'object' && 'code' in reason ? String(reason.code) : ''
          if (['music_tagging_changed', 'music_tagging_stale', 'music_tagging_journal'].includes(code)) {
            invalidated.value = true
            approved.value = false
          }
        }
      } finally {
        if (!disposed) {
          acting.value = false
          schedulePoll()
        }
      }
    }
    function close() {
      dialog.value?.close()
      props.onClose?.()
    }
    scope.watch(draftKey, () => {
      approved.value = false
      discardApproved.value = false
      if (creating.value) {
        previewVersion++
        previewBusy.value = false
        previewFailure.value = null
      }
    })
    scope.mount(async () => {
      await afterRender()
      if (!disposed) {
        dialog.value?.showModal()
        void loadDestinations()
        void loadHistory()
      }
    })
    scope.dispose(() => {
      disposed = true
      destinationVersion++
      historyVersion++
      planVersion++
      previewVersion++
      clearPoll()
      dialog.value?.close()
    })
    return () => {
      const renderedCreating = creating.value
      const renderedRunning = running.value
      const renderedActing = acting.value
      const renderedDestinationBusy = destinationBusy.value
      const renderedDestinations = destinations.value
      const renderedSelectionIds = selectionIds.value
      const renderedDestinationFailure = destinationFailure.value
      const renderedAttemptedDestinationPage = attemptedDestinationPage.value
      const renderedSelected = selected.value
      const renderedSelectedCoverUrl = selectedCoverUrl.value
      const renderedCoverValid = coverValid.value
      const renderedCanPreview = canPreview.value
      const renderedTextPolicy = textPolicy.value
      const renderedCoverPolicy = coverPolicy.value
      const renderedCoverSource = coverSource.value
      const renderedCoverPath = coverPath.value
      const renderedPreviewBusy = previewBusy.value
      const renderedPlanBusy = planBusy.value
      const renderedPreviewFailure = previewFailure.value
      const renderedPlanFailure = planFailure.value
      const renderedAttemptedPlan = attemptedPlan.value
      const renderedActionFailure = actionFailure.value
      const renderedCanExecute = canExecute.value
      const renderedCanDiscard = canDiscard.value
      const renderedDiscarded = discarded.value
      const renderedPlan = plan.value
      const renderedDraftChanged = draftChanged.value
      const renderedFinished = finished.value
      const renderedCancelRequested = cancelRequested.value
      const renderedResumable = resumable.value
      const renderedInvalidated = invalidated.value
      const renderedApproved = approved.value
      const renderedDiscardApproved = discardApproved.value
      const renderedHistoryBusy = historyBusy.value
      const renderedHistory = history.value
      const renderedHistoryFailure = historyFailure.value
      const renderedAttemptedHistoryPage = attemptedHistoryPage.value
      return (
        <dialog
          ref={dialog.attach}
          aria-label={t('musicTagging')}
          onCancel={($event) => {
            $event.preventDefault()
            forwardEvent(close, $event)
          }}
          onClose={() => {
            props.onClose?.()
          }}
          className={'modal music-tagging-dialog'}
          data-screen-music-tagging={''}
        >
          <button
            type={'button'}
            aria-label={t('close')}
            onClick={($event) => {
              forwardEvent(close, $event)
            }}
            className={'icon-button modal-close'}
            data-screen-music-tagging={''}
          >
            <X size={20} />
          </button>
          <h2 data-screen-music-tagging={''}>{t('musicTagging')}</h2>
          <p className={'helper'} data-screen-music-tagging={''}>
            {t('musicTaggingHint')}
          </p>
          {!renderedCreating && !renderedRunning ? (
            <button
              type={'button'}
              disabled={renderedActing}
              onClick={($event) => {
                forwardEvent(newPreview, $event)
              }}
              className={'button secondary'}
              data-screen-music-tagging={''}
            >
              {t('musicTaggingNewPreview')}
            </button>
          ) : null}
          {renderedCreating ? (
            <form
              onSubmit={($event) => {
                $event.preventDefault()
                forwardEvent(preview, $event)
              }}
              className={'tagging-form'}
              data-screen-music-tagging={''}
            >
              <fieldset disabled={renderedActing || renderedRunning} data-screen-music-tagging={''}>
                <section aria-label={t('musicTaggingDestinations')} data-screen-music-tagging={''}>
                  <h3 data-screen-music-tagging={''}>{t('musicTaggingDestinations')}</h3>
                  <p className={'helper'} data-screen-music-tagging={''}>
                    {t('musicTaggingSelectionHint')}
                  </p>
                  <div className={'tagging-actions'} data-screen-music-tagging={''}>
                    <button
                      type={'button'}
                      disabled={renderedDestinationBusy}
                      onClick={() => {
                        loadDestinations(renderedDestinations?.page ?? 1)
                      }}
                      className={'button secondary small-button'}
                      data-screen-music-tagging={''}
                    >
                      <RefreshCw size={14} />
                      {t('musicTaggingReloadDestinations')}
                    </button>
                    <button
                      type={'button'}
                      disabled={!renderedSelectionIds.length}
                      onClick={() => {
                        selected.value = {}
                      }}
                      className={'text-button'}
                      data-screen-music-tagging={''}
                    >
                      {t('musicTaggingClear')}
                    </button>
                  </div>
                  {renderedDestinationBusy ? (
                    <p role={'status'} className={'loading-line'} data-screen-music-tagging={''}>
                      <LoaderCircle size={15} className={'spin'} />
                      {t('loading')}
                    </p>
                  ) : null}
                  {renderedDestinationFailure ? (
                    <div role={'alert'} className={'error-banner'} data-screen-music-tagging={''}>
                      <p data-screen-music-tagging={''}>{reasonText(renderedDestinationFailure)}</p>
                      <button
                        type={'button'}
                        onClick={() => {
                          loadDestinations(renderedAttemptedDestinationPage)
                        }}
                        className={'text-button'}
                        data-screen-music-tagging={''}
                      >
                        {t('browseRetry')}
                      </button>
                    </div>
                  ) : null}
                  {renderedDestinations?.items.length ? (
                    <ul className={'tagging-destinations'} data-screen-music-tagging={''}>
                      {renderedDestinations.items.map((item) => (
                        <li key={item.id} data-screen-music-tagging={''}>
                          <label className={'checkbox-label'} data-screen-music-tagging={''}>
                            <input
                              type={'checkbox'}
                              checked={!!renderedSelected[item.id]}
                              disabled={!renderedSelected[item.id] && renderedSelectionIds.length >= 20}
                              aria-label={t('musicTaggingSelect', { path: item.path })}
                              onChange={($event) => {
                                toggleDestination(item, $event)
                              }}
                              data-screen-music-tagging={''}
                            />
                            <span data-screen-music-tagging={''}>
                              {item.path}
                              <small data-screen-music-tagging={''}>
                                {t('musicLibraryReleaseIds')}
                                {': '}
                                {item.release_id}
                              </small>
                            </span>
                          </label>
                        </li>
                      ))}
                    </ul>
                  ) : !renderedDestinationBusy && !renderedDestinationFailure ? (
                    <p className={'helper'} data-screen-music-tagging={''}>
                      {t('musicTaggingEmptyDestinations')}
                    </p>
                  ) : null}
                  {renderedDestinations && renderedDestinations.pages > 1 ? (
                    <nav
                      aria-label={t('musicTaggingDestinations')}
                      className={'library-pagination'}
                      data-screen-music-tagging={''}
                    >
                      <button
                        type={'button'}
                        disabled={renderedDestinationBusy || renderedDestinations.page <= 1}
                        onClick={() => {
                          loadDestinations(renderedDestinations.page - 1)
                        }}
                        className={'button secondary'}
                        data-screen-music-tagging={''}
                      >
                        {t('previousPage')}
                      </button>
                      <span data-screen-music-tagging={''}>
                        {t('browsePage', { page: renderedDestinations.page, pages: renderedDestinations.pages })}
                      </span>
                      <button
                        type={'button'}
                        disabled={renderedDestinationBusy || renderedDestinations.page >= renderedDestinations.pages}
                        onClick={() => {
                          loadDestinations(renderedDestinations.page + 1)
                        }}
                        className={'button secondary'}
                        data-screen-music-tagging={''}
                      >
                        {t('nextPage')}
                      </button>
                    </nav>
                  ) : null}
                  <p className={'helper'} data-screen-music-tagging={''}>
                    {t('musicTaggingSelected', { count: renderedSelectionIds.length })}
                  </p>
                </section>
                <TaggingPolicy
                  coverUrl={renderedSelectedCoverUrl}
                  coverValid={renderedCoverValid}
                  canPreview={renderedCanPreview}
                  textPolicy={renderedTextPolicy}
                  onTextPolicyChange={(value) => {
                    textPolicy.value = value as typeof textPolicy.value
                  }}
                  coverPolicy={renderedCoverPolicy}
                  onCoverPolicyChange={(value) => {
                    coverPolicy.value = value as typeof coverPolicy.value
                  }}
                  coverSource={renderedCoverSource}
                  onCoverSourceChange={(value) => {
                    coverSource.value = value as typeof coverSource.value
                  }}
                  coverPath={renderedCoverPath}
                  onCoverPathChange={(value) => {
                    coverPath.value = value as typeof coverPath.value
                  }}
                />
              </fieldset>
            </form>
          ) : null}
          {renderedPreviewBusy || renderedPlanBusy ? (
            <p role={'status'} className={'loading-line'} data-screen-music-tagging={''}>
              <LoaderCircle size={15} className={'spin'} />
              {t('loading')}
            </p>
          ) : null}
          {renderedPreviewFailure ? (
            <div role={'alert'} className={'error-banner'} data-screen-music-tagging={''}>
              <p data-screen-music-tagging={''}>{reasonText(renderedPreviewFailure)}</p>
              <button
                type={'button'}
                disabled={!renderedCanPreview}
                onClick={($event) => {
                  forwardEvent(preview, $event)
                }}
                className={'text-button'}
                data-screen-music-tagging={''}
              >
                {t('browseRetry')}
              </button>
            </div>
          ) : null}
          {renderedPlanFailure ? (
            <div role={'alert'} className={'error-banner'} data-screen-music-tagging={''}>
              <div data-screen-music-tagging={''}>
                <p data-screen-music-tagging={''}>{reasonText(renderedPlanFailure)}</p>
                {renderedRunning ? <p data-screen-music-tagging={''}>{t('musicTaggingPollStopped')}</p> : null}
              </div>
              <button
                type={'button'}
                disabled={renderedActing}
                onClick={() => {
                  renderedAttemptedPlan && loadPlan(renderedAttemptedPlan)
                }}
                className={'text-button'}
                data-screen-music-tagging={''}
              >
                {t('browseRetry')}
              </button>
            </div>
          ) : null}
          {renderedActionFailure ? (
            <div role={'alert'} className={'error-banner'} data-screen-music-tagging={''}>
              <p data-screen-music-tagging={''}>{reasonText(renderedActionFailure.reason)}</p>
              <button
                type={'button'}
                disabled={
                  renderedActing ||
                  (renderedActionFailure.action.kind === 'execute'
                    ? !renderedCanExecute
                    : renderedActionFailure.action.kind === 'discard'
                      ? !renderedCanDiscard
                      : !renderedRunning)
                }
                onClick={() => {
                  act(renderedActionFailure.action)
                }}
                className={'text-button'}
                data-screen-music-tagging={''}
              >
                {t('browseRetry')}
              </button>
            </div>
          ) : null}
          {renderedDiscarded ? (
            <p role={'status'} className={'info-note'} data-screen-music-tagging={''}>
              {t('musicTaggingDiscarded')}
            </p>
          ) : null}
          {renderedPlan ? (
            <section
              data-plan-id={renderedPlan.id}
              aria-label={t('musicTaggingReview')}
              className={'tagging-review'}
              data-screen-music-tagging={''}
            >
              <h3 data-screen-music-tagging={''}>{t('musicTaggingReview')}</h3>
              <p className={'helper'} data-screen-music-tagging={''}>
                {t('musicTaggingFrozen')}
              </p>
              {renderedDraftChanged ? (
                <p className={'info-note'} data-screen-music-tagging={''}>
                  {t('musicTaggingDraftChanged')}
                </p>
              ) : null}
              {!renderedPlan.can_execute && !['running', 'completed', 'discarded'].includes(renderedPlan.state) ? (
                <p className={'info-note'} data-screen-music-tagging={''}>
                  {t('musicTaggingReadOnly')}
                </p>
              ) : null}
              <dl className={'tagging-facts'} data-screen-music-tagging={''}>
                <div data-screen-music-tagging={''}>
                  <dt data-screen-music-tagging={''}>{t('musicTaggingPlanId')}</dt>
                  <dd data-screen-music-tagging={''}>{renderedPlan.id}</dd>
                </div>
                <div data-screen-music-tagging={''}>
                  <dt data-screen-music-tagging={''}>{t('musicTaggingState')}</dt>
                  <dd data-screen-music-tagging={''}>{t(`musicTaggingState_${renderedPlan.state}`)}</dd>
                </div>
                <div data-screen-music-tagging={''}>
                  <dt data-screen-music-tagging={''}>{t('musicTaggingTextPolicy')}</dt>
                  <dd data-screen-music-tagging={''}>{t(`musicTaggingPolicy_${renderedPlan.text_policy}`)}</dd>
                </div>
                <div data-screen-music-tagging={''}>
                  <dt data-screen-music-tagging={''}>{t('musicTaggingCoverPolicy')}</dt>
                  <dd data-screen-music-tagging={''}>{t(`musicTaggingPolicy_${renderedPlan.cover_policy}`)}</dd>
                </div>
                <div data-screen-music-tagging={''}>
                  <dt data-screen-music-tagging={''}>{t('musicTaggingCoverSource')}</dt>
                  <dd data-screen-music-tagging={''}>{t(`musicTaggingCoverSource_${renderedPlan.cover_source}`)}</dd>
                </div>
                <div data-screen-music-tagging={''}>
                  <dt data-screen-music-tagging={''}>
                    {t(renderedPlan.cover_source === 'release' ? 'musicTaggingCoverUrl' : 'musicTaggingCoverPath')}
                  </dt>
                  <dd data-screen-music-tagging={''}>
                    {renderedPlan.cover_url || renderedPlan.cover_path || t('musicTaggingNoValue')}
                  </dd>
                </div>
              </dl>
              {renderedPlan.warnings.length ? (
                <ul className={'tagging-warnings'} data-screen-music-tagging={''}>
                  {renderedPlan.warnings.map((warning, index) => (
                    <li key={index} data-screen-music-tagging={''}>
                      {warningText(warning)}
                    </li>
                  ))}
                </ul>
              ) : null}
              {renderedPlan.entries.map((entry) => (
                <article
                  key={entry.id}
                  data-entry-id={entry.id}
                  className={'tagging-entry'}
                  data-screen-music-tagging={''}
                >
                  <div className={'tagging-entry-heading'} data-screen-music-tagging={''}>
                    <h4 data-screen-music-tagging={''}>{entry.path}</h4>
                    <span data-screen-music-tagging={''}>{t(`musicTaggingOutcome_${entry.state}`)}</span>
                  </div>
                  <details className={'tagging-identity'} data-screen-music-tagging={''}>
                    <summary data-screen-music-tagging={''}>{t('musicTaggingIdentity')}</summary>
                    <dl className={'tagging-facts'} data-screen-music-tagging={''}>
                      <div data-screen-music-tagging={''}>
                        <dt data-screen-music-tagging={''}>{t('musicTaggingBindingRevision')}</dt>
                        <dd data-screen-music-tagging={''}>{entry.binding.revision}</dd>
                      </div>
                    </dl>
                    <MusicIdentity candidate={entry.binding.candidate} />
                  </details>
                  <p className={'helper'} data-screen-music-tagging={''}>
                    {t(entry.requires_write ? 'musicTaggingWriteRequired' : 'musicTaggingNoop')}
                  </p>

                  {entry.changes.length ? (
                    <section
                      aria-label={t('musicTaggingFields')}
                      className={'tagging-table-scroll'}
                      data-screen-music-tagging={''}
                    >
                      <table className={'tagging-table'} data-screen-music-tagging={''}>
                        <thead data-screen-music-tagging={''}>
                          <tr data-screen-music-tagging={''}>
                            <th scope={'col'} data-screen-music-tagging={''}>
                              {t('musicTaggingField')}
                            </th>
                            <th scope={'col'} data-screen-music-tagging={''}>
                              {t('musicTaggingBefore')}
                            </th>
                            <th scope={'col'} data-screen-music-tagging={''}>
                              {t('musicTaggingAfter')}
                            </th>
                          </tr>
                        </thead>
                        <tbody data-screen-music-tagging={''}>
                          {entry.changes.map((change, index) => (
                            <tr key={index} data-screen-music-tagging={''}>
                              <th scope={'row'} data-screen-music-tagging={''}>
                                {fieldName(change.field)}
                              </th>
                              <td data-screen-music-tagging={''}>{values(change.before)}</td>
                              <td data-screen-music-tagging={''}>{values(change.after)}</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </section>
                  ) : (
                    <p className={'helper'} data-screen-music-tagging={''}>
                      {t('musicTaggingNoFieldChanges')}
                    </p>
                  )}
                  <p className={'tagging-cover'} data-screen-music-tagging={''}>
                    <strong data-screen-music-tagging={''}>
                      {t('musicTaggingCover')}
                      {':'}
                    </strong>{' '}
                    {t('musicTaggingCoverCounts', {
                      before: entry.cover.before_count,
                      after: entry.cover.after_count,
                    })}
                  </p>
                  {entry.cover.replaces_all ? (
                    <p className={'info-note'} data-screen-music-tagging={''}>
                      {t('musicTaggingCoverReplace')}
                    </p>
                  ) : null}
                  {entry.cover.digest ? (
                    <dl className={'tagging-facts'} data-screen-music-tagging={''}>
                      <div data-screen-music-tagging={''}>
                        <dt data-screen-music-tagging={''}>{t('musicTaggingCoverDigest')}</dt>
                        <dd data-screen-music-tagging={''}>{entry.cover.digest}</dd>
                      </div>
                    </dl>
                  ) : null}
                  {entry.warnings.length ? (
                    <ul className={'tagging-warnings'} data-screen-music-tagging={''}>
                      {entry.warnings.map((warning, index) => (
                        <li key={index} data-screen-music-tagging={''}>
                          {warningText(warning)}
                        </li>
                      ))}
                    </ul>
                  ) : null}
                  {entry.error_code ? (
                    <p className={'tagging-error'} data-screen-music-tagging={''}>
                      {reasonText({ code: entry.error_code })}
                    </p>
                  ) : null}
                </article>
              ))}
              {renderedPlan.job ? (
                <div role={'status'} className={'tagging-progress'} data-screen-music-tagging={''}>
                  <p data-screen-music-tagging={''}>
                    {t('musicTaggingProgress', { completed: renderedFinished, total: renderedPlan.entries.length })}
                  </p>
                  <progress
                    value={renderedFinished}
                    max={Math.max(1, renderedPlan.entries.length)}
                    aria-label={t('musicTaggingProgress', {
                      completed: renderedFinished,
                      total: renderedPlan.entries.length,
                    })}
                    data-screen-music-tagging={''}
                  />
                  {renderedPlan.job.localized_detail ? (
                    <p className={'helper'} data-screen-music-tagging={''}>
                      {messageText(renderedPlan.job.detail, renderedPlan.job.localized_detail)}
                    </p>
                  ) : null}
                </div>
              ) : null}
              <div className={'tagging-actions'} data-screen-music-tagging={''}>
                <button
                  type={'button'}
                  disabled={renderedActing || renderedPlanBusy}
                  onClick={() => {
                    loadPlan(renderedPlan.id)
                  }}
                  className={'button secondary small-button'}
                  data-screen-music-tagging={''}
                >
                  <RefreshCw size={14} />
                  {t('musicTaggingReloadPlan')}
                </button>
                {renderedRunning ? (
                  <button
                    type={'button'}
                    disabled={renderedActing || renderedCancelRequested || !renderedPlan.job}
                    onClick={() => {
                      renderedPlan.job && act({ kind: 'cancel', id: renderedPlan.job.id })
                    }}
                    className={'button secondary small-button'}
                    data-screen-music-tagging={''}
                  >
                    <Square size={14} />
                    {t('musicTaggingCancel')}
                  </button>
                ) : null}
              </div>
              {renderedCancelRequested ? (
                <p className={'helper'} data-screen-music-tagging={''}>
                  {t('musicTaggingCancelling')}
                </p>
              ) : null}
              {!renderedRunning && !['completed', 'discarded'].includes(renderedPlan.state) ? (
                <>
                  {renderedResumable ? (
                    <p className={'helper'} data-screen-music-tagging={''}>
                      {t('musicTaggingResumeHint')}
                    </p>
                  ) : null}
                  <PlanApproval
                    locked={
                      renderedActing ||
                      renderedPlanBusy ||
                      !renderedPlan.can_execute ||
                      renderedInvalidated ||
                      renderedDraftChanged ||
                      !!renderedPlanFailure ||
                      !!renderedPreviewFailure
                    }
                    ready={!!renderedCanExecute}
                    confirmation={t('musicTaggingConfirm')}
                    label={t(renderedResumable ? 'musicTaggingResume' : 'musicTaggingExecute')}
                    onApply={() => {
                      act({ kind: 'execute', id: renderedPlan.id, revision: renderedPlan.revision })
                    }}
                    modelValue={renderedApproved}
                    onModelValueChange={(value) => {
                      approved.value = value as typeof approved.value
                    }}
                  />
                </>
              ) : null}
              {!['running', 'completed', 'discarded'].includes(renderedPlan.state) ? (
                <section className={'tagging-discard'} data-screen-music-tagging={''}>
                  <PlanApproval
                    discard={true}
                    locked={renderedActing}
                    ready={renderedCanDiscard}
                    confirmation={t('musicTaggingDiscardConfirm')}
                    label={t('musicTaggingDiscard')}
                    onApply={() => {
                      act({ kind: 'discard', id: renderedPlan.id, revision: renderedPlan.revision })
                    }}
                    modelValue={renderedDiscardApproved}
                    onModelValueChange={(value) => {
                      discardApproved.value = value as typeof discardApproved.value
                    }}
                  />
                </section>
              ) : null}
            </section>
          ) : null}
          <section aria-label={t('musicTaggingHistory')} className={'tagging-history'} data-screen-music-tagging={''}>
            <h3 data-screen-music-tagging={''}>{t('musicTaggingHistory')}</h3>
            <button
              type={'button'}
              disabled={renderedHistoryBusy || renderedActing}
              onClick={() => {
                loadHistory(renderedHistory?.page ?? 1)
              }}
              className={'button secondary small-button'}
              data-screen-music-tagging={''}
            >
              <RefreshCw size={14} />
              {t('musicTaggingReloadHistory')}
            </button>
            {renderedHistoryBusy ? (
              <p role={'status'} className={'loading-line'} data-screen-music-tagging={''}>
                {t('loading')}
              </p>
            ) : null}
            {renderedHistoryFailure ? (
              <div role={'alert'} className={'error-banner'} data-screen-music-tagging={''}>
                <p data-screen-music-tagging={''}>{reasonText(renderedHistoryFailure)}</p>
                <button
                  type={'button'}
                  onClick={() => {
                    loadHistory(renderedAttemptedHistoryPage)
                  }}
                  className={'text-button'}
                  data-screen-music-tagging={''}
                >
                  {t('browseRetry')}
                </button>
              </div>
            ) : null}
            {renderedHistory?.items.length ? (
              <ul className={'tagging-history-list'} data-screen-music-tagging={''}>
                {renderedHistory.items.map((item) => (
                  <li key={item.id} data-screen-music-tagging={''}>
                    <button
                      type={'button'}
                      disabled={renderedActing}
                      aria-label={t('musicTaggingOpenPlan', { id: item.id })}
                      onClick={() => {
                        openPlan(item.id)
                      }}
                      className={'text-button'}
                      data-screen-music-tagging={''}
                    >
                      {date(item.created_at)}
                      {' · '}
                      {t(`musicTaggingState_${item.state}`)}
                      <small data-screen-music-tagging={''}>
                        {item.entries.length}
                        {' · '}
                        {item.entries[0]?.path}
                      </small>
                    </button>
                  </li>
                ))}
              </ul>
            ) : !renderedHistoryBusy && !renderedHistoryFailure ? (
              <p className={'helper'} data-screen-music-tagging={''}>
                {t('musicTaggingEmptyHistory')}
              </p>
            ) : null}
            {renderedHistory && renderedHistory.pages > 1 ? (
              <nav
                aria-label={t('musicTaggingHistory')}
                className={'library-pagination'}
                data-screen-music-tagging={''}
              >
                <button
                  type={'button'}
                  disabled={renderedHistoryBusy || renderedHistory.page <= 1}
                  onClick={() => {
                    loadHistory(renderedHistory.page - 1)
                  }}
                  className={'button secondary'}
                  data-screen-music-tagging={''}
                >
                  {t('previousPage')}
                </button>
                <span data-screen-music-tagging={''}>
                  {t('browsePage', { page: renderedHistory.page, pages: renderedHistory.pages })}
                </span>
                <button
                  type={'button'}
                  disabled={renderedHistoryBusy || renderedHistory.page >= renderedHistory.pages}
                  onClick={() => {
                    loadHistory(renderedHistory.page + 1)
                  }}
                  className={'button secondary'}
                  data-screen-music-tagging={''}
                >
                  {t('nextPage')}
                </button>
              </nav>
            ) : null}
          </section>
        </dialog>
      )
    }
  },
)
export default MusicTagging
