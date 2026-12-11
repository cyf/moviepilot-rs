import { Button, Checkbox, Field, Input, MessageBar, MessageBarBody, Select } from '@fluentui/react-components'
import type { WebhookConfig, WebhookReceiptPage } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './webhooks.css'

export function Webhooks({
  workflows,
  selected,
  draft,
  endpoint,
  token,
  tokenSaved,
  showToken,
  receipts,
  date,
  busy,
  error,
  status,
  actions,
  t,
}: {
  workflows: { id: string; name: string }[]
  selected: string
  draft: WebhookConfig | null
  endpoint?: string | null
  token: string
  tokenSaved?: boolean
  showToken: boolean
  receipts: WebhookReceiptPage
  date: (value: string) => string
  busy: boolean
  error: string
  status: string
  actions: {
    toggle: (opened: boolean) => void
    select: (id: string) => void
    rename: (name: string) => void
    setToken: (token: string) => void
    generate: () => void
    toggleToken: () => void
    enable: (value: boolean) => void
    save: () => void
    reload: () => void
    rotate?: () => void
    remove?: () => void
    page: (page: number) => void
  }
  t: (key: TranslationKey, params?: Record<string, string>) => string
}) {
  return (
    <details
      className="workflow-webhooks"
      onToggle={(event) => {
        if (event.target === event.currentTarget) actions.toggle(event.currentTarget.open)
      }}
    >
      <summary>{t('webhookTitle')}</summary>
      <div className="workflow-webhook-content">
        {!workflows.length ? (
          <p className="webhook-muted">{t('webhookNoWorkflows')}</p>
        ) : (
          <Field label={t('webhookChoose')}>
            <Select disabled={busy} value={selected} onChange={(_, data) => actions.select(data.value)}>
              <option value="">{t('webhookSelect')}</option>
              {workflows.map((workflow) => (
                <option key={workflow.id} value={workflow.id}>
                  {workflow.name}
                </option>
              ))}
            </Select>
          </Field>
        )}
        {error && (
          <MessageBar intent="error" role="alert">
            <MessageBarBody>{error}</MessageBarBody>
          </MessageBar>
        )}
        {status && (
          <MessageBar intent="success" role="status">
            <MessageBarBody>{status}</MessageBarBody>
          </MessageBar>
        )}
        {draft && (
          <>
            <form
              className="workflow-webhook-form"
              onSubmit={(event) => {
                event.preventDefault()
                actions.save()
              }}
            >
              <Field label={t('webhookName')}>
                <Input
                  value={draft.name}
                  required
                  maxLength={120}
                  disabled={busy}
                  onChange={(_, data) => actions.rename(data.value)}
                />
              </Field>
              <div>
                <Field label={t('webhookToken')} hint={t('webhookTokenHint')}>
                  <Input
                    type={showToken ? 'text' : 'password'}
                    value={token}
                    autoComplete="new-password"
                    minLength={16}
                    maxLength={256}
                    required={!tokenSaved}
                    placeholder={tokenSaved ? '••••••••' : ''}
                    disabled={busy}
                    onChange={(_, data) => actions.setToken(data.value)}
                  />
                </Field>
                <div className="workflow-webhook-actions">
                  <Button size="small" appearance="subtle" disabled={busy} onClick={actions.generate}>
                    {t('webhookGenerate')}
                  </Button>
                  <Button size="small" appearance="subtle" disabled={!token} onClick={actions.toggleToken}>
                    {t(showToken ? 'webhookHide' : 'webhookShow')}
                  </Button>
                </div>
              </div>
              <Checkbox
                label={t('webhookEnabled')}
                checked={draft.enabled}
                disabled={busy}
                onChange={(_, data) => actions.enable(data.checked === true)}
              />
              {endpoint ? (
                <Field label={t('webhookEndpoint')} hint={t('webhookRequestHint')}>
                  <Input readOnly value={endpoint} />
                </Field>
              ) : (
                tokenSaved && <p className="webhook-muted">{t('webhookOffline')}</p>
              )}
              <div className="workflow-webhook-actions">
                <Button type="submit" appearance="primary" disabled={busy}>
                  {t('webhookSave')}
                </Button>
                <Button appearance="subtle" disabled={busy} onClick={actions.reload}>
                  {t('webhookRefresh')}
                </Button>
                {actions.rotate && (
                  <Button appearance="subtle" disabled={busy} onClick={actions.rotate}>
                    {t('webhookRotate')}
                  </Button>
                )}
                {actions.remove && (
                  <Button appearance="subtle" disabled={busy} onClick={actions.remove}>
                    {t('webhookDelete')}
                  </Button>
                )}
              </div>
            </form>
            <section className="workflow-webhook-receipts" aria-label={t('webhookReceipts')}>
              <h3>{t('webhookReceipts')}</h3>
              {!receipts.items.length && <p className="webhook-muted">{t('webhookNoReceipts')}</p>}
              {receipts.items.map((receipt) => (
                <article key={receipt.id} className="webhook-receipt">
                  <p>{t('webhookReceiptId', { id: receipt.request_id })}</p>
                  <small>{date(receipt.received_at)}</small>
                  <details>
                    <summary>{t('webhookPayload')}</summary>
                    <pre>{JSON.stringify(receipt.payload, null, 2)}</pre>
                  </details>
                </article>
              ))}
              {receipts.pages > 1 && (
                <div className="workflow-webhook-actions">
                  <Button
                    size="small"
                    disabled={busy || receipts.page <= 1}
                    onClick={() => actions.page(receipts.page - 1)}
                  >
                    {t('previousPage')}
                  </Button>
                  <span>{t('libraryPage', { page: String(receipts.page), pages: String(receipts.pages) })}</span>
                  <Button
                    size="small"
                    disabled={busy || receipts.page >= receipts.pages}
                    onClick={() => actions.page(receipts.page + 1)}
                  >
                    {t('nextPage')}
                  </Button>
                </div>
              )}
            </section>
          </>
        )}
      </div>
    </details>
  )
}
