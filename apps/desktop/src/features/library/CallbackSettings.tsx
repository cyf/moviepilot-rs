import { Badge, Button, Checkbox, Field, Input, MessageBar, MessageBarBody, Spinner } from '@fluentui/react-components'
import { ArrowClockwiseRegular, KeyRegular } from '@fluentui/react-icons'
import type { CallbackConfig, CallbackReceiptPage, CallbackStatus } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './server-connections.css'

type Translate = (key: TranslationKey, params?: Record<string, string | number>) => string

type Controls = {
  busy: boolean
  available: boolean
  healthLoading: boolean
  receiptsLoading: boolean
  dirty: boolean
  stale: boolean
  refresh: () => void
  save: () => void
  reload: () => void
}

function CallbackMessage({ children, intent }: { children: string; intent: 'warning' | 'error' | 'success' }) {
  if (!children) return null
  return (
    <MessageBar intent={intent} role={intent === 'error' ? 'alert' : intent === 'success' ? 'status' : 'note'}>
      <MessageBarBody>{children}</MessageBarBody>
    </MessageBar>
  )
}

export function CallbackSettings({
  status,
  draft,
  stateLabel,
  action,
  credentials,
  receipts,
  errors,
  notice,
  update,
  t,
}: {
  status: CallbackStatus | null
  draft: CallbackConfig | null
  stateLabel: string
  action: Controls & { discarding: boolean; keepDraft: () => void }
  credentials: {
    token: string
    changeToken: (token: string) => void
    returned: string
    hide: () => void
    confirm: boolean
    request: () => void
    cancel: () => void
    rotate: () => void
  }
  receipts: React.ReactNode
  errors: string[]
  notice: string
  update: (change: Partial<CallbackConfig>) => void
  t: Translate
}) {
  const title = t('callbacksTitle')
  const loading = action.healthLoading || action.receiptsLoading
  const locked = action.busy || !action.available
  return (
    <section className="server-connections callback-settings" aria-label={title}>
      <div className="server-connections-heading">
        <h2>{title}</h2>
        <Button
          icon={loading ? <Spinner size="tiny" /> : <ArrowClockwiseRegular />}
          disabled={loading || locked}
          onClick={action.refresh}
        >
          {t('callbacksRefresh')}
        </Button>
      </div>
      {errors.map((message) => (
        <CallbackMessage key={message} intent="error">
          {message}
        </CallbackMessage>
      ))}
      {status && draft && (
        <>
          <div className="server-connection-actions">
            <Badge appearance="tint" color={status.running ? 'success' : 'subtle'}>
              {stateLabel}
            </Badge>
            <p>{t(status.token_saved ? 'callbacksTokenSaved' : 'callbacksTokenMissing')}</p>
          </div>
          {status.endpoint && (
            <Field label={t('callbacksEndpoint')}>
              <Input value={status.endpoint} readOnly spellCheck={false} />
            </Field>
          )}
          <CallbackMessage intent="success">{notice}</CallbackMessage>
          <form
            className="server-connection-editor"
            aria-label={title}
            onSubmit={(event) => {
              event.preventDefault()
              action.save()
            }}
          >
            <fieldset disabled={locked}>
              <div className="server-connection-fields">
                <div className="full-width callback-options">
                  <Checkbox
                    label={t('callbacksEnabled')}
                    checked={draft.enabled}
                    onChange={(_, data) => update({ enabled: data.checked === true })}
                  />
                  <Checkbox
                    label={t('callbacksBodyDedup')}
                    checked={draft.body_dedup}
                    onChange={(_, data) => update({ body_dedup: data.checked === true })}
                  />
                  <p>{t('callbacksBodyDedupHint')}</p>
                </div>
                <Field label={t('callbacksAddress')}>
                  <Input
                    value={draft.bind_address}
                    required
                    maxLength={45}
                    spellCheck={false}
                    onChange={(_, data) => update({ bind_address: data.value })}
                  />
                </Field>
                <Field label={t('callbacksPort')}>
                  <Input
                    type="number"
                    value={Number.isFinite(draft.port) ? String(draft.port) : ''}
                    required
                    min={1024}
                    max={65535}
                    step={1}
                    onChange={(event) => update({ port: event.currentTarget.valueAsNumber })}
                  />
                </Field>
                <p className="full-width">{t('callbacksReachability')}</p>
                <Field label={t('callbacksToken')} hint={t('callbacksTokenHint')} className="full-width">
                  <Input
                    value={credentials.token}
                    type="password"
                    autoComplete="new-password"
                    maxLength={256}
                    spellCheck={false}
                    placeholder={status.token_saved ? '••••••••' : ''}
                    onChange={(_, data) => credentials.changeToken(data.value)}
                  />
                </Field>
              </div>
              {action.stale && <CallbackMessage intent="warning">{t('callbacksStale')}</CallbackMessage>}
              <div className="server-connection-actions">
                <Button type="submit" appearance="primary" disabled={!action.dirty || locked}>
                  {t('callbacksSave')}
                </Button>
                <Button disabled={action.healthLoading || locked} onClick={action.reload}>
                  {t('callbacksReload')}
                </Button>
              </div>
            </fieldset>
          </form>
          {action.discarding && (
            <div className="callback-confirmation">
              <p>{t('callbacksDiscardPrompt')}</p>
              <div className="server-connection-actions">
                <Button disabled={locked} onClick={action.reload}>
                  {t('callbacksDiscard')}
                </Button>
                <Button appearance="subtle" disabled={locked} onClick={action.keepDraft}>
                  {t('cancel')}
                </Button>
              </div>
            </div>
          )}
          <div className="callback-confirmation">
            <Button icon={<KeyRegular />} disabled={locked || action.dirty} onClick={credentials.request}>
              {t('callbacksRotate')}
            </Button>
            {action.dirty && <p>{t('callbacksRotateFirst')}</p>}
            {credentials.confirm && (
              <>
                <p>{t('callbacksRotatePrompt')}</p>
                <div className="server-connection-actions">
                  <Button appearance="primary" disabled={locked || action.dirty} onClick={credentials.rotate}>
                    {t('callbacksRotateConfirm')}
                  </Button>
                  <Button appearance="subtle" disabled={locked} onClick={credentials.cancel}>
                    {t('cancel')}
                  </Button>
                </div>
              </>
            )}
            {credentials.returned && (
              <>
                <Field label={t('callbacksReturnedToken')} hint={t('callbacksOneTime')}>
                  <Input value={credentials.returned} readOnly autoComplete="off" spellCheck={false} />
                </Field>
                <Button appearance="subtle" onClick={credentials.hide}>
                  {t('callbacksDismissToken')}
                </Button>
              </>
            )}
          </div>
        </>
      )}
      {receipts}
    </section>
  )
}

