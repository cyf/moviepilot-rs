import { FolderInput, LoaderCircle, Plus, RefreshCw, ScanLine, Square } from 'lucide-react'
import { api, desktop } from '@/shared/api/client'
import type { IntakeEntry, IntakePage, IntakeSource, IntakeState, Job } from '@/shared/api/generated'
import { fieldValue, forwardEvent, joinClasses, optionValue } from '@/shared/form-controls'
import { messageText, stateKeys } from '@/shared/i18n'
import { displayPath } from '@/shared/path'
import EntryReview from './EntryReview'
import { intakeError } from './errors'
import SourceEditor from './SourceEditor'
import './IntakePanel.css'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'

const IntakePanel = component<{ active: boolean; revision: number }>((scope, props) => {
  const { t, locale } = desktopStrings()
  const sources = observableState<IntakeSource[]>([])
  const history = observableState<IntakePage | null>(null)
  const sourceFailure = observableState<unknown>(null)
  const historyFailure = observableState<unknown>(null)
  const actionFailure = observableState<unknown>(null)
  const notice = observableState(false)
  const scanJobs = observableState<Job[]>([])
  const jobFailure = observableState<unknown>(null)
  const cancellationRequested = observableState<string[]>([])
  const sourceLoading = observableState(false)
  const historyLoading = observableState(false)
  const scanning = observableState(false)
  const editorBusy = observableState(false)
  const detailBusy = observableState(false)
  const editing = observableState(false)
  const editingId = observableState<string | null>(null)
  const editorKey = observableState(0)
  const selectedId = observableState<string | null>(null)
  const detailRevision = observableState(0)
  const sourceFilter = observableState('')
  const stateFilter = observableState<IntakeState | ''>('')
  const attemptedPage = observableState(1)
  const importExisting = observableState<Record<string, boolean>>({})
  const states: IntakeState[] = ['baseline', 'settling', 'review', 'ready', 'running', 'completed', 'skipped']
  const busy = derived(() => scanning.value || editorBusy.value || detailBusy.value)
  const currentSource = derived(() => sources.value.find((source) => source.id === editingId.value) ?? null)
  let sourceVersion = 0
  let historyVersion = 0
  let jobsVersion = 0
  let disposed = false
  let refreshQueued = false
  let timer: ReturnType<typeof setTimeout> | undefined
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  const activeJob = (job: Job) => ['queued', 'pending', 'running'].includes(job.state)
  const sourceName = (id: string) => sources.value.find((source) => source.id === id)?.name ?? id
  const jobDetail = (job: Job) =>
    job.localized_detail?.kind === 'error'
      ? intakeError(job.localized_detail, t)
      : messageText(job.detail, job.localized_detail)
  function clearPoll() {
    if (timer !== undefined) clearTimeout(timer)
    timer = undefined
  }
  function schedulePoll() {
    clearPoll()
    if (disposed || !props.active) return
    if (
      selectedId.value ||
      scanJobs.value.some(activeJob) ||
      sources.value.some((source) => source.monitoring_enabled) ||
      history.value?.items.some((entry) => ['settling', 'running'].includes(entry.state))
    ) {
      timer = setTimeout(() => {
        if (document.hidden) schedulePoll()
        else void refresh()
      }, 2500)
    }
  }
  async function loadJobs() {
    const version = ++jobsVersion
    try {
      const result = await api({ type: 'jobs' })
      if (disposed || version !== jobsVersion) return
      if (!Array.isArray(result)) throw new Error(t('intakeUnavailable'))
      scanJobs.value = result.filter((job) => job.kind === 'intake_scan').slice(0, 5)
      jobFailure.value = null
      cancellationRequested.value = cancellationRequested.value.filter((id) =>
        scanJobs.value.some((job) => job.id === id && activeJob(job)),
      )
    } catch (error) {
      if (!disposed && version === jobsVersion) jobFailure.value = error
    }
  }
  async function loadSources() {
    const version = ++sourceVersion
    sourceLoading.value = true
    try {
      const result = await api({ type: 'intake_sources' })
      if (disposed || version !== sourceVersion) return
      if (!Array.isArray(result) || result.some((source) => !source.id || !source.revision))
        throw new Error(t('intakeUnavailable'))
      sources.value = result
      sourceFailure.value = null
    } catch (error) {
      if (!disposed && version === sourceVersion) sourceFailure.value = error
    } finally {
      if (!disposed && version === sourceVersion) sourceLoading.value = false
    }
  }
  async function loadHistory(page = attemptedPage.value) {
    const version = ++historyVersion
    attemptedPage.value = page
    historyLoading.value = true
    try {
      const result = await api({
        type: 'intake_entries',
        args: {
          request: { source_id: sourceFilter.value || null, state: stateFilter.value || null, page, page_size: 20 },
        },
      })
      if (disposed || version !== historyVersion) return
      if (!Array.isArray(result?.items)) throw new Error(t('intakeUnavailable'))
      if (page > Math.max(1, result.pages)) {
        await loadHistory(Math.max(1, result.pages))
        return
      }
      history.value = result
      historyFailure.value = null
    } catch (error) {
      if (!disposed && version === historyVersion) historyFailure.value = error
    } finally {
      if (!disposed && version === historyVersion) historyLoading.value = false
    }
  }
  async function refresh() {
    if (disposed || !props.active || !desktop) return
    if (busy.value) {
      refreshQueued = true
      return
    }
    clearPoll()
    refreshQueued = false
    await Promise.allSettled([loadSources(), loadHistory(), loadJobs()])
    if (!disposed) {
      detailRevision.value++
      schedulePoll()
    }
  }
  function edit(source: IntakeSource | null) {
    if (busy.value || editing.value) return
    editingId.value = source?.id ?? null
    editorKey.value++
    editing.value = true
    actionFailure.value = null
  }
  function saved(source: IntakeSource) {
    sourceVersion++
    sourceLoading.value = false
    const index = sources.value.findIndex((item) => item.id === source.id)
    if (index < 0) sources.value = [...sources.value, source]
    else sources.value = sources.value.map((item) => (item.id === source.id ? source : item))
    editingId.value = source.id
    sourceFailure.value = null
    detailRevision.value++
    schedulePoll()
  }
  function deleted() {
    editing.value = false
    if (sourceFilter.value === editingId.value) sourceFilter.value = ''
    editingId.value = null
    refreshQueued = true
  }
  async function scan(source: IntakeSource) {
    if (!desktop || busy.value || sourceLoading.value || sourceFailure.value) return
    clearPoll()
    scanning.value = true
    jobsVersion++
    actionFailure.value = null
    notice.value = false
    try {
      const job = await api({
        type: 'start_intake_scan',
        args: { request: { source_id: source.id, import_existing: !!importExisting.value[source.id] } },
      })
      if (!disposed) {
        scanJobs.value = [job, ...scanJobs.value.filter((item) => item.id !== job.id)].slice(0, 5)
        notice.value = true
      }
    } catch (error) {
      if (!disposed) actionFailure.value = error
    } finally {
      if (!disposed) {
        scanning.value = false
        await refresh()
      }
    }
  }
  async function cancelScan(job: Job) {
    if (busy.value || !activeJob(job) || cancellationRequested.value.includes(job.id)) return
    scanning.value = true
    jobsVersion++
    actionFailure.value = null
    try {
      await api({ type: 'cancel_job', args: { id: job.id } })
      if (!disposed) cancellationRequested.value.push(job.id)
    } catch (error) {
      if (!disposed) actionFailure.value = error
    } finally {
      if (!disposed) {
        scanning.value = false
        await refresh()
      }
    }
  }
  function inspect(entry: IntakeEntry) {
    if (!busy.value) selectedId.value = entry.id
  }
  scope.watch([sourceFilter, stateFilter], () => {
    if (desktop && props.active) void loadHistory(1)
  })
  scope.watch(
    () => [props.active, props.revision],
    () => {
      if (props.active) void refresh()
      else {
        clearPoll()
        sourceVersion++
        historyVersion++
        jobsVersion++
      }
    },
    { immediate: true },
  )
  scope.watch(busy, (value) => {
    if (!value && refreshQueued) void refresh()
  })
  scope.dispose(() => {
    disposed = true
    sourceVersion++
    historyVersion++
    jobsVersion++
    clearPoll()
  })
  return () => {
    const renderedBusy = busy.value
    const renderedSourceLoading = sourceLoading.value
    const renderedHistoryLoading = historyLoading.value
    const renderedEditing = editing.value
    const renderedSourceFailure = sourceFailure.value
    const renderedSources = sources.value
    const renderedImportExisting = importExisting.value
    const renderedEditorKey = editorKey.value
    const renderedCurrentSource = currentSource.value
    const renderedScanning = scanning.value
    const renderedDetailBusy = detailBusy.value
    const renderedActionFailure = actionFailure.value
    const renderedNotice = notice.value
    const renderedJobFailure = jobFailure.value
    const renderedScanJobs = scanJobs.value
    const renderedCancellationRequested = cancellationRequested.value
    const renderedSourceFilter = sourceFilter.value
    const renderedStateFilter = stateFilter.value
    const renderedHistory = history.value
    const renderedHistoryFailure = historyFailure.value
    const renderedSelectedId = selectedId.value
    const renderedRevision = props.revision
    const renderedDetailRevision = detailRevision.value
    return (
      <section aria-label={t('intakeTitle')} className={'intake-panel'} data-screen-intake-panel={''}>
        <div className={'section-heading intake-heading'} data-screen-intake-panel={''}>
          <div data-screen-intake-panel={''}>
            <h2 data-screen-intake-panel={''}>{t('intakeTitle')}</h2>
            <p className={'helper'} data-screen-intake-panel={''}>
              {t('intakeHint')}
            </p>
          </div>
          <button
            type={'button'}
            disabled={!desktop || renderedBusy || renderedSourceLoading || renderedHistoryLoading}
            onClick={($event) => {
              forwardEvent(refresh, $event)
            }}
            className={'button secondary'}
            data-screen-intake-panel={''}
          >
            <RefreshCw size={15} />
            {t('intakeRefresh')}
          </button>
        </div>
        <p className={'info-note'} data-screen-intake-panel={''}>
          {t('intakePreserveHint')}
        </p>
        <p className={'helper intake-stability'} data-screen-intake-panel={''}>
          {t('intakeStabilityHint')}
        </p>
        <div className={'section-heading intake-heading'} data-screen-intake-panel={''}>
          <h3 data-screen-intake-panel={''}>{t('intakeSources')}</h3>
          <button
            type={'button'}
            disabled={!desktop || renderedBusy || renderedEditing || renderedSourceLoading || !!renderedSourceFailure}
            onClick={() => {
              edit(null)
            }}
            className={'button primary small-button'}
            data-screen-intake-panel={''}
          >
            <Plus size={15} />
            {t('intakeAddSource')}
          </button>
        </div>
        {renderedSourceLoading && !renderedSources.length ? (
          <p role={'status'} className={'loading-line'} data-screen-intake-panel={''}>
            <LoaderCircle size={15} className={'spin'} />
            {t('loading')}
          </p>
        ) : null}
        {renderedSourceFailure ? (
          <p role={'alert'} className={'error-banner'} data-screen-intake-panel={''}>
            {intakeError(renderedSourceFailure, t)}
          </p>
        ) : null}
        {renderedSources.length ? (
          <div className={'intake-source-grid'} data-screen-intake-panel={''}>
            {renderedSources.map((source) => (
              <article
                key={source.id}
                data-source-id={source.id}
                className={'panel intake-source-card'}
                data-screen-intake-panel={''}
              >
                <h4 data-screen-intake-panel={''}>
                  <FolderInput size={17} />
                  {source.name}
                </h4>
                <p className={'intake-path'} data-screen-intake-panel={''}>
                  {displayPath(source.source_path)}
                </p>
                <p className={'helper'} data-screen-intake-panel={''}>
                  {t('intakeDestination')}
                </p>
                <p className={'intake-path'} data-screen-intake-panel={''}>
                  {displayPath(source.destination_path)}
                </p>
                <div className={'intake-badges'} data-screen-intake-panel={''}>
                  <span className={'badge'} data-screen-intake-panel={''}>
                    {t(source.monitoring_enabled ? 'intakeMonitoringOn' : 'intakeMonitoringOff')}
                  </span>
                  <span className={'badge'} data-screen-intake-panel={''}>
                    {t(source.auto_organize ? 'intakeAutomaticOn' : 'intakeAutomaticOff')}
                  </span>
                </div>
                <label className={'checkbox-label'} data-screen-intake-panel={''}>
                  <input
                    type={'checkbox'}
                    disabled={renderedBusy}
                    data-screen-intake-panel={''}
                    checked={!!renderedImportExisting[source.id]}
                    onChange={($event) => {
                      renderedImportExisting[source.id] = $event.currentTarget.checked
                    }}
                  />{' '}
                  {t('intakeIncludeExisting')}
                </label>
                <div className={'intake-actions'} data-screen-intake-panel={''}>
                  <button
                    type={'button'}
                    disabled={renderedBusy || renderedSourceLoading || !!renderedSourceFailure}
                    onClick={() => {
                      scan(source)
                    }}
                    className={'button secondary small-button'}
                    data-screen-intake-panel={''}
                  >
                    <ScanLine size={15} />
                    {t('intakeScan')}
                  </button>
                  <button
                    type={'button'}
                    disabled={renderedBusy || renderedEditing || renderedSourceLoading || !!renderedSourceFailure}
                    onClick={() => {
                      edit(source)
                    }}
                    className={'text-button'}
                    data-screen-intake-panel={''}
                  >
                    {t('intakeEditSource')}
                  </button>
                </div>
              </article>
            ))}
          </div>
        ) : !renderedSourceLoading && !renderedSourceFailure ? (
          <p className={'helper'} data-screen-intake-panel={''}>
            {t('intakeNoSources')}
          </p>
        ) : null}
        <p className={'helper'} data-screen-intake-panel={''}>
          {t('intakeManualHint')}
        </p>
        {renderedEditing ? (
          <SourceEditor
            key={renderedEditorKey}
            source={renderedCurrentSource}
            disabled={renderedScanning || renderedDetailBusy}
            onBusy={($event) => {
              editorBusy.value = $event
            }}
            onSaved={saved}
            onDeleted={deleted}
            onCancel={() => {
              editing.value = false
            }}
          />
        ) : null}
        {renderedActionFailure ? (
          <p role={'alert'} className={'error-banner'} data-screen-intake-panel={''}>
            {intakeError(renderedActionFailure, t)}
          </p>
        ) : null}
        {renderedNotice ? (
          <p role={'status'} className={'info-note'} data-screen-intake-panel={''}>
            {t('intakeScanAccepted')}
          </p>
        ) : null}
        {renderedJobFailure ? (
          <p role={'alert'} className={'error-banner'} data-screen-intake-panel={''}>
            {intakeError(renderedJobFailure, t)}
          </p>
        ) : null}
        {renderedScanJobs.length ? (
          <section
            aria-label={t('intakeScanHistory')}
            className={'panel intake-scan-jobs'}
            data-screen-intake-panel={''}
          >
            <h3 data-screen-intake-panel={''}>{t('intakeScanHistory')}</h3>
            {renderedScanJobs.map((job) => (
              <article key={job.id} className={'intake-scan-job'} data-screen-intake-panel={''}>
                <div className={'intake-entry-info'} data-screen-intake-panel={''}>
                  <h4 data-screen-intake-panel={''}>{job.title}</h4>
                  <p className={'helper'} data-screen-intake-panel={''}>
                    {jobDetail(job)}
                  </p>
                  {renderedCancellationRequested.includes(job.id) ? (
                    <p role={'status'} className={'helper'} data-screen-intake-panel={''}>
                      {t('intakeCancelling')}
                    </p>
                  ) : null}
                </div>
                <span className={joinClasses('badge', job.state)} data-screen-intake-panel={''}>
                  {stateKeys[job.state] ? t(stateKeys[job.state]) : job.state}
                </span>
                {activeJob(job) ? (
                  <button
                    type={'button'}
                    aria-label={t('cancelJob')}
                    disabled={renderedBusy || renderedCancellationRequested.includes(job.id)}
                    onClick={() => {
                      cancelScan(job)
                    }}
                    className={'icon-button'}
                    data-screen-intake-panel={''}
                  >
                    <Square size={15} />
                  </button>
                ) : null}
              </article>
            ))}
          </section>
        ) : null}
        <div className={'section-heading intake-heading intake-history-heading'} data-screen-intake-panel={''}>
          <h3 data-screen-intake-panel={''}>{t('intakeHistory')}</h3>
          <div className={'intake-filters'} data-screen-intake-panel={''}>
            <label data-screen-intake-panel={''}>
              {t('intakeSourceFolder')}
              <select
                disabled={renderedBusy}
                data-screen-intake-panel={''}
                value={renderedSourceFilter ?? ''}
                onChange={($event) => {
                  sourceFilter.value = fieldValue($event.currentTarget, 'text')
                }}
              >
                <option value={''} data-screen-intake-panel={''}>
                  {t('intakeAllSources')}
                </option>
                {renderedSources.map((source) => (
                  <option key={source.id} data-screen-intake-panel={''} {...optionValue(source.id)}>
                    {source.name}
                  </option>
                ))}
              </select>
            </label>
            <label data-screen-intake-panel={''}>
              {t('intakeStatus')}
              <select
                disabled={renderedBusy}
                data-screen-intake-panel={''}
                value={renderedStateFilter ?? ''}
                onChange={($event) => {
                  stateFilter.value = fieldValue($event.currentTarget, 'text')
                }}
              >
                <option value={''} data-screen-intake-panel={''}>
                  {t('intakeAllStates')}
                </option>
                {states.map((state) => (
                  <option key={state} data-screen-intake-panel={''} {...optionValue(state)}>
                    {t(`intakeState_${state}`)}
                  </option>
                ))}
              </select>
            </label>
          </div>
        </div>
        {renderedHistoryLoading && !renderedHistory ? (
          <p role={'status'} className={'loading-line'} data-screen-intake-panel={''}>
            <LoaderCircle size={15} className={'spin'} />
            {t('loading')}
          </p>
        ) : null}
        {renderedHistoryFailure ? (
          <p role={'alert'} className={'error-banner'} data-screen-intake-panel={''}>
            {intakeError(renderedHistoryFailure, t)}
          </p>
        ) : null}
        {renderedHistory?.items.length ? (
          <div aria-busy={renderedHistoryLoading} className={'panel intake-history'} data-screen-intake-panel={''}>
            {renderedHistory.items.map((entry) => (
              <article
                key={entry.id}
                data-entry-id={entry.id}
                data-state={entry.state}
                className={'intake-entry'}
                data-screen-intake-panel={''}
              >
                <div className={'intake-entry-info'} data-screen-intake-panel={''}>
                  <h4 data-screen-intake-panel={''}>
                    {entry.media?.title || entry.recognition.title || displayPath(entry.path)}
                  </h4>
                  <p className={'intake-path'} data-screen-intake-panel={''}>
                    {displayPath(entry.path)}
                  </p>
                  <p className={'helper'} data-screen-intake-panel={''}>
                    {sourceName(entry.source_id)}
                    {' · '}
                    {date(entry.updated_at)}
                  </p>
                  {entry.error ? (
                    <p className={'intake-entry-error'} data-screen-intake-panel={''}>
                      {intakeError(entry.error, t)}
                    </p>
                  ) : null}
                </div>
                <span
                  className={joinClasses('badge', entry.error ? 'failed' : entry.state)}
                  data-screen-intake-panel={''}
                >
                  {t(`intakeState_${entry.state}`)}
                </span>
                <button
                  type={'button'}
                  disabled={renderedBusy}
                  onClick={() => {
                    inspect(entry)
                  }}
                  className={'button secondary small-button'}
                  data-screen-intake-panel={''}
                >
                  {t('intakeInspect')}
                </button>
              </article>
            ))}
          </div>
        ) : renderedHistory && !renderedHistoryFailure ? (
          <p className={'helper'} data-screen-intake-panel={''}>
            {t('intakeEmpty')}
          </p>
        ) : null}
        {renderedHistory && renderedHistory.pages > 1 ? (
          <nav aria-label={t('intakeHistory')} className={'library-pagination'} data-screen-intake-panel={''}>
            <button
              type={'button'}
              disabled={renderedBusy || renderedHistoryLoading || renderedHistory.page <= 1}
              onClick={() => {
                loadHistory(renderedHistory.page - 1)
              }}
              className={'button secondary'}
              data-screen-intake-panel={''}
            >
              {t('previousPage')}
            </button>
            <span data-screen-intake-panel={''}>
              {t('browsePage', { page: renderedHistory.page, pages: renderedHistory.pages })}
            </span>
            <button
              type={'button'}
              disabled={renderedBusy || renderedHistoryLoading || renderedHistory.page >= renderedHistory.pages}
              onClick={() => {
                loadHistory(renderedHistory.page + 1)
              }}
              className={'button secondary'}
              data-screen-intake-panel={''}
            >
              {t('nextPage')}
            </button>
          </nav>
        ) : null}
        {renderedSelectedId ? (
          <EntryReview
            key={renderedSelectedId}
            id={renderedSelectedId}
            sources={renderedSources}
            sourcesReliable={!renderedSourceFailure && !renderedSourceLoading}
            revision={renderedRevision + renderedDetailRevision}
            onBusy={($event) => {
              detailBusy.value = $event
            }}
            onChanged={() => {
              refreshQueued = true
            }}
            onClose={() => {
              selectedId.value = null
              detailBusy.value = false
              schedulePoll()
            }}
          />
        ) : null}
      </section>
    )
  }
})
export default IntakePanel
