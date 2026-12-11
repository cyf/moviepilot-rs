import {
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  useRestoreFocusSource,
} from '@fluentui/react-components'
import type { ReactNode } from 'react'
import './library-review.css'

export function LibraryReview({
  title,
  busy,
  close,
  actions,
  children,
}: {
  title: string
  busy: boolean
  close: () => void
  actions: ReactNode
  children: ReactNode
}) {
  const restore = useRestoreFocusSource()
  return (
    <Dialog
      open
      onOpenChange={(_, data) => {
        if (!data.open && !busy && data.type !== 'backdropClick') close()
      }}
    >
      <DialogSurface
        {...restore}
        aria-label={title}
        className="library-review-dialog"
        backdrop={{ className: 'library-review-backdrop' }}
      >
        <DialogBody>
          <DialogTitle>{title}</DialogTitle>
          <DialogContent className="library-review-content">{children}</DialogContent>
          <DialogActions>{actions}</DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  )
}
