import { createElement } from 'react'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { AcquireSearch } from './AcquireControls'

const AcquireSearchFields = component<
  { recording?: boolean; busy: boolean; disabled: boolean } & {
    modelValue: string
    onModelValueChange?: (value: string) => void
  }
>((_scope, props) => {
  const query = controlled<string>(
    () => props.modelValue,
    (value) => props.onModelValueChange?.(value),
    props.modelValue,
  )
  const { t, locale } = desktopStrings()

  const renderContent = () => {
    const language = locale.value
    return createElement(AcquireSearch, {
      ...props,
      recording: !!props.recording,
      query: query.value,
      edit: (value) => {
        query.value = value
      },
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default AcquireSearchFields
