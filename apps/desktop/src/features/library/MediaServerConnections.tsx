import {
  Badge,
  Button,
  Checkbox,
  Field,
  Input,
  MessageBar,
  MessageBarActions,
  MessageBarBody,
  Select,
} from '@fluentui/react-components'
import { AddRegular } from '@fluentui/react-icons'
import type { MediaServerConfig, MediaServerInstance, ServerLibrary } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { ScanPathFields } from './ScanPathFields'
import './server-connections.css'

type Translate = (key: TranslationKey, params?: Record<string, string | number>) => string
type Login = { username: string; password: string; access_code: string }

const scanProviders = new Set(['jellyfin', 'emby', 'plex', 'vyo', 'trimemedia', 'ugreen_internal', 'zspace'])

export function MediaServerConnections({
  servers,
  editing,
  busy,
  tested,
  error,
  edit,
  test,
  remove,
  retry,
  t,
}: {
  servers: readonly MediaServerInstance[]
  editing: React.ReactNode
  busy: boolean
  tested: string | null
  error: string
  edit: (config?: MediaServerConfig) => void
  test: (id: string) => void
  remove: (config: MediaServerConfig) => void
  retry: () => void
  t: Translate
}) {
  const title = t('serverConnections')
  return (
    <section className="server-connections" aria-label={title} aria-busy={busy}>
      <div className="server-connections-heading">
        <h2>{title}</h2>
        <Button icon={<AddRegular />} disabled={busy} onClick={() => edit()}>
          {t('serverAdd')}
        </Button>
      </div>
      {servers.map(({ config, credential_saved }) => (
        <article key={config.id} className="server-connection-row">
          <div>
            <div className="server-connection-actions">
              <h3>{config.name}</h3>
              {!config.enabled && (
                <Badge appearance="tint" color="subtle">
                  {t('disabled')}
                </Badge>
              )}
            </div>
            <p>{config.url}</p>
            <p>
              {providerLabel(config.kind, t)} · {t(credential_saved ? 'credentialSaved' : 'credentialMissing')}
              {config.sync_enabled &&
                config.enabled &&
                ` · ${t('serverIntervalSummary', { minutes: config.sync_interval_minutes })}`}
            </p>
          </div>
          <div className="server-connection-actions">
            <Button size="small" disabled={busy} onClick={() => edit(config)}>
              {t('settings')}
            </Button>
            {config.enabled && (
              <Button size="small" appearance="subtle" disabled={busy} onClick={() => test(config.id)}>
                {t(tested === config.id ? 'connectionSuccess' : 'test')}
              </Button>
            )}
            <Button size="small" appearance="subtle" disabled={busy} onClick={() => remove(config)}>
              {t('remove')}
            </Button>
          </div>
        </article>
      ))}
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
          <MessageBarActions>
            <Button size="small" disabled={busy} onClick={retry}>
              {t('browseRetry')}
            </Button>
          </MessageBarActions>
        </MessageBar>
      )}
      {editing}
    </section>
  )
}

const providers = [
  ['jellyfin', 'Jellyfin'],
  ['emby', 'Emby'],
  ['plex', 'Plex'],
  ['kodi', 'Kodi'],
  ['navidrome', 'Navidrome'],
  ['vyo', 'Vyo'],
] as const
const localizedProviders = {
  trimemedia: 'trimeProvider',
  zspace: 'zspaceProvider',
  ugreen: 'ugreenProvider',
  ugreen_internal: 'ugreenInternalProvider',
} as const

function providerLabel(kind: string, t: Translate) {
  if (Object.hasOwn(localizedProviders, kind)) return t(localizedProviders[kind as keyof typeof localizedProviders])
  return providers.find(([id]) => id === kind)?.[1] ?? kind
}

