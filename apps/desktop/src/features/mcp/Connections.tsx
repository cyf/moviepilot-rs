import {
  Accordion,
  AccordionHeader,
  AccordionItem,
  AccordionPanel,
  Button,
  Checkbox,
  Field,
  Input,
  MessageBar,
  MessageBarBody,
  Spinner,
} from '@fluentui/react-components'
import { ArrowSyncRegular, LinkDismissRegular, LinkRegular } from '@fluentui/react-icons'
import type { ReactNode } from 'react'
import type { McpConfig, McpState, RemoteConnectionStatus, ServiceTool, ServiceToolCall } from '@/shared/api/generated'
import './connections.css'

export type Translate = (key: string, params?: Record<string, number | string>) => string

export function ConnectionSection({
  label,
  open,
  toggle,
  children,
}: {
  label: string
  open: boolean
  toggle: (open: boolean) => void
  children: ReactNode
}) {
  return (
    <Accordion
      className="connection-section"
      role="region"
      aria-label={label}
      collapsible
      openItems={open ? ['settings'] : []}
      onToggle={(_, { openItems }) => toggle(openItems.includes('settings'))}
    >
      <AccordionItem value="settings">
        <AccordionHeader as="h2">{label}</AccordionHeader>
        <AccordionPanel aria-hidden={!open} inert={!open}>
          <div className="connection-content">{children}</div>
        </AccordionPanel>
      </AccordionItem>
    </Accordion>
  )
}

export function ConnectionError({ children }: { children: ReactNode }) {
  return (
    <MessageBar intent="error" role="alert">
      <MessageBarBody>{children}</MessageBarBody>
    </MessageBar>
  )
}

export function RemoteConnection({
  open,
  toggle,
  desktop,
  status,
  stateLabel,
  stateError,
  endpoint,
  token,
  busy,
  error,
  changeEndpoint,
  changeToken,
  connect,
  disconnect,
  t,
}: {
  open: boolean
  toggle: (open: boolean) => void
  desktop: boolean
  status: RemoteConnectionStatus | null
  stateLabel: string
  stateError: string
  endpoint: string
  token: string
  busy: string
  error: string
  changeEndpoint: (endpoint: string) => void
  changeToken: (token: string) => void
  connect: () => void
  disconnect: () => void
  t: Translate
}) {
  return (
    <ConnectionSection label={t('remoteConnectionTitle')} open={open} toggle={toggle}>
      {!desktop && <p>{t('remoteConnectionUnavailable')}</p>}
      {busy === 'load' && <Spinner size="tiny" label={t('loading')} />}
      {status && (
        <div className="connection-state">
          <strong role="status">{stateLabel}</strong>
          {status.endpoint && <code>{status.endpoint}</code>}
          {status.server_version && <small>{t('remoteConnectionVersion', { version: status.server_version })}</small>}
          {stateError && <ConnectionError>{stateError}</ConnectionError>}
        </div>
      )}
      {desktop && (
        <form
          className="connection-form"
          onSubmit={(event) => {
            event.preventDefault()
            connect()
          }}
        >
          <Field label={t('remoteConnectionEndpoint')} hint={t('remoteConnectionEndpointHint')}>
            <Input
              value={endpoint}
              type="url"
              inputMode="url"
              autoComplete="off"
              spellCheck={false}
              placeholder="http://192.0.2.10:33261/api"
              required
              onChange={(_, { value }) => changeEndpoint(value)}
            />
          </Field>
          <Field label={t('remoteConnectionToken')}>
            <Input
              value={token}
              type="password"
              autoComplete="off"
              spellCheck={false}
              required
              onChange={(_, { value }) => changeToken(value)}
            />
          </Field>
          <div className="connection-actions">
            <Button
              appearance="primary"
              type="submit"
              icon={<LinkRegular />}
              disabled={!!busy || !endpoint.trim() || !token.trim()}
            >
              {t('remoteConnectionConnect')}
            </Button>
            {status?.configured && (
              <Button icon={<LinkDismissRegular />} disabled={!!busy} onClick={disconnect}>
                {t('remoteConnectionDisconnect')}
              </Button>
            )}
          </div>
        </form>
      )}
      {error && <ConnectionError>{error}</ConnectionError>}
    </ConnectionSection>
  )
}

