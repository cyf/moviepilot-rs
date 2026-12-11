import {
  Button,
  Checkbox,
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
import { DismissRegular } from '@fluentui/react-icons'
import { useEffect, useRef, useState } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { Download, TorrentContent } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './torrent-files.css'

export type TorrentSelection = Pick<Download, 'hash' | 'name'> & { downloaderId: string }

const wantedFiles = (content: TorrentContent) =>
  content.files.filter(({ priority }) => priority > 0).map(({ index }) => index)

export function TorrentFiles({
  selection,
  close,
  busyChange,
  refresh,
  locale,
  t,
}: {
  selection: TorrentSelection | null
  close: () => void
  busyChange: (value: boolean) => void
  refresh: () => void
  locale: string
  t: (key: TranslationKey) => string
}) {
  const restoreFocus = useRestoreFocusSource()
  const busyRef = useRef(false)
  const [busy, setBusy] = useState(false)
  const [content, setContent] = useState<TorrentContent | null>(null)
  const [selected, setSelected] = useState<number[]>([])
  const [failure, setFailure] = useState<unknown>(null)
  const [reload, setReload] = useState(0)
  const percent = new Intl.NumberFormat(locale, { style: 'percent' })

  useEffect(() => {
    if (!selection) return
    let active = true
    busyRef.current = true
    setBusy(true)
    busyChange(true)
    setContent(null)
    setFailure(null)
    const { hash, downloaderId } = selection
    void api({
      type: 'torrent_content',
      args: { hash, downloader_id: downloaderId === 'legacy' ? null : downloaderId },
    })
      .then((result) => {
        if (!active) return
        setContent(result)
        setSelected(wantedFiles(result))
      })
      .catch((error: unknown) => {
        if (active) setFailure(error)
      })
      .finally(() => {
        if (!active) return
        busyRef.current = false
        setBusy(false)
        busyChange(false)
      })
    return () => {
      active = false
    }
  }, [selection, reload, busyChange])

  async function apply() {
    if (!selection || !content || !selected.length || busyRef.current) return
    busyRef.current = true
    setBusy(true)
    busyChange(true)
    setFailure(null)
    try {
      const updated = await api({
        type: 'set_torrent_content',
        args: {
          hash: selection.hash,
          revision: content.revision,
          wanted: [...selected].sort((left, right) => left - right),
          confirmed: true,
          downloader_id: selection.downloaderId === 'legacy' ? null : selection.downloaderId,
        },
      })
      setContent(updated)
      setSelected(wantedFiles(updated))
      refresh()
    } catch (error) {
      setContent(null)
      setFailure(error)
    } finally {
      busyRef.current = false
      setBusy(false)
      busyChange(false)
    }
  }

  function dismiss() {
    if (busyRef.current) return
    setContent(null)
    setFailure(null)
    close()
  }

  return (
    <Dialog
      open={selection !== null}
      onOpenChange={(_, { open }) => {
        if (!open) dismiss()
      }}
    >
      <DialogSurface
        {...restoreFocus}
        className="torrent-file-dialog"
        backdrop={{ className: 'torrent-file-backdrop' }}
      >
        <DialogBody>
          <DialogTitle
            action={
              <Button
                appearance="subtle"
                icon={<DismissRegular />}
                aria-label={t('close')}
                disabledFocusable={busy}
                onClick={dismiss}
              />
            }
          >
            {t('torrentFilesTitle')}
          </DialogTitle>
          <DialogContent className="torrent-file-content">
            <p className="torrent-file-name">{selection?.name}</p>
            {content && <p className="helper">{t('torrentFilesHint')}</p>}
            {selection && (busy || (!content && failure == null)) && (
              <Spinner className="torrent-file-loading" size="tiny" label={t('working')} />
            )}
            {failure != null && (
              <MessageBar intent="error" role="alert">
                <MessageBarBody>{errorMessage(failure)}</MessageBarBody>
              </MessageBar>
            )}
            {content && (
              <ul className="torrent-files">
                {content.files.map((file) => (
                  <li key={file.index}>
                    <Checkbox
                      label={file.name}
                      checked={selected.includes(file.index)}
                      disabled={busy}
                      onChange={(_, { checked }) =>
                        setSelected((current) =>
                          checked === true ? [...current, file.index] : current.filter((index) => index !== file.index),
                        )
                      }
                    />
                    {file.progress_percent != null && (
                      <span className="file-progress">{percent.format(file.progress_percent / 100)}</span>
                    )}
                  </li>
                ))}
              </ul>
            )}
          </DialogContent>
          <DialogActions fluid>
            <Button disabledFocusable={busy} onClick={dismiss}>
              {t('cancel')}
            </Button>
            {failure != null && !content ? (
              <Button appearance="primary" disabled={busy} onClick={() => setReload((value) => value + 1)}>
                {t('torrentFilesReload')}
              </Button>
            ) : (
              <Button appearance="primary" disabled={busy || !content || !selected.length} onClick={() => void apply()}>
                {t('torrentFilesApply')}
              </Button>
            )}
          </DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  )
}
