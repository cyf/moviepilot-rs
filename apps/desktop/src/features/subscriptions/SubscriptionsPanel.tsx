import { createElement } from 'react'
import type { Media, Subscription } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'
import { type SubscriptionData, Subscriptions } from './Subscriptions'

const SubscriptionsPanel = component<
  SubscriptionData & { onEdit?: (...args: [subscription: Subscription]) => unknown } & {
    onReview?: (...args: [subscription: Subscription, shareId: number]) => unknown
  } & { onToggle?: (...args: [subscription: Subscription]) => unknown } & {
    onRemove?: (...args: [subscription: Subscription]) => unknown
  } & { onRun?: (...args: []) => unknown } & { onBrowse?: (...args: []) => unknown } & {
    onRefresh?: (...args: []) => unknown
  } & { onDetails?: (...args: [media: Media]) => unknown } & { onSearch?: (...args: [media: Media]) => unknown }
>((_scope, props) => {
  const { t, locale } = desktopStrings()

  const renderContent = () =>
    createElement(Subscriptions, {
      ...props,
      locale: locale.value,
      t: (key, values) => (typeof values === 'number' ? t(key, values) : t(key, values ?? {})),
      edit: (subscription) => props.onEdit?.(subscription),
      review: (subscription, shareId) => props.onReview?.(subscription, shareId),
      toggle: (subscription) => props.onToggle?.(subscription),
      remove: (subscription) => props.onRemove?.(subscription),
      run: () => props.onRun?.(),
      browse: () => props.onBrowse?.(),
      refresh: () => props.onRefresh?.(),
      details: (media) => props.onDetails?.(media),
      search: (media) => props.onSearch?.(media),
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default SubscriptionsPanel
