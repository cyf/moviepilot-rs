import { Badge, Button, Checkbox, Field, Input, MessageBar, MessageBarBody, Select } from '@fluentui/react-components'
import { AddRegular, ArrowClockwiseRegular } from '@fluentui/react-icons'
import { useId } from 'react'
import type { ModelConfig, ModelProtocol, ModelProvider } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './model-settings.css'

type Translate = (key: TranslationKey, params?: Record<string, string | number>) => string

const protocols: Record<ModelProtocol, TranslationKey> = {
  openai_responses: 'assistantResponses',
  openai_chat: 'assistantChatProtocol',
  anthropic: 'assistantAnthropic',
  gemini: 'assistantGemini',
}

export function ModelSettingsView({
  available,
  busy,
  loaded,
  providers,
  error,
  replies,
  catalogs,
  editor,
  open,
  refresh,
  edit,
  catalog,
  test,
  remove,
  t,
}: {
  available: boolean
  busy: boolean
  loaded: boolean
  providers: ModelProvider[]
  error: string
  replies: Record<string, string>
  catalogs: Record<string, string[]>
  editor: React.ReactNode
  open: () => void
  refresh: () => void
  edit: (provider?: ModelProvider) => void
  catalog: (provider: ModelProvider) => void
  test: (provider: ModelProvider) => void
  remove: (provider: ModelProvider) => void
  t: Translate
}) {
  const title = t('assistantModels')
  return (
    <section className="model-settings" aria-label={title}>
      <details
        onToggle={(event) => {
          if (event.currentTarget === event.target && event.currentTarget.open) open()
        }}
      >
        <summary>{title}</summary>
        <div className="model-settings-body">
          {error && (
            <MessageBar intent="error" role="alert">
              <MessageBarBody>{error}</MessageBarBody>
            </MessageBar>
          )}
          {available ? (
            <div className="model-actions">
              <Button icon={<AddRegular />} disabled={busy} onClick={() => edit()}>
                {t('assistantAddModel')}
              </Button>
              <Button icon={<ArrowClockwiseRegular />} disabled={busy} onClick={refresh}>
                {t('refresh')}
              </Button>
            </div>
          ) : (
            <p>{t('assistantDesktop')}</p>
          )}
          {loaded && !providers.length && <p>{t('assistantNoModels')}</p>}
          {providers.map((provider) => {
            const { config, credential_saved } = provider
            const models = catalogs[config.id]
            const reply = replies[config.id]
            return (
              <article className="model-card" key={config.id}>
                <div className="model-actions">
                  <h3>{config.name}</h3>
                  {!config.enabled && (
                    <Badge appearance="tint" color="subtle">
                      {t('assistantModelDisabled')}
                    </Badge>
                  )}
                </div>
                <p>
                  {config.model} · {t(protocols[config.protocol])}
                </p>
                <p>{config.base_url}</p>
                <p>
                  {t(
                    config.credential_required
                      ? credential_saved
                        ? 'credentialSaved'
                        : 'credentialMissing'
                      : 'assistantNoCredential',
                  )}
                </p>
                <div className="model-actions">
                  <Button size="small" disabled={busy} onClick={() => edit(provider)}>
                    {t('assistantEditModel')}
                  </Button>
                  <Button size="small" disabled={busy || !config.enabled} onClick={() => catalog(provider)}>
                    {t('assistantLoadModels')}
                  </Button>
                  <Button size="small" disabled={busy || !config.enabled} onClick={() => test(provider)}>
                    {t('assistantTestModel')}
                  </Button>
                  <Button size="small" appearance="subtle" disabled={busy} onClick={() => remove(provider)}>
                    {t('remove')}
                  </Button>
                </div>
                {reply && (
                  <MessageBar intent="success" role="status">
                    <MessageBarBody>
                      {t('assistantModelTestSuccess')} {reply}
                    </MessageBarBody>
                  </MessageBar>
                )}
                {models && (
                  <details>
                    <summary>{t('assistantAvailableModels', { count: models.length })}</summary>
                    <ul>
                      {models.map((model) => (
                        <li key={model}>
                          <code>{model}</code>
                        </li>
                      ))}
                    </ul>
                  </details>
                )}
              </article>
            )
          })}
          {editor}
        </div>
      </details>
    </section>
  )
}

