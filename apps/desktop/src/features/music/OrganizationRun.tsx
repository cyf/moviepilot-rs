import { createElement } from 'react'
import { component, desktopStrings } from '@/shared/controller'
import { OrganizationRun } from './OrganizationControls'

const OrganizationRunPanel = component<
  {
    progress: { completed: number; total: number; detail: string } | null
    running: boolean
    refreshLocked: boolean
    cancelLocked: boolean
    cancelling: boolean
  } & { onRefresh?: (...args: []) => unknown } & { onCancel?: (...args: []) => unknown }
>((_scope, props) => {
  const { t, locale } = desktopStrings()

  const renderContent = () => {
    const language = locale.value
    return createElement(OrganizationRun, {
      ...props,
      refresh: () => props.onRefresh?.(),
      cancel: () => props.onCancel?.(),
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default OrganizationRunPanel
