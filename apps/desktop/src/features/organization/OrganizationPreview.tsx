import { createElement } from 'react'
import type { OrganizationPlan } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'
import { PlanReview } from './PlanReview'

const OrganizationPreview = component<{ plan: OrganizationPlan }>((_scope, props) => {
  const { t } = desktopStrings()
  const renderContent = () => createElement(PlanReview, { plan: props.plan, t })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default OrganizationPreview
