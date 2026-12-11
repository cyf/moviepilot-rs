import {
  Badge,
  Button,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  MessageBar,
  MessageBarBody,
  Spinner,
  useRestoreFocusSource,
} from '@fluentui/react-components'
import { ArrowClockwiseRegular, DismissRegular } from '@fluentui/react-icons'
import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { Download, DownloadRemovalPage, DownloadRemovalPreview } from '@/shared/api/generated'
import { localizedError, type TranslationKey } from '@/shared/i18n'
import { blankConsent, RemovalOptions } from './RemovalOptions'
import './download-removal.css'

type Translate = (key: TranslationKey, values?: Record<string, string | number>) => string
export type RemovalCandidate = { download: Download; downloaderId: string; routed: boolean }
const colors = { removing: 'informative', review: 'warning', removed: 'success', failed: 'danger' } as const
const discard = (id: string) => api({ type: 'discard_download_removal', args: { preview_id: id } }).catch(() => {})

export function DownloadRemoval({
  revision,
  candidate,
  dismiss,
  busyChange,
  refresh,
  locale,
  t,
}: {
  revision: number
  candidate: RemovalCandidate | null
  dismiss: () => void
  busyChange: (busy: boolean) => void
  refresh: () => void
  locale: string
  t: Translate
}) {
  const heading = useId()
  const [history, setHistory] = useState<DownloadRemovalPage>({ items: [], page: 1, total: 0 })
  const [loading, setLoading] = useState(true)
  const [failure, setFailure] = useState<unknown>()
  const [checking, setChecking] = useState<string>()
  const historyRequest = useRef(0)
  const historyPage = useRef(1)
  const checkInFlight = useRef(false)
  const mounted = useRef(false)
  const pages = Math.max(1, Math.ceil(history.total / 20))

  const load = useCallback(async (page = historyPage.current) => {
    const request = ++historyRequest.current
    setLoading(true)
    setFailure(undefined)
    try {
      const result = await api({ type: 'download_removals', args: { page } })
      if (request === historyRequest.current) {
        historyPage.current = result.page ?? 1
        setHistory({ items: result.items ?? [], page: historyPage.current, total: result.total ?? 0 })
      }
    } catch (error) {
      if (request === historyRequest.current) setFailure(error)
    } finally {
      if (request === historyRequest.current) setLoading(false)
    }
  }, [])

  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
      historyRequest.current++
    }
  }, [])

  useEffect(() => {
    void load()
  }, [revision, load])

  async function check(id: string) {
    if (checkInFlight.current || candidate) return
    checkInFlight.current = true
    busyChange(true)
    setChecking(id)
    setFailure(undefined)
    try {
      await api({ type: 'check_download_removal', args: { id } })
      if (!mounted.current) return
      await load()
      if (mounted.current) refresh()
    } catch (error) {
      if (mounted.current) setFailure(error)
    } finally {
      checkInFlight.current = false
      if (mounted.current) {
        busyChange(false)
        setChecking(undefined)
      }
    }
  }

  return (
    <section className="removal-history" aria-labelledby={heading}>
      <div className="removal-heading">
        <h2 id={heading}>{t('downloadRemovalHistory')}</h2>
        <Button appearance="subtle" icon={<ArrowClockwiseRegular />} disabled={loading} onClick={() => void load()}>
          {t('refresh')}
        </Button>
      </div>
      {!!failure && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{errorMessage(failure)}</MessageBarBody>
        </MessageBar>
      )}
      {loading && <Spinner size="tiny" label={t('loading')} />}
      {history.items.length > 0 ? (
        <ul className="removal-records">
          {history.items.map((item) => (
            <li key={item.id} className="removal-record">
              <div className="removal-record-summary">
                <h3>{item.download.name}</h3>
                <p>
                  {t(item.delete_files ? 'downloadRemovalDeleteRequested' : 'downloadRemovalKeepFiles')} ·{' '}
                  <time dateTime={item.created_at}>{new Date(item.created_at).toLocaleString(locale)}</time>
                </p>
                <code>{item.download.hash}</code>
                {item.error_code && <p>{localizedError(item.error_code, t('errorServiceResponse'))}</p>}
              </div>
              <div className="removal-record-actions">
                <Badge color={colors[item.state]} appearance="tint">
                  {t(`downloadRemovalState_${item.state}`)}
                </Badge>
                {(item.state === 'removing' || item.state === 'review') && (
                  <Button
                    icon={checking === item.id ? <Spinner size="tiny" /> : <ArrowClockwiseRegular />}
                    disabled={!!checking || !!candidate}
                    onClick={() => void check(item.id)}
                  >
                    {t('downloadRemovalCheck')}
                  </Button>
                )}
              </div>
            </li>
          ))}
        </ul>
      ) : (
        !loading && !failure && <p className="removal-empty">{t('downloadRemovalEmpty')}</p>
      )}
      {pages > 1 && (
        <div className="removal-pages">
          <Button disabled={loading || history.page <= 1} onClick={() => void load(history.page - 1)}>
            {t('previousPage')}
          </Button>
          <span>{t('browsePage', { page: history.page, pages })}</span>
          <Button disabled={loading || history.page >= pages} onClick={() => void load(history.page + 1)}>
            {t('nextPage')}
          </Button>
        </div>
      )}
      <RemovalDialog
        candidate={candidate}
        dismiss={dismiss}
        busyChange={busyChange}
        t={t}
        onSubmitted={async (success) => {
          await load(1)
          if (success && mounted.current) refresh()
        }}
      />
    </section>
  )
}

