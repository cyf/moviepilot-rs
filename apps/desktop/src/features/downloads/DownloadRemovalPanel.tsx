import { createElement } from 'react'
import type { Download } from '@/shared/api/generated'
import { connections } from './connections'
import { DownloadRemoval, type RemovalCandidate } from './DownloadRemoval'
export type DownloadRemovalPanelHandle = { preview: (download: Download, downloaderId?: string) => void; busy: boolean }

import type { Ref } from 'react'
import { component, desktopStrings, state as observableState, shallowState } from '@/shared/controller'

const DownloadRemovalPanel = component<
  { revision: number } & { ref?: Ref<DownloadRemovalPanelHandle> } & { onRefresh?: (...args: []) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const candidate = shallowState<RemovalCandidate | null>(null)
  const busy = observableState(false)

  function preview(download: Download, downloaderId = 'legacy') {
    if (busy.value || candidate.value) return
    busy.value = true
    candidate.value = { download, downloaderId, routed: connections.value.instances.length > 0 }
  }

  function busyChange(value: boolean) {
    busy.value = value
  }

  const renderContent = () =>
    createElement(DownloadRemoval, {
      revision: props.revision,
      candidate: candidate.value,
      dismiss: () => {
        candidate.value = null
      },
      busyChange,
      refresh: () => props.onRefresh?.(),
      locale: locale.value,
      t: (key, values) => t(key, values ?? {}),
    })

  scope.expose({
    preview,
    get busy() {
      return busy.value
    },
  })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default DownloadRemovalPanel
