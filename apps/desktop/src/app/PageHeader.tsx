import {
  Button,
  MessageBar,
  MessageBarActions,
  MessageBarBody,
  MessageBarTitle,
  Spinner,
} from '@fluentui/react-components'
import { ArrowClockwiseRegular, DismissRegular } from '@fluentui/react-icons'
import type { ReactNode } from 'react'
import { useTranslation } from '@/shared/i18n/useTranslation'

type Props = {
  title: string
  subtitle: string
  actions?: ReactNode
  loading: boolean
  refreshing: boolean
  error: string
  refresh?: () => void
  dismiss: () => void
}

export function PageHeader({ title, subtitle, actions, loading, refreshing, error, refresh, dismiss }: Props) {
  const { t } = useTranslation()
  return (
    <>
      <div className="page-heading">
        <div>
          <h1>{title}</h1>
          {subtitle && <p>{subtitle}</p>}
        </div>
        {actions}
        {refresh && (
          <Button
            disabled={refreshing}
            icon={refreshing ? <Spinner size="tiny" /> : <ArrowClockwiseRegular />}
            onClick={refresh}
          >
            {t('refresh')}
          </Button>
        )}
      </div>
      {error && (
        <MessageBar className="page-error" intent="error" role="alert">
          <MessageBarBody>
            <MessageBarTitle>{t('actionFailed')}</MessageBarTitle>
            {error}
          </MessageBarBody>
          <MessageBarActions>
            <Button appearance="transparent" aria-label={t('close')} icon={<DismissRegular />} onClick={dismiss} />
          </MessageBarActions>
        </MessageBar>
      )}
      {loading && <Spinner className="page-loading" size="tiny" label={t('loading')} />}
    </>
  )
}
