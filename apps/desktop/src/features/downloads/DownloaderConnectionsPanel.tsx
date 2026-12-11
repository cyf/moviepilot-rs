import { createElement } from 'react'
import { component, desktopStrings } from '@/shared/controller'
import { connections, loadConnections } from './connections'
import { DownloaderConnections } from './DownloaderConnections'

const DownloaderConnectionsPanel = component(() => {
  const { t, locale } = desktopStrings()
  const renderContent = () =>
    createElement(DownloaderConnections, { state: connections.value, load: loadConnections, t, locale: locale.value })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default DownloaderConnectionsPanel
