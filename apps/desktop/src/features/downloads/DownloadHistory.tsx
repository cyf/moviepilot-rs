import {
  Badge,
  Button,
  Card,
  Field,
  MessageBar,
  MessageBarBody,
  Select,
  Spinner,
  Text,
  useRestoreFocusTarget,
} from '@fluentui/react-components'
import { ArrowSyncRegular, DeleteRegular, FolderOpenRegular, LinkRegular } from '@fluentui/react-icons'
import { useId, useLayoutEffect, useRef, useState } from 'react'
import { ClassificationDetails } from '@/features/classification/ClassificationDetails'
import { api, errorMessage } from '@/shared/api/client'
import type {
  Download,
  DownloaderConnections,
  DownloadTask,
  DownloadHistory as History,
  Media,
} from '@/shared/api/generated'
import { localizedError, type TranslationKey } from '@/shared/i18n'
import { displayPath } from '@/shared/path'
import './download-history.css'

type Props = {
  history: History
  downloads: Download[]
  connections: DownloaderConnections['instances']
  locale: string
  t: (key: TranslationKey, values?: Record<string, string | number>) => string
  refresh: () => void
  library: () => void
  organize: (selection: { download: Download; media: Media | null; downloaderId: string }) => void
}
type Binding = { task: DownloadTask; downloads?: Download[]; failure?: unknown }

const reviewStates = ['error', 'missing', 'unmatched', 'uncertain', 'outside_category', 'connection_changed']
const review = (task: DownloadTask) => reviewStates.includes(task.state)
const active = (task: DownloadTask) => !['failed', 'retired'].includes(task.state)
const pageSize = 50

