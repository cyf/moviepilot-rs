import { createElement } from 'react'
import type { SubscriptionSource, SubscriptionSourcePolicy } from '@/shared/api/generated'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { SourceFields } from './SourceFields'

const SubscriptionSources = component<
  { source: SubscriptionSource } & {
    modelValue?: SubscriptionSourcePolicy | undefined
    onModelValueChange?: (value: SubscriptionSourcePolicy | undefined) => void
  }
>((_scope, props) => {
  const model = controlled<SubscriptionSourcePolicy | undefined>(
    () => props.modelValue,
    (value) => props.onModelValueChange?.(value),
    undefined,
  )
  const { t } = desktopStrings()
  const renderContent = () =>
    createElement(SourceFields, {
      source: props.source,
      value: model.value,
      t,
      change: (value) => {
        model.value = value
      },
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default SubscriptionSources