export function McpConnection({
  desktop,
  open,
  toggle,
  busy,
  error,
  stateError,
  state,
  draft,
  dirty,
  query,
  selected,
  tools,
  toolCount,
  token,
  copied,
  testCount,
  calls,
  callLabel,
  callError,
  toolLabel,
  date,
  change,
  changeQuery,
  changeSelected,
  changeTool,
  save,
  reload,
  rotate,
  copy,
  dismiss,
  test,
  t,
}: {
  desktop: boolean
  open: boolean
  toggle: (open: boolean) => void
  busy: string
  error: string
  stateError: string
  state: McpState | null
  draft: McpConfig | null
  dirty: boolean
  query: string
  selected: boolean
  tools: ServiceTool[]
  toolCount: number
  token: string
  copied: boolean
  testCount: number | null
  calls: ServiceToolCall[]
  callLabel: (call: ServiceToolCall) => string
  callError: (code: string) => string
  toolLabel: (name: string) => string
  date: (value: string) => string
  change: (value: Partial<McpConfig>) => void
  changeQuery: (value: string) => void
  changeSelected: (value: boolean) => void
  changeTool: (name: string, selected: boolean) => void
  save: () => void
  reload: () => void
  rotate: () => void
  copy: () => void
  dismiss: () => void
  test: () => void
  t: Translate
}) {
  return (
    <ConnectionSection label={t('mcpTitle')} open={open} toggle={toggle}>
      {!desktop && <p>{t('mcpDesktop')}</p>}
      {error && <ConnectionError>{error}</ConnectionError>}
      {busy === 'load' && <Spinner size="tiny" label={t('mcpLoading')} />}
      {desktop && (
        <div className="connection-heading">
          {state && <p role="status">{t(state.running ? 'mcpRunning' : 'mcpStopped')}</p>}
          <Button size="small" icon={<ArrowSyncRegular />} disabled={!!busy} onClick={reload}>
            {t('mcpReload')}
          </Button>
        </div>
      )}
      {state && draft && (
        <>
          {stateError && <ConnectionError>{stateError}</ConnectionError>}
          {(state.endpoint || state.api_endpoint) && (
            <dl className="connection-addresses">
              {state.api_endpoint && (
                <>
                  <dt>{t('mcpApiEndpoint')}</dt>
                  <dd>
                    <code>{state.api_endpoint}</code>
                  </dd>
                </>
              )}
              {state.endpoint && (
                <>
                  <dt>{t('mcpMcpEndpoint')}</dt>
                  <dd>
                    <code>{state.endpoint}</code>
                  </dd>
                </>
              )}
            </dl>
          )}
          <form
            onSubmit={(event) => {
              event.preventDefault()
              save()
            }}
          >
            <fieldset className="connection-form" disabled={!!busy}>
              <Checkbox
                label={t('mcpEnable')}
                checked={draft.enabled}
                onChange={(_, { checked }) => change({ enabled: checked === true })}
              />
              <div className="connection-network">
                <Field label={t('mcpBindAddress')} hint={t('mcpBindHint')}>
                  <Input
                    value={draft.bind_address}
                    autoComplete="off"
                    spellCheck={false}
                    required
                    onChange={(_, { value }) => change({ bind_address: value })}
                  />
                </Field>
                <Field label={t('mcpPort')}>
                  <Input
                    value={Number.isFinite(draft.port) ? String(draft.port) : ''}
                    type="number"
                    min={1024}
                    max={65535}
                    step={1}
                    required
                    onChange={(_, { value }) => change({ port: value ? Number(value) : Number.NaN })}
                  />
                </Field>
              </div>
              <fieldset className="connection-tools">
                <legend>{t('mcpTools')}</legend>
                <p className="connection-secondary">{t('mcpToolHint')}</p>
                <div className="connection-filters">
                  <Field label={t('mcpFindTools')}>
                    <Input value={query} type="search" onChange={(_, { value }) => changeQuery(value)} />
                  </Field>
                  <Checkbox
                    label={t('mcpSelectedOnly')}
                    checked={selected}
                    onChange={(_, { checked }) => changeSelected(checked === true)}
                  />
                </div>
                <p role="status" className="connection-secondary">
                  {t('mcpToolCount', { selected: draft.tools.length, total: toolCount })}
                </p>
                {tools.length > 0 ? (
                  <ul className="connection-tool-list">
                    {tools.map((tool) => (
                      <li key={tool.name} title={tool.description}>
                        <Checkbox
                          label={toolLabel(tool.name)}
                          checked={draft.tools.includes(tool.name)}
                          onChange={(_, { checked }) => changeTool(tool.name, checked === true)}
                        />
                        <small>
                          <code>{tool.name}</code> · {t(tool.read_only ? 'mcpReadOnly' : 'mcpAction')}
                        </small>
                      </li>
                    ))}
                  </ul>
                ) : (
                  <p>{t('mcpNoMatchingTools')}</p>
                )}
              </fieldset>
              <Button appearance="primary" type="submit" disabled={!dirty || !!busy}>
                {t('mcpSave')}
              </Button>
            </fieldset>
          </form>
          <div className="connection-group">
            <div className="connection-actions">
              <Button disabled={!!busy || dirty} onClick={rotate}>
                {t(state.credential_saved ? 'mcpRotateToken' : 'mcpCreateToken')}
              </Button>
              <Button disabled={!!busy || dirty || !state.running} onClick={test}>
                {t('test')}
              </Button>
            </div>
            <p className="connection-secondary">{t('mcpTokenHint')}</p>
            {token && (
              <div className="connection-token">
                <Field label={t('mcpNewToken')}>
                  <Input value={token} type="password" readOnly autoComplete="off" spellCheck={false} />
                </Field>
                <Button disabled={!!busy} onClick={copy}>
                  {t(copied ? 'mcpCopied' : 'mcpCopyToken')}
                </Button>
                <Button appearance="subtle" onClick={dismiss}>
                  {t('mcpDismissToken')}
                </Button>
              </div>
            )}
            {testCount !== null && <p role="status">{t('mcpTestSuccess', { count: testCount })}</p>}
          </div>
          <div className="connection-group">
            <h3>{t('mcpHistory')}</h3>
            {!calls.length ? (
              <p className="connection-secondary">{t('mcpNoCalls')}</p>
            ) : (
              <ol className="mcp-history">
                {calls.map((call) => (
                  <li key={call.id}>
                    <div className="connection-heading">
                      <strong>{callLabel(call)}</strong>
                      <span>{t(`serviceToolState_${call.state}`)}</span>
                    </div>
                    <small>{date(call.started_at)}</small>
                    {call.error_code && <p className="connection-secondary">{callError(call.error_code)}</p>}
                  </li>
                ))}
              </ol>
            )}
          </div>
        </>
      )}
    </ConnectionSection>
  )
}
