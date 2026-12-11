import {
  Button,
  Dialog,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  useRestoreFocusSource,
} from '@fluentui/react-components'
import { DismissRegular } from '@fluentui/react-icons'
import type { ReactNode } from 'react'
import './recognition.css'

export function MusicDialog({
  title,
  closeLabel,
  close,
  children,
}: {
  title: string
  closeLabel: string
  close: () => void
  children: ReactNode
}) {
  const restoreFocus = useRestoreFocusSource()
  return (
    <Dialog
      open
      onOpenChange={(_, data) => {
        if (!data.open && data.type !== 'backdropClick') close()
      }}
    >
      <DialogSurface
        {...restoreFocus}
        aria-label={title}
        className="music-identification-surface"
        backdrop={{ className: 'music-identification-backdrop' }}
      >
        <DialogBody>
          <DialogTitle
            action={<Button appearance="subtle" icon={<DismissRegular />} aria-label={closeLabel} onClick={close} />}
          >
            {title}
          </DialogTitle>
          <DialogContent className="music-identification-content">{children}</DialogContent>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  )
}
