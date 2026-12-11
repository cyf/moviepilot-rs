import { createElement } from 'react'
import type { NamingRules } from '@/shared/api/generated'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { Naming } from './Naming'

const NamingPanel = component<{ modelValue: NamingRules; onModelValueChange?: (value: NamingRules) => void }>(
  (_scope, props) => {
    const model = controlled<NamingRules>(
      () => props.modelValue,
      (value) => props.onModelValueChange?.(value),
      props.modelValue,
    )
    const { t } = desktopStrings()
    const renderContent = () =>
      createElement(Naming, {
        rules: { ...model.value },
        update: (rules) => {
          model.value = rules
        },
        t,
      })
    return () => {
      return <div className={'shell-component'}>{renderContent()}</div>
    }
  },
)
export default NamingPanel
