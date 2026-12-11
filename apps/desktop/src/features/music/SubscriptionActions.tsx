import { Button, MessageBar, MessageBarBody, Spinner, Tooltip } from '@fluentui/react-components'
import {
  ArrowClockwiseRegular,
  DeleteRegular,
  DismissRegular,
  HistoryRegular,
  PauseRegular,
  PlayRegular,
  SettingsRegular,
} from '@fluentui/react-icons'
import type { TranslationKey } from '@/shared/i18n'
import { MusicFeedback, type TranslateMusic } from './DetailControls'
import './music-subscriptions.css'

export function SubscriptionToolbar({
  title,
  runLabel,
  refreshLabel,
  busy,
  loading,
  disabled,
  canRun,
  error,
  mutationError,
  saved,
  runNotice,
  onRun,
  onRefresh,
  t,
}: {
  title: TranslationKey
  runLabel: TranslationKey
  refreshLabel: TranslationKey
  busy: boolean
  loading: boolean
  disabled: boolean
  canRun: boolean
  error: string
  mutationError: string
  saved: string
  runNotice: string
  onRun: () => void
  onRefresh: () => void
  t: TranslateMusic
}) {
  return (
    <div className="music-subscription-tools">
      <div className="subscription-batch-toolbar">
        <h2>{t(title)}</h2>
        <div className="music-subscription-actions">
          <Button
            appearance="primary"
            icon={busy ? <Spinner size="extra-tiny" /> : <PlayRegular />}
            disabled={disabled || !canRun}
            onClick={onRun}
          >
            {t(runLabel)}
          </Button>
          <Button icon={<ArrowClockwiseRegular />} disabled={disabled} onClick={onRefresh}>
            {t(refreshLabel)}
          </Button>
        </div>
      </div>
      <MusicFeedback loading={loading} error={error} retry={onRefresh} disabled={disabled} t={t} />
      {mutationError && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{mutationError}</MessageBarBody>
        </MessageBar>
      )}
      {saved && <p role="status">{saved}</p>}
      {runNotice && <p role="status">{runNotice}</p>}
    </div>
  )
}

export type SubscriptionAction = 'toggle' | 'remove' | 'search' | 'cancel' | 'edit' | 'history'

export function SubscriptionRowActions({
  enabled,
  activeJob,
  disabled,
  searchDisabled,
  historyDisabled,
  labels,
  action,
}: {
  enabled: boolean
  activeJob: boolean
  disabled: boolean
  searchDisabled: boolean
  historyDisabled: boolean
  labels: Record<'search' | 'cancel' | 'toggle' | 'edit' | 'remove' | 'history', string>
  action: (action: SubscriptionAction) => void
}) {
  const tools = [
    { key: 'toggle', icon: enabled ? <PauseRegular /> : <PlayRegular />, disabled },
    { key: 'edit', icon: <SettingsRegular />, disabled },
    { key: 'history', icon: <HistoryRegular />, disabled: historyDisabled },
    { key: 'remove', icon: <DeleteRegular />, disabled },
  ] as const
  return (
    <div className="music-subscription-actions">
      <Button
        size="small"
        icon={activeJob ? <DismissRegular /> : <PlayRegular />}
        disabled={disabled || (!activeJob && searchDisabled)}
        onClick={() => action(activeJob ? 'cancel' : 'search')}
      >
        {activeJob ? labels.cancel : labels.search}
      </Button>
      {tools.map(({ key, icon, disabled }) => (
        <Tooltip key={key} content={labels[key]} relationship="description">
          <Button
            size="small"
            appearance="subtle"
            icon={icon}
            disabled={disabled}
            aria-label={labels[key]}
            onClick={() => action(key)}
          />
        </Tooltip>
      ))}
    </div>
  )
}
