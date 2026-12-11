import { createElement } from 'react'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { ImdbOption } from './ImdbOption'

const ImdbPreference = component<{ modelValue?: boolean; onModelValueChange?: (value: boolean) => void }>(
  (_scope, props) => {
    const model = controlled<boolean>(
      () => props.modelValue,
      (value) => props.onModelValueChange?.(value),
      false,
    )
    const { t } = desktopStrings()
    const renderContent = () =>
      createElement(ImdbOption, {
        value: model.value,
        label: t('searchPreferImdb'),
        hint: t('searchPreferImdbHint'),
        change: (value) => {
          model.value = value
        },
      })
    return () => {
      return <div className={'shell-component'}>{renderContent()}</div>
    }
  },
)
export default ImdbPreference
