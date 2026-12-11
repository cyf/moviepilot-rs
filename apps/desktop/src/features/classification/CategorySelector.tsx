import { createElement } from 'react'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { CategoryPicker } from './CategoryPicker'

const CategorySelector = component<
  { modelValue: string | null | undefined; onModelValueChange?: (value: string | null | undefined) => void } & {
    kind?: string
    label?: string
    emptyLabel?: string
    hint?: string
    disabled?: boolean
  }
>((_scope, props) => {
  const model = controlled<string | null | undefined>(
    () => props.modelValue,
    (value) => props.onModelValueChange?.(value),
    props.modelValue,
  )

  const { t } = desktopStrings()
  const renderContent = () =>
    createElement(CategoryPicker, {
      ...props,
      t,
      value: model.value,
      change: (value) => {
        model.value = value
      },
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default CategorySelector
