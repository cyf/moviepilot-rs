import { createElement } from 'react'
import { desktop } from '@/shared/api/client'
import { component, controlled, desktopStrings, state as observableState } from '@/shared/controller'
import { connections, loadConnections } from './connections'
import { type DownloadReviewItem, ReviewDownload } from './ReviewDownload'

const DownloadReviewPanel = component<
  {
    item: DownloadReviewItem | null
    downloaderName: string
    inheritedDirectory?: string | null
    categoryKind?: string
    checking: boolean
    submitting: boolean
    ready: boolean
    destinationFailure: string
    submissionFailure: string
  } & { target: string | null; onTargetChange?: (value: string | null) => void } & {
    directory: string | null
    onDirectoryChange?: (value: string | null) => void
  } & { category: string | null; onCategoryChange?: (value: string | null) => void } & {
    onClose?: (...args: []) => unknown
  } & { onSubmit?: (...args: []) => unknown } & { onReviewDestination?: (...args: []) => unknown }
>((scope, props) => {
  const target = controlled<string | null>(
    () => props.target,
    (value) => props.onTargetChange?.(value),
    props.target,
  )
  const directory = controlled<string | null>(
    () => props.directory,
    (value) => props.onDirectoryChange?.(value),
    props.directory,
  )
  const category = controlled<string | null>(
    () => props.category,
    (value) => props.onCategoryChange?.(value),
    props.category,
  )

  const { t } = desktopStrings()
  const registryFailure = observableState<unknown>(null)
  let registryRequest = 0

  async function reloadRegistry() {
    const request = ++registryRequest
    registryFailure.value = null
    if (!desktop || !props.item) return
    try {
      await loadConnections()
    } catch (error) {
      if (request === registryRequest) registryFailure.value = error
    }
  }
  scope.watch(
    () => props.item?.id,
    () => void reloadRegistry(),
  )

  const renderContent = () =>
    createElement(ReviewDownload, {
      ...props,
      instances: connections.value.instances,
      registryFailure: registryFailure.value,
      target: target.value,
      directory: directory.value,
      category: category.value,
      changeTarget: (value) => {
        target.value = value
      },
      changeDirectory: (value) => {
        directory.value = value
      },
      changeCategory: (value) => {
        category.value = value
      },
      reloadRegistry,
      reviewDestination: () => props.onReviewDestination?.(),
      close: () => props.onClose?.(),
      submit: () => props.onSubmit?.(),
      t,
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default DownloadReviewPanel
