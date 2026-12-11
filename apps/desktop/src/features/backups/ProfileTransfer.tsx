import {
  Accordion,
  AccordionHeader,
  AccordionItem,
  AccordionPanel,
  Button,
  Checkbox,
  Field,
  MessageBar,
  MessageBarBody,
  Spinner,
  Textarea,
} from '@fluentui/react-components'
import { ArrowDownloadRegular, FolderOpenRegular } from '@fluentui/react-icons'
import { useRef } from 'react'
import type { ProfileImportPreview, ProfileImportResult } from '@/shared/api/generated'
import type { BackupTranslate } from './BackupView'
import './backups.css'

export function ProfileTransfer({
  payload,
  exported,
  preview,
  result,
  confirmed,
  busy,
  error,
  desktop,
  selectedFile,
  payloadBytes,
  changePayload,
  setConfirmed,
  read,
  exportProfile,
  download,
  review,
  apply,
  t,
}: {
  payload: string
  exported: string
  preview: ProfileImportPreview | null
  result: ProfileImportResult | null
  confirmed: boolean
  busy: boolean
  error: string
  desktop: boolean
  selectedFile: string
  payloadBytes: number
  changePayload: (value: string) => void
  setConfirmed: (value: boolean) => void
  read: (file: File) => void
  exportProfile: () => void
  download: () => void
  review: () => void
  apply: () => void
  t: BackupTranslate
}) {
  const filePicker = useRef<HTMLInputElement>(null)
  const disabled = busy || !desktop
  return (
    <Accordion role="region" aria-label={t('profileTransferTitle')} className="profile-transfer" collapsible>
      <AccordionItem value="transfer">
        <AccordionHeader as="h3">{t('profileTransferTitle')}</AccordionHeader>
        <AccordionPanel>
          <div className="profile-transfer-content">
            <p className="backup-secondary">{t('profilePrivacyHint')}</p>
            {error && (
              <MessageBar intent="error" role="alert">
                <MessageBarBody>{error}</MessageBarBody>
              </MessageBar>
            )}
            {busy && <Spinner size="tiny" label={t('loading')} />}
            <section className="profile-transfer-group" aria-label={t('profileExport')}>
              <div className="backup-actions">
                <Button size="small" icon={<ArrowDownloadRegular />} disabled={disabled} onClick={exportProfile}>
                  {t('profileExport')}
                </Button>
                {exported && (
                  <Button size="small" disabled={busy} onClick={download}>
                    {t('profileDownload')}
                  </Button>
                )}
              </div>
              {exported && (
                <Field label={t('profileExportData')}>
                  <Textarea value={exported} readOnly rows={5} spellCheck={false} resize="vertical" />
                </Field>
              )}
            </section>
            <form
              className="profile-transfer-group"
              onSubmit={(event) => {
                event.preventDefault()
                review()
              }}
            >
              <h4>{t('profileImport')}</h4>
              <div className="backup-actions">
                <input
                  hidden
                  ref={filePicker}
                  type="file"
                  accept=".json,application/json"
                  aria-label={t('profileChooseFile')}
                  disabled={disabled}
                  onChange={(event) => {
                    const file = event.currentTarget.files?.[0]
                    event.currentTarget.value = ''
                    if (file) read(file)
                  }}
                />
                <Button
                  size="small"
                  type="button"
                  icon={<FolderOpenRegular />}
                  disabled={disabled}
                  onClick={() => filePicker.current?.click()}
                >
                  {t('profileChooseFile')}
                </Button>
                {selectedFile && <span className="backup-secondary">{selectedFile}</span>}
              </div>
              <Field
                label={t('profileImportData')}
                hint={payloadBytes ? t('profilePayloadSize', { size: payloadBytes }) : undefined}
              >
                <Textarea
                  value={payload}
                  rows={5}
                  disabled={disabled}
                  required
                  spellCheck={false}
                  resize="vertical"
                  onChange={(_, { value }) => changePayload(value)}
                />
              </Field>
              <Button type="submit" size="small" disabled={disabled || !payload.trim()}>
                {t('profileReview')}
              </Button>
            </form>
            {preview && (
              <section className="profile-transfer-group profile-review" aria-label={t('profileReviewTitle')}>
                <h4>{t('profileReviewTitle')}</h4>
                <dl className="profile-counts">
                  <div>
                    <dt>{t('profileNewCount')}</dt>
                    <dd>{preview.new_count}</dd>
                  </div>
                  <div>
                    <dt>{t('profileReplaceCount')}</dt>
                    <dd>{preview.replace_count}</dd>
                  </div>
                </dl>
                {preview.entries.length > 0 && (
                  <ul className="profile-entry-list">
                    {preview.entries.slice(0, 200).map((entry) => (
                      <li key={JSON.stringify([entry.collection, entry.id])}>
                        <code>
                          {entry.collection} / {entry.id}
                        </code>
                      </li>
                    ))}
                  </ul>
                )}
                {preview.entries.length > 200 && (
                  <p className="backup-secondary">{t('profileMoreEntries', { count: preview.entries.length - 200 })}</p>
                )}
                <Checkbox
                  checked={confirmed}
                  disabled={busy}
                  label={t('profileConfirmOverwrite', { count: preview.replace_count })}
                  onChange={(_, { checked }) => setConfirmed(checked === true)}
                />
                <Button size="small" appearance="primary" disabled={busy || !confirmed} onClick={apply}>
                  {t('profileApply')}
                </Button>
              </section>
            )}
            {result && (
              <p role="status">
                {t('profileImported', { imported: result.imported, replaced: result.replaced, total: result.total })}
              </p>
            )}
          </div>
        </AccordionPanel>
      </AccordionItem>
    </Accordion>
  )
}
