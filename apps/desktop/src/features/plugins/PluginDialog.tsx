import {
  Button,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  MessageBar,
  MessageBarActions,
  MessageBarBody,
} from '@fluentui/react-components'
import { DismissRegular } from '@fluentui/react-icons'
import type { CSSProperties, ReactNode } from 'react'
import './plugins.css'

export type Translate = (key: string, options?: Record<string, string | number>) => string

export function PluginConfirmation({
  label,
  message,
  close,
  confirm,
  t,
}: {
  label: string
  message: string
  close: () => void
  confirm: () => void
  t: Translate
}) {
  return (
    <PluginDialog
      open={!!message}
      title={label}
      alert
      close={close}
      t={t}
      actions={
        <>
          <Button onClick={close}>{t('cancel')}</Button>
          <Button appearance="primary" onClick={confirm}>
            {label}
          </Button>
        </>
      }
    >
      <p>{message}</p>
    </PluginDialog>
  )
}

export function PluginError({ text, action }: { text: string; action?: ReactNode }) {
  return (
    <MessageBar intent="error" role="alert">
      <MessageBarBody>{text}</MessageBarBody>
      {action && <MessageBarActions>{action}</MessageBarActions>}
    </MessageBar>
  )
}

export function PluginDialog({
  open,
  title,
  busy,
  close,
  children,
  actions,
  submit,
  alert,
  style,
  className,
  t,
}: {
  open: boolean
  title: string
  busy?: boolean
  close: () => void
  children: ReactNode
  actions: ReactNode
  submit?: () => void
  alert?: boolean
  style?: CSSProperties
  className?: string
  t: Translate
}) {
  const header = (
    <DialogTitle
      action={
        alert ? undefined : (
          <Button
            appearance="subtle"
            icon={<DismissRegular />}
            aria-label={t('close')}
            disabled={busy}
            onClick={close}
          />
        )
      }
    >
      {title}
    </DialogTitle>
  )
  const body = (
    <>
      {header}
      <DialogContent className="fluent-plugin-dialog-content">{children}</DialogContent>
      <DialogActions>{actions}</DialogActions>
    </>
  )
  return (
    <Dialog
      open={open}
      modalType={alert ? 'alert' : 'modal'}
      onOpenChange={(_, data) => {
        if (!data.open && !busy && data.type !== 'backdropClick') close()
      }}
    >
      <DialogSurface className={className ? `fluent-plugin-dialog ${className}` : 'fluent-plugin-dialog'} style={style}>
        {submit ? (
          <form
            onSubmit={(event) => {
              event.preventDefault()
              submit()
            }}
          >
            <DialogBody>{body}</DialogBody>
          </form>
        ) : (
          <DialogBody>{body}</DialogBody>
        )}
      </DialogSurface>
    </Dialog>
  )
}
