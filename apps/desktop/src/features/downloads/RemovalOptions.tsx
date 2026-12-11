import { Checkbox, Field, MessageBar, MessageBarBody, Select } from '@fluentui/react-components'
import type { ReactNode } from 'react'
import type { TranslationKey } from '@/shared/i18n'

export const blankConsent = { deleteFiles: false, torrent: false, files: false }

export function RemovalOptions({
  consent,
  update,
  deleteSupported,
  local,
  busy,
  confirmation,
  t,
  children,
}: {
  consent: typeof blankConsent
  update: (value: typeof blankConsent) => void
  deleteSupported: boolean
  local: boolean
  busy: boolean
  confirmation: string
  t: (key: TranslationKey) => string
  children?: ReactNode
}) {
  return (
    <>
      <Field label={t('downloadRemovalMode')}>
        <Select
          value={consent.deleteFiles ? 'delete' : 'keep'}
          disabled={busy}
          onChange={(_, { value }) => update({ ...blankConsent, deleteFiles: value === 'delete' })}
        >
          <option value="keep">{t('downloadRemovalKeepFiles')}</option>
          <option value="delete" disabled={!deleteSupported}>
            {t('downloadRemovalDeleteFiles')}
          </option>
        </Select>
      </Field>
      {!deleteSupported && <p className="removal-empty">{t('downloadRemovalRtorrent')}</p>}
      {children}
      {consent.deleteFiles && (
        <MessageBar intent="warning">
          <MessageBarBody>{t(local ? 'downloadRemovalLocalWarning' : 'downloadRemovalFilesWarning')}</MessageBarBody>
        </MessageBar>
      )}
      <div className="removal-consent">
        <Checkbox
          label={confirmation}
          checked={consent.torrent}
          disabled={busy}
          onChange={(_, { checked }) => update({ ...consent, torrent: checked === true })}
        />
        {consent.deleteFiles && (
          <Checkbox
            label={t(local ? 'downloadRemovalConfirmLocal' : 'downloadRemovalConfirmFiles')}
            checked={consent.files}
            disabled={busy}
            onChange={(_, { checked }) => update({ ...consent, files: checked === true })}
          />
        )}
      </div>
    </>
  )
}
