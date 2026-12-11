import {
  Button,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  MessageBar,
  MessageBarBody,
  useRestoreFocusSource,
} from '@fluentui/react-components'
import { DismissRegular } from '@fluentui/react-icons'
import { useState } from 'react'
import type { DownloadRemovalBatchPreview } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { blankConsent, RemovalOptions } from './RemovalOptions'
import './download-removal.css'

type Translate = (key: TranslationKey, values?: Record<string, number>) => string
type Submit = { deleteFiles: boolean; filesConfirmed: boolean }

export function BatchRemoval({
  preview,
  busy,
  error,
  dismiss,
  submit,
  t,
}: {
  preview: DownloadRemovalBatchPreview | null
  busy: boolean
  error: string
  dismiss: () => void
  submit: (value: Submit) => void
  t: Translate
}) {
  const restore = useRestoreFocusSource()
  const [edit, setEdit] = useState<{ id: string; value: typeof blankConsent }>()
  const consent = edit?.id === preview?.id ? (edit?.value ?? blankConsent) : blankConsent
  const paths = preview?.local_source_paths ?? []
  const close = () => {
    if (!busy) dismiss()
  }
  return (
    <Dialog
      open={!!preview}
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
            {t('downloadBatchRemovalTitle')}
          </DialogTitle>
          <DialogContent className="removal-content">
            {!!error && (
              <MessageBar intent="error" role="alert">
                <MessageBarBody>{error}</MessageBarBody>
              </MessageBar>
            )}
            {preview && (
              <>
                {preview.downloads.length > 0 && (
                  <ul className="removal-targets">
                    {preview.downloads.map((download) => (
                      <li key={download.hash}>{download.name}</li>
                    ))}
                  </ul>
                )}
                {preview.missing.length > 0 && (
                  <p className="removal-empty">{t('downloadBatchRemovalMissing', { count: preview.missing.length })}</p>
                )}
                <RemovalOptions
                  consent={consent}
                  update={(value) => setEdit({ id: preview.id, value })}
                  busy={busy}
                  deleteSupported={preview.delete_files_supported}
                  local={paths.length > 0}
                  confirmation={t('downloadBatchRemovalConfirm', { count: preview.downloads.length })}
                  t={t}
                >
                  {consent.deleteFiles && paths.length > 0 && (
                    <dl className="removal-paths">
                      <dt>{t('downloadRemovalLocalPath')}</dt>
                      <dd>
                        <ul className="removal-targets">
                          {paths.map((path) => (
                            <li key={path}>
                              <code>{path}</code>
                            </li>
                          ))}
                        </ul>
                      </dd>
                    </dl>
                  )}
                </RemovalOptions>
              </>
            )}
          </DialogContent>
          <DialogActions>
            <Button disabled={busy} onClick={close}>
              {t('cancel')}
            </Button>
            <Button
              appearance="primary"
              disabled={
                busy || !preview?.downloads.length || !consent.torrent || (consent.deleteFiles && !consent.files)
              }
              onClick={() => submit({ deleteFiles: consent.deleteFiles, filesConfirmed: consent.files })}
            >
              {t(consent.deleteFiles ? 'downloadRemovalSubmitFiles' : 'downloadRemovalSubmit')}
            </Button>
          </DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  )
}
