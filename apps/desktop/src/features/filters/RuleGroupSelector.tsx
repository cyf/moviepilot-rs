import { createElement } from 'react'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { RuleGroupPicker } from './RuleGroupPicker'

const RuleGroupSelector = component<{ modelValue?: string[]; onModelValueChange?: (value: string[]) => void }>(
  (_scope, props) => {
    const selected = controlled<string[]>(
      () => props.modelValue,
      (value) => props.onModelValueChange?.(value),
      (() => [])(),
    )
    const { t } = desktopStrings()
    const renderContent = () =>
      createElement(RuleGroupPicker, {
        selected: [...selected.value],
        t,
        change: (value) => {
          selected.value = value
        },
      })
    return () => {
      return <div className={'shell-component'}>{renderContent()}</div>
    }
  },
)
export default RuleGroupSelector
