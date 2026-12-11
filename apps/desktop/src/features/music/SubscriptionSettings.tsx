import { createElement } from 'react'
import { component, desktopStrings } from '@/shared/controller'
import { type EditableSubscription, SubscriptionFields } from './SubscriptionFields'

const SubscriptionSettings = component<
  { config: EditableSubscription; recording?: boolean; editorKey: string } & {
    onChange?: (...args: [patch: Partial<EditableSubscription>]) => unknown
  }
>((_scope, props) => {
  const { t, locale } = desktopStrings()

  const renderContent = () => {
    const language = locale.value
    return createElement(SubscriptionFields, {
      config: { ...props.config },
      recording: !!props.recording,
      editorKey: props.editorKey,
      change: (patch) => props.onChange?.(patch),
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default SubscriptionSettings
