import {
  Badge,
  Button,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  DrawerBody,
  DrawerHeader,
  DrawerHeaderTitle,
  OverlayDrawer,
  Skeleton,
  SkeletonItem,
  useRestoreFocusSource,
  useRestoreFocusTarget,
} from '@fluentui/react-components'
import {
  AddRegular,
  ArrowClockwiseRegular,
  DeleteRegular,
  DismissRegular,
  HistoryRegular,
  PauseRegular,
  PlayRegular,
  SendRegular,
  SettingsRegular,
} from '@fluentui/react-icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import { Telegram } from '@/features/messaging/Telegram'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  Notification,
  NotificationChannel,
  NotificationChannelConfig,
  NotificationCredential,
  NotificationDelivery,
  NotificationDeliveryState,
} from '@/shared/api/generated'
import { localizedError, messageText, type TranslationKey } from '@/shared/i18n'
import { useTranslation } from '@/shared/i18n/useTranslation'
import { ChannelEditor, channelName, levelKeys, type Translate } from './ChannelEditor'
import { Inbox, type InboxView, NotificationTabs } from './Inbox'
import './notifications.css'

const deliveryStates: Record<NotificationDeliveryState, TranslationKey> = {
  pending: 'notificationPending',
  sending: 'notificationSending',
  sent: 'notificationSent',
  failed: 'notificationFailed',
  uncertain: 'notificationUncertain',
  cancelled: 'notificationCancelled',
}

export interface NotificationsData {
  view: InboxView
  messagingOpened: boolean
  revision: number
  items: readonly Notification[]
  clearing: boolean
  date: (date: string) => string
  status: (level: string) => string
}

export function Notifications({
  view,
  messagingOpened,
  change,
  ...data
}: Omit<NotificationsData, 'date'> & {
  change: (view: InboxView) => void
  refresh: () => void
  clear: () => void
}) {
  const { t, language } = useTranslation()
  const date = (value: string) => new Date(value).toLocaleString(language)
  const [panel, setPanel] = useState<DrawerView>()
  const restore = useRestoreFocusTarget()

  function manageChannels() {
    change('notifications')
    setPanel('channels')
  }

  return (
    <div className="notifications-workspace">
      <div className="notification-toolbar">
        <NotificationTabs view={view} change={change} t={t} />
        {view === 'notifications' && (
          <div className="notification-tools">
            <Button {...restore} appearance="subtle" icon={<HistoryRegular />} onClick={() => setPanel('history')}>
              {t('notificationHistory')}
            </Button>
            <Button {...restore} appearance="subtle" icon={<SettingsRegular />} onClick={() => setPanel('channels')}>
              {t('notificationChannels')}
            </Button>
          </div>
        )}
      </div>
      <div
        id="notifications-panel"
        role="tabpanel"
        aria-labelledby="notifications-tab"
        hidden={view !== 'notifications'}
      >
        <Delivery {...data} date={date} t={t} panel={panel} showPanel={setPanel} />
      </div>
      <div id="telegram-panel" role="tabpanel" aria-labelledby="telegram-tab" hidden={view !== 'telegram'}>
        {messagingOpened && (
          <Telegram
            active={view === 'telegram'}
            revision={data.revision}
            date={date}
            t={t}
            manageChannels={manageChannels}
          />
        )}
      </div>
    </div>
  )
}

type Confirmation = { label: TranslationKey; message: string; run: () => void }
type DrawerView = 'channels' | 'history'

