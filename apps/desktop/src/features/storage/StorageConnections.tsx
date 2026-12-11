import { Badge, Button, Checkbox, Field, Input, MessageBar, MessageBarBody, Select } from '@fluentui/react-components'
import { AddRegular, OpenRegular } from '@fluentui/react-icons'
import type {
  AliPanAuthorization,
  AliPanAuthorizationStatus,
  StorageConnection,
  StorageConnectionConfig,
} from '@/shared/api/generated'
import type { TranslateStorage } from './StorageBrowser'
import './storage-connections.css'

type Authorization = { qr?: AliPanAuthorization; browser?: string; kind: string; status: AliPanAuthorizationStatus }
const providers = [
  ['webdav', 'WebDAV'],
  ['alist', 'AList / OpenList'],
  ['alistgo', 'AListGo'],
  ['rclone', 'rclone'],
  ['smb', 'SMB'],
  ['alipan', ''],
  ['u115', '115'],
] as const

export function StorageConnections({
  connections,
  draft,
  usesPassword,
  credentials,
  browserSetup,
  authorization,
  busy,
  error,
  isQrProvider,
  providerName,
  commands,
  t,
}: {
  connections: StorageConnection[]
  draft: StorageConnectionConfig
  usesPassword: boolean
  credentials: {
    username: string
    password: string
    setUser: (name: string) => void
    setPassword: (value: string) => void
  }
  browserSetup: { url: string; change: (url: string) => void } | null
  authorization: Authorization | null
  busy: boolean
  error: string
  isQrProvider: (kind: string) => boolean
  providerName: (kind: string) => string
  commands: {
    edit: (connection?: StorageConnection) => void
    change: (patch: Partial<StorageConnectionConfig>) => void
    save: () => void
    test: (connection: StorageConnection) => void
    remove: (connection: StorageConnection) => void
    authorize: (connection: StorageConnection) => void
    browser: (connection: StorageConnection) => void
    signIn: () => void
    closeAuthorization: () => void
  }
  t: TranslateStorage
}) {
  const qr = isQrProvider(draft.kind)
  const rclone = draft.kind === 'rclone'
  const smb = draft.kind === 'smb'
  return (
    <section className="storage-remote-config" aria-label={t('storageRemote')}>
      <div className="storage-remote-heading">
        <h2>{t('storageRemote')}</h2>
        <Button icon={<AddRegular />} disabled={busy} onClick={() => commands.edit()}>
          {t('storageRemoteNew')}
        </Button>
      </div>
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
      {!!connections.length && (
        <div className="storage-remote-list">
          {connections.map((connection) => {
            const { config } = connection
            const provider = isQrProvider(config.kind)
            return (
              <article key={config.id} className="storage-remote-card">
                <div>
                  <div className="storage-browser-actions">
                    <strong>{config.name}</strong>
                    {!config.enabled && (
                      <Badge appearance="tint" color="subtle">
                        {t('storageRemoteDisabled')}
                      </Badge>
                    )}
                  </div>
                  <p>
                    {provider ? providerName(config.kind) : config.url}
                    {config.base_path ? `/${config.base_path}` : ''}
                  </p>
                </div>
                <div className="storage-browser-actions">
                  {provider && (
                    <Button size="small" disabled={busy} onClick={() => commands.authorize(connection)}>
                      {t(connection.credential_saved ? 'storageQrReconnect' : 'storageQrConnect', {
                        provider: providerName(config.kind),
                      })}
                    </Button>
                  )}
                  {config.kind === 'u115' && (
                    <Button size="small" disabled={busy} onClick={() => commands.browser(connection)}>
                      {t('storageBrowserConnect')}
                    </Button>
                  )}
                  <Button
                    size="small"
                    disabled={busy || (provider && !connection.credential_saved)}
                    onClick={() => commands.test(connection)}
                  >
                    {t('storageRemoteTest')}
                  </Button>
                  <Button size="small" disabled={busy} onClick={() => commands.edit(connection)}>
                    {t('storageRemoteEdit')}
                  </Button>
                  <Button size="small" appearance="subtle" disabled={busy} onClick={() => commands.remove(connection)}>
                    {t('storageRemoteDelete')}
                  </Button>
                </div>
              </article>
            )
          })}
        </div>
      )}
      {browserSetup && (
        <form
          className="storage-remote-form"
          onSubmit={(event) => {
            event.preventDefault()
            if (!busy) commands.signIn()
          }}
        >
          <Field label={t('storageBrokerUrl')}>
            <Input
              value={browserSetup.url}
              type="url"
              required
              maxLength={2048}
              disabled={busy}
              onChange={(_, data) => browserSetup.change(data.value)}
            />
          </Field>
          <div className="storage-browser-actions">
            <Button type="submit" appearance="primary" disabled={busy}>
              {t('storageBrowserConnect')}
            </Button>
            <Button type="button" onClick={commands.closeAuthorization}>
              {t('cancel')}
            </Button>
          </div>
        </form>
      )}
      {authorization && (
        <StorageAuthorization
          authorization={authorization}
          provider={providerName(authorization.kind)}
          close={commands.closeAuthorization}
          t={t}
        />
      )}
      {!authorization && !browserSetup && (
        <form
          className="storage-remote-form"
          onSubmit={(event) => {
            event.preventDefault()
            if (!busy) commands.save()
          }}
        >
          <Field label={t('storageRemoteName')}>
            <Input
              value={draft.name}
              required
              maxLength={100}
              disabled={busy}
              onChange={(_, data) => commands.change({ name: data.value })}
            />
          </Field>
          <Field label={t('storageRemoteProvider')}>
            <Select
              value={draft.kind}
              disabled={busy}
              onChange={(_, data) => commands.change({ kind: data.value as StorageConnectionConfig['kind'] })}
            >
              {providers.map(([id, label]) => (
                <option value={id} key={id}>
                  {label || t('storageAliPan')}
                </option>
              ))}
            </Select>
          </Field>
          <Field
            label={
              rclone
                ? t('storageRcloneRemote')
                : qr
                  ? t('storageQrAppId', { provider: providerName(draft.kind) })
                  : t(smb ? 'storageSmbShare' : 'storageRemoteUrl')
            }
          >
            <Input
              value={draft.url}
              type={rclone || qr ? 'text' : 'url'}
              required
              disabled={busy}
              maxLength={rclone ? 100 : qr ? 128 : undefined}
              placeholder={smb ? 'smb://nas/media' : undefined}
              onChange={(_, data) => commands.change({ url: data.value })}
            />
          </Field>
          <Field label={t('storageRemotePath')}>
            <Input
              value={draft.base_path}
              disabled={busy}
              placeholder={t('storageRemotePathPlaceholder')}
              onChange={(_, data) => commands.change({ base_path: data.value })}
            />
          </Field>
          {usesPassword && (
            <>
              <Field label={t('storageRemoteUsername')}>
                <Input
                  value={credentials.username}
                  autoComplete="username"
                  disabled={busy}
                  onChange={(_, data) => credentials.setUser(data.value)}
                />
              </Field>
              <Field label={t('storageRemotePassword')}>
                <Input
                  value={credentials.password}
                  type="password"
                  autoComplete="new-password"
                  disabled={busy}
                  onChange={(_, data) => credentials.setPassword(data.value)}
                />
              </Field>
            </>
          )}
          <Checkbox
            label={t('storageRemoteEnabled')}
            checked={draft.enabled}
            disabled={busy}
            onChange={(_, data) => commands.change({ enabled: data.checked === true })}
          />
          <div className="storage-browser-actions">
            <Button type="submit" appearance="primary" disabled={busy}>
              {t('storageRemoteSave')}
            </Button>
            <Button type="button" disabled={busy} onClick={() => commands.edit()}>
              {t('cancel')}
            </Button>
          </div>
        </form>
      )}
    </section>
  )
}

