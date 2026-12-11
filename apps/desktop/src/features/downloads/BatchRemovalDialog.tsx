import { createElement } from 'react'
import type { DownloadRemovalBatchPreview } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'
import { BatchRemoval } from './BatchRemoval'

const BatchRemovalDialog = component<
  { preview: DownloadRemovalBatchPreview | null; busy: boolean; error: string } & {
    onClose?: (...args: []) => unknown
  } & { onSubmit?: (...args: [value: { deleteFiles: boolean; filesConfirmed: boolean }]) => unknown }
>((_scope, props) => {
  const { t } = desktopStrings()

  const renderContent = () =>
    createElement(BatchRemoval, {
      ...props,
      t: (key, values) => t(key, values ?? {}),
      dismiss: () => props.onClose?.(),
      submit: (value) => props.onSubmit?.(value),
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default BatchRemovalDialog
