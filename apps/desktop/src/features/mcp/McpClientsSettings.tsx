import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { McpClient, McpClientConfig, McpClientCredentials } from '@/shared/api/generated'
import { component, desktopStrings, state as observableState } from '@/shared/controller'
import { ClientConnections, type ClientSecret } from './ClientConnections'

const McpClientsSettings = component((scope) => {
  const { t } = desktopStrings()
  const clients = observableState<McpClient[]>([]),
    draft = observableState<McpClientConfig | null>(null)
  const argumentsText = observableState('[]'),
    secrets = observableState<ClientSecret[]>([]),
    clearCredentials = observableState(false)
  const busy = observableState(''),
    error = observableState<unknown>(null),
    loaded = observableState(false)
  const open = observableState(false)
  const credentialName = (name: string) =>
    `${t(name.startsWith('env:') ? 'mcpClientEnvName' : 'mcpClientHeaderName')}: ${name.slice(name.indexOf(':') + 1)}`
  const copy = <T,>(value: T): T => JSON.parse(JSON.stringify(value))
  async function task(name: string, action: () => Promise<void>) {
    if (busy.value) return
    busy.value = name
    error.value = null
    try {
      await action()
    } catch (cause) {
      error.value = cause
    } finally {
      busy.value = ''
    }
  }
  async function load() {
    await task('load', async () => {
      clients.value = await api({ type: 'mcp_clients' })
      loaded.value = true
    })
  }
  function toggle(value: boolean) {
    open.value = value
    if (value && !loaded.value && desktop) void load()
  }
  function cancel() {
    draft.value = null
    secrets.value = []
    clearCredentials.value = false
  }
  function edit(client?: McpClient) {
    draft.value = client
      ? copy(client.config)
      : {
          id: '',
          revision: '',
          name: '',
          enabled: true,
          transport: 'streamable_http',
          url: '',
          command: '',
          arguments: [],
          working_directory: '',
          timeout_seconds: 30,
        }
    argumentsText.value = JSON.stringify(draft.value.arguments, null, 2)
    secrets.value = []
    clearCredentials.value = false
    error.value = null
  }
  function changeTransport() {
    secrets.value = []
    clearCredentials.value = false
  }
  function credentials(): McpClientCredentials | null {
    if (clearCredentials.value) return { headers: {}, environment: {} }
    if (!secrets.value.length) return null
    const values: Record<string, string> = {}
    for (const secret of secrets.value) {
      if (!secret.name.trim() || !secret.value || Object.hasOwn(values, secret.name))
        throw { code: 'mcp_client_configuration' }
      Object.defineProperty(values, secret.name, { value: secret.value, enumerable: true })
    }
    return draft.value?.transport === 'stdio'
      ? { headers: {}, environment: values }
      : { headers: values, environment: {} }
  }
  async function save() {
    if (!draft.value) return
    await task('save', async () => {
      if (!draft.value) return
      const config = copy(draft.value)
      if (config.transport === 'stdio') {
        try {
          const args: unknown = JSON.parse(argumentsText.value)
          if (!Array.isArray(args) || !args.every((arg) => typeof arg === 'string')) throw Error()
          config.arguments = args
        } catch {
          throw { code: 'mcp_client_configuration' }
        }
      }
      await api({ type: 'save_mcp_client', args: { config, credentials: credentials() } })
      clients.value = await api({ type: 'mcp_clients' })
      cancel()
    })
  }
  async function discover(client: McpClient) {
    await task(client.config.id, async () => {
      const result = await api({
        type: 'discover_mcp_client',
        args: { id: client.config.id, revision: client.config.revision },
      })
      clients.value = clients.value.map((item) => (item.config.id === result.config.id ? result : item))
    })
  }
  async function remove(client: McpClient) {
    await task('delete', async () => {
      await api({ type: 'delete_mcp_client', args: { id: client.config.id, revision: client.config.revision } })
      clients.value = await api({ type: 'mcp_clients' })
      if (draft.value?.id === client.config.id) cancel()
    })
  }
  scope.dispose(() => {
    secrets.value = []
  })

  function change(values: Partial<McpClientConfig>) {
    if (!draft.value) return
    if (values.transport && values.transport !== draft.value.transport) changeTransport()
    Object.assign(draft.value, values)
  }

  const renderContent = () =>
    createElement(ClientConnections, {
      desktop,
      open: open.value,
      toggle,
      clients: clients.value,
      draft: draft.value ? { ...draft.value } : null,
      loaded: loaded.value,
      busy: busy.value,
      error: error.value ? errorMessage(error.value) : '',
      argumentsText: argumentsText.value,
      secrets: secrets.value.map((value) => ({ ...value })),
      clear: clearCredentials.value,
      reload: load,
      edit,
      discover,
      remove,
      credentialName,
      change,
      setArguments: (value) => {
        argumentsText.value = value
      },
      changeClear: (value) => {
        clearCredentials.value = value
      },
      addSecret: () => {
        secrets.value.push({ name: '', value: '' })
      },
      changeSecret: (index, value) => {
        const secret = secrets.value[index]
        if (secret) Object.assign(secret, value)
      },
      removeSecret: (index) => {
        secrets.value.splice(index, 1)
      },
      save,
      cancel,
      t,
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default McpClientsSettings
