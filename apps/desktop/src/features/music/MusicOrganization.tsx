import { LoaderCircle, X } from 'lucide-react'
import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { MusicOrganizationPage, MusicOrganizationPlan } from '@/shared/api/generated'
import { forwardEvent } from '@/shared/form-controls'
import { messageText } from '@/shared/i18n'
import { displayPath } from '@/shared/path'
import MusicIdentity from './MusicIdentity'
import { OrganizationHistory } from './OrganizationControls'
import OrganizationForm from './OrganizationForm'
import OrganizationRun from './OrganizationRun'
import PlanApproval from './PlanApprovalPanel'
import './MusicOrganization.css'
import {
  afterRender,
  component,
  derived,
  desktopStrings,
  elementRef,
  state as observableState,
} from '@/shared/controller'

const MusicOrganization = component<
  { fileIds: string[] } & { onClose?: (...args: []) => unknown } & { onChanged?: (...args: []) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const dialog = elementRef<HTMLDialogElement | null>(null)
  const destination = observableState('')
  const template = observableState('')
  const companions = observableState(false)
  const creating = observableState(props.fileIds.length > 0)
  const history = observableState<MusicOrganizationPage | null>(null)
  const historyBusy = observableState(false)
  const historyFailure = observableState<unknown>(null)
  const attemptedPage = observableState(1)
  const plan = observableState<MusicOrganizationPlan | null>(null)
  const attemptedPlan = observableState<string | null>(null)
  const planBusy = observableState(false)
  const planFailure = observableState<unknown>(null)
  const previewBusy = observableState(false)
  const previewFailure = observableState<unknown>(null)
  const previewKey = observableState<string | null>(null)
  const approved = observableState(false)
  const discardApproved = observableState(false)
  const acting = observableState(false)
  const cancelRequested = observableState(false)
  const invalidated = observableState(false)
  type Action =
    { kind: 'execute'; id: string } | { kind: 'cancel'; id: string } | { kind: 'discard'; id: string; revision: string }
  const actionFailure = observableState<{ reason: unknown; action: Action } | null>(null)
  const discarded = observableState(false)
  let historyVersion = 0,
    planVersion = 0,
    previewVersion = 0
  let observationVersion = 0
  const observedPlans = new Map<string, { version: number; value: MusicOrganizationPlan }>()
  let disposed = false
  let pollTimer: ReturnType<typeof setTimeout> | undefined
  const draftKey = derived(() =>
    JSON.stringify({
      file_ids: props.fileIds,
      destination: destination.value.trim(),
      template: template.value,
      include_companions: companions.value,
    }),
  )
  const draftChanged = derived(() => creating.value && previewKey.value != null && previewKey.value !== draftKey.value)
  const running = derived(() => plan.value?.state === 'running')
  const resumable = derived(() => ['review_required', 'failed', 'cancelled'].includes(plan.value?.state ?? ''))
  const collisions = derived(() =>
    plan.value?.warnings.some((item) => ['collision', 'duplicate_destination'].includes(item.code)),
  )
  const canExecute = derived(
    () =>
      plan.value?.can_execute &&
      !running.value &&
      !collisions.value &&
      !invalidated.value &&
      !draftChanged.value &&
      !previewBusy.value &&
      !previewFailure.value &&
      !planBusy.value &&
      !planFailure.value &&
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
  const completed = derived(() => plan.value?.entries.filter((entry) => entry.state === 'completed').length ?? 0)
  const warningKeys: Record<string, string> = {
    partial_selection: 'musicOrganizationWarningPartial',
    missing_album_artist: 'musicOrganizationWarningArtist',
    unknown_year: 'musicOrganizationWarningYear',
    unknown_disc_count: 'musicOrganizationWarningDiscs',
    companions_skipped: 'musicOrganizationWarningCompanions',
    ambiguous_artwork: 'musicOrganizationWarningArtwork',
    skipped_link: 'musicOrganizationWarningLink',
    collision: 'musicOrganizationCollision',
    duplicate_destination: 'musicOrganizationCollision',
  }
  const errorKeys: Record<string, string> = {
    music_organization_selection: 'musicOrganizationNoSelection',
    music_organization_unbound: 'musicOrganizationIdentity',
    music_organization_cue: 'musicOrganizationUnsupported',
    music_organization_overlap: 'musicOrganizationOverlap',
    music_organization_changed: 'musicOrganizationStale',
    music_recognition_changed: 'musicOrganizationStale',
    music_organization_collision: 'musicOrganizationCollision',
    music_organization_confirmation: 'musicOrganizationConfirm',
    music_organization_state: 'musicOrganizationErrorState',
    music_organization_not_found: 'musicOrganizationErrorMissing',
    music_organization_journal: 'musicOrganizationErrorJournal',
    music_organization_publish: 'musicOrganizationErrorPublish',
    music_naming_template: 'musicOrganizationErrorTemplate',
    music_naming_path: 'musicOrganizationDestinationError',
  }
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
  function observePlan(value: MusicOrganizationPlan) {
    observedPlans.set(value.id, { version: ++observationVersion, value })
    if (history.value)
      history.value = {
        ...history.value,
        items: history.value.items.map((item) => (item.id === value.id ? value : item)),
      }
  }
  function setPlan(value: MusicOrganizationPlan) {
    if (plan.value?.id !== value.id || plan.value.revision !== value.revision || plan.value.state !== value.state) {
      approved.value = false
      discardApproved.value = false
    }
    plan.value = value
    observePlan(value)
    invalidated.value = false
    if (!running.value) cancelRequested.value = false
  }
  async function loadHistory(page = 1) {
    const current = ++historyVersion
    const observedAtStart = observationVersion
    attemptedPage.value = page
    historyBusy.value = true
    historyFailure.value = null
    try {
      const response = await api({ type: 'music_organization_plans', args: { page } })
      if (disposed || current !== historyVersion) return
      history.value = {
        ...response,
        items: response.items.map((item) => {
          // A list snapshot must not replace plan updates observed while it was in flight,
          // including updates to a plan that is no longer selected.
          const observed = observedPlans.get(item.id)
          return observed && observed.version > observedAtStart ? observed.value : item
        }),
      }
      if (!template.value) template.value = response.default_template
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
      const response = await api({ type: 'music_organization_plan', args: { id } })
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
  function openPlan(id: string) {
    if (acting.value) return
    previewVersion++
    previewBusy.value = false
    previewFailure.value = null
    previewKey.value = null
    actionFailure.value = null
    creating.value = false
    discarded.value = false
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
    if (
      !props.fileIds.length ||
      props.fileIds.length > 100 ||
      !destination.value.trim() ||
      !template.value.trim() ||
      acting.value ||
      running.value ||
      previewBusy.value
    )
      return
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
        type: 'preview_music_organization',
        args: {
          file_ids: [...props.fileIds],
          destination: destination.value.trim(),
          template: template.value,
          include_companions: companions.value,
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
    if (action.kind === 'execute' && (!canExecute.value || action.id !== planId)) return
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
        const job = await api({ type: 'execute_music_organization', args: { plan_id: action.id, confirmed: true } })
        if (disposed || plan.value?.id !== planId) return
        setPlan({ ...plan.value, state: 'running', can_execute: false, job })
      } else if (action.kind === 'cancel') {
        await api({ type: 'cancel_job', args: { id: action.id } })
        if (disposed || plan.value?.id !== planId) return
        cancelRequested.value = true
      } else {
        await api({
          type: 'discard_music_organization',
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
        if (
          [
            'music_organization_changed',
            'music_organization_collision',
            'music_organization_unbound',
            'music_organization_cue',
          ].includes(code)
        ) {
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
      void loadHistory()
    }
  })
  scope.dispose(() => {
    disposed = true
    historyVersion++
    planVersion++
    previewVersion++
    clearPoll()
    dialog.value?.close()
  })
  const renderContent = () => {
    const language = locale.value
    return createElement(OrganizationHistory, {
      history: history.value,
      locale: language,
      busy: historyBusy.value,
      error: historyFailure.value ? reasonText(historyFailure.value) : '',
      locked: acting.value,
      load: loadHistory,
      retry: () => void loadHistory(attemptedPage.value),
      open: openPlan,
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    const renderedCreating = creating.value
    const renderedRunning = running.value
    const renderedActing = acting.value
    const renderedPreviewBusy = previewBusy.value
    const renderedDestination = destination.value
    const renderedTemplate = template.value
    const renderedCompanions = companions.value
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
    const renderedCompleted = completed.value
    const renderedCancelRequested = cancelRequested.value
    const renderedResumable = resumable.value
    const renderedCollisions = collisions.value
    const renderedInvalidated = invalidated.value
    const renderedApproved = approved.value
    const renderedDiscardApproved = discardApproved.value
    return (
      <dialog
        ref={dialog.attach}
        aria-label={t('musicOrganization')}
        onCancel={($event) => {
          $event.preventDefault()
          forwardEvent(close, $event)
        }}
        onClose={() => {
          props.onClose?.()
        }}
        className={'modal music-organization-dialog'}
        data-screen-music-organization={''}
      >
        <button
          type={'button'}
          aria-label={t('close')}
          onClick={($event) => {
            forwardEvent(close, $event)
          }}
          className={'icon-button modal-close'}
          data-screen-music-organization={''}
        >
          <X size={20} />
        </button>
        <h2 data-screen-music-organization={''}>{t('musicOrganization')}</h2>
        {!renderedCreating && props.fileIds.length && !renderedRunning ? (
          <button
            type={'button'}
            disabled={renderedActing}
            onClick={($event) => {
              forwardEvent(newPreview, $event)
            }}
            className={'button secondary'}
            data-screen-music-organization={''}
          >
            {t('musicOrganizationNewPreview')}
          </button>
        ) : null}
        {renderedCreating ? (
          <OrganizationForm
            count={props.fileIds.length}
            locked={renderedActing || renderedRunning}
            ready={
              !renderedPreviewBusy &&
              props.fileIds.length > 0 &&
              props.fileIds.length <= 100 &&
              !!renderedDestination.trim() &&
              !!renderedTemplate.trim()
            }
            onPreview={preview}
            destination={renderedDestination}
            onDestinationChange={(value) => {
              destination.value = value as typeof destination.value
            }}
            template={renderedTemplate}
            onTemplateChange={(value) => {
              template.value = value as typeof template.value
            }}
            companions={renderedCompanions}
            onCompanionsChange={(value) => {
              companions.value = value as typeof companions.value
            }}
          />
        ) : !props.fileIds.length ? (
          <p className={'helper'} data-screen-music-organization={''}>
            {t('musicOrganizationNoSelection')}
          </p>
        ) : null}
        {renderedPreviewBusy || renderedPlanBusy ? (
          <p role={'status'} className={'loading-line'} data-screen-music-organization={''}>
            <LoaderCircle size={15} className={'spin'} />
            {t('loading')}
          </p>
        ) : null}
        {renderedPreviewFailure ? (
          <div role={'alert'} className={'error-banner'} data-screen-music-organization={''}>
            <p data-screen-music-organization={''}>{reasonText(renderedPreviewFailure)}</p>
            <button
              type={'button'}
              disabled={renderedPreviewBusy}
              onClick={($event) => {
                forwardEvent(preview, $event)
              }}
              className={'text-button'}
              data-screen-music-organization={''}
            >
              {t('browseRetry')}
            </button>
          </div>
        ) : null}
        {renderedPlanFailure ? (
          <div role={'alert'} className={'error-banner'} data-screen-music-organization={''}>
            <div data-screen-music-organization={''}>
              <p data-screen-music-organization={''}>{reasonText(renderedPlanFailure)}</p>
              {renderedRunning ? <p data-screen-music-organization={''}>{t('musicOrganizationPollStopped')}</p> : null}
            </div>
            <button
              type={'button'}
              disabled={renderedActing}
              onClick={() => {
                renderedAttemptedPlan && loadPlan(renderedAttemptedPlan)
              }}
              className={'text-button'}
              data-screen-music-organization={''}
            >
              {t('browseRetry')}
            </button>
          </div>
        ) : null}
        {renderedActionFailure ? (
          <div role={'alert'} className={'error-banner'} data-screen-music-organization={''}>
            <p data-screen-music-organization={''}>{reasonText(renderedActionFailure.reason)}</p>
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
              data-screen-music-organization={''}
            >
              {t('browseRetry')}
            </button>
          </div>
        ) : null}
        {renderedDiscarded ? (
          <p role={'status'} className={'info-note'} data-screen-music-organization={''}>
            {t('musicOrganizationDiscarded')}
          </p>
        ) : null}
        {renderedPlan ? (
          <section
            data-plan-id={renderedPlan.id}
            aria-label={t('musicOrganizationReview')}
            className={'organization-review'}
            data-screen-music-organization={''}
          >
            <h3 data-screen-music-organization={''}>{t('musicOrganizationReview')}</h3>
            {renderedDraftChanged ? (
              <p className={'info-note'} data-screen-music-organization={''}>
                {t('musicOrganizationDraftChanged')}
              </p>
            ) : null}
            <dl className={'organization-facts'} data-screen-music-organization={''}>
              <div data-screen-music-organization={''}>
                <dt data-screen-music-organization={''}>{t('musicOrganizationPlanId')}</dt>
                <dd data-screen-music-organization={''}>{renderedPlan.id}</dd>
              </div>
              <div data-screen-music-organization={''}>
                <dt data-screen-music-organization={''}>{t('musicOrganizationState')}</dt>
                <dd data-screen-music-organization={''}>{t(`musicOrganizationState_${renderedPlan.state}`)}</dd>
              </div>
              <div data-screen-music-organization={''}>
                <dt data-screen-music-organization={''}>{t('musicOrganizationDestination')}</dt>
                <dd data-screen-music-organization={''}>{displayPath(renderedPlan.destination_root)}</dd>
              </div>
              <div data-screen-music-organization={''}>
                <dt data-screen-music-organization={''}>{t('musicOrganizationTemplate')}</dt>
                <dd data-screen-music-organization={''}>{renderedPlan.template}</dd>
              </div>
              <div data-screen-music-organization={''}>
                <dt data-screen-music-organization={''}>{t('musicLibraryReleaseGroupIds')}</dt>
                <dd data-screen-music-organization={''}>
                  {[...new Set(renderedPlan.entries.map((entry) => entry.binding.candidate.album.id))].join(', ')}
                </dd>
              </div>
              <div data-screen-music-organization={''}>
                <dt data-screen-music-organization={''}>{t('musicLibraryReleaseIds')}</dt>
                <dd data-screen-music-organization={''}>
                  {[...new Set(renderedPlan.entries.map((entry) => entry.binding.candidate.release.id))].join(', ')}
                </dd>
              </div>
            </dl>
            <p className={'helper'} data-screen-music-organization={''}>
              {t('musicOrganizationAudioCount', {
                count: renderedPlan.entries.filter((entry) => entry.kind === 'audio' || entry.kind === 'cue_image')
                  .length,
              })}
            </p>
            {renderedPlan.warnings.length ? (
              <ul className={'organization-warnings'} data-screen-music-organization={''}>
                {renderedPlan.warnings.map((warning, index) => (
                  <li key={index} data-screen-music-organization={''}>
                    {warningKeys[warning.code] ? t(warningKeys[warning.code]) : warning.message}
                    {warning.path ? (
                      <small data-screen-music-organization={''}>{displayPath(warning.path)}</small>
                    ) : null}
                  </li>
                ))}
              </ul>
            ) : null}
            <OrganizationRun
              progress={
                renderedPlan.job
                  ? {
                      completed: renderedCompleted,
                      total: renderedPlan.entries.length,
                      detail: renderedPlan.job.localized_detail
                        ? messageText(renderedPlan.job.detail, renderedPlan.job.localized_detail)
                        : '',
                    }
                  : null
              }
              running={renderedRunning}
              refreshLocked={renderedActing || renderedPlanBusy}
              cancelLocked={renderedActing || renderedCancelRequested || !renderedPlan.job}
              cancelling={renderedCancelRequested}
              onRefresh={() => {
                loadPlan(renderedPlan.id)
              }}
              onCancel={() => {
                renderedPlan.job && act({ kind: 'cancel', id: renderedPlan.job.id })
              }}
            />
            <section
              aria-label={t('musicOrganizationEntries')}
              className={'organization-entries'}
              data-screen-music-organization={''}
            >
              {renderedPlan.entries.map((entry) => (
                <article
                  key={entry.id}
                  data-entry-id={entry.id}
                  className={'organization-entry'}
                  data-screen-music-organization={''}
                >
                  <div className={'entry-heading'} data-screen-music-organization={''}>
                    <strong data-screen-music-organization={''}>{t(`musicOrganizationEntry_${entry.kind}`)}</strong>
                    <span data-screen-music-organization={''}>{t(`musicOrganizationOutcome_${entry.state}`)}</span>
                  </div>
                  <dl className={'organization-paths'} data-screen-music-organization={''}>
                    <div data-screen-music-organization={''}>
                      <dt data-screen-music-organization={''}>{t('musicOrganizationSource')}</dt>
                      <dd data-screen-music-organization={''}>{displayPath(entry.source)}</dd>
                    </div>
                    <div data-screen-music-organization={''}>
                      <dt data-screen-music-organization={''}>{t('musicOrganizationTarget')}</dt>
                      <dd data-screen-music-organization={''}>{displayPath(entry.destination)}</dd>
                    </div>
                    <div data-screen-music-organization={''}>
                      <dt data-screen-music-organization={''}>{t('musicOrganizationMethod')}</dt>
                      <dd data-screen-music-organization={''}>
                        {entry.method ? t(`musicOrganizationMethod_${entry.method}`) : t('musicUnknown')}
                      </dd>
                    </div>
                  </dl>
                  {entry.error_code ? (
                    <p className={'organization-entry-error'} data-screen-music-organization={''}>
                      {reasonText({ code: entry.error_code, message: t('musicOrganizationErrorPublish') })}
                    </p>
                  ) : null}
                  <details data-screen-music-organization={''}>
                    <summary data-screen-music-organization={''}>{t('musicOrganizationIdentityDetails')}</summary>
                    <MusicIdentity candidate={entry.binding.candidate} />
                  </details>
                </article>
              ))}
            </section>
            {!renderedRunning && !['completed', 'discarded'].includes(renderedPlan.state) ? (
              <>
                {renderedResumable ? (
                  <p className={'helper'} data-screen-music-organization={''}>
                    {t('musicOrganizationResumeHint')}
                  </p>
                ) : null}
                <PlanApproval
                  locked={
                    renderedActing ||
                    renderedPlanBusy ||
                    !renderedPlan.can_execute ||
                    !!renderedCollisions ||
                    renderedInvalidated ||
                    renderedDraftChanged ||
                    !!renderedPlanFailure ||
                    !!renderedPreviewFailure
                  }
                  ready={!!renderedCanExecute}
                  confirmation={t('musicOrganizationConfirm')}
                  label={t(renderedResumable ? 'musicOrganizationResume' : 'musicOrganizationExecute')}
                  onApply={() => {
                    act({ kind: 'execute', id: renderedPlan.id })
                  }}
                  modelValue={renderedApproved}
                  onModelValueChange={(value) => {
                    approved.value = value as typeof approved.value
                  }}
                />
              </>
            ) : null}
            {!['running', 'completed', 'discarded'].includes(renderedPlan.state) ? (
              <section className={'organization-discard'} data-screen-music-organization={''}>
                <PlanApproval
                  discard={true}
                  locked={renderedActing}
                  ready={renderedCanDiscard}
                  confirmation={t('musicOrganizationDiscardConfirm')}
                  label={t('musicOrganizationDiscard')}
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
        <div className={'shell-component'} data-screen-music-organization={''}>
          {renderContent()}
        </div>
      </dialog>
    )
  }
})
export default MusicOrganization
