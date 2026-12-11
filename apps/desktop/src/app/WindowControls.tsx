import { useEffect, useState } from 'react'
import { createPortal } from 'react-dom'
import { useTranslation } from '@/shared/i18n/useTranslation'
import { WindowActions } from './WindowActions'
import './window-controls.css'

export function WindowControls(props: Omit<Parameters<typeof WindowActions>[0], 't'>) {
  const { t } = useTranslation()
  const [modal, setModal] = useState<HTMLDialogElement | null>(null)
  useEffect(() => {
    let stack = [...document.querySelectorAll<HTMLDialogElement>('dialog:modal')]
    const synchronize = (changes: MutationRecord[] = []) => {
      stack = stack.filter((dialog) => dialog.isConnected && dialog.matches(':modal'))
      for (const change of changes) {
        const target = change.target
        if (
          change.type !== 'attributes' ||
          change.oldValue !== null ||
          !(target instanceof HTMLDialogElement) ||
          !target.isConnected ||
          !target.matches(':modal')
        )
          continue
        stack = stack.filter((dialog) => dialog !== target)
        stack.push(target)
      }
      setModal(stack.at(-1) ?? null)
    }
    const observer = new MutationObserver(synchronize)
    observer.observe(document.body, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ['open'],
      attributeOldValue: true,
    })
    synchronize()
    return () => observer.disconnect()
  }, [])

  const surface = (
    <div className={modal ? 'window-control-surface window-control-overlay' : 'window-control-surface'} data-no-drag>
      <WindowActions {...props} t={t} />
    </div>
  )
  return (
    <div className="window-chrome" data-no-drag>
      {modal ? createPortal(surface, modal) : surface}
    </div>
  )
}
