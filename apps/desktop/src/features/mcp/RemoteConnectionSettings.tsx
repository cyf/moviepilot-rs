import { invoke } from '@tauri-apps/api/core'
import { createElement } from 'react'
import { desktop, errorMessage } from '@/shared/api/client'
import type { RemoteConnectionStatus } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { localizedError } from '@/shared/i18n'
import { RemoteConnection } from './Connections'

const RemoteConnectionSettings = component<{ onChanged?: (...args: []) => unknown }>((_scope, props) => {
  const { t } = desktopStrings()
  const status = observableState<RemoteConnectionStatus | null>(null)
  const endpoint = observableState('')
  const token = observableState('')
  const busy = observableState<'load' | 'connect' | 'disconnect' | ''>('')
  const failure = observableState<unknown>(null)
  const open = observableState(false)
  const stateLabel = derived(() => {
    if (!status.value?.configured) return t('remoteConnectionLocal')
    return t(status.value.connected ? 'remoteConnectionRemote' : 'remoteConnectionConfiguredOffline')
  })

  async function task(name: 'load' | 'connect' | 'disconnect', action: () => Promise<void>) {
    if (!desktop || busy.value) return
    busy.value = name
    failure.value = null
    try {
      await action()
    } catch (reason) {
      failure.value = reason
    } finally {
      busy.value = ''
    }
  }

  async function load() {
    await task('load', async () => {
      status.value = await invoke<RemoteConnectionStatus>('remote_status')
      endpoint.value = status.value.endpoint ?? ''
    })
  }

  function toggle(value: boolean) {
    open.value = value
    if (value && !status.value) void load()
  }

  async function connect() {
    if (!endpoint.value.trim() || !token.value.trim()) return
    await task('connect', async () => {
      status.value = await invoke<RemoteConnectionStatus>('connect_remote', {
        endpoint: endpoint.value.trim(),
        token: token.value.trim(),
      })
      token.value = ''
      props.onChanged?.()
    })
  }

  async function disconnect() {
    await task('disconnect', async () => {
      status.value = await invoke<RemoteConnectionStatus>('disconnect_remote')
      endpoint.value = status.value.endpoint ?? ''
      token.value = ''
      props.onChanged?.()
    })
  }

  const renderContent = () =>
    createElement(RemoteConnection, {
      open: open.value,
      toggle,
      desktop,
      status: status.value,
      stateLabel: stateLabel.value,
      stateError: status.value?.error_code ? localizedError(status.value.error_code, t('remoteConnectionError')) : '',
      endpoint: endpoint.value,
      token: token.value,
      busy: busy.value,
      error: failure.value ? errorMessage(failure.value) : '',
      changeEndpoint: (value) => {
        endpoint.value = value
      },
      changeToken: (value) => {
        token.value = value
      },
      connect,
      disconnect,
      t,
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default RemoteConnectionSettings
