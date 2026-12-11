import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { McpConfig, McpState, ServiceTool, ServiceToolCall } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { localizedError } from '@/shared/i18n'
import { McpConnection } from './Connections'

const McpSettings = component((scope) => {
  const { t, te, locale } = desktopStrings()
  const state = observableState<McpState | null>(null),
    draft = observableState<McpConfig | null>(null),
    tools = observableState<ServiceTool[]>([]),
    calls = observableState<ServiceToolCall[]>([])
  const busy = observableState(''),
    error = observableState<unknown>(null),
    token = observableState(''),
    copied = observableState(false),
    testCount = observableState<number | null>(null),
    open = observableState(false)
  let tokenSession = 0
  const toolQuery = observableState(''),
    selectedOnly = observableState(false)
  const toolLabel = (name: string) =>
    te(`serviceTool_${name}`) ? t(`serviceTool_${name}`) : t('mcpOperationName', { name: name.replace(/^mpc_/, '') })
  const visibleTools = derived(() => {
    const query = toolQuery.value.trim().toLocaleLowerCase()
    return tools.value.filter(
      (tool) =>
        (!selectedOnly.value || draft.value?.tools.includes(tool.name)) &&
        (!query || `${tool.name} ${toolLabel(tool.name)} ${tool.description}`.toLocaleLowerCase().includes(query)),
    )
  })
  const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value))
  const dirty = derived(
    () => !!state.value && !!draft.value && JSON.stringify(state.value.config) !== JSON.stringify(draft.value),
  )
  async function task(name: string, action: () => Promise<void>) {
    if (busy.value) return
    busy.value = name
    error.value = null
    try {
      await action()
    } catch (e) {
      error.value = e
    } finally {
      busy.value = ''
    }
  }
  async function load() {
    await task('load', async () => {
      token.value = ''
      copied.value = false
      const [next, catalog, history] = await Promise.all([
        api({ type: 'mcp_state' }),
        api({ type: 'service_tools' }),
        api({ type: 'service_tool_history' }),
      ])
      if (!next?.config || !Array.isArray(catalog) || !Array.isArray(history)) throw { code: 'mcp_response' }
      state.value = next
      draft.value = clone(next.config)
      tools.value = catalog
      calls.value = history
      testCount.value = null
      token.value = ''
      copied.value = false
    })
  }
  function dismissToken() {
    tokenSession++
    token.value = ''
    copied.value = false
  }
  function toggle(value: boolean) {
    open.value = value
    if (value && !state.value && desktop) void load()
    if (!value) dismissToken()
  }
  async function save() {
    if (!draft.value) return
    await task('save', async () => {
      if (!draft.value) return
      const config = clone(draft.value)
      config.bind_address = config.bind_address.trim()
      const result = await api({ type: 'save_mcp_config', args: { config } })
      state.value = result
      draft.value = clone(result.config)
      testCount.value = null
    })
  }
  async function rotate() {
    if (!state.value) return
    await task('token', async () => {
      if (!state.value) return
      token.value = ''
      copied.value = false
      const session = tokenSession
      const result = await api({ type: 'rotate_mcp_token', args: { revision: state.value.config.revision } })
      token.value = open.value && session === tokenSession ? result.token : ''
      state.value = result.state
      draft.value = clone(result.state.config)
      testCount.value = null
    })
  }
  async function copy() {
    await task('copy', async () => {
      await navigator.clipboard.writeText(token.value)
      copied.value = true
    })
  }
  async function test() {
    await task('test', async () => {
      const result = await api({ type: 'test_mcp_server' })
      testCount.value = result.tools.length
    })
  }
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  scope.dispose(dismissToken)

  function changeTool(name: string, selected: boolean) {
    const current = draft.value
    if (!current) return
    if (selected && !current.tools.includes(name)) current.tools.push(name)
    if (!selected) current.tools = current.tools.filter((tool) => tool !== name)
  }

  const renderContent = () =>
    createElement(McpConnection, {
      desktop,
      open: open.value,
      toggle,
      busy: busy.value,
      error: error.value ? errorMessage(error.value) : '',
      stateError: state.value?.error_code ? localizedError(state.value.error_code, t('errorMcpUnavailable')) : '',
      state: state.value,
      draft: draft.value ? { ...draft.value, tools: [...draft.value.tools] } : null,
      dirty: dirty.value,
      query: toolQuery.value,
      selected: selectedOnly.value,
      tools: visibleTools.value,
      toolCount: tools.value.length,
      token: token.value,
      copied: copied.value,
      testCount: testCount.value,
      calls: calls.value,
      callLabel: (call) =>
        call.source_label || (tools.value.some((tool) => tool.name === call.tool) ? toolLabel(call.tool) : call.tool),
      callError: (code) => localizedError(code, t('errorMcpTool')),
      toolLabel,
      date,
      change: (value) => {
        if (draft.value) Object.assign(draft.value, value)
      },
      changeQuery: (value) => {
        toolQuery.value = value
      },
      changeSelected: (value) => {
        selectedOnly.value = value
      },
      changeTool,
      save,
      reload: load,
      rotate,
      copy,
      dismiss: dismissToken,
      test,
      t,
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default McpSettings
