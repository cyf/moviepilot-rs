import { Button, Tab, TabList } from '@fluentui/react-components'
import {
  CheckmarkCircleRegular,
  DeleteRegular,
  ErrorCircleRegular,
  InfoRegular,
  MailInboxRegular,
  WarningRegular,
} from '@fluentui/react-icons'
import type { Notification } from '@/shared/api/generated'
import { messageText, type TranslationKey } from '@/shared/i18n'

export type InboxView = 'notifications' | 'telegram'
type Translate = (key: TranslationKey) => string

export function NotificationTabs({
  view,
  change,
  t,
}: {
  view: InboxView
  change: (view: InboxView) => void
  t: Translate
}) {
  return (
    <TabList
      selectedValue={view}
      selectTabOnFocus
      aria-label={t('messagingViews')}
      onTabSelect={(_, { value }) => {
        if (value === 'notifications' || value === 'telegram') change(value)
      }}
    >
      <Tab id="notifications-tab" value="notifications" aria-controls="notifications-panel">
        {t('messagingNotificationsTab')}
      </Tab>
      <Tab id="telegram-tab" value="telegram" aria-controls="telegram-panel">
        {t('messagingTitle')}
      </Tab>
    </TabList>
  )
}

const statuses = {
  info: InfoRegular,
  success: CheckmarkCircleRegular,
  warning: WarningRegular,
  error: ErrorCircleRegular,
} as const

export function Inbox({
  items,
  clearing,
  clear,
  date,
  status,
  t,
}: {
  items: readonly Notification[]
  clearing: boolean
  clear: () => void
  date: (date: string) => string
  status: (level: string) => string
  t: Translate
}) {
  return (
    <div className="inbox-surface">
      {items.length > 0 ? (
        <>
          <ul className="inbox-list" aria-label={t('messagingNotificationsTab')}>
            {items.map((item) => {
              const Icon = statuses[item.level as keyof typeof statuses] ?? InfoRegular
              return (
                <li key={item.id} className="inbox-row">
                  <span
                    className="inbox-severity"
                    data-level={item.level}
                    role="img"
                    aria-label={status(item.level)}
                    title={status(item.level)}
                  >
                    <Icon aria-hidden="true" />
                  </span>
                  <p>{messageText(item.message, item.localized_message)}</p>
                  <time dateTime={item.created_at}>{date(item.created_at)}</time>
                </li>
              )
            })}
          </ul>
          <div className="inbox-footer">
            <Button appearance="subtle" icon={<DeleteRegular />} disabled={clearing} onClick={clear}>
              {t('notificationClearInbox')}
            </Button>
          </div>
        </>
      ) : (
        <div className="inbox-empty">
          <MailInboxRegular aria-hidden="true" />
          <p>{t('noNotifications')}</p>
        </div>
      )}
    </div>
  )
}
