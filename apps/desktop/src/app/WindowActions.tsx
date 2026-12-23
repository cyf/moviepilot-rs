import { Button } from '@fluentui/react-components'
import { DismissRegular, SquareRegular, SubtractRegular, WindowMultipleRegular } from '@fluentui/react-icons'
import type { TranslationKey } from '@/shared/i18n'

type Props = {
  maximized: boolean
  busy: boolean
  failed: boolean
  t: (key: TranslationKey) => string
  minimize: () => void
  maximize: () => void
  close: () => void
  closeToTray?: boolean
  dismiss: () => void
}

export function WindowActions({
  maximized,
  busy,
  failed,
  t,
  minimize,
  maximize,
  close,
  closeToTray = true,
  dismiss,
}: Props) {
  const maximizeLabel = t(maximized ? 'restoreWindow' : 'maximizeWindow')
  return (
    <>
      <fieldset className="window-controls" aria-label={t('windowControls')} aria-busy={busy}>
        <Button
          type="button"
          appearance="subtle"
          className="window-control"
          disabled={busy}
          aria-label={t('minimizeWindow')}
          title={t('minimizeWindow')}
          icon={<SubtractRegular />}
          onClick={minimize}
        />
        <Button
          type="button"
          appearance="subtle"
          className="window-control"
          disabled={busy}
          aria-label={maximizeLabel}
          title={maximizeLabel}
          icon={maximized ? <WindowMultipleRegular /> : <SquareRegular />}
          onClick={maximize}
        />
        <Button
          type="button"
          appearance="subtle"
          className="window-control window-close"
          disabled={busy}
          aria-label={t('closeWindow')}
          title={t(closeToTray ? 'closeWindowToTray' : 'startupQuit')}
          icon={<DismissRegular />}
          onClick={close}
        />
      </fieldset>
      {failed && (
        <div className="window-control-error" role="alert">
          <span>{t('windowControlError')}</span>
          <Button
            type="button"
            appearance="subtle"
            icon={<DismissRegular />}
            aria-label={t('dismissWindowError')}
            className="window-controls-error-dismiss"
            onClick={dismiss}
          />
        </div>
      )}
    </>
  )
}
