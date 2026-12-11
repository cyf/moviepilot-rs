import { Badge, Button, Field, Input, Select } from '@fluentui/react-components'
import type { DownloaderKind, Settings } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import './destination-fields.css'

export const providers = {
  qbittorrent: { name: 'qBittorrent', label: 'serviceUrl', example: 'http://localhost:8080' },
  transmission: {
    name: 'Transmission',
    label: 'transmissionRpcUrl',
    example: 'http://localhost:9091/transmission/rpc',
  },
  rtorrent: { name: 'rTorrent', label: 'rtorrentRpcUrl', example: 'scgi://localhost:5000' },
} as const satisfies Record<DownloaderKind, { name: string; label: TranslationKey; example: string }>

export type ProviderSetting = 'downloader_kind' | `${DownloaderKind}_url` | `${DownloaderKind}_username`
export type ProviderPassword = `${DownloaderKind}_password`

export function ProviderSettings({
  settings,
  password,
  passwordSaved,
  testing,
  tested,
  changed,
  update,
  updatePassword,
  test,
  t,
}: {
  settings: Pick<Settings, ProviderSetting>
  password: string
  passwordSaved: boolean
  testing: boolean
  tested: boolean
  changed: boolean
  update: <K extends ProviderSetting>(key: K, value: Settings[K]) => void
  updatePassword: (key: ProviderPassword, value: string) => void
  test: () => void
  t: (key: TranslationKey) => string
}) {
  const kind = settings.downloader_kind
  const provider = providers[kind]
  const urlKey = `${kind}_url` as const
  const usernameKey = `${kind}_username` as const
  const username = settings[usernameKey]
  const url = settings[urlKey]
  const rpc = kind === 'rtorrent'
  const useCredentials = !rpc || /^https?:\/\//i.test(url)
  const showCredentialStatus = kind === 'qbittorrent' || (useCredentials && username)
  const connectionHint = rpc ? 'rtorrentHint' : kind === 'transmission' ? 'transmissionHint' : undefined
  const authHint = rpc
    ? useCredentials
      ? 'rtorrentAuthHint'
      : 'rtorrentScgiHint'
    : kind === 'transmission'
      ? 'transmissionAuthHint'
      : undefined
  return (
    <fieldset className="downloader-settings" aria-label={t('downloader')}>
      <Field label={t('downloader')} hint={t('downloaderChoiceHint')}>
        <Select
          value={kind}
          onChange={(_, { value }) => {
            if (Object.hasOwn(providers, value)) update('downloader_kind', value as DownloaderKind)
          }}
        >
          {Object.entries(providers).map(([value, { name }]) => (
            <option key={value} value={value}>
              {name}
            </option>
          ))}
        </Select>
      </Field>
      <div className="service-form-heading">
        <h3>{provider.name}</h3>
        {showCredentialStatus && (
          <Badge appearance="tint" color={passwordSaved ? 'success' : 'subtle'}>
            {t(passwordSaved ? 'credentialSaved' : 'credentialMissing')}
          </Badge>
        )}
      </div>
      <div className="form-grid">
        <Field className="full-width" label={t(provider.label)} hint={connectionHint && t(connectionHint)}>
          <Input
            type={rpc ? 'text' : 'url'}
            inputMode="url"
            spellCheck={false}
            value={url}
            placeholder={provider.example}
            onChange={(_, { value }) => update(urlKey, value)}
          />
        </Field>
        {useCredentials && (
          <>
            <Field label={t('username')}>
              <Input
                value={username}
                autoComplete="username"
                placeholder={kind === 'qbittorrent' ? 'admin' : undefined}
                onChange={(_, { value }) => update(usernameKey, value)}
              />
            </Field>
            <Field label={t('password')}>
              <Input
                type="password"
                value={password}
                autoComplete="new-password"
                placeholder={passwordSaved ? '••••••••' : ''}
                onChange={(_, { value }) => updatePassword(`${kind}_password`, value)}
              />
            </Field>
          </>
        )}
      </div>
      {authHint && <p className="helper">{t(authHint)}</p>}
      <div className="downloader-test">
        {changed && <p className="helper">{t('downloaderSaveHint')}</p>}
        <Button disabled={testing || changed} onClick={test}>
          {t(tested && !changed ? 'connectionSuccess' : 'test')}
        </Button>
      </div>
    </fieldset>
  )
}
