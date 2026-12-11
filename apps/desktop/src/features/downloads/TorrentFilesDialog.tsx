import { createElement } from 'react'
import type { Download } from '@/shared/api/generated'
import { TorrentFiles, type TorrentSelection } from './TorrentFiles'
export type TorrentFilesDialogHandle = { open: (download: Download, downloaderId?: string) => void; busy: boolean }

import type { Ref } from 'react'
import { component, desktopStrings, state as observableState, shallowState } from '@/shared/controller'

const TorrentFilesDialog = component<
  { ref?: Ref<TorrentFilesDialogHandle> } & { onRefresh?: (...args: []) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const selection = shallowState<TorrentSelection | null>(null)
  const busy = observableState(false)

  function open({ hash, name }: Pick<Download, 'hash' | 'name'>, downloaderId = 'legacy') {
    if (busy.value) return
    busy.value = true
    selection.value = { hash, name, downloaderId }
  }

  function busyChange(value: boolean) {
    busy.value = value
  }

  const renderContent = () =>
    createElement(TorrentFiles, {
      selection: selection.value,
      close: () => {
        selection.value = null
      },
      busyChange,
      refresh: () => props.onRefresh?.(),
      locale: locale.value,
      t,
    })

  scope.expose({
    open,
    get busy() {
      return busy.value
    },
  })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default TorrentFilesDialog