function RemovalDialog({
  candidate,
  dismiss,
  busyChange,
  t,
  onSubmitted,
}: {
  candidate: RemovalCandidate | null
  dismiss: () => void
  busyChange: (busy: boolean) => void
  t: Translate
  onSubmitted: (success: boolean) => Promise<void>
}) {
  const restore = useRestoreFocusSource()
  const [preview, setPreview] = useState<DownloadRemovalPreview>()
  const [failure, setFailure] = useState<unknown>()
  const [attempt, setAttempt] = useState(0)
  const [reading, setReading] = useState(false)
  const [writing, setWriting] = useState(false)
  const [consent, setConsent] = useState(blankConsent)
  const writeInFlight = useRef(false)
  const consumed = useRef<string | undefined>(undefined)
  const mounted = useRef(false)
  const download = preview?.download ?? candidate?.download
  const busy = reading || writing

  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
    }
  }, [])

  useEffect(() => {
    setPreview(undefined)
    setConsent(blankConsent)
    setFailure(undefined)
    if (!candidate) return
    const {
      download: { hash },
      routed,
      downloaderId,
    } = candidate
    let closed = false
    let received: string | undefined
    setReading(true)
    busyChange(true)
    const request = routed
      ? api({ type: 'preview_download_removal_on', args: { hash, downloader_id: downloaderId } })
      : api({ type: 'preview_download_removal', args: { hash } })
    void request
      .then(
        (result) => {
          received = result.id
          if (closed) void discard(result.id)
          else setPreview(result)
        },
        (error: unknown) => {
          if (!closed) setFailure(error)
        },
      )
      .finally(() => {
        if (!closed) {
          setReading(false)
          busyChange(false)
        }
      })
    return () => {
      closed = true
      if (received && consumed.current !== received) void discard(received)
    }
  }, [candidate, attempt, busyChange])

  async function submit() {
    if (!preview || failure || !consent.torrent || (consent.deleteFiles && !consent.files) || writeInFlight.current)
      return
    writeInFlight.current = true
    setWriting(true)
    busyChange(true)
    try {
      await api({
        type: 'confirm_download_removal',
        args: {
          preview_id: preview.id,
          delete_files: consent.deleteFiles,
          confirmed: consent.torrent,
          confirmed_files: consent.files,
        },
      })
      consumed.current = preview.id
      if (!mounted.current) return
      dismiss()
      await onSubmitted(true)
    } catch (error) {
      if (mounted.current) {
        setFailure(error)
        await onSubmitted(false)
      }
    } finally {
      writeInFlight.current = false
      if (mounted.current) {
        setWriting(false)
        busyChange(false)
      }
    }
  }

  function close() {
    if (!busy && !writeInFlight.current) dismiss()
  }

  return (
    <Dialog
      open={!!candidate}
      onOpenChange={(_, { open }) => {
        if (!open) close()
      }}
    >
      <DialogSurface {...restore} className="removal-dialog" backdrop={{ className: 'removal-backdrop' }}>
        <DialogBody>
          <DialogTitle
            action={
              <Button
                appearance="subtle"
                icon={<DismissRegular />}
                aria-label={t('close')}
                disabled={busy}
                onClick={close}
              />
            }
          >
            {t('downloadRemovalTitle')}
          </DialogTitle>
          <DialogContent className="removal-content">
            {download && (
              <div className="removal-subject">
                <h3>{download.name}</h3>
                <code>{download.hash}</code>
              </div>
            )}
            {busy && <Spinner size="tiny" label={t('working')} />}
            {!!failure && (
              <>
                <MessageBar intent="error" role="alert">
                  <MessageBarBody>{errorMessage(failure)}</MessageBarBody>
                </MessageBar>
                <div>
                  <Button
                    appearance="subtle"
                    icon={<ArrowClockwiseRegular />}
                    disabled={busy}
                    onClick={() => setAttempt((number) => number + 1)}
                  >
                    {t('downloadRemovalReload')}
                  </Button>
                </div>
              </>
            )}
            {preview && (
              <RemovalOptions
                consent={consent}
                update={setConsent}
                busy={busy}
                deleteSupported={preview.delete_files_supported}
                local={!!preview.local_source_path}
                confirmation={t('downloadRemovalConfirm', { name: preview.download.name })}
                t={t}
              >
                <dl className="removal-paths">
                  <dt>{t('downloadRemovalPath')}</dt>
                  <dd>
                    <code>{preview.download.content_path || t('downloadRemovalUnknownPath')}</code>
                  </dd>
                  {consent.deleteFiles && preview.local_source_path && (
                    <>
                      <dt>{t('downloadRemovalLocalPath')}</dt>
                      <dd>
                        <code>{preview.local_source_path}</code>
                      </dd>
                    </>
                  )}
                </dl>
              </RemovalOptions>
            )}
          </DialogContent>
          <DialogActions>
            <Button disabled={busy} onClick={close}>
              {t('cancel')}
            </Button>
            <Button
              appearance="primary"
              disabled={busy || !preview || !!failure || !consent.torrent || (consent.deleteFiles && !consent.files)}
              onClick={() => void submit()}
            >
              {t(consent.deleteFiles ? 'downloadRemovalSubmitFiles' : 'downloadRemovalSubmit')}
            </Button>
          </DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  )
}