function StorageAuthorization({
  authorization,
  provider,
  close,
  t,
}: {
  authorization: Authorization
  provider: string
  close: () => void
  t: TranslateStorage
}) {
  const { browser, qr, status } = authorization
  const title = browser ? t('storageBrowserConnect') : t('storageQrCode', { provider })
  const statusText = {
    waiting: browser ? 'storageBrowserWaiting' : 'storageQrWaiting',
    scanned: 'storageQrScanned',
    connected: 'storageQrConnected',
    expired: browser ? 'storageBrowserExpired' : 'storageQrExpired',
  } as const
  return (
    <section className="storage-qr-authorization" aria-label={title}>
      {qr &&
        (status === 'waiting' || status === 'scanned') &&
        (qr.image ? (
          <img src={`data:${qr.image.mime_type};base64,${qr.image.data}`} alt={title} width={160} height={160} />
        ) : (
          <Field label={t('storageQrUrl')}>
            <Input value={qr.qr_url} readOnly />
          </Field>
        ))}
      <div className="storage-qr-status">
        <p role="status">{t(statusText[status], { provider })}</p>
        <div className="storage-browser-actions">
          {browser && status === 'waiting' && (
            <Button
              as="a"
              href={browser}
              appearance="primary"
              icon={<OpenRegular />}
              target="_blank"
              rel="noopener noreferrer"
            >
              {t('storageBrowserLink')}
            </Button>
          )}
          <Button size="small" onClick={close}>
            {t('close')}
          </Button>
        </div>
      </div>
    </section>
  )
}
