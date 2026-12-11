import {
  Badge,
  Button,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  Field,
  MessageBar,
  MessageBarBody,
  Select,
  Spinner,
  useRestoreFocusSource,
  useRestoreFocusTarget,
} from '@fluentui/react-components'
import { ArrowClockwiseRegular, DismissRegular, FolderOpenRegular, PlayRegular } from '@fluentui/react-icons'
import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { PlanReview } from '@/features/organization/PlanReview'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { PostprocessDetail, PostprocessOlderVersion, PostprocessTask } from '@/shared/api/generated'
import { localizedError, type TranslationKey } from '@/shared/i18n'
import './post-processing.css'

type Translate = (key: TranslationKey, values?: Record<string, string | number>) => string
const active = (record: PostprocessTask) => record.state === 'queued' || record.state === 'running'
const colors = {
  queued: 'informative',
  running: 'brand',
  review: 'warning',
  completed: 'success',
  skipped: 'subtle',
} as const
const filterLabels = { all: 'downloadAll', review: 'downloadReview', active: 'postprocessPending' } as const
const pageSize = 50

export function PostProcessing({
  revision,
  enabled,
  locale,
  t,
  settings,
  library,
  refresh,
}: {
  revision: number
  enabled: boolean
  locale: string
  t: Translate
  settings: () => void
  library: () => void
  refresh: () => void
}) {
  const heading = useId()
  const restore = useRestoreFocusTarget()
  const [records, setRecords] = useState<PostprocessTask[]>()
  const [detail, setDetail] = useState<PostprocessDetail>()
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState<unknown>()
  const [readError, setReadError] = useState<unknown>()
  const [filter, setFilter] = useState<keyof typeof filterLabels>('all')
  const [page, setPage] = useState(1)
  const selected = useRef<string | undefined>(undefined)
  const generation = useRef(0)
  const mounted = useRef(false)
  const inFlight = useRef(false)
  const refreshInFlight = useRef(false)
  const date = (value: string) => new Date(value).toLocaleString(locale)
  const backgroundWork = records?.some(active) ?? false
  const displayError = failure ?? readError

  const load = useCallback(async () => {
    if (!desktop) return
    const current = ++generation.current
    const id = selected.current
    try {
      const [result, opened] = await Promise.all([
        api({ type: 'postprocess_tasks' }),
        id ? api({ type: 'postprocess_detail', args: { id } }) : Promise.resolve(null),
      ])
      if (current !== generation.current) return
      setRecords(result)
      setReadError(undefined)
      if (opened && selected.current === id) setDetail(opened)
    } catch (error) {
      if (current === generation.current) setReadError(error)
    }
  }, [])

  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
      generation.current++
    }
  }, [])

  useEffect(() => {
    void load()
  }, [revision, load])

  useEffect(() => {
    if (!backgroundWork) return
    const timer = window.setInterval(async () => {
      if (document.hidden || inFlight.current || refreshInFlight.current) return
      refreshInFlight.current = true
      try {
        await load()
      } finally {
        refreshInFlight.current = false
      }
    }, 1500)
    return () => clearInterval(timer)
  }, [backgroundWork, load])

  async function task(work: () => Promise<unknown>, reload = true) {
    if (inFlight.current) return
    inFlight.current = true
    setBusy(true)
    setFailure(undefined)
    try {
      await work()
      if (mounted.current && reload) {
        await load()
        if (mounted.current) refresh()
      }
    } catch (error) {
      if (mounted.current) setFailure(error)
    } finally {
      inFlight.current = false
      if (mounted.current) setBusy(false)
    }
  }

  function close() {
    selected.current = undefined
    setDetail(undefined)
    setFailure(undefined)
  }

  function inspect(id: string) {
    void task(async () => {
      const result = await api({ type: 'postprocess_detail', args: { id } })
      if (mounted.current) {
        selected.current = id
        setDetail(result)
      }
    }, false)
  }

  function changeTask(operation: 'skip' | 'rebuild' | 'resume') {
    const id = selected.current
    if (!id) return
    void task(async () => {
      if (operation === 'skip') await api({ type: 'skip_postprocess', args: { id } })
      else await api({ type: 'retry_postprocess', args: { id, rebuild: operation === 'rebuild' } })
      if (mounted.current) close()
    })
  }

  function deleteVersion(version: PostprocessOlderVersion) {
    const id = selected.current
    if (!id) return
    void task(async () => {
      const { root_id, root_revision, path, revision } = version.deletion
      const current = await api({ type: 'postprocess_detail', args: { id } })
      const valid = current.older_versions?.some(
        (candidate) =>
          candidate.path === version.path &&
          candidate.replacement === version.replacement &&
          candidate.deletion.root_revision === root_revision &&
          candidate.deletion.revision === revision,
      )
      if (!valid) {
        if (mounted.current && selected.current === id) setDetail(current)
        throw { code: 'storage_changed' }
      }
      await api({
        type: 'delete_storage_entry',
        args: { request: { root_id, root_revision, path, revision, confirmed: true } },
      })
      if (mounted.current) close()
    })
  }

  const filtered = (records ?? []).filter(
    (record) => filter === 'all' || (filter === 'review' ? record.state === 'review' : active(record)),
  )
  const pages = Math.max(1, Math.ceil(filtered.length / pageSize))
  const currentPage = Math.min(page, pages)
  const visible = filtered.slice((currentPage - 1) * pageSize, currentPage * pageSize)

  return (
    <section className="postprocess-panel" aria-labelledby={heading}>
      <div className="postprocess-heading">
        <h2 id={heading}>{t('postprocessing')}</h2>
        <Button
          icon={<PlayRegular />}
          disabled={busy || !enabled || !desktop}
          onClick={() => void task(() => api({ type: 'run_postprocessing' }))}
        >
          {t('processCompleted')}
        </Button>
      </div>
      {!enabled && (
        <div className="postprocess-settings">
          <p>{t('postprocessOff')}</p>
          <Button appearance="subtle" onClick={settings}>
            {t('openSettings')}
          </Button>
        </div>
      )}
      {!detail && !!displayError && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{errorMessage(displayError)}</MessageBarBody>
        </MessageBar>
      )}
      {desktop && !records && !readError ? (
        <Spinner size="tiny" label={t('loading')} />
      ) : (
        <>
          {!!records?.length && (
            <Field className="postprocess-filter" label={t('postprocessFilter')}>
              <Select
                value={filter}
                onChange={(_, { value }) => {
                  setFilter(value as keyof typeof filterLabels)
                  setPage(1)
                }}
              >
                {(Object.keys(filterLabels) as (keyof typeof filterLabels)[]).map((value) => (
                  <option key={value} value={value}>
                    {t(filterLabels[value])}
                  </option>
                ))}
              </Select>
            </Field>
          )}
          {!!visible.length && (
            <ul className="postprocess-list">
              {visible.map((record) => (
                <li key={record.id} className="postprocess-row">
                  <div className="postprocess-summary">
                    <h3>{record.title}</h3>
                    <p>
                      {t(`postPhase_${record.phase}`)} ·{' '}
                      <time dateTime={record.updated_at}>{date(record.updated_at)}</time>
                    </p>
                    {!!record.scrapes.length && (
                      <p>
                        {t('postprocessScrapeProgress', {
                          completed: record.scrapes.filter((item) => item.completed).length,
                          total: record.scrapes.length,
                        })}
                      </p>
                    )}
                    {record.error_code && <p>{localizedError(record.error_code, t('postprocessReviewHint'))}</p>}
                  </div>
                  <div className="postprocess-row-actions">
                    {record.phase !== 'complete' && (
                      <Badge appearance="tint" color={colors[record.state]}>
                        {t(`postState_${record.state}`)}
                      </Badge>
                    )}
                    <Button {...restore} aria-haspopup="dialog" disabled={busy} onClick={() => inspect(record.id)}>
                      {t('postprocessInspect')}
                    </Button>
                    {record.state === 'running' && record.job_id && (
                      <Button
                        appearance="subtle"
                        disabled={busy}
                        onClick={() => {
                          const id = record.job_id
                          if (id) void task(() => api({ type: 'cancel_job', args: { id } }))
                        }}
                      >
                        {t('cancelJob')}
                      </Button>
                    )}
                    {record.phase !== 'organization' && (
                      <Button appearance="subtle" icon={<FolderOpenRegular />} onClick={library}>
                        {t('downloadOpenLibrary')}
                      </Button>
                    )}
                  </div>
                </li>
              ))}
            </ul>
          )}
          {!visible.length && !readError && <p className="postprocess-empty">{t('postprocessEmpty')}</p>}
          {pages > 1 && (
            <div className="postprocess-pagination">
              <Button disabled={currentPage <= 1} onClick={() => setPage(currentPage - 1)}>
                {t('previousPage')}
              </Button>
              <span>{t('libraryPage', { page: currentPage, pages })}</span>
              <Button disabled={currentPage >= pages} onClick={() => setPage(currentPage + 1)}>
                {t('nextPage')}
              </Button>
            </div>
          )}
        </>
      )}
      <ProcessingDetails
        detail={detail}
        error={displayError}
        busy={busy}
        enabled={enabled}
        t={t}
        close={close}
        changeTask={changeTask}
        deleteVersion={deleteVersion}
      />
    </section>
  )
}