function Delivery({
  revision,
  items,
  clearing,
  date,
  status,
  t,
  refresh,
  clear,
  panel,
  showPanel,
}: Omit<NotificationsData, 'view' | 'messagingOpened'> & {
  t: Translate
  refresh: () => void
  clear: () => void
  panel: DrawerView | undefined
  showPanel: (view?: DrawerView) => void
}) {
  const [channels, setChannels] = useState<NotificationChannel[]>([])
  const [deliveries, setDeliveries] = useState<NotificationDelivery[]>([])
  const [total, setTotal] = useState(0)
  const [page, setPage] = useState(0)
  const [loaded, setLoaded] = useState(!desktop)
  const [busy, setBusy] = useState('')
  const [error, setError] = useState<unknown>(null)
  const [notice, setNotice] = useState<TranslationKey>()
  const [editor, setEditor] = useState<{ channel?: NotificationChannel }>()
  const [confirmation, setConfirmation] = useState<Confirmation>()
  const request = useRef(0)
  const running = useRef(false)
  const restore = useRestoreFocusSource()
  const errorText = error ? errorMessage(error) : ''
  const drawerTitle = t(panel === 'history' ? 'notificationHistory' : 'notificationChannels')

  const load = useCallback(async (historyPage: number) => {
    if (!desktop) return
    const current = ++request.current
    try {
      const [saved, history] = await Promise.all([
        api({ type: 'notification_channels' }),
        api({ type: 'notification_deliveries', args: { page: historyPage } }),
      ])
      if (current !== request.current) return
      setChannels(saved)
      setDeliveries(history.items ?? [])
      setTotal(history.total ?? 0)
    } catch (error) {
      if (current === request.current) setError(error)
    } finally {
      if (current === request.current) setLoaded(true)
    }
  }, [])

  useEffect(() => {
    void load(page)
    return () => {
      request.current++
    }
  }, [revision, page, load])

  async function task(id: string, action: () => Promise<void>) {
    if (running.current) return
    running.current = true
    setBusy(id)
    setError(null)
    setNotice(undefined)
    try {
      await action()
    } catch (error) {
      setError(error)
    } finally {
      running.current = false
      setBusy('')
    }
  }

  function edit(channel?: NotificationChannel) {
    setError(null)
    setEditor({ channel })
  }

  function closeEditor() {
    setError(null)
    setEditor(undefined)
  }

  function save(config: NotificationChannelConfig, credential: NotificationCredential | null) {
    void task('save', async () => {
      await api({ type: 'save_notification_channel', args: { config, credential } })
      closeEditor()
      setNotice('notificationSaved')
      await load(page)
      refresh()
    })
  }

  function toggle({ config }: NotificationChannel) {
    void task(config.id, async () => {
      await api({
        type: 'save_notification_channel',
        args: { config: { ...config, enabled: !config.enabled }, credential: null },
      })
      await load(page)
    })
  }

  function remove({ config }: NotificationChannel) {
    setConfirmation({
      label: 'remove',
      message: t('notificationRemove', { name: config.name }),
      run: () =>
        void task(config.id, async () => {
          await api({ type: 'delete_notification_channel', args: { id: config.id } })
          await load(page)
        }),
    })
  }

  function sendTest({ config }: NotificationChannel) {
    setConfirmation({
      label: 'notificationTest',
      message: t('notificationTestConfirm', { name: config.name }),
      run: () =>
        void task(config.id, async () => {
          await api({ type: 'test_notification_channel', args: { id: config.id } })
          setNotice('notificationQueued')
          showPanel('history')
          if (page === 0) await load(0)
          else setPage(0)
          refresh()
        }),
    })
  }

  function changeDelivery(delivery: NotificationDelivery, retry: boolean) {
    setConfirmation({
      label: retry ? 'notificationRetry' : 'notificationCancel',
      message: t(retry ? 'notificationRetryConfirm' : 'notificationCancelConfirm'),
      run: () =>
        void task(delivery.id, async () => {
          if (retry) await api({ type: 'retry_notification_delivery', args: { id: delivery.id, confirmed: true } })
          else await api({ type: 'cancel_notification_delivery', args: { id: delivery.id } })
          await load(page)
        }),
    })
  }

  function process() {
    void task('process', async () => {
      await api({ type: 'process_notification_queue' })
      await load(page)
    })
  }

  const notificationById = new Map(items.map((item) => [item.id, item]))
  return (
    <>
      <Inbox
        items={items}
        clearing={clearing}
        date={date}
        status={status}
        t={t}
        clear={() =>
          setConfirmation({
            label: 'notificationClearInbox',
            message: t('notificationClearConfirm'),
            run: clear,
          })
        }
      />
      {!editor && !confirmation && (
        <OverlayDrawer
          {...restore}
          className="notification-drawer"
          backdrop={{ className: 'notification-drawer-backdrop' }}
          open={!!panel}
          position="end"
          size="medium"
          aria-labelledby="notification-drawer-title"
          onOpenChange={(_, { open }) => {
            if (!open) showPanel()
          }}
        >
          <DrawerHeader>
            <DrawerHeaderTitle
              heading={{ id: 'notification-drawer-title' }}
              action={
                <Button
                  appearance="subtle"
                  icon={<DismissRegular />}
                  aria-label={t('close')}
                  onClick={() => showPanel()}
                />
              }
            >
              {drawerTitle}
            </DrawerHeaderTitle>
          </DrawerHeader>
          <DrawerBody>
            {notice && (
              <p className="notification-feedback" role="status">
                {t(notice)}
              </p>
            )}
            {errorText && !editor && (
              <div className="error-banner" role="alert">
                {errorText}
              </div>
            )}
            {panel === 'channels' && (
              <div className="notification-drawer-content">
                <div className="notification-drawer-actions">
                  <Button appearance="primary" icon={<AddRegular />} disabled={!!busy} onClick={() => edit()}>
                    {t('notificationAdd')}
                  </Button>
                </div>
                {!loaded && (
                  <Skeleton aria-busy="true">
                    <SkeletonItem size={48} />
                  </Skeleton>
                )}
                {loaded && channels.length === 0 && !errorText && (
                  <p className="notification-empty">{t('notificationNoChannels')}</p>
                )}
                {channels.length > 0 && (
                  <ul className="notification-list">
                    {channels.map((channel) => {
                      const { config } = channel
                      return (
                        <li key={config.id} className="notification-channel notification-list-row">
                          <div className="notification-row-summary">
                            <h3>{config.name}</h3>
                            <p>{[channelName(config.kind, t), config.target].filter(Boolean).join(' · ')}</p>
                            <p>
                              {config.levels
                                .map((level) => t(levelKeys[level as keyof typeof levelKeys] ?? 'statusInfo'))
                                .join(' · ')}
                            </p>
                            {config.kind !== 'desktop' && (
                              <p>{t(channel.credential_saved ? 'credentialSaved' : 'credentialMissing')}</p>
                            )}
                          </div>
                          <div className="notification-actions">
                            {config.enabled || <Badge appearance="outline">{t('disabled')}</Badge>}
                            <Button
                              appearance="secondary"
                              icon={<SendRegular />}
                              disabled={!!busy || !config.enabled}
                              onClick={() => sendTest(channel)}
                            >
                              {t('notificationTest')}
                            </Button>
                            <Button
                              appearance="subtle"
                              icon={<SettingsRegular />}
                              aria-label={`${t('notificationEdit')} ${config.name}`}
                              disabled={!!busy}
                              onClick={() => edit(channel)}
                            />
                            <Button
                              appearance="subtle"
                              icon={config.enabled ? <PauseRegular /> : <PlayRegular />}
                              aria-label={t(config.enabled ? 'pause' : 'resume')}
                              disabled={!!busy}
                              onClick={() => toggle(channel)}
                            />
                            <Button
                              appearance="subtle"
                              icon={<DeleteRegular />}
                              aria-label={`${t('remove')} ${config.name}`}
                              disabled={!!busy}
                              onClick={() => remove(channel)}
                            />
                          </div>
                        </li>
                      )
                    })}
                  </ul>
                )}
              </div>
            )}

            {panel === 'history' && (
              <div className="notification-drawer-content">
                <div className="notification-drawer-actions">
                  <Button appearance="secondary" icon={<ArrowClockwiseRegular />} disabled={!!busy} onClick={process}>
                    {t('notificationProcess')}
                  </Button>
                </div>
                {!loaded && (
                  <Skeleton aria-busy="true">
                    <SkeletonItem size={48} />
                  </Skeleton>
                )}
                {loaded && deliveries.length === 0 && !errorText && (
                  <p className="notification-empty">{t('notificationNoHistory')}</p>
                )}
                {deliveries.length > 0 && (
                  <ul className="notification-list">
                    {deliveries.map((delivery) => {
                      const item = notificationById.get(delivery.notification_id)
                      const canRetry = ['failed', 'uncertain', 'cancelled'].includes(delivery.state)
                      const canCancel = ['pending', 'sending'].includes(delivery.state)
                      return (
                        <li key={delivery.id} className="notification-delivery-row notification-list-row">
                          <div className="notification-row-summary">
                            <h3>{delivery.channel_name}</h3>
                            <p>{item ? messageText(item.message, item.localized_message) : delivery.notification_id}</p>
                            <p>
                              <time dateTime={delivery.created_at}>{date(delivery.created_at)}</time> ·{' '}
                              {t('notificationAttempts', { count: delivery.attempts })}
                            </p>
                            {delivery.error_code && (
                              <p className="feed-error">
                                {localizedError(
                                  ['credentials', 'authentication'].includes(delivery.error_code)
                                    ? 'notification_credentials'
                                    : delivery.error_code,
                                  t('errorNotificationApi'),
                                )}
                              </p>
                            )}
                          </div>
                          <div className="notification-actions">
                            <Badge
                              className="badge"
                              appearance="tint"
                              color={
                                delivery.state === 'sent'
                                  ? 'success'
                                  : delivery.state === 'failed'
                                    ? 'danger'
                                    : delivery.state === 'uncertain'
                                      ? 'warning'
                                      : 'informative'
                              }
                            >
                              {t(deliveryStates[delivery.state])}
                            </Badge>
                            {(canRetry || canCancel) && (
                              <Button disabled={!!busy} onClick={() => changeDelivery(delivery, canRetry)}>
                                {t(canRetry ? 'notificationRetry' : 'notificationCancel')}
                              </Button>
                            )}
                          </div>
                        </li>
                      )
                    })}
                  </ul>
                )}
                {(total > 50 || page > 0) && (
                  <div className="notification-actions notification-pagination">
                    <small>{t('notificationTotal', { count: total })}</small>
                    <Button
                      disabled={!!busy || page === 0}
                      onClick={() => {
                        setError(null)
                        setPage(page - 1)
                      }}
                    >
                      {t('notificationPrevious')}
                    </Button>
                    <Button
                      disabled={!!busy || (page + 1) * 50 >= total}
                      onClick={() => {
                        setError(null)
                        setPage(page + 1)
                      }}
                    >
                      {t('notificationNext')}
                    </Button>
                  </div>
                )}
              </div>
            )}
          </DrawerBody>
        </OverlayDrawer>
      )}

      {editor && (
        <ChannelEditor
          channel={editor.channel}
          saving={busy === 'save'}
          error={errorText}
          t={t}
          close={closeEditor}
          save={save}
        />
      )}
      {confirmation && (
        <Dialog
          open
          modalType="alert"
          onOpenChange={(_, { open }) => {
            if (!open) setConfirmation(undefined)
          }}
        >
          <DialogSurface>
            <DialogBody>
              <DialogTitle>{t(confirmation.label)}</DialogTitle>
              <DialogContent>{confirmation.message}</DialogContent>
              <DialogActions>
                <Button onClick={() => setConfirmation(undefined)}>{t('cancel')}</Button>
                <Button
                  appearance="primary"
                  onClick={() => {
                    setConfirmation(undefined)
                    confirmation.run()
                  }}
                >
                  {t(confirmation.label)}
                </Button>
              </DialogActions>
            </DialogBody>
          </DialogSurface>
        </Dialog>
      )}
    </>
  )
}