export function DownloadHistory({ history, downloads, connections, locale, t, refresh, library, organize }: Props) {
  const heading = useId()
  const bindingHeading = useId()
  const restoreOrganizeFocus = useRestoreFocusTarget()
  const [busy, setBusy] = useState(false)
  const inFlight = useRef(false)
  const [failure, setFailure] = useState<unknown>(null)
  const [notice, setNotice] = useState<'downloadChecked' | 'downloadRetryAllowed'>()
  const [filter, setFilter] = useState('all')
  const [page, setPage] = useState(1)
  const [binding, setBinding] = useState<Binding | null>(null)
  const [hash, setHash] = useState('')
  const bindingDialog = useRef<HTMLDialogElement>(null)
  const rows = history.tasks.filter((task) => filter === 'all' || (filter === 'review' ? review(task) : active(task)))
  const pages = Math.max(1, Math.ceil(rows.length / pageSize))
  const currentPage = Math.min(pages, page)
  const visible = rows.slice((currentPage - 1) * pageSize, currentPage * pageSize)
  const date = (value: string) => new Date(value).toLocaleString(locale)
  const error = failure ? errorMessage(failure) : ''
  const bindingError = binding?.failure ? errorMessage(binding.failure) : error
  const bindingOpen = !!binding

  useLayoutEffect(() => {
    const dialog = bindingDialog.current
    if (bindingOpen && dialog && !dialog.open) dialog.showModal()
    if (!bindingOpen && dialog?.open) dialog.close()
  }, [bindingOpen])

  async function run(action: () => Promise<void>) {
    if (inFlight.current) return
    inFlight.current = true
    setBusy(true)
    setFailure(null)
    setNotice(undefined)
    try {
      await action()
    } catch (error) {
      setFailure(error)
    } finally {
      inFlight.current = false
      setBusy(false)
      refresh()
    }
  }

  function listDownloads(task: DownloadTask) {
    return connections.length || task.downloader_id
      ? api({ type: 'downloads_on', args: { downloader_id: task.downloader_id ?? 'legacy' } })
      : Promise.resolve(downloads)
  }

  function closeBinding() {
    setFailure(null)
    setBinding(null)
  }

  async function openBinding(task: DownloadTask) {
    const opened = { task }
    setFailure(null)
    setNotice(undefined)
    setHash('')
    setBinding(opened)
    try {
      const downloads = await listDownloads(task)
      setBinding((current) => (current === opened ? { task, downloads } : current))
    } catch (failure) {
      setBinding((current) => (current === opened ? { task, failure } : current))
    }
  }

  return (
    <section className="download-history" aria-labelledby={heading}>
      <div className="section-heading">
        <h2 id={heading}>{t('downloadHistory')}</h2>
        <Button
          type="button"
          disabled={busy}
          icon={busy ? <Spinner size="tiny" /> : <ArrowSyncRegular />}
          onClick={() =>
            void run(async () => {
              if ((await api({ type: 'reconcile_downloads' })).checked) setNotice('downloadChecked')
            })
          }
        >
          {t('reconcileDownloads')}
        </Button>
      </div>
      {history.monitor?.successful_at && (
        <p className="download-observation">{t('downloadLastCheck', { date: date(history.monitor.successful_at) })}</p>
      )}
      {history.monitor?.error_code && (
        <MessageBar intent="warning">
          <MessageBarBody>
            <strong>{t('downloadMonitorFailed')}</strong>
            <p>{localizedError(history.monitor.error_code, t('actionFailed'))}</p>
          </MessageBarBody>
        </MessageBar>
      )}
      {error && !binding && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
      {notice && (
        <MessageBar intent="success" role="status">
          <MessageBarBody>{t(notice)}</MessageBarBody>
        </MessageBar>
      )}
      <Field className="download-history-filter" label={t('downloadFilter')}>
        <Select
          value={filter}
          onChange={(_, { value }) => {
            setFilter(value)
            setPage(1)
          }}
        >
          <option value="all">{t('downloadAll')}</option>
          <option value="review">{t('downloadReview')}</option>
          <option value="active">{t('downloadActive')}</option>
        </Select>
      </Field>
      {visible.length ? (
        <Card className="download-history-list">
          {visible.map((item) => (
            <article key={item.id} className="download-history-row">
              <div className="download-history-info">
                <Text weight="semibold">{item.release_title}</Text>
                <Text size={200}>
                  {item.downloader_id
                    ? (connections.find(({ config }) => config.id === item.downloader_id)?.config.name ??
                      t('downloaderUnavailable'))
                    : t('downloaderLegacy')}
                </Text>
                {item.media && (
                  <Text size={200}>
                    {item.media.title} · {item.media.year}
                  </Text>
                )}
                <Text size={200}>
                  {date(item.created_at)} · {Math.round(item.progress * 100)}%
                </Text>
                <Text size={200}>
                  {item.last_seen_at
                    ? t('downloadObserved', { date: date(item.last_seen_at) })
                    : t('downloadNeverObserved')}
                </Text>
                {item.error_code && (
                  <Text size={200} className="download-history-error">
                    {localizedError(item.error_code, t('downloadReviewHint'))}
                  </Text>
                )}
                <ClassificationDetails snapshot={item.classification} t={t} />
                {item.requested_directory && (
                  <Text size={200}>
                    {t('downloadRequestedDirectory')} · <code>{displayPath(item.requested_directory)}</code>
                  </Text>
                )}
                {item.torrent_hash && (
                  <Text size={200} font="monospace">
                    {item.torrent_hash}
                  </Text>
                )}
                {item.library_item_ids.length > 0 && (
                  <Text size={200}>{t('downloadOrganized', { count: item.library_item_ids.length })}</Text>
                )}
              </div>
              <Badge
                appearance="tint"
                color={review(item) ? 'warning' : item.state === 'completed' ? 'success' : 'informative'}
              >
                {t(`downloadTask_${item.state}`)}
              </Badge>
              <div className="download-history-actions">
                {item.state === 'completed' && (
                  <Button
                    {...restoreOrganizeFocus}
                    size="small"
                    icon={<FolderOpenRegular />}
                    aria-haspopup="dialog"
                    disabled={busy}
                    onClick={() =>
                      void run(async () => {
                        const download = (await listDownloads(item)).find(
                          (download) => download.hash === item.torrent_hash,
                        )
                        if (download)
                          organize({ download, media: item.media, downloaderId: item.downloader_id ?? 'legacy' })
                      })
                    }
                  >
                    {t('organize')}
                  </Button>
                )}
                {active(item) &&
                  !item.error_code?.startsWith('download_remov') &&
                  (review(item) || ['awaiting', 'untracked'].includes(item.state)) && (
                    <Button size="small" icon={<LinkRegular />} disabled={busy} onClick={() => void openBinding(item)}>
                      {t('bindDownload')}
                    </Button>
                  )}
                {active(item) && (review(item) || item.state === 'untracked') && (
                  <Button
                    size="small"
                    appearance="subtle"
                    disabled={busy}
                    onClick={() => {
                      if (!window.confirm(t('downloadRetryPrompt'))) return
                      void run(async () => {
                        await api({ type: 'allow_download_retry', args: { task_id: item.id, confirmed_absent: true } })
                        setNotice('downloadRetryAllowed')
                      })
                    }}
                  >
                    {t('allowRetry')}
                  </Button>
                )}
                {item.library_item_ids.length > 0 && (
                  <Button size="small" appearance="subtle" onClick={library}>
                    {t('downloadOpenLibrary')}
                  </Button>
                )}
                <Button
                  size="small"
                  appearance="subtle"
                  icon={<DeleteRegular />}
                  disabled={busy}
                  onClick={() => {
                    if (!window.confirm(t('downloadHistoryRemoveConfirm', { title: item.release_title }))) return
                    void run(async () => {
                      await api({ type: 'remove_download_history', args: { task_id: item.id, confirmed: true } })
                    })
                  }}
                >
                  {t('downloadHistoryRemove')}
                </Button>
              </div>
            </article>
          ))}
        </Card>
      ) : (
        <p className="download-observation">{t('noDownloadHistory')}</p>
      )}
      {pages > 1 && (
        <div className="download-history-actions">
          <Button size="small" disabled={currentPage <= 1} onClick={() => setPage(currentPage - 1)}>
            {t('previousPage')}
          </Button>
          <Text>{t('libraryPage', { page: currentPage, pages })}</Text>
          <Button size="small" disabled={currentPage >= pages} onClick={() => setPage(currentPage + 1)}>
            {t('nextPage')}
          </Button>
        </div>
      )}
      <dialog
        ref={bindingDialog}
        className="download-binding-dialog"
        aria-labelledby={bindingHeading}
        onCancel={(event) => {
          event.preventDefault()
          if (!inFlight.current) closeBinding()
        }}
      >
        {binding && (
          <>
            <h2 id={bindingHeading}>{t('bindDownloadTitle')}</h2>
            <div className="download-binding">
              <Text weight="semibold">{binding.task.release_title}</Text>
              <Field label={t('bindTorrent')} hint={t('bindDownloadHint')}>
                <Select
                  disabled={!binding.downloads?.length || busy}
                  value={hash}
                  onChange={(_, { value }) => setHash(value)}
                >
                  <option disabled value="">
                    {t('bindTorrent')}
                  </option>
                  {binding.downloads?.map(({ name, hash }) => (
                    <option key={hash} value={hash}>
                      {name} · {hash}
                    </option>
                  ))}
                </Select>
              </Field>
              {binding.downloads?.length === 0 && <Text>{t('noBindingTorrents')}</Text>}
              {!binding.downloads && !binding.failure && <Spinner size="small" label={t('loading')} />}
              {bindingError && (
                <MessageBar intent="error" role="alert">
                  <MessageBarBody>{bindingError}</MessageBarBody>
                </MessageBar>
              )}
            </div>
            <div className="download-binding-actions">
              <Button disabled={busy} onClick={closeBinding}>
                {t('cancel')}
              </Button>
              <Button
                appearance="primary"
                disabled={busy || !hash}
                onClick={() =>
                  void run(async () => {
                    await api({ type: 'bind_download', args: { task_id: binding.task.id, hash } })
                    closeBinding()
                  })
                }
              >
                {t('confirmTorrent')}
              </Button>
            </div>
          </>
        )}
      </dialog>
    </section>
  )
}
