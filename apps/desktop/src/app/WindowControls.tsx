import { useEffect, useState } from 'react'
import { createPortal } from 'react-dom'
import { useTranslation } from '@/shared/i18n/useTranslation'
import { WindowActions } from './WindowActions'
import type { useWindowChrome } from './window-chrome'
import './window-controls.css'

const edges = ['North', 'East', 'South', 'West', 'NorthWest', 'NorthEast', 'SouthEast', 'SouthWest'] as const

type Props = Omit<Parameters<typeof WindowActions>[0], 't'> & Pick<ReturnType<typeof useWindowChrome>, 'resize'>

export function WindowControls({ resize, ...props }: Props) {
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
      {!props.maximized &&
        createPortal(
          <div className="window-edges" aria-hidden data-no-drag>
            {edges.map((edge) => (
              <div
                key={edge}
                data-edge={edge}
                onPointerDown={(event) => {
                  if (!event.isPrimary || event.button !== 0) return
                  event.preventDefault()
                  resize(edge)
                }}
              />
            ))}
          </div>,
          modal ?? document.body,
        )}
    </div>
  )
}
