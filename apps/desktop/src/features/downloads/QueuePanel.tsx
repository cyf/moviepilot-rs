import { createElement } from 'react'
import type { Download, DownloadQueueAction } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'
import { DownloadQueue, type QueueView } from './DownloadQueue'

const QueuePanel = component<
  { view: QueueView } & { onSearch?: (...args: []) => unknown } & {
    onSelectAll?: (...args: [selected: boolean]) => unknown
  } & { onSelect?: (...args: [download: Download, selected: boolean]) => unknown } & {
    onBatch?: (...args: [action: 'resume' | 'pause' | 'recheck']) => unknown
  } & { onBatchRemove?: (...args: []) => unknown } & {
    onControl?: (...args: [download: Download, action: 'resume' | 'pause' | 'recheck']) => unknown
  } & { onPriority?: (...args: [download: Download, action: DownloadQueueAction]) => unknown } & {
    onFiles?: (...args: [download: Download]) => unknown
  } & { onSettings?: (...args: [download: Download]) => unknown } & {
    onRemove?: (...args: [download: Download]) => unknown
  } & { onOrganize?: (...args: [download: Download]) => unknown }
>((_scope, props) => {
  const { t } = desktopStrings()
  const renderContent = () =>
    createElement(DownloadQueue, {
      t,
      view: props.view,
      actions: {
        search: () => props.onSearch?.(),
        selectAll: (selected) => props.onSelectAll?.(selected),
        select: (download, selected) => props.onSelect?.(download, selected),
        batch: (action) => props.onBatch?.(action),
        batchRemove: () => props.onBatchRemove?.(),
        control: (download, action) => props.onControl?.(download, action),
        priority: (download, action) => props.onPriority?.(download, action),
        files: (download) => props.onFiles?.(download),
        settings: (download) => props.onSettings?.(download),
        remove: (download) => props.onRemove?.(download),
        organize: (download) => props.onOrganize?.(download),
      },
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default QueuePanel
