import { Button, Checkbox, Field, Input, MessageBar, MessageBarBody, Select } from '@fluentui/react-components'
import { AddRegular, ArrowClockwiseRegular, SettingsRegular } from '@fluentui/react-icons'
import type { ReactNode } from 'react'
import type { AgentSessionPage, ModelProvider } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './assistant.css'

export type TranslateAssistant = (key: TranslationKey, params?: Record<string, string | number>) => string

export function ProviderField({
  providers,
  value,
  setValue,
  required,
  disabled,
  t,
}: {
  providers: ModelProvider[]
  value: string
  setValue: (value: string) => void
  required?: boolean
  disabled?: boolean
  t: TranslateAssistant
}) {
  return (
    <Field label={t('assistantProvider')}>
      <Select value={value} required={required} disabled={disabled} onChange={(_, data) => setValue(data.value)}>
        <option value="" disabled>
          {t('assistantChooseProvider')}
        </option>
        {providers.map(({ config }) => (
          <option key={config.id} value={config.id}>
            {config.name} · {config.model}
          </option>
        ))}
      </Select>
    </Field>
  )
}

export function CreateConversation({
  busy,
  providers,
  provider,
  title,
  query,
  total,
  selectedCount,
  tools,
  setProvider,
  setTitle,
  setQuery,
  changeTool,
  submit,
  t,
}: {
  busy: boolean
  providers: ModelProvider[]
  provider: string
  title: string
  query: string
  total: number
  selectedCount: number
  tools: { id: string; label: string; readOnly: boolean; selected: boolean }[]
  setProvider: (value: string) => void
  setTitle: (value: string) => void
  setQuery: (value: string) => void
  changeTool: (name: string, checked: boolean) => void
  submit: () => void
  t: TranslateAssistant
}) {
  return (
    <form
      className="assistant-create"
      aria-label={t('assistantNewChat')}
      onSubmit={(event) => {
        event.preventDefault()
        submit()
      }}
    >
      <fieldset disabled={busy}>
        <div className="assistant-form-fields">
          <ProviderField providers={providers} value={provider} setValue={setProvider} required t={t} />
          <Field label={t('assistantChatTitle')}>
            <Input
              value={title}
              maxLength={120}
              placeholder={t('assistantDefaultTitle')}
              onChange={(_, data) => setTitle(data.value)}
            />
          </Field>
        </div>
        <p className="assistant-muted">{t('assistantPrivacy')}</p>
        {!providers.length && <p className="assistant-muted">{t('assistantNoModels')}</p>}
        <details>
          <summary>{t('assistantAllowedTools')}</summary>
          <div className="assistant-tool-picker">
            <p className="assistant-muted">{t('assistantToolsHint')}</p>
            <Field label={t('mcpFindTools')}>
              <Input type="search" value={query} onChange={(_, data) => setQuery(data.value)} />
            </Field>
            <p className="assistant-muted">{t('mcpToolCount', { selected: selectedCount, total })}</p>
            <div className="assistant-tool-policy">
              {tools.map(({ id, label, readOnly, selected }) => (
                <Checkbox
                  key={id}
                  label={`${label} · ${t(readOnly ? 'mcpReadOnly' : 'mcpAction')}`}
                  checked={selected}
                  onChange={(_, data) => changeTool(id, data.checked === true)}
                />
              ))}
            </div>
          </div>
        </details>
        <Button appearance="primary" type="submit" disabled={!provider}>
          {t('assistantCreate')}
        </Button>
      </fieldset>
    </form>
  )
}

export function AssistantView({
  available,
  busy,
  error,
  listing,
  selected,
  createForm,
  conversation,
  toggleCreate,
  reload,
  settings,
  open,
  changePage,
  t,
}: {
  available: boolean
  busy: boolean
  error: string
  listing: AgentSessionPage
  selected: string
  createForm: ReactNode
  conversation: ReactNode
  toggleCreate: () => void
  reload: () => void
  settings: () => void
  open: (id: string) => void
  changePage: (page: number) => void
  t: TranslateAssistant
}) {
  return (
    <section className="assistant-panel" aria-label={t('assistant')}>
      <div className="assistant-toolbar">
        <Button
          appearance="primary"
          icon={<AddRegular />}
          aria-expanded={!!createForm}
          disabled={!available || busy}
          onClick={toggleCreate}
        >
          {t('assistantNewChat')}
        </Button>
        <Button icon={<ArrowClockwiseRegular />} disabled={!available || busy} onClick={reload}>
          {t('refresh')}
        </Button>
        <Button appearance="subtle" icon={<SettingsRegular />} onClick={settings}>
          {t('assistantConfigureModels')}
        </Button>
      </div>
      {!available && (
        <MessageBar>
          <MessageBarBody>{t('assistantDesktop')}</MessageBarBody>
        </MessageBar>
      )}
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
      {createForm}
      <div className="assistant-layout">
        <aside className="assistant-sessions" aria-label={t('assistantConversations')}>
          <h2>{t('assistantConversations')}</h2>
          {!listing.items.length && <p className="assistant-muted">{t('assistantNoChats')}</p>}
          {listing.items.map((chat) => (
            <Button
              key={chat.id}
              className="assistant-session"
              appearance="subtle"
              aria-current={chat.id === selected ? 'true' : undefined}
              disabled={busy}
              onClick={() => open(chat.id)}
            >
              <span>
                <strong>{chat.title}</strong>
                <small>
                  {t(`assistantState_${chat.state}`)} · {chat.message_count}
                </small>
              </span>
            </Button>
          ))}
          {listing.pages > 1 && (
            <nav className="assistant-toolbar" aria-label={t('assistantConversations')}>
              <Button size="small" disabled={busy || listing.page <= 1} onClick={() => changePage(listing.page - 1)}>
                {t('assistantPrevious')}
              </Button>
              <span>
                {listing.page} / {listing.pages}
              </span>
              <Button
                size="small"
                disabled={busy || listing.page >= listing.pages}
                onClick={() => changePage(listing.page + 1)}
              >
                {t('assistantNext')}
              </Button>
            </nav>
          )}
        </aside>
        {conversation ?? (
          <div className="assistant-empty">
            <h2>{t('assistantWelcome')}</h2>
            <p className="assistant-muted">{t('assistantWelcomeHint')}</p>
          </div>
        )}
      </div>
    </section>
  )
}
