import { createElement } from 'react'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { ScheduleFields } from './ScheduleFields'

const SubscriptionSchedule = component<
  { systemHours?: number } & { modelValue?: number | null; onModelValueChange?: (value: number | null) => void }
>((_scope, props) => {
  const model = controlled<number | null>(
    () => props.modelValue,
    (value) => props.onModelValueChange?.(value),
    null,
  )
  const { t } = desktopStrings()
  const renderContent = () =>
    createElement(ScheduleFields, {
      value: model.value,
      systemHours: props.systemHours,
      t,
      change: (value) => {
        model.value = value
      },
    })
  return () => {
    return <div className={'full-width shell-component'}>{renderContent()}</div>
  }
})
export default SubscriptionSchedule