export function CallbackReceipts({
  receipts,
  loading,
  error,
  page,
  load,
  date,
  reason,
  t,
}: {
  receipts: CallbackReceiptPage
  loading: boolean
  error: string
  page: number
  load: (page: number) => void
  date: (value: string) => string
  reason: (code: string) => string
  t: Translate
}) {
  const title = t('callbacksReceipts')
  return (
    <section className="callback-receipts" aria-label={title} aria-busy={loading}>
      <h3>{title}</h3>
      <p>{t('callbacksAcknowledgement')}</p>
      <CallbackMessage intent="error">{error}</CallbackMessage>
      {!receipts.items.length && !loading && !error && <p>{t('callbacksEmpty')}</p>}
      <div>
        {receipts.items.map((receipt) => (
          <article key={receipt.id} className="callback-receipt" data-receipt-id={receipt.id}>
            <div className="server-connections-heading">
              <h4>{receipt.source || t('callbacksUnknownSource')}</h4>
              <Badge
                appearance="tint"
                color={receipt.state === 'processed' ? 'success' : receipt.state === 'rejected' ? 'danger' : 'subtle'}
              >
                {t(`callbacksState_${receipt.state}`)}
              </Badge>
            </div>
            <p>
              {t('callbacksReceived', { time: date(receipt.received_at) })}
              {receipt.finished_at && ` · ${t('callbacksFinished', { time: date(receipt.finished_at) })}`}
            </p>
            {receipt.error_code && <p className="callback-receipt-error">{reason(receipt.error_code)}</p>}
            {!!receipt.events.length && (
              <details>
                <summary>{t('callbacksEvents', { count: receipt.events.length })}</summary>
                <ul>
                  {receipt.events.map((event, index) => (
                    <li key={index}>
                      <strong>{event.event}</strong>
                      <p>{t('callbacksEventChannel', { channel: event.channel })}</p>
                      {event.server_name && <p>{t('callbacksEventServer', { server: event.server_name })}</p>}
                      {event.item_name && <p>{t('callbacksEventItem', { item: event.item_name })}</p>}
                      {event.media_source && event.media_id && (
                        <p>{t('callbacksEventIdentity', { source: event.media_source, id: event.media_id })}</p>
                      )}
                    </li>
                  ))}
                </ul>
              </details>
            )}
          </article>
        ))}
      </div>
      {!!receipts.total && (
        <nav className="server-connection-actions" aria-label={title}>
          {receipts.pages > 1 && (
            <Button size="small" disabled={loading || page <= 1} onClick={() => load(page - 1)}>
              {t('callbacksPrevious')}
            </Button>
          )}
          <p>{t('callbacksPage', { page: receipts.page, pages: receipts.pages, total: receipts.total })}</p>
          {receipts.pages > 1 && (
            <Button size="small" disabled={loading || page >= receipts.pages} onClick={() => load(page + 1)}>
              {t('callbacksNext')}
            </Button>
          )}
        </nav>
      )}
    </section>
  )
}
