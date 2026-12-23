import { LoaderCircle, RefreshCw, X } from 'lucide-react'
import OrganizationPreview from '@/features/organization/OrganizationPreview'
import { api } from '@/shared/api/client'
import type { IntakeEntry, IntakeMatchReview, IntakeSource, Media } from '@/shared/api/generated'
import { fieldValue, forwardEvent, joinClasses } from '@/shared/form-controls'
import { displayPath } from '@/shared/path'
import { intakeError } from './errors'
import './EntryReview.css'
import {
  afterRender,
  component,
  derived,
  desktopStrings,
  elementRef,
  state as observableState,
} from '@/shared/controller'

const EntryReview = component<
  { id: string; sources: IntakeSource[]; sourcesReliable: boolean; revision: number } & {
    onClose?: (...args: []) => unknown
  } & { onChanged?: (...args: []) => unknown } & { onBusy?: (...args: [value: boolean]) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const dialog = elementRef<HTMLDialogElement | null>(null)
  const entry = observableState<IntakeEntry | null>(null)
  const match = observableState<IntakeMatchReview | null>(null)
  const selected = observableState<Media | null>(null)
  const query = observableState('')
  const kind = observableState('movie')
  const season = observableState(1)
  const episodesText = observableState('')
  const loading = observableState(false)
  const pending = observableState(false)
  const readFailure = observableState<unknown>(null)
  const actionFailure = observableState<unknown>(null)
  const notice = observableState<string | null>(null)
  const invalidated = observableState(false)
  const previewStale = observableState(false)
  const approved = observableState(false)
  const retryApproved = observableState(false)
  const skipApproved = observableState(false)
  const cancelRequested = observableState(false)
  const previewFence = observableState<string | null>(null)
  const searchFence = observableState<string | null>(null)
  let draftBaseline = ''
  let disposed = false
  let readVersion = 0
  let actionVersion = 0
  let refreshQueued = false
  const currentSource = derived(() => props.sources.find((source) => source.id === entry.value?.source_id))
  const sameSource = derived(
    () => !!currentSource.value && currentSource.value.revision === entry.value?.source_revision,
  )
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  const searchKey = () => JSON.stringify([query.value.trim(), kind.value])
  const inputKey = () =>
    JSON.stringify([query.value.trim(), kind.value, selected.value?.id, season.value, episodesText.value.trim()])
  const decisionKey = () =>
    JSON.stringify([entry.value?.id, entry.value?.revision, currentSource.value?.revision, inputKey()])
  const activeMatch = derived(() => (searchFence.value === searchKey() ? match.value : null))
  const actionable = derived(
    () => !!entry.value && !pending.value && !loading.value && !readFailure.value && !invalidated.value,
  )
  const editable = derived(
    () => !!entry.value && ['review', 'ready'].includes(entry.value.state) && !invalidated.value && !readFailure.value,
  )
  const canMatch = derived(() => actionable.value && editable.value && sameSource.value && props.sourcesReliable)
  const episodes = derived(() => episodesText.value.split(',').map((value) => Number(value.trim())))
  const validEpisodes = derived(
    () =>
      kind.value === 'movie' ||
      (Number.isInteger(season.value) &&
        season.value >= 0 &&
        season.value <= 99 &&
        /^\s*\d+(\s*,\s*\d+)*\s*$/.test(episodesText.value) &&
        episodes.value.length <= 500 &&
        new Set(episodes.value).size === episodes.value.length &&
        episodes.value.every((value) => value >= 1 && value <= 999)),
  )
  const canPreview = derived(
    () =>
      canMatch.value &&
      validEpisodes.value &&
      !!selected.value &&
      selected.value.kind === kind.value &&
      !!activeMatch.value?.candidates.some((media) => media.id === selected.value?.id && media.kind === kind.value),
  )
  const canExecute = derived(
    () =>
      actionable.value &&
      props.sourcesReliable &&
      sameSource.value &&
      entry.value?.state === 'ready' &&
      !!entry.value.organization?.entries.length &&
      !entry.value.organization.entries.some((file) => file.collision) &&
      previewFence.value === decisionKey() &&
      approved.value,
  )
  const canRetry = derived(
    () =>
      actionable.value &&
      props.sourcesReliable &&
      !!currentSource.value &&
      !!entry.value &&
      ['review', 'ready', 'skipped'].includes(entry.value.state) &&
      retryApproved.value,
  )
  const canSkip = derived(
    () =>
      actionable.value &&
      !!entry.value &&
      !['running', 'completed', 'skipped'].includes(entry.value.state) &&
      skipApproved.value,
  )
  function resetApprovals() {
    approved.value = false
    retryApproved.value = false
    skipApproved.value = false
  }
  scope.watch(
    [query, kind, selected, season, episodesText],
    () => {
      resetApprovals()
      if (previewFence.value) previewStale.value = true
      previewFence.value = null
    },
    { flush: 'sync' },
  )
  scope.watch(
    kind,
    () => {
      selected.value = null
    },
    { flush: 'sync' },
  )
  scope.watch(
    () => currentSource.value?.revision,
    (value, previous) => {
      if (previous && value !== previous) {
        resetApprovals()
        previewFence.value = null
        previewStale.value = true
      }
    },
  )
  function recognitionKind(recognition: IntakeEntry['recognition']) {
    const television = recognition.tmdb_tv ?? (recognition.season !== null || recognition.episodes.length > 0)
    return television ? 'tv' : 'movie'
  }
  function seed(value: IntakeEntry) {
    query.value = value.match_review?.query ?? value.recognition.title
    kind.value =
      value.match_review?.kind ?? value.media?.kind ?? currentSource.value?.kind ?? recognitionKind(value.recognition)
    season.value = value.organization
      ? (value.recognition.season ?? 1)
      : (value.match_review?.season ?? value.recognition.season ?? 1)
    episodesText.value = (
      value.organization ? value.recognition.episodes : (value.match_review?.episodes ?? value.recognition.episodes)
    ).join(',')
    selected.value = value.media
    match.value = value.match_review
    searchFence.value = value.match_review ? searchKey() : null
    draftBaseline = inputKey()
  }
  function validEntry(value: IntakeEntry) {
    return (
      value?.id === props.id && !!value.revision && !!value.source_revision && Array.isArray(value.library_item_ids)
    )
  }
  async function load() {
    if (disposed) return
    if (pending.value) {
      refreshQueued = true
      return
    }
    const version = ++readVersion
    loading.value = true
    try {
      const value = await api({ type: 'intake_entry', args: { id: props.id } })
      if (disposed || version !== readVersion) return
      if (!validEntry(value)) throw new Error(t('intakeUnavailable'))
      const previous = entry.value
      const changed = previous && previous.revision !== value.revision
      const dirty = !!previous && inputKey() !== draftBaseline
      if (changed) {
        resetApprovals()
        previewFence.value = null
        previewStale.value = !!previous.organization
      }
      entry.value = value
      if (!previous || (changed && !dirty)) {
        seed(value)
        if (value.state === 'ready' && value.organization && sameSource.value) previewFence.value = decisionKey()
      }
      invalidated.value = false
      readFailure.value = null
      if (value.state !== 'running') cancelRequested.value = false
    } catch (error) {
      if (!disposed && version === readVersion) {
        readFailure.value = error
        resetApprovals()
        previewFence.value = null
      }
    } finally {
      if (!disposed && version === readVersion) loading.value = false
    }
  }
  async function action(work: () => Promise<void>) {
    if (!actionable.value) return
    const version = ++actionVersion
    readVersion++
    loading.value = false
    pending.value = true
    props.onBusy?.(true)
    actionFailure.value = null
    notice.value = null
    try {
      await work()
    } catch (error) {
      if (!disposed && version === actionVersion) {
        actionFailure.value = error
        invalidated.value = true
        previewFence.value = null
        resetApprovals()
      }
    } finally {
      if (!disposed && version === actionVersion) {
        pending.value = false
        props.onBusy?.(false)
        if (refreshQueued) {
          refreshQueued = false
          void load()
        }
      }
    }
  }
  async function findCandidates() {
    if (!canMatch.value || !entry.value) return
    const recognition = entry.value.recognition
    const inferredKind = recognitionKind(recognition)
    const request = {
      id: entry.value.id,
      revision: entry.value.revision,
      query:
        !entry.value.match_review && query.value.trim() === entry.value.recognition.title.trim()
          ? null
          : query.value.trim() || null,
      kind:
        !entry.value.match_review &&
        !currentSource.value?.kind &&
        kind.value === inferredKind &&
        query.value.trim() === recognition.title.trim()
          ? null
          : kind.value,
    }
    const inputs = inputKey()
    const searched = searchKey()
    previewFence.value = null
    resetApprovals()
    await action(async () => {
      const result = await api({ type: 'preview_intake_match', args: { request } })
      if (disposed) return
      if (result?.entry_id !== props.id || !result.revision || !Array.isArray(result.candidates))
        throw new Error(t('intakeUnavailable'))
      if (!entry.value) return
      entry.value = {
        ...entry.value,
        revision: result.revision,
        state: 'review',
        match_review: result,
        organization: null,
      }
      match.value = result
      searchFence.value = searched
      if (inputKey() === inputs) {
        selected.value = null
        kind.value = result.kind === 'tv' ? 'tv' : 'movie'
        season.value = result.season ?? season.value
        episodesText.value = result.episodes.join(',')
        searchFence.value = searchKey()
        draftBaseline = inputKey()
        previewStale.value = false
      } else {
        notice.value = 'intakePreviewChanged'
      }
      props.onChanged?.()
    })
  }
  async function preview() {
    if (!canPreview.value || !entry.value || !selected.value) return
    const inputs = inputKey()
    const request = {
      id: entry.value.id,
      revision: entry.value.revision,
      media_id: selected.value.id,
      season: kind.value === 'tv' ? season.value : null,
      episodes: kind.value === 'tv' ? [...episodes.value] : [],
    }
    resetApprovals()
    previewFence.value = null
    await action(async () => {
      const result = await api({ type: 'preview_intake_organization', args: { request } })
      if (disposed) return
      if (!validEntry(result) || !result.organization) throw new Error(t('intakeUnavailable'))
      entry.value = result
      match.value = result.match_review
      if (inputKey() === inputs && sameSource.value) {
        previewFence.value = decisionKey()
        previewStale.value = false
        draftBaseline = inputKey()
      } else {
        previewStale.value = true
        notice.value = 'intakePreviewChanged'
      }
      props.onChanged?.()
    })
  }
  async function execute() {
    if (!canExecute.value || !entry.value) return
    const request = { id: entry.value.id, revision: entry.value.revision, confirmed: true }
    previewFence.value = null
    approved.value = false
    await action(async () => {
      await api({ type: 'execute_intake_entry', args: { request } })
      if (disposed) return
      notice.value = 'intakeExecutionAccepted'
      refreshQueued = true
      props.onChanged?.()
    })
  }
  async function decide(decision: 'retry' | 'skip') {
    if (!entry.value || !(decision === 'retry' ? canRetry.value : canSkip.value)) return
    const request = { id: entry.value.id, revision: entry.value.revision }
    resetApprovals()
    previewFence.value = null
    await action(async () => {
      const result =
        decision === 'retry'
          ? await api({ type: 'retry_intake_entry', args: { request } })
          : await api({ type: 'skip_intake_entry', args: { request } })
      if (disposed) return
      if (!validEntry(result)) throw new Error(t('intakeUnavailable'))
      entry.value = result
      seed(result)
      previewStale.value = false
      if (result.state === 'ready' && result.organization && sameSource.value) previewFence.value = decisionKey()
      notice.value = decision === 'retry' ? 'intakeRetryAccepted' : 'intakeSkipped'
      props.onChanged?.()
    })
  }
  async function cancel() {
    if (!actionable.value || !entry.value?.job_id || entry.value.state !== 'running' || cancelRequested.value) return
    const id = entry.value.job_id
    await action(async () => {
      await api({ type: 'cancel_job', args: { id } })
      if (!disposed) {
        cancelRequested.value = true
        refreshQueued = true
        props.onChanged?.()
      }
    })
  }
  function close() {
    if (pending.value) return
    dialog.value?.close()
    props.onClose?.()
  }
  scope.watch(
    () => props.revision,
    () => void load(),
  )
  scope.mount(async () => {
    await afterRender()
    if (!disposed) {
      dialog.value?.showModal()
      void load()
    }
  })
  scope.dispose(() => {
    disposed = true
    readVersion++
    actionVersion++
    dialog.value?.close()
  })
  return () => {
    const renderedPending = pending.value
    const renderedLoading = loading.value
    const renderedReadFailure = readFailure.value
    const renderedActionFailure = actionFailure.value
    const renderedNotice = notice.value
    const renderedEntry = entry.value
    const renderedCurrentSource = currentSource.value
    const renderedInvalidated = invalidated.value
    const renderedSameSource = sameSource.value
    const renderedEditable = editable.value
    const renderedQuery = query.value
    const renderedKind = kind.value
    const renderedCanMatch = canMatch.value
    const renderedActiveMatch = activeMatch.value
    const renderedSelected = selected.value
    const renderedSeason = season.value
    const renderedEpisodesText = episodesText.value
    const renderedValidEpisodes = validEpisodes.value
    const renderedCanPreview = canPreview.value
    const renderedPreviewStale = previewStale.value
    const renderedPreviewFence = previewFence.value
    const renderedActionable = actionable.value
    const renderedSourcesReliable = props.sourcesReliable
    const renderedApproved = approved.value
    const renderedCanExecute = canExecute.value
    const renderedCancelRequested = cancelRequested.value
    const renderedRetryApproved = retryApproved.value
    const renderedCanRetry = canRetry.value
    const renderedSkipApproved = skipApproved.value
    const renderedCanSkip = canSkip.value
    return (
      <dialog
        ref={dialog.attach}
        aria-labelledby={'intake-review-title'}
        aria-busy={renderedPending || renderedLoading}
        onCancel={($event) => {
          $event.preventDefault()
          forwardEvent(close, $event)
        }}
        className={'modal intake-review'}
        data-screen-entry-review={''}
      >
        <div className={'section-heading intake-review-heading'} data-screen-entry-review={''}>
          <h2 id={'intake-review-title'} data-screen-entry-review={''}>
            {t('intakeDetail')}
          </h2>
          <button
            type={'button'}
            aria-label={t('intakeClose')}
            disabled={renderedPending}
            onClick={($event) => {
              forwardEvent(close, $event)
            }}
            className={'icon-button'}
            data-screen-entry-review={''}
          >
            <X size={18} />
          </button>
        </div>
        {renderedLoading ? (
          <p role={'status'} className={'loading-line'} data-screen-entry-review={''}>
            <LoaderCircle size={15} className={'spin'} />
            {t('loading')}
          </p>
        ) : null}
        {renderedReadFailure ? (
          <p role={'alert'} className={'error-banner'} data-screen-entry-review={''}>
            {intakeError(renderedReadFailure, t)}
          </p>
        ) : null}
        {renderedActionFailure ? (
          <p role={'alert'} className={'error-banner'} data-screen-entry-review={''}>
            {intakeError(renderedActionFailure, t)}
          </p>
        ) : null}
        {renderedNotice ? (
          <p role={'status'} className={'info-note'} data-screen-entry-review={''}>
            {t(renderedNotice)}
          </p>
        ) : null}
        <button
          type={'button'}
          disabled={renderedPending || renderedLoading}
          onClick={($event) => {
            forwardEvent(load, $event)
          }}
          className={'button secondary small-button'}
          data-screen-entry-review={''}
        >
          <RefreshCw size={14} />
          {t('intakeReload')}
        </button>
        {renderedEntry ? (
          <>
            <dl className={'intake-facts'} data-screen-entry-review={''}>
              <div data-screen-entry-review={''}>
                <dt data-screen-entry-review={''}>{t('intakeSource')}</dt>
                <dd data-screen-entry-review={''}>{displayPath(renderedEntry.path)}</dd>
              </div>
              <div data-screen-entry-review={''}>
                <dt data-screen-entry-review={''}>{t('intakeSourceFolder')}</dt>
                <dd data-screen-entry-review={''}>{renderedCurrentSource?.name || renderedEntry.source_id}</dd>
              </div>
              <div data-screen-entry-review={''}>
                <dt data-screen-entry-review={''}>{t('intakeDestination')}</dt>
                <dd data-screen-entry-review={''}>{renderedCurrentSource?.destination_path || '—'}</dd>
              </div>
              <div data-screen-entry-review={''}>
                <dt data-screen-entry-review={''}>{t('intakeStatus')}</dt>
                <dd data-screen-entry-review={''}>
                  <span
                    className={joinClasses('badge', renderedEntry.error ? 'failed' : renderedEntry.state)}
                    data-screen-entry-review={''}
                  >
                    {t(`intakeState_${renderedEntry.state}`)}
                  </span>
                </dd>
              </div>
              <div data-screen-entry-review={''}>
                <dt data-screen-entry-review={''}>{t('intakeObservedAt')}</dt>
                <dd data-screen-entry-review={''}>{date(renderedEntry.first_seen)}</dd>
              </div>
              <div data-screen-entry-review={''}>
                <dt data-screen-entry-review={''}>{t('intakeUpdatedAt')}</dt>
                <dd data-screen-entry-review={''}>{date(renderedEntry.updated_at)}</dd>
              </div>
            </dl>
            {renderedEntry.error ? (
              <p role={'alert'} className={'error-banner'} data-screen-entry-review={''}>
                {intakeError(renderedEntry.error, t)}
              </p>
            ) : null}
            {renderedInvalidated || !renderedSameSource ? (
              <p className={'info-note'} data-screen-entry-review={''}>
                {t('intakePreviewChanged')}
              </p>
            ) : null}
            {renderedEntry.state === 'baseline' ? (
              <p className={'info-note'} data-screen-entry-review={''}>
                {t('intakeBaselineHint')}
              </p>
            ) : null}
            {renderedEntry.state === 'settling' ? (
              <p className={'info-note'} data-screen-entry-review={''}>
                {t('intakeStableWaiting')}
              </p>
            ) : null}
            {renderedEntry.state === 'baseline' || renderedEntry.state === 'settling' ? (
              <p className={'helper'} data-screen-entry-review={''}>
                {t('intakeStabilityHint')}
              </p>
            ) : null}
            {renderedEntry.state === 'review' || renderedEntry.state === 'ready' ? (
              <section aria-label={t('intakeCandidates')} className={'intake-matching'} data-screen-entry-review={''}>
                <p className={'helper'} data-screen-entry-review={''}>
                  {t('intakeRecognitionHint')}
                </p>
                <form
                  onSubmit={($event) => {
                    $event.preventDefault()
                    forwardEvent(findCandidates, $event)
                  }}
                  data-screen-entry-review={''}
                >
                  <div className={'intake-match-fields'} data-screen-entry-review={''}>
                    <label data-screen-entry-review={''}>
                      {t('intakeQuery')}
                      <input
                        maxLength={200}
                        disabled={!renderedEditable || renderedLoading}
                        data-screen-entry-review={''}
                        value={renderedQuery ?? ''}
                        onChange={($event) => {
                          query.value = $event.currentTarget.value
                        }}
                      />
                    </label>
                    <label data-screen-entry-review={''}>
                      {t('intakeMediaKind')}
                      <select
                        disabled={!renderedEditable || renderedLoading}
                        data-screen-entry-review={''}
                        value={renderedKind ?? ''}
                        onChange={($event) => {
                          kind.value = fieldValue($event.currentTarget, 'text')
                        }}
                      >
                        <option
                          value={'movie'}
                          disabled={!!renderedCurrentSource?.kind && renderedCurrentSource.kind !== 'movie'}
                          data-screen-entry-review={''}
                        >
                          {t('intakeMovie')}
                        </option>
                        <option
                          value={'tv'}
                          disabled={!!renderedCurrentSource?.kind && renderedCurrentSource.kind !== 'tv'}
                          data-screen-entry-review={''}
                        >
                          {t('intakeTv')}
                        </option>
                      </select>
                    </label>
                  </div>
                  <button
                    type={'submit'}
                    disabled={!renderedCanMatch}
                    className={'button secondary'}
                    data-screen-entry-review={''}
                  >
                    {t('intakeRecognize')}
                  </button>
                </form>
                {renderedActiveMatch && !renderedActiveMatch.candidates.length ? (
                  <p className={'info-note'} data-screen-entry-review={''}>
                    {t('intakeNoCandidates')}
                  </p>
                ) : null}
                {renderedActiveMatch?.truncated ? (
                  <p className={'helper'} data-screen-entry-review={''}>
                    {t('intakeCandidatesTruncated')}
                  </p>
                ) : null}
                {renderedActiveMatch?.candidates.length ? (
                  <div className={'intake-candidates'} data-screen-entry-review={''}>
                    {renderedActiveMatch.candidates.map((candidate) => (
                      <button
                        key={`${candidate.kind}:${candidate.id}`}
                        aria-pressed={renderedSelected?.id === candidate.id && renderedSelected.kind === candidate.kind}
                        type={'button'}
                        disabled={!renderedCanMatch || candidate.kind !== renderedKind}
                        onClick={() => {
                          selected.value = candidate
                        }}
                        className={joinClasses('intake-candidate', {
                          selected: renderedSelected?.id === candidate.id && renderedSelected.kind === candidate.kind,
                        })}
                        data-screen-entry-review={''}
                      >
                        <strong data-screen-entry-review={''}>{candidate.title}</strong>
                        <span data-screen-entry-review={''}>
                          {candidate.year}
                          {' · '}
                          {t(candidate.kind === 'tv' ? 'intakeTv' : 'intakeMovie')}
                          {' · TMDB '}
                          {candidate.id}
                        </span>
                        <small data-screen-entry-review={''}>{t('intakeSelectCandidate')}</small>
                      </button>
                    ))}
                  </div>
                ) : null}
                {renderedSelected ? (
                  <p className={'info-note'} data-screen-entry-review={''}>
                    {t('intakeSelectedMedia')}
                    {': '}
                    {renderedSelected.title}
                    {' · '}
                    {renderedSelected.year}
                    {' · TMDB '}
                    {renderedSelected.id}
                  </p>
                ) : null}
                {renderedKind === 'tv' ? (
                  <>
                    <div className={'intake-match-fields'} data-screen-entry-review={''}>
                      <label data-screen-entry-review={''}>
                        {t('intakeSeason')}
                        <input
                          type={'number'}
                          min={'0'}
                          max={'99'}
                          step={'1'}
                          disabled={!renderedEditable || renderedLoading}
                          data-screen-entry-review={''}
                          value={renderedSeason ?? ''}
                          onChange={($event) => {
                            season.value = fieldValue($event.currentTarget, 'number')
                          }}
                        />
                      </label>
                      <label data-screen-entry-review={''}>
                        {t('intakeEpisodes')}
                        <input
                          maxLength={2000}
                          disabled={!renderedEditable || renderedLoading}
                          data-screen-entry-review={''}
                          value={renderedEpisodesText ?? ''}
                          onChange={($event) => {
                            episodesText.value = $event.currentTarget.value
                          }}
                        />
                      </label>
                    </div>
                    <p className={'helper'} data-screen-entry-review={''}>
                      {t('intakeEpisodeHint')}
                    </p>
                    {!renderedValidEpisodes && renderedEpisodesText ? (
                      <p role={'alert'} className={'intake-validation'} data-screen-entry-review={''}>
                        {t('intakeInvalidEpisodes')}
                      </p>
                    ) : null}
                  </>
                ) : null}
                <button
                  type={'button'}
                  disabled={!renderedCanPreview}
                  onClick={($event) => {
                    forwardEvent(preview, $event)
                  }}
                  className={'button primary'}
                  data-screen-entry-review={''}
                >
                  {t('intakePreview')}
                </button>
              </section>
            ) : null}
            {renderedEntry.organization ? (
              <section aria-label={t('intakePreviewTitle')} className={'intake-preview'} data-screen-entry-review={''}>
                <h3 data-screen-entry-review={''}>{t('intakePreviewTitle')}</h3>
                <p className={'helper'} data-screen-entry-review={''}>
                  {t('intakePreviewHint')}
                </p>
                <OrganizationPreview plan={renderedEntry.organization} />
                {renderedPreviewStale || renderedPreviewFence !== decisionKey() ? (
                  <p className={'info-note'} data-screen-entry-review={''}>
                    {t('intakePreviewStale')}
                  </p>
                ) : null}
                {renderedEntry.state === 'ready' ? (
                  <>
                    <label className={'checkbox-label intake-consent'} data-screen-entry-review={''}>
                      <input
                        type={'checkbox'}
                        disabled={
                          !renderedActionable ||
                          !renderedSameSource ||
                          !renderedSourcesReliable ||
                          renderedPreviewFence !== decisionKey() ||
                          renderedEntry.organization.entries.some((file) => file.collision)
                        }
                        data-screen-entry-review={''}
                        checked={!!renderedApproved}
                        onChange={($event) => {
                          approved.value = $event.currentTarget.checked
                        }}
                      />
                      {t('intakeApproveExecution')}
                    </label>
                    <button
                      type={'button'}
                      disabled={!renderedCanExecute}
                      onClick={($event) => {
                        forwardEvent(execute, $event)
                      }}
                      className={'button primary'}
                      data-screen-entry-review={''}
                    >
                      {t('intakeExecute')}
                    </button>
                  </>
                ) : null}
              </section>
            ) : null}
            {renderedEntry.state === 'completed' || renderedEntry.library_item_ids.length ? (
              <section aria-label={t('intakeOutcome')} className={'intake-outcome'} data-screen-entry-review={''}>
                <h3 data-screen-entry-review={''}>{t('intakeOutcome')}</h3>
                <p className={'helper'} data-screen-entry-review={''}>
                  {t('intakeResultHint')}
                </p>
                {renderedEntry.library_item_ids.length ? (
                  <>
                    <h4 data-screen-entry-review={''}>{t('intakeLibraryItems')}</h4>
                    <ul data-screen-entry-review={''}>
                      {renderedEntry.library_item_ids.map((id) => (
                        <li key={id} data-screen-entry-review={''}>
                          <code data-screen-entry-review={''}>{id}</code>
                        </li>
                      ))}
                    </ul>
                  </>
                ) : (
                  <p className={'helper'} data-screen-entry-review={''}>
                    {t('intakeNoOutcome')}
                  </p>
                )}
              </section>
            ) : null}
            {renderedEntry.state === 'running' && renderedEntry.job_id ? (
              <div className={'intake-decisions'} data-screen-entry-review={''}>
                <p className={'helper'} data-screen-entry-review={''}>
                  {t('intakeJob')}
                  {': '}
                  {renderedEntry.job_id}
                </p>
                <button
                  type={'button'}
                  disabled={!renderedActionable || renderedCancelRequested}
                  onClick={($event) => {
                    forwardEvent(cancel, $event)
                  }}
                  className={'button secondary'}
                  data-screen-entry-review={''}
                >
                  {t(renderedCancelRequested ? 'intakeCancelling' : 'cancelJob')}
                </button>
              </div>
            ) : null}
            {!['running', 'completed'].includes(renderedEntry.state) ? (
              <section className={'intake-decisions'} data-screen-entry-review={''}>
                {['review', 'ready', 'skipped'].includes(renderedEntry.state) ? (
                  <>
                    <label className={'checkbox-label'} data-screen-entry-review={''}>
                      <input
                        type={'checkbox'}
                        disabled={!renderedActionable || !renderedSourcesReliable || !renderedCurrentSource}
                        data-screen-entry-review={''}
                        checked={!!renderedRetryApproved}
                        onChange={($event) => {
                          retryApproved.value = $event.currentTarget.checked
                        }}
                      />
                      {t('intakeApproveRetry')}
                    </label>
                    <button
                      type={'button'}
                      disabled={!renderedCanRetry}
                      onClick={() => {
                        decide('retry')
                      }}
                      className={'button secondary'}
                      data-screen-entry-review={''}
                    >
                      {t('intakeRetry')}
                    </button>
                  </>
                ) : null}
                {renderedEntry.state !== 'skipped' ? (
                  <>
                    <label className={'checkbox-label'} data-screen-entry-review={''}>
                      <input
                        type={'checkbox'}
                        disabled={!renderedActionable}
                        data-screen-entry-review={''}
                        checked={!!renderedSkipApproved}
                        onChange={($event) => {
                          skipApproved.value = $event.currentTarget.checked
                        }}
                      />
                      {t('intakeApproveSkip')}
                    </label>
                    <button
                      type={'button'}
                      disabled={!renderedCanSkip}
                      onClick={() => {
                        decide('skip')
                      }}
                      className={'button secondary'}
                      data-screen-entry-review={''}
                    >
                      {t('intakeSkip')}
                    </button>
                  </>
                ) : null}
              </section>
            ) : null}
          </>
        ) : null}
      </dialog>
    )
  }
})
export default EntryReview