function ProcessingDetails({
  detail,
  error,
  busy,
  enabled,
  t,
  close,
  changeTask,
  deleteVersion,
}: {
  detail?: PostprocessDetail
  error: unknown
  busy: boolean
  enabled: boolean
  t: Translate
  close: () => void
  changeTask: (operation: 'skip' | 'resume' | 'rebuild') => void
  deleteVersion: (version: PostprocessOlderVersion) => void
}) {
  const restore = useRestoreFocusSource()
  const cancel = useRef<HTMLButtonElement>(null)
  const rebuildButton = useRef<HTMLButtonElement>(null)
  const resumeButton = useRef<HTMLButtonElement>(null)
  const restoreRetry = useRef<'resume' | 'rebuild' | undefined>(undefined)
  const [confirmation, setConfirmation] = useState<'resume' | 'rebuild'>()
  const [version, setVersion] = useState<PostprocessOlderVersion>()
  const deleteTrigger = useRef<HTMLButtonElement | null>(null)
  const olderVersions = detail?.older_versions ?? []
  const review = detail?.task.state === 'review'
  const canSkip = review || detail?.task.state === 'queued'
  const retryLabel = confirmation === 'rebuild' ? 'postprocessRebuild' : 'postprocessResume'

  useEffect(() => {
    if (confirmation || version) {
      cancel.current?.focus()
    } else if (restoreRetry.current) {
      const trigger = restoreRetry.current === 'rebuild' ? rebuildButton : resumeButton
      restoreRetry.current = undefined
      trigger.current?.focus()
    } else if (deleteTrigger.current) {
      deleteTrigger.current.focus()
      deleteTrigger.current = null
    }
  }, [confirmation, version])

  function cancelRetry() {
    restoreRetry.current = confirmation
    setConfirmation(undefined)
  }

  function dismiss() {
    setConfirmation(undefined)
    setVersion(undefined)
    deleteTrigger.current = null
    close()
  }

  return (
    <Dialog
      open={!!detail}
      onOpenChange={(_, { open }) => {
        if (!open) {
          if (version) setVersion(undefined)
          else if (confirmation) cancelRetry()
          else dismiss()
        }
      }}
    >
      <DialogSurface {...restore} className="postprocess-dialog" backdrop={{ className: 'postprocess-backdrop' }}>
        <DialogBody>
          <DialogTitle
            action={<Button appearance="subtle" icon={<DismissRegular />} aria-label={t('close')} onClick={dismiss} />}
          >
            {t('postprocessInspect')}
          </DialogTitle>
          {detail && (
            <DialogContent>
              <div className="postprocess-task-title">
                <h3>{detail.task.title}</h3>
                {detail.task.phase !== 'complete' && (
                  <Badge appearance="tint" color={colors[detail.task.state]}>
                    {t(`postState_${detail.task.state}`)}
                  </Badge>
                )}
              </div>
              <p className="postprocess-task-phase">{t(`postPhase_${detail.task.phase}`)}</p>
              {!error && detail.task.error_code && (
                <MessageBar intent="warning">
                  <MessageBarBody>{localizedError(detail.task.error_code, t('postprocessReviewHint'))}</MessageBarBody>
                </MessageBar>
              )}
              {!!error && (
                <MessageBar intent="error" role="alert">
                  <MessageBarBody>{errorMessage(error)}</MessageBarBody>
                </MessageBar>
              )}
              {detail.organization && <PlanReview plan={detail.organization} t={t} />}
              {!!olderVersions.length && (
                <section className="postprocess-versions">
                  <h3>{t('postprocessOlderVersions')}</h3>
                  <ul>
                    {olderVersions.map((older) => (
                      <li key={older.path}>
                        <span>{older.path}</span>
                        <Button
                          size="small"
                          disabled={busy || !!version}
                          onClick={(event) => {
                            deleteTrigger.current = event.currentTarget
                            setVersion(older)
                          }}
                        >
                          {t('storageDelete')}
                        </Button>
                      </li>
                    ))}
                  </ul>
                </section>
              )}
              {detail.scrapes.length > 0 && (
                <section className="postprocess-scrapes" aria-label={t('scrapeMetadata')}>
                  <h3>{t('scrapeMetadata')}</h3>
                  <ul>
                    {detail.scrapes.flatMap((plan) =>
                      plan.entries.map((entry) => <li key={`${plan.id}:${entry.id}`}>{entry.path}</li>),
                    )}
                  </ul>
                </section>
              )}
              {!detail.organization && !detail.scrapes.length && !olderVersions.length && (
                <p className="postprocess-empty">{t('postprocessNoPreview')}</p>
              )}
            </DialogContent>
          )}
          {version ? (
            <DialogActions>
              <p className="postprocess-confirmation-text">
                <span>{t('storageDeletePrompt', { name: version.path })}</span>
                <br />
                <span>{t('postprocessKeepVersion', { path: version.replacement })}</span>
              </p>
              <Button ref={cancel} onClick={() => setVersion(undefined)}>
                {t('cancel')}
              </Button>
              <Button
                appearance="primary"
                disabled={busy}
                onClick={() => {
                  setVersion(undefined)
                  deleteVersion(version)
                }}
              >
                {t('postprocessDeleteVersion')}
              </Button>
            </DialogActions>
          ) : confirmation ? (
            <DialogActions>
              <p className="postprocess-confirmation-text">
                {t(confirmation === 'rebuild' ? 'postprocessRebuildConfirm' : 'postprocessResumeConfirm')}
              </p>
              <Button ref={cancel} onClick={cancelRetry}>
                {t('cancel')}
              </Button>
              <Button
                appearance="primary"
                disabled={busy || !enabled}
                onClick={() => {
                  setConfirmation(undefined)
                  changeTask(confirmation)
                }}
              >
                {t(retryLabel)}
              </Button>
            </DialogActions>
          ) : (
            canSkip && (
              <DialogActions>
                <Button appearance="subtle" disabled={busy} onClick={() => changeTask('skip')}>
                  {t('postprocessSkip')}
                </Button>
                {review && (
                  <>
                    <Button
                      ref={rebuildButton}
                      icon={<ArrowClockwiseRegular />}
                      disabled={busy || !enabled}
                      onClick={() => setConfirmation('rebuild')}
                    >
                      {t('postprocessRebuild')}
                    </Button>
                    <Button
                      ref={resumeButton}
                      appearance="primary"
                      disabled={busy || !enabled}
                      onClick={() => setConfirmation('resume')}
                    >
                      {t('postprocessResume')}
                    </Button>
                  </>
                )}
              </DialogActions>
            )
          )}
        </DialogBody>
      </DialogSurface>
    </Dialog>
  )
}