export function MediaServerEditor({
  draft,
  credentials,
  update,
  changeProvider,
  library,
  busy,
  canSave,
  cancel,
  submit,
  t,
}: {
  draft: MediaServerConfig
  credentials: {
    usesLogin: boolean
    editingLogin: boolean
    token: string
    setToken: (value: string) => void
    clear: boolean
    setClear: (value: boolean) => void
    saved: boolean
    login: Login
    changeLogin: (values: Partial<Login>) => void
  }
  update: (values: Partial<MediaServerConfig>) => void
  changeProvider: (provider: string) => void
  library: {
    items: readonly ServerLibrary[]
    all: boolean
    setAll: (value: boolean) => void
    load: () => void
    canLoad: boolean
  }
  busy: boolean
  canSave: boolean
  cancel: () => void
  submit: () => void
  t: Translate
}) {
  const selected = draft.sync_libraries
  const { login, changeLogin } = credentials
  return (
    <form
      className="server-connection-editor"
      aria-label={t('serverEdit')}
      onSubmit={(event) => {
        event.preventDefault()
        submit()
      }}
    >
      <h3>{t(draft.id ? 'serverEdit' : 'serverAdd')}</h3>
      <fieldset disabled={busy}>
        <div className="server-connection-fields">
          <Field label={t('serverConnectionName')}>
            <Input value={draft.name} required maxLength={100} onChange={(_, data) => update({ name: data.value })} />
          </Field>
          <Field label={t('mediaServer')}>
            <Select value={draft.kind} onChange={(_, data) => changeProvider(data.value)}>
              {[...providers.map(([id]) => id), ...Object.keys(localizedProviders)].map((kind) => (
                <option key={kind} value={kind}>
                  {providerLabel(kind, t)}
                </option>
              ))}
            </Select>
          </Field>
          <Field label={t('serviceUrl')} className="full-width">
            <Input
              value={draft.url}
              type="url"
              required
              maxLength={4096}
              spellCheck={false}
              onChange={(_, data) => update({ url: data.value })}
            />
          </Field>
        </div>
        <div className="server-connection-fields">
          {credentials.usesLogin ? (
            <>
              <Field label={t('username')}>
                <Input
                  value={login.username}
                  disabled={credentials.clear}
                  required={credentials.editingLogin && !credentials.clear}
                  autoComplete="off"
                  maxLength={256}
                  onChange={(_, data) => changeLogin({ username: data.value })}
                />
              </Field>
              <Field label={t('password')}>
                <Input
                  value={login.password}
                  type="password"
                  disabled={credentials.clear}
                  required={credentials.editingLogin && !credentials.clear}
                  autoComplete="new-password"
                  maxLength={1024}
                  onChange={(_, data) => changeLogin({ password: data.value })}
                />
              </Field>
              {draft.kind === 'trimemedia' && (
                <Field label={t('trimeAccessCode')}>
                  <Input
                    value={login.access_code}
                    type="password"
                    disabled={credentials.clear}
                    autoComplete="off"
                    maxLength={512}
                    onChange={(_, data) => changeLogin({ access_code: data.value })}
                  />
                </Field>
              )}
            </>
          ) : (
            <Field
              label={t('apiKey')}
              hint={t(
                draft.kind === 'kodi'
                  ? 'kodiTokenHint'
                  : draft.kind === 'navidrome'
                    ? 'navidromeTokenHint'
                    : 'serverTokenHint',
              )}
              className="full-width"
            >
              <Input
                value={credentials.token}
                type="password"
                disabled={credentials.clear}
                autoComplete="new-password"
                maxLength={8192}
                onChange={(_, data) => credentials.setToken(data.value)}
              />
            </Field>
          )}
          {credentials.saved && (
            <div className="full-width">
              <Checkbox
                label={t(credentials.usesLogin ? 'serverClearLogin' : 'serverClearToken')}
                checked={credentials.clear}
                onChange={(_, data) => credentials.setClear(data.checked === true)}
              />
            </div>
          )}
        </div>
        <div className="server-connection-fields">
          <div>
            <Checkbox
              label={t('serverEnabled')}
              checked={draft.enabled}
              onChange={(_, data) => update({ enabled: data.checked === true })}
            />
            <Checkbox
              label={t('serverSyncEnabled')}
              checked={draft.sync_enabled}
              onChange={(_, data) => update({ sync_enabled: data.checked === true })}
            />
          </div>
          <Field label={t('serverInterval')}>
            <Input
              value={Number.isFinite(draft.sync_interval_minutes) ? String(draft.sync_interval_minutes) : ''}
              type="number"
              min={1}
              max={10080}
              step={1}
              required
              onChange={(event) => update({ sync_interval_minutes: event.currentTarget.valueAsNumber })}
            />
          </Field>
          {scanProviders.has(draft.kind) && (
            <ScanPathFields paths={draft.scan_paths ?? []} change={(scan_paths) => update({ scan_paths })} t={t} />
          )}
        </div>
        <div className="server-library-selection">
          <div className="server-connections-heading">
            <h3>{t('serverLibraries')}</h3>
            <Button size="small" disabled={!library.canLoad} onClick={library.load}>
              {t('serverLoadLibraries')}
            </Button>
          </div>
          {!library.canLoad && <p>{t('serverLoadHint')}</p>}
          <Checkbox
            label={t('serverAllLibraries')}
            checked={library.all}
            disabled={!library.items.length && library.all}
            onChange={(_, data) => library.setAll(data.checked === true)}
          />
          {!library.all && (
            <>
              {library.items.map(({ id, name }) => (
                <Checkbox
                  key={id}
                  label={name}
                  checked={selected.includes(id)}
                  onChange={(_, { checked }) =>
                    update({
                      sync_libraries: checked ? [...selected, id] : selected.filter((item) => item !== id),
                    })
                  }
                />
              ))}
              {!selected.length && <p>{t('serverSelectAtLeastOne')}</p>}
              {!library.items.length && !!selected.length && (
                <p>{t('serverSelectedLibraries', { ids: selected.join(', ') })}</p>
              )}
            </>
          )}
        </div>
      </fieldset>
      <div className="server-connection-actions">
        <Button appearance="primary" type="submit" disabled={busy || !canSave}>
          {t('save')}
        </Button>
        <Button disabled={busy} onClick={cancel}>
          {t('cancel')}
        </Button>
      </div>
    </form>
  )
}
