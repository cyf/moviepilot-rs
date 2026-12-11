import { createElement } from 'react'
import { component, controlled } from '@/shared/controller'
import { PlanApproval } from './PlanApproval'

const PlanApprovalPanel = component<
  { modelValue: boolean; onModelValueChange?: (value: boolean) => void } & {
    discard?: boolean
    locked: boolean
    ready: boolean
    confirmation: string
    label: string
  } & { onApply?: (...args: []) => unknown }
>((_scope, props) => {
  const approved = controlled<boolean>(
    () => props.modelValue,
    (value) => props.onModelValueChange?.(value),
    props.modelValue,
  )

  const renderContent = () => {
    return createElement(PlanApproval, {
      ...props,
      approved: approved.value,
      setApproved: (value) => {
        approved.value = value
      },
      apply: () => props.onApply?.(),
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default PlanApprovalPanel
