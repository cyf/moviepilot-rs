import { createElement } from 'react'
import type { Settings } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'
import { type ProviderSetting, ProviderSettings } from './ProviderSettings'

const DownloaderSettings = component<
  {
    settings: Settings
    secrets: Record<string, string>
    secretStatus: Record<string, boolean | undefined>
    testing: boolean
    tested: boolean
    changed: boolean
  } & { onTest?: (...args: []) => unknown }
>((_scope, props) => {
  const { t } = desktopStrings()

  function update<K extends ProviderSetting>(key: K, value: Settings[K]) {
    props.settings[key] = value
  }

  const renderContent = () => {
    const kind = props.settings.downloader_kind
    const password = `${kind}_password`
    return createElement(ProviderSettings, {
      settings: {
        downloader_kind: kind,
        qbittorrent_url: props.settings.qbittorrent_url,
        transmission_url: props.settings.transmission_url,
        rtorrent_url: props.settings.rtorrent_url,
        qbittorrent_username: props.settings.qbittorrent_username,
        transmission_username: props.settings.transmission_username,
        rtorrent_username: props.settings.rtorrent_username,
      },
      password: props.secrets[password] ?? '',
      passwordSaved: !!props.secretStatus[password],
      testing: props.testing,
      tested: props.tested,
      changed: props.changed,
      update,
      updatePassword: (key, value) => {
        props.secrets[key] = value
      },
      test: () => props.onTest?.(),
      t,
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default DownloaderSettings
