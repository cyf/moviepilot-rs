import { createElement } from 'react'
import { component, desktopStrings } from '@/shared/controller'
import { PostProcessing } from './PostProcessing'

const PostProcessingPanel = component<
  { revision: number; enabled: boolean } & { onSettings?: (...args: []) => unknown } & {
    onLibrary?: (...args: []) => unknown
  } & { onRefresh?: (...args: []) => unknown }
>((_scope, props) => {
  const { t, locale } = desktopStrings()

  const renderContent = () =>
    createElement(PostProcessing, {
      ...props,
      locale: locale.value,
      t: (key, values) => t(key, values ?? {}),
      settings: () => props.onSettings?.(),
      library: () => props.onLibrary?.(),
      refresh: () => props.onRefresh?.(),
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default PostProcessingPanel
