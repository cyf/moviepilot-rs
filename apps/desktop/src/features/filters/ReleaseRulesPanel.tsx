import { createElement } from 'react'
import { component, desktopStrings } from '@/shared/controller'
import { ReleaseRules } from './ReleaseRules'

const ReleaseRulesPanel = component(() => {
  const { t, te } = desktopStrings()

  const renderContent = () =>
    createElement(ReleaseRules, {
      t: (key, values) => t(key, values ?? {}),
      hasLabel: te,
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default ReleaseRulesPanel
