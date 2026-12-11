import { createElement } from 'react'
import type { Media } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'
import { MediaGrid } from './MediaGrid'

const MediaCards = component<{ items: Media[] } & { onSelect?: (...args: [media: Media]) => unknown }>(
  (_scope, props) => {
    const { t } = desktopStrings()
    const renderContent = () =>
      createElement(MediaGrid, {
        items: [...props.items],
        movies: t('movies'),
        television: t('tv'),
        select: (media) => props.onSelect?.(media),
      })
    return () => {
      return <div className={'shell-component'}>{renderContent()}</div>
    }
  },
)
export default MediaCards
