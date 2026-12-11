import { createElement } from 'react'
import type { MusicExploreRequest } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'
import { ExploreFilters } from './ExploreFilters'

const MusicExploreFilters = component<
  { filters: MusicExploreRequest } & { onChange?: (...args: [change: Partial<MusicExploreRequest>]) => unknown }
>((_scope, props) => {
  const { t, locale } = desktopStrings()

  const renderContent = () => {
    const language = locale.value
    return createElement(ExploreFilters, {
      filters: { ...props.filters },
      t: (key) => t(key, {}, { locale: language }),
      onChange: (change) => props.onChange?.(change),
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default MusicExploreFilters
