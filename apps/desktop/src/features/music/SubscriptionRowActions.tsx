import { createElement } from 'react'
import { component, desktopStrings } from '@/shared/controller'
import { type SubscriptionAction, SubscriptionRowActions } from './SubscriptionActions'

const SubscriptionRowActionsPanel = component<
  {
    kind: 'album' | 'recording'
    enabled: boolean
    activeJob: boolean
    disabled: boolean
    searchDisabled: boolean
    historyDisabled: boolean
  } & { onAction?: (...args: [action: SubscriptionAction]) => unknown }
>((_scope, props) => {
  const { t } = desktopStrings()

  const renderContent = () => {
    const recording = props.kind === 'recording'
    return createElement(SubscriptionRowActions, {
      ...props,
      labels: {
        search: t(recording ? 'recordingSubscriptionSearch' : 'musicSubscriptionSearch'),
        cancel: t('cancelJob'),
        toggle: t(props.enabled ? 'pause' : 'resume'),
        edit: t(recording ? 'recordingSubscriptionEdit' : 'musicSubscriptionEdit'),
        remove: t(recording ? 'recordingSubscriptionRemove' : 'musicSubscriptionRemove'),
        history: t('musicSubscriptionViewHistory'),
      },
      action: (value) => props.onAction?.(value),
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default SubscriptionRowActionsPanel
