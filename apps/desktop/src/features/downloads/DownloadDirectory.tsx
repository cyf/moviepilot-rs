import { createElement } from 'react'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { DestinationDirectory } from './DestinationFields'

const DownloadDirectory = component<
  { modelValue: string | null | undefined; onModelValueChange?: (value: string | null | undefined) => void } & {
    inherited?: string | null
    systemDefault?: boolean
    routedDefault?: boolean
  }
>((_scope, props) => {
  const model = controlled<string | null | undefined>(
    () => props.modelValue,
    (value) => props.onModelValueChange?.(value),
    props.modelValue,
  )

  const { t } = desktopStrings()
  const renderContent = () =>
    createElement(DestinationDirectory, {
      ...props,
      t,
      directory: model.value,
      change: (value) => {
        model.value = value
      },
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default DownloadDirectory
