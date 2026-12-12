import {
  Button,
  Checkbox,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  Field,
  Input,
  MessageBar,
  MessageBarBody,
  Spinner,
  useRestoreFocusSource,
} from '@fluentui/react-components'
import type { ReactNode } from 'react'
import './storage-operation.css'

export function StorageOperation({
  title,
  cancel,
  cancelLabel,
  submit,
  submitLabel,
  busy,
  ready,
  error,
  warning,
  children,
}: {
  title: string
  cancel: () => void
  cancelLabel: string
  submit: () => void
  submitLabel: string
  busy: boolean
  ready: boolean
  error: string
  warning?: boolean
  children: ReactNode
}) {
  const restore = useRestoreFocusSource()
  return (
    <Dialog
      open
      onOpenChange={(_, data) => {
        if (!data.open && !busy && data.type !== 'backdropClick') cancel()
      }}
    >
      <DialogSurface
        {...restore}
        aria-label={title}
        className="storage-operation-dialog"
        backdrop={{ className: 'storage-operation-backdrop' }}
      >
        <form
          onSubmit={(event) => {
            event.preventDefault()
            if (ready && !busy) submit()
          }}
        >
          <DialogBody>
            <DialogTitle>{title}</DialogTitle>
            <DialogContent className="storage-operation-content">
              {children}
              {error && (
                <MessageBar intent="error" role="alert">
                  <MessageBarBody>{error}</MessageBarBody>
                </MessageBar>
              )}
            </DialogContent>
            <DialogActions>
              <Button type="button" disabled={busy} onClick={cancel}>
                {cancelLabel}
              </Button>
              <Button
                type="submit"
                appearance="primary"
                className={warning ? 'storage-operation-delete' : undefined}
                disabled={!ready || busy}
                icon={busy ? <Spinner size="tiny" /> : undefined}
              >
                {submitLabel}
              </Button>
            </DialogActions>
          </DialogBody>
        </form>
      </DialogSurface>
    </Dialog>
  )
}

export function FileOperation({
  path,
  name,
  removal,
  busy,
  ...action
}: Omit<React.ComponentProps<typeof StorageOperation>, 'children' | 'warning'> & {
  path: string
  name: { label: string; value: string; change: (value: string) => void }
  removal?: {
    prompt: string
    loadingText: string
    loading: boolean
    summary: string
    confirmed: boolean
    confirmLabel: string
    setConfirmed: (value: boolean) => void
    retry: () => void
    retryLabel: string
    permanent: boolean
  }
}) {
  return (
    <StorageOperation {...action} busy={busy} warning={removal?.permanent}>
      <p className="storage-operation-path">{path}</p>
      {removal ? (
        <>
          <p>{removal.prompt}</p>
          {removal.loading ? (
            <Spinner size="small" label={removal.loadingText} />
          ) : removal.summary ? (
            <>
              <strong>{removal.summary}</strong>
              <Checkbox
                // The review loads after the surface mounts; focusing it here
                // keeps the open modalizer active for assistive technology.
                autoFocus
                checked={removal.confirmed}
                label={removal.confirmLabel}
                disabled={busy}
                onChange={(_, data) => removal.setConfirmed(data.checked === true)}
              />
            </>
          ) : (
            <Button type="button" className="storage-operation-inline" disabled={busy} onClick={removal.retry}>
              {removal.retryLabel}
            </Button>
          )}
        </>
      ) : (
        <Field label={name.label}>
          <Input
            value={name.value}
            autoFocus
            required
            maxLength={255}
            disabled={busy}
            onChange={(_, data) => name.change(data.value)}
          />
        </Field>
      )}
    </StorageOperation>
  )
}
