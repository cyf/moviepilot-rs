import { Button, Checkbox, Field, Input, Spinner } from '@fluentui/react-components'
import { ArrowDownloadRegular, SearchRegular } from '@fluentui/react-icons'
import type { TranslateMusic } from './DetailControls'
import './music-acquisition.css'

export function AcquireSearch({
  recording,
  query,
  busy,
  disabled,
  edit,
  t,
}: {
  recording: boolean
  query: string
  busy: boolean
  disabled: boolean
  edit: (query: string) => void
  t: TranslateMusic
}) {
  return (
    <div className="music-acquire-search-row">
      <Field
        className="music-acquire-query"
        label={t(recording ? 'recordingAcquisitionQuery' : 'musicAcquisitionQuery')}
        hint={t(recording ? 'recordingAcquisitionQueryHint' : 'musicAcquisitionQueryHint')}
      >
        <Input value={query} maxLength={200} disabled={disabled} onChange={(_, data) => edit(data.value)} />
      </Field>
      <Button
        type="submit"
        appearance="primary"
        icon={busy ? <Spinner size="extra-tiny" /> : <SearchRegular />}
        disabled={busy || disabled}
      >
        {t(recording ? 'recordingAcquisitionSearch' : 'musicAcquisitionSearch')}
      </Button>
    </div>
  )
}

export function AcquireReview({
  recording,
  needsConsent,
  consent,
  busy,
  canSubmit,
  consentChanged,
  submit,
  t,
}: {
  recording: boolean
  needsConsent: boolean
  consent: boolean
  busy: boolean
  canSubmit: boolean
  consentChanged: (value: boolean) => void
  submit: () => void
  t: TranslateMusic
}) {
  return (
    <div className="music-acquire-review-actions">
      {needsConsent && (
        <Checkbox
          label={t(recording ? 'recordingAcquisitionCandidateConsent' : 'musicResourceCandidateConsent')}
          checked={consent}
          disabled={busy}
          onChange={(_, data) => consentChanged(data.checked === true)}
        />
      )}
      <Button
        appearance="primary"
        icon={busy ? <Spinner size="extra-tiny" /> : <ArrowDownloadRegular />}
        disabled={!canSubmit}
        onClick={submit}
      >
        {t(recording ? 'recordingAcquisitionSubmit' : 'musicAcquisitionSubmit')}
      </Button>
    </div>
  )
}
