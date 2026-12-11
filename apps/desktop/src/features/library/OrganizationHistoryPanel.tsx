import { createElement } from 'react'
import { component, desktopStrings } from '@/shared/controller'
import { OrganizationHistory } from './OrganizationHistory'

const OrganizationHistoryPanel = component<
  { day: string | null; revision: number } & { onClearDay?: (...args: []) => unknown }
>((_scope, props) => {
  const { locale, t } = desktopStrings()
  const renderContent = () =>
    createElement(OrganizationHistory, { ...props, t, locale: locale.value, clearDay: () => props.onClearDay?.() })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default OrganizationHistoryPanel