export function ModelEditor({
  draft,
  busy,
  endpoints,
  catalog,
  credentials,
  update,
  chooseProtocol,
  submit,
  cancel,
  t,
}: {
  draft: ModelConfig
  busy: boolean
  endpoints: Record<ModelProtocol, string>
  catalog: string[]
  credentials: {
    key: string
    clear: boolean
    changeKey: (value: string) => void
    changeClear: (value: boolean) => void
  }
  update: (patch: Partial<ModelConfig>) => void
  chooseProtocol: (protocol: ModelProtocol) => void
  submit: () => void
  cancel: () => void
  t: Translate
}) {
  const catalogId = useId()
  return (
    <form
      className="model-editor"
      aria-label={t('assistantModelEditor')}
      onSubmit={(event) => {
        event.preventDefault()
        submit()
      }}
    >
      <h3>{t('assistantModelEditor')}</h3>
      <fieldset disabled={busy}>
        <div className="model-editor-fields">
          <Field label={t('assistantModelName')}>
            <Input value={draft.name} required maxLength={100} onChange={(_, data) => update({ name: data.value })} />
          </Field>
          <Field label={t('assistantProtocol')}>
            <Select value={draft.protocol} onChange={(_, data) => chooseProtocol(data.value as ModelProtocol)}>
              {(Object.keys(protocols) as ModelProtocol[]).map((protocol) => (
                <option key={protocol} value={protocol}>
                  {t(protocols[protocol])}
                </option>
              ))}
            </Select>
          </Field>
          <Field label={t('assistantBaseUrl')} hint={t('assistantBaseUrlHint')} className="full-width">
            <Input
              value={draft.base_url}
              type="url"
              required
              maxLength={2048}
              placeholder={endpoints[draft.protocol]}
              onChange={(_, data) => update({ base_url: data.value })}
            />
          </Field>
          <Field label={t('assistantModelId')}>
            <Input
              value={draft.model}
              list={catalogId}
              required
              maxLength={200}
              onChange={(_, data) => update({ model: data.value })}
            />
          </Field>
          <Field label={t('assistantMaxTokens')}>
            <Input
              type="number"
              value={Number.isFinite(draft.max_output_tokens) ? String(draft.max_output_tokens) : ''}
              min={32}
              max={32768}
              step={1}
              required
              onChange={(event) => update({ max_output_tokens: event.currentTarget.valueAsNumber })}
            />
          </Field>
        </div>
        <datalist id={catalogId}>
          {catalog.map((model) => (
            <option key={model} value={model} />
          ))}
        </datalist>
        <div className="model-editor-options">
          <Checkbox
            label={t('assistantStreamReplies')}
            checked={draft.stream}
            onChange={(_, data) => update({ stream: data.checked === true })}
          />
          <p>{t('assistantStreamHint')}</p>
          <Checkbox
            label={t('enabled')}
            checked={draft.enabled}
            onChange={(_, data) => update({ enabled: data.checked === true })}
          />
          <Checkbox
            label={t('assistantRequireCredential')}
            checked={draft.credential_required}
            onChange={(_, data) => update({ credential_required: data.checked === true })}
          />
        </div>
        <Field label={t('assistantApiKey')} hint={t('assistantKeyHint')}>
          <Input
            value={credentials.key}
            type="password"
            autoComplete="new-password"
            maxLength={8192}
            disabled={!draft.credential_required || credentials.clear}
            onChange={(_, data) => credentials.changeKey(data.value)}
          />
        </Field>
        {draft.id && (
          <Checkbox
            label={t('assistantClearCredential')}
            checked={credentials.clear}
            onChange={(_, data) => credentials.changeClear(data.checked === true)}
          />
        )}
        <div className="model-actions">
          <Button type="submit" appearance="primary" disabled={busy}>
            {t('assistantSaveModel')}
          </Button>
          <Button disabled={busy} onClick={cancel}>
            {t('cancel')}
          </Button>
        </div>
      </fieldset>
    </form>
  )
}
