import { Badge, Button, ProgressBar, Tab, TabList } from '@fluentui/react-components'
import { AddRegular, ArrowClockwiseRegular, CheckmarkRegular, DismissRegular, PlayRegular } from '@fluentui/react-icons'
import type { TranslationKey } from '@/shared/i18n'
import './subscription-toolbar.css'

const views = {
  titles: 'subscriptions',
  calendar: 'subscriptionCalendar',
  feeds: 'rssFeeds',
  history: 'acquisitionHistory',
  completed: 'subscriptionCompletionHistory',
} as const satisfies Record<string, TranslationKey>

export type SubscriptionView = keyof typeof views
export type SearchBatchView = {
  title: string
  label: string
  progress: number
  detail: string
  canCancel: boolean
  canDismiss: boolean
}

export function SubscriptionToolbar({
  view,
  count,
  uncertain,
  busy,
  refreshing,
  batch,
  t,
  changeView,
  selecting,
  toggleSelecting,
  browse,
  run,
  refresh,
  reconcile,
  cancelBatch,
  dismissBatch,
}: {
  view: SubscriptionView
  count: number
  uncertain: number
  busy: boolean
  refreshing: boolean
  batch: SearchBatchView | null
  t: (key: TranslationKey) => string
  changeView: (view: SubscriptionView) => void
  selecting: boolean
  toggleSelecting: () => void
  browse: () => void
  run: () => void
  refresh: () => void
  reconcile: () => void
  cancelBatch: () => void
  dismissBatch: () => void
}) {
  return (
    <div className="subscription-toolbar">
      <TabList
        aria-label={t('subscriptions')}
        selectedValue={view}
        onTabSelect={(_, { value }) => {
          if (typeof value === 'string' && Object.hasOwn(views, value)) changeView(value as SubscriptionView)
        }}
      >
        {Object.entries(views).map(([id, label]) => (
          <Tab key={id} id={`subscription-tab-${id}`} value={id} aria-controls={`subscription-panel-${id}`}>
            {t(label)}
            {id === 'history' && uncertain > 0 && (
              <Badge appearance="tint" color="warning" size="small">
                {uncertain}
              </Badge>
            )}
          </Tab>
        ))}
      </TabList>
      {view === 'titles' && (
        <div className="subscription-commands">
          <Button appearance="primary" icon={<AddRegular />} onClick={browse}>
            {t('addSubscription')}
          </Button>
          <Button icon={<PlayRegular />} disabled={busy || !count} onClick={run}>
            {t('runNow')}
          </Button>
          <Button
            className="refresh-resources"
            icon={<ArrowClockwiseRegular />}
            disabled={busy || refreshing}
            onClick={refresh}
          >
            {t('subscriptionRefreshResources')}
          </Button>
          <Button icon={<CheckmarkRegular />} disabled={busy || !count} onClick={reconcile}>
            {t('subscriptionReconcile')}
          </Button>
          <Button disabled={busy || !count} onClick={toggleSelecting}>
            {t(selecting ? 'cancel' : 'subscriptionSelect')}
          </Button>
        </div>
      )}
      {view === 'titles' && batch && (
        <div className="search-batch" role="status">
          <div className="search-batch-copy">
            <div className="search-batch-heading">
              <strong>{batch.title}</strong>
              <span>{batch.label}</span>
            </div>
            <ProgressBar value={batch.progress} max={100} aria-label={batch.label} />
            {batch.detail && <p className="helper">{batch.detail}</p>}
          </div>
          {batch.canCancel && (
            <Button size="small" icon={<DismissRegular />} onClick={cancelBatch}>
              {t('subscriptionSearchBatchCancel')}
            </Button>
          )}
          {!batch.canCancel && batch.canDismiss && (
            <Button appearance="subtle" icon={<DismissRegular />} aria-label={t('close')} onClick={dismissBatch} />
          )}
        </div>
      )}
    </div>
  )
}
