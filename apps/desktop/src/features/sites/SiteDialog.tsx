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
} from '@fluentui/react-components'
import { DismissRegular } from '@fluentui/react-icons'
import type { ReactNode } from 'react'
import './sites.css'

export type SiteTranslate = (key: string, parameters?: Record<string, string | number>) => string

export function SiteError({ children }: { children: string }) {
  return (
    <MessageBar intent="error" role="alert">
      <MessageBarBody>{children}</MessageBarBody>
    </MessageBar>
  )
}

export function SiteDialog({
  title,
  busy,
  alert,
  close,
  submit,
  actions,
  children,
  t,
}: {
  title: string
  busy?: boolean
  alert?: boolean
  close: () => void
  submit?: () => void
  actions?: ReactNode
  children: ReactNode
  t: SiteTranslate
}) {
  const body = (
    <DialogBody>
      <DialogTitle
        action={
          alert ? undefined : (
            <Button
              type="button"
              appearance="subtle"
              icon={<DismissRegular />}
              disabledFocusable={busy}
              aria-label={t('close')}
              onClick={() => {
                if (!busy) close()
              }}
            />
          )
        }
      >
        {title}
      </DialogTitle>
      <DialogContent className="site-dialog-content">{children}</DialogContent>
      {actions && <DialogActions>{actions}</DialogActions>}
    </DialogBody>
  )
  return (
    <Dialog
      open
      modalType={alert ? 'alert' : 'modal'}
      onOpenChange={(_, data) => {
        if (!data.open && data.type !== 'backdropClick' && !busy) close()
      }}
    >
      <DialogSurface className="fluent-site-dialog">
        {submit ? (
          <form
            onSubmit={(event) => {
              event.preventDefault()
              submit()
            }}
          >
            {body}
          </form>
        ) : (
          body
        )}
      </DialogSurface>
    </Dialog>
  )
}
