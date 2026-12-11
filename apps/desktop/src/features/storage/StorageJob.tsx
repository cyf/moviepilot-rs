import { Badge, Button, MessageBar, MessageBarBody, ProgressBar, Spinner } from '@fluentui/react-components'
import { ArrowDownloadRegular } from '@fluentui/react-icons'

export function StorageJob({
  title,
  state,
  stateCode,
  detail,
  hint,
  error,
  file,
  cancel,
  download,
}: {
  title: string
  state: string
  stateCode: string
  detail: string
  hint: string
  error: string
  file: { name: string; detail: string; progress: string; fraction?: number } | null
  cancel: { label: string; disabled: boolean; action: () => void } | null
  download: {
    label: string
    discardLabel: string
    downloading: boolean
    inactive: boolean
    locked: boolean
    save: () => void
    discard: () => void
  } | null
}) {
  return (
    <>
      {title && (
        <section className="storage-job" aria-live="polite">
          <div className="storage-pathbar">
            <h3>{title}</h3>
            <Badge
              appearance="tint"
              color={stateCode === 'completed' ? 'success' : stateCode === 'failed' ? 'danger' : 'subtle'}
            >
              {state}
            </Badge>
          </div>
          {detail && <p>{detail}</p>}
          {hint && <p>{hint}</p>}
          {file && (
            <>
              <p>
                <strong>{file.name}</strong> · {file.detail}
              </p>
              {file.progress && (
                <>
                  <ProgressBar value={file.fraction} aria-label={file.progress} />
                  <p>{file.progress}</p>
                </>
              )}
            </>
          )}
          {(cancel || download) && (
            <div className="storage-browser-actions">
              {cancel && (
                <Button size="small" disabled={cancel.disabled} onClick={cancel.action}>
                  {cancel.label}
                </Button>
              )}
              {download && (
                <>
                  <Button
                    appearance="primary"
                    icon={download.downloading ? <Spinner size="tiny" /> : <ArrowDownloadRegular />}
                    disabled={download.inactive}
                    onClick={download.save}
                  >
                    {download.label}
                  </Button>
                  <Button disabled={download.locked} onClick={download.discard}>
                    {download.discardLabel}
                  </Button>
                </>
              )}
            </div>
          )}
        </section>
      )}
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
    </>
  )
}
