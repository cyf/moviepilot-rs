import { createElement } from 'react'
import type { Download, DownloadHistory as History, Media } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'
import { connections } from './connections'
import { DownloadHistory } from './DownloadHistory'

const DownloadHistoryPanel = component<
  { history: History; downloads: Download[] } & { onRefresh?: (...args: []) => unknown } & {
    onLibrary?: (...args: []) => unknown
  } & {
    onOrganize?: (...args: [selection: { download: Download; media: Media | null; downloaderId: string }]) => unknown
  }
>((_scope, props) => {
  const { t, locale } = desktopStrings()
  const renderContent = () =>
    createElement(DownloadHistory, {
      ...props,
      connections: connections.value.instances,
      locale: locale.value,
      t,
      refresh: () => props.onRefresh?.(),
      library: () => props.onLibrary?.(),
      organize: (selection) => props.onOrganize?.(selection),
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default DownloadHistoryPanel
