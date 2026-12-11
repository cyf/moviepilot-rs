import {
  Badge,
  Button,
  Checkbox,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  Field,
  Input,
  Menu,
  MenuItem,
  MenuList,
  MenuPopover,
  MenuTrigger,
  MessageBar,
  MessageBarBody,
  Select,
  Spinner,
  Switch,
  useRestoreFocusSource,
  useRestoreFocusTarget,
} from '@fluentui/react-components'
import {
  AddRegular,
  CheckmarkCircleRegular,
  ChevronRightRegular,
  MoreHorizontalRegular,
  ServerRegular,
} from '@fluentui/react-icons'
import { useEffect, useId, useRef, useState } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { DownloaderConnections as Connections, DownloaderConfig } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { DestinationDirectory } from './DestinationFields'
import { providers } from './ProviderSettings'
import './connections.css'

type Translate = (key: TranslationKey, values?: Record<string, string>) => string

const newConnection: DownloaderConfig = {
  id: '',
  revision: '',
  name: '',
  kind: 'qbittorrent',
  url: '',
  username: '',
  enabled: true,
  download_directory: null,
  path_mappings: [],
}

export function DownloaderConnections({
  state,
  load,
  locale,
  t,
}: {
  state: Connections
  load: () => Promise<void>
  locale: string
  t: Translate
}) {
  const heading = useId()
  const restoreSource = useRestoreFocusSource()
  const restoreTarget = useRestoreFocusTarget()
  const [draft, setDraft] = useState<DownloaderConfig>()
  const [remove, setRemove] = useState<DownloaderConfig>()
  const [password, setPassword] = useState('')
  const [clearPassword, setClearPassword] = useState(false)
  const [busy, setBusy] = useState(desktop)
  const [failure, setFailure] = useState<unknown>()
  const [tested, setTested] = useState<string>()
  const inFlight = useRef(false)

  async function run(action: () => Promise<void>) {
    if (inFlight.current) return
    inFlight.current = true
    setBusy(true)
    setFailure(undefined)
    setTested(undefined)
    try {
      await action()
    } catch (error) {
      setFailure(error)
    } finally {
      inFlight.current = false
      setBusy(false)
    }
  }

  useEffect(() => {
    if (desktop) void run(load)
  }, [load])

  function edit(config = newConnection) {
    setFailure(undefined)
    setDraft(config)
    setPassword('')
    setClearPassword(false)
  }

  function closeEditor() {
    setDraft(undefined)
    setPassword('')
    setClearPassword(false)
    setFailure(undefined)
  }

  function update(changes: Partial<DownloaderConfig>) {
    setDraft((current) => current && { ...current, ...changes })
  }

  function setDefault(id: string | null) {
    void run(async () => {
      await api({ type: 'set_default_downloader', args: { id } })
      await load()
    })
  }

  function save(config: DownloaderConfig) {
    void run(async () => {
      await api({
        type: 'save_downloader_connection',
        args: { config, password: clearPassword ? '' : password || null },
      })
      closeEditor()
      await load()
    })
  }

  function deleteConnection(config: DownloaderConfig) {
    void run(async () => {
      await api({ type: 'delete_downloader_connection', args: { id: config.id, revision: config.revision } })
      setRemove(undefined)
      await load()
    })
  }

  const passwordSaved = state.instances.some(
    ({ config, credential_saved }) => config.id === draft?.id && credential_saved,
  )
  const failureMessage = failure != null && (
    <MessageBar intent="error" role="alert">
      <MessageBarBody>{errorMessage(failure)}</MessageBarBody>
    </MessageBar>
  )

  return (
    <section className="downloader-connections" lang={locale} aria-labelledby={heading} aria-busy={busy}>
      <div className="downloader-connections-heading">
        <h2 id={heading}>{t('downloaderConnections')}</h2>
        <Button {...restoreTarget} icon={<AddRegular />} disabled={busy} onClick={() => edit()}>
          {t('downloaderAdd')}
        </Button>
      </div>
      <div className="downloader-connections-list">
        <div className="downloader-connection">
          <ServerRegular aria-hidden />
          <div className="downloader-connection-info">
            <h3>{t('downloaderLegacy')}</h3>
            {!state.default_id && (
              <Badge appearance="tint" color="brand">
                {t('downloaderDefault')}
              </Badge>
            )}
          </div>
          {!!state.default_id && (
            <Button appearance="subtle" disabled={busy} onClick={() => setDefault(null)}>
              {t('downloaderMakeDefault')}
            </Button>
          )}
        </div>
        {state.instances.map(({ config, credential_saved }) => {
          const requiresPassword =
            config.kind === 'qbittorrent' ||
            (!!config.username && (config.kind !== 'rtorrent' || /^https?:/i.test(config.url)))
          return (
            <article className="downloader-connection" key={config.id}>
              <ServerRegular aria-hidden />
              <div className="downloader-connection-info">
                <h3>{config.name}</h3>
                {state.default_id === config.id && (
                  <Badge appearance="tint" color="brand">
                    {t('downloaderDefault')}
                  </Badge>
                )}
                {!config.enabled && (
                  <Badge appearance="tint" color="subtle">
                    {t('disabled')}
                  </Badge>
                )}
                <p>
                  {providers[config.kind].name} · {config.url}
                </p>
                {tested === config.id ? (
                  <p className="downloader-test-result" role="status">
                    <CheckmarkCircleRegular />
                    {t('connectionSuccess')}
                  </p>
                ) : (
                  (credential_saved || requiresPassword) && (
                    <p>{t(credential_saved ? 'credentialSaved' : 'credentialMissing')}</p>
                  )
                )}
              </div>
              <div className="downloader-connection-actions">
                <Button
                  {...restoreTarget}
                  appearance="subtle"
                  icon={<ChevronRightRegular />}
                  iconPosition="after"
                  disabled={busy}
                  onClick={() => edit(config)}
                >
                  {t('settings')}
                </Button>
                <Menu>
                  <MenuTrigger disableButtonEnhancement>
                    <Button
                      appearance="subtle"
                      icon={<MoreHorizontalRegular />}
                      aria-label={t('downloaderActions', { name: config.name })}
                      disabled={busy}
                    />
                  </MenuTrigger>
                  <MenuPopover>
                    <MenuList>
                      {config.enabled && (
                        <MenuItem
                          onClick={() =>
                            void run(async () => {
                              await api({ type: 'test_downloader_connection', args: { id: config.id } })
                              setTested(config.id)
                            })
                          }
                        >
                          {t('test')}
                        </MenuItem>
                      )}
                      {config.enabled && state.default_id !== config.id && (
                        <MenuItem onClick={() => setDefault(config.id)}>{t('downloaderMakeDefault')}</MenuItem>
                      )}
                      <MenuItem
                        onClick={() => {
                          setFailure(undefined)
                          setRemove(config)
                        }}
                      >
                        {t('remove')}
                      </MenuItem>
                    </MenuList>
                  </MenuPopover>
                </Menu>
              </div>
            </article>
          )
        })}
      </div>
      {busy && !draft && !remove && <Spinner size="tiny" label={t('loading')} />}
      {!draft && !remove && failureMessage}
      {!draft && !remove && failure != null && (
        <Button appearance="subtle" onClick={() => void run(load)}>
          {t('browseRetry')}
        </Button>
      )}
      {draft && (
        <Dialog
          open={!!draft}
          onOpenChange={(_, { open }) => {
            if (!open && !busy) closeEditor()
          }}
        >
          <DialogSurface {...restoreSource} className="downloader-editor" lang={locale}>
            <form
              onSubmit={(event) => {
                event.preventDefault()
                save(draft)
              }}
            >
              <DialogBody>
                <DialogTitle>
                  {draft.id
                    ? (state.instances.find(({ config }) => config.id === draft.id)?.config.name ?? t('settings'))
                    : t('downloaderAdd')}
                </DialogTitle>
                <DialogContent>
                  <fieldset className="downloader-editor-fields" disabled={busy}>
                    <Field label={t('downloaderConnectionName')} required>
                      <Input
                        required
                        value={draft.name}
                        maxLength={100}
                        onChange={(_, { value }) => update({ name: value })}
                      />
                    </Field>
                    <Field label={t('downloader')}>
                      <Select
                        value={draft.kind}
                        onChange={(_, { value }) => {
                          if (Object.hasOwn(providers, value)) update({ kind: value as DownloaderConfig['kind'] })
                        }}
                      >
                        {Object.entries(providers).map(([kind, provider]) => (
                          <option key={kind} value={kind}>
                            {provider.name}
                          </option>
                        ))}
                      </Select>
                    </Field>
                    <Field className="full-width" label={t('serviceUrl')} required>
                      <Input
                        required
                        value={draft.url}
                        inputMode="url"
                        maxLength={4096}
                        spellCheck={false}
                        placeholder={providers[draft.kind].example}
                        onChange={(_, { value }) => update({ url: value })}
                      />
                    </Field>
                    <Field label={t('username')}>
                      <Input
                        value={draft.username}
                        autoComplete="username"
                        maxLength={256}
                        onChange={(_, { value }) => update({ username: value })}
                      />
                    </Field>
                    <Field
                      label={t('password')}
                      hint={passwordSaved && !clearPassword ? t('downloaderPasswordHint') : undefined}
                    >
                      <Input
                        type="password"
                        value={clearPassword ? '' : password}
                        disabled={clearPassword}
                        autoComplete="new-password"
                        maxLength={8192}
                        onChange={(_, { value }) => setPassword(value)}
                      />
                    </Field>
                    {passwordSaved && (
                      <Checkbox
                        className="full-width"
                        label={t('downloaderClearPassword')}
                        checked={clearPassword}
                        onChange={(_, { checked }) => setClearPassword(checked === true)}
                      />
                    )}
                    <Switch
                      className="full-width"
                      label={t('downloaderEnabled')}
                      checked={draft.enabled}
                      onChange={(_, { checked }) => update({ enabled: checked })}
                    />
                    <DestinationDirectory
                      directory={draft.download_directory}
                      systemDefault
                      change={(value) => update({ download_directory: value })}
                      t={t}
                    />
                    <div className="downloader-mappings full-width">
                      <h3>{t('pathMappings')}</h3>
                      {draft.path_mappings.map((mapping, index) => (
                        <div className="downloader-mapping" key={index}>
                          <Field label={t('remotePath')} required>
                            <Input
                              required
                              value={mapping.remote}
                              onChange={(_, { value }) =>
                                update({
                                  path_mappings: draft.path_mappings.map((item, i) =>
                                    i === index ? { ...item, remote: value } : item,
                                  ),
                                })
                              }
                            />
                          </Field>
                          <Field label={t('localPath')} required>
                            <Input
                              required
                              value={mapping.local}
                              onChange={(_, { value }) =>
                                update({
                                  path_mappings: draft.path_mappings.map((item, i) =>
                                    i === index ? { ...item, local: value } : item,
                                  ),
                                })
                              }
                            />
                          </Field>
                          <Button
                            type="button"
                            appearance="subtle"
                            onClick={() => update({ path_mappings: draft.path_mappings.filter((_, i) => i !== index) })}
                          >
                            {t('remove')}
                          </Button>
                        </div>
                      ))}
                      <Button
                        type="button"
                        icon={<AddRegular />}
                        onClick={() => update({ path_mappings: [...draft.path_mappings, { remote: '', local: '' }] })}
                      >
                        {t('addMapping')}
                      </Button>
                    </div>
                  </fieldset>
                  {failureMessage}
                </DialogContent>
                <DialogActions>
                  <Button type="button" disabled={busy} onClick={closeEditor}>
                    {t('cancel')}
                  </Button>
                  <Button type="submit" appearance="primary" disabled={busy}>
                    {t(busy ? 'saving' : 'save')}
                  </Button>
                </DialogActions>
              </DialogBody>
            </form>
          </DialogSurface>
        </Dialog>
      )}
      {remove && (
        <Dialog
          modalType="alert"
          open={!!remove}
          onOpenChange={(_, { open }) => {
            if (!open && !busy) {
              setRemove(undefined)
              setFailure(undefined)
            }
          }}
        >
          <DialogSurface {...restoreSource} lang={locale}>
            <DialogBody>
              <DialogTitle>{t('downloaderDeleteConfirm', { name: remove.name })}</DialogTitle>
              {failureMessage && <DialogContent>{failureMessage}</DialogContent>}
              <DialogActions>
                <Button
                  disabled={busy}
                  onClick={() => {
                    setRemove(undefined)
                    setFailure(undefined)
                  }}
                >
                  {t('cancel')}
                </Button>
                <Button appearance="primary" disabled={busy} onClick={() => deleteConnection(remove)}>
                  {t('remove')}
                </Button>
              </DialogActions>
            </DialogBody>
          </DialogSurface>
        </Dialog>
      )}
    </section>
  )
}
