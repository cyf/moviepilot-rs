import { createElement } from 'react'
import { desktop } from '@/shared/api/client'
import { component, controlled, desktopStrings, state as observableState } from '@/shared/controller'
import { connections, loadConnections } from './connections'
import { DownloaderTarget } from './DestinationFields'

const DownloaderSelector = component<
  { modelValue?: string | null; onModelValueChange?: (value: string | null) => void } & {
    siteRouting?: boolean
    hint?: string
  }
>((scope, props) => {
  const selected = controlled<string | null>(
    () => props.modelValue,
    (value) => props.onModelValueChange?.(value),
    null,
  )

  const failure = observableState<unknown>(null)
  const { t } = desktopStrings()
  async function load() {
    try {
      await loadConnections()
      failure.value = null
    } catch (error) {
      failure.value = error
    }
  }
  scope.mount(() => {
    if (desktop) void load()
  })
  const renderContent = () =>
    createElement(DownloaderTarget, {
      ...props,
      t,
      selected: selected.value,
      instances: connections.value.instances,
      failure: failure.value,
      change: (value) => {
        selected.value = value
      },
      retry: () => void load(),
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default DownloaderSelector
