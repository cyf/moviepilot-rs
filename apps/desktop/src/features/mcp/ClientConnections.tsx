import {
  Accordion,
  AccordionHeader,
  AccordionItem,
  AccordionPanel,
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
  Select,
  Spinner,
  Textarea,
} from '@fluentui/react-components'
import { AddRegular, ArrowSyncRegular, DeleteRegular } from '@fluentui/react-icons'
import { useState } from 'react'
import type { McpClient, McpClientConfig } from '@/shared/api/generated'
import { displayPath } from '@/shared/path'
import { ConnectionError, ConnectionSection, type Translate } from './Connections'

export type ClientSecret = { name: string; value: string }

function ToolList({ client, t }: { client: McpClient; t: Translate }) {
  return (
    <Accordion collapsible>
      <AccordionItem value="tools">
        <AccordionHeader as="h4" size="small">
          {t('mcpClientTools', { count: client.tools.length })}
        </AccordionHeader>
        <AccordionPanel>
          <ul className="connection-client-tools">
            {client.tools.map((tool) => (
              <li key={tool.name}>
                <strong>{tool.original_name}</strong>
                {tool.description && <p>{tool.description}</p>}
                <details>
                  <summary>{t('mcpClientSchema')}</summary>
                  <pre>{JSON.stringify(tool.input_schema, null, 2)}</pre>
                </details>
              </li>
            ))}
          </ul>
        </AccordionPanel>
      </AccordionItem>
    </Accordion>
  )
}

function ClientEditor({
  draft,
  argumentsText,
  secrets,
  clear,
  busy,
  change,
  setArguments,
  changeClear,
  addSecret,
  changeSecret,
  removeSecret,
  save,
  cancel,
  t,
}: {
  draft: McpClientConfig
  argumentsText: string
  secrets: ClientSecret[]
  clear: boolean
  busy: boolean
  change: (values: Partial<McpClientConfig>) => void
  setArguments: (value: string) => void
  changeClear: (value: boolean) => void
  addSecret: () => void
  changeSecret: (index: number, value: Partial<ClientSecret>) => void
  removeSecret: (index: number) => void
  save: () => void
  cancel: () => void
  t: Translate
}) {
  const stdio = draft.transport === 'stdio'
  return (
    <form
      className="connection-group"
      aria-label={t('mcpClientEditor')}
      onSubmit={(event) => {
        event.preventDefault()
        save()
      }}
    >
      <fieldset disabled={busy} className="connection-form">
        <legend>{t('mcpClientEditor')}</legend>
        <div className="connection-client-fields">
          <Field label={t('mcpClientName')}>
            <Input value={draft.name} maxLength={100} required onChange={(_, { value }) => change({ name: value })} />
          </Field>
          <Field label={t('mcpClientTransport')}>
            <Select
              value={draft.transport}
              onChange={(_, { value }) => change({ transport: value as McpClientConfig['transport'] })}
            >
              <option value="streamable_http">{t('mcpClientTransport_streamable_http')}</option>
              <option value="stdio">{t('mcpClientTransport_stdio')}</option>
              <option value="sse">{t('mcpClientTransport_sse')}</option>
            </Select>
          </Field>
        </div>
        {stdio ? (
          <>
            <Field label={t('mcpClientCommand')} hint={t('mcpClientStdioHint')}>
              <Input
                value={draft.command}
                maxLength={2048}
                required
                onChange={(_, { value }) => change({ command: value })}
              />
            </Field>
            <Field label={t('mcpClientArguments')}>
              <Textarea
                value={argumentsText}
                rows={3}
                spellCheck={false}
                required
                onChange={(_, { value }) => setArguments(value)}
              />
            </Field>
            <Field label={t('mcpClientDirectory')}>
              <Input
                value={displayPath(draft.working_directory)}
                maxLength={4096}
                onChange={(_, { value }) => change({ working_directory: value })}
              />
            </Field>
          </>
        ) : (
          <Field label={t('mcpClientUrl')}>
            <Input
              value={draft.url}
              type="url"
              maxLength={2048}
              placeholder="https://example.com/mcp"
              required
              onChange={(_, { value }) => change({ url: value })}
            />
          </Field>
        )}
        <div className="connection-client-fields">
          <Field label={t('mcpClientTimeout')}>
            <Input
              value={Number.isFinite(draft.timeout_seconds) ? String(draft.timeout_seconds) : ''}
              type="number"
              min={1}
              max={600}
              required
              onChange={(_, { value }) => change({ timeout_seconds: value ? Number(value) : Number.NaN })}
            />
          </Field>
          <Checkbox
            label={t('enabled')}
            checked={draft.enabled}
            onChange={(_, { checked }) => change({ enabled: checked === true })}
          />
        </div>
        {!!draft.id && (
          <Checkbox
            label={t('mcpClientClearCredentials')}
            checked={clear}
            onChange={(_, { checked }) => changeClear(checked === true)}
          />
        )}
        {secrets.map((secret, index) => (
          <div key={index} className="connection-client-secret">
            <Field label={t(stdio ? 'mcpClientEnvName' : 'mcpClientHeaderName')}>
              <Input
                value={secret.name}
                disabled={clear}
                maxLength={100}
                required
                onChange={(_, { value }) => changeSecret(index, { name: value })}
              />
            </Field>
            <Field label={t('mcpClientSecretValue')}>
              <Input
                value={secret.value}
                disabled={clear}
                type="password"
                autoComplete="new-password"
                maxLength={8192}
                required
                onChange={(_, { value }) => changeSecret(index, { value })}
              />
            </Field>
            <Button
              appearance="subtle"
              icon={<DeleteRegular />}
              aria-label={t('remove')}
              disabled={clear}
              onClick={() => removeSecret(index)}
            />
          </div>
        ))}
        <div className="connection-actions">
          <Button icon={<AddRegular />} disabled={clear} onClick={addSecret}>
            {t(stdio ? 'mcpClientAddEnv' : 'mcpClientAddHeader')}
          </Button>
        </div>
        <div className="connection-actions">
          <Button appearance="primary" type="submit">
            {t('mcpClientSave')}
          </Button>
          <Button onClick={cancel}>{t('cancel')}</Button>
        </div>
      </fieldset>
    </form>
  )
}

export function ClientConnections({
  desktop,
  open,
  toggle,
  clients,
  draft,
  loaded,
  busy,
  error,
  argumentsText,
  secrets,
  clear,
  reload,
  edit,
  discover,
  remove,
  credentialName,
  change,
  setArguments,
  changeClear,
  addSecret,
  changeSecret,
  removeSecret,
  save,
  cancel,
  t,
}: {
  desktop: boolean
  open: boolean
  toggle: (open: boolean) => void
  clients: McpClient[]
  draft: McpClientConfig | null
  loaded: boolean
  busy: string
  error: string
  argumentsText: string
  secrets: ClientSecret[]
  clear: boolean
  reload: () => void
  edit: (client?: McpClient) => void
  discover: (client: McpClient) => void
  remove: (client: McpClient) => void
  credentialName: (name: string) => string
  change: (values: Partial<McpClientConfig>) => void
  setArguments: (value: string) => void
  changeClear: (value: boolean) => void
  addSecret: () => void
  changeSecret: (index: number, value: Partial<ClientSecret>) => void
  removeSecret: (index: number) => void
  save: () => void
  cancel: () => void
  t: Translate
}) {
  const [removing, setRemoving] = useState<McpClient | null>(null)
  return (
    <ConnectionSection label={t('mcpClientsTitle')} open={open} toggle={toggle}>
      {!desktop && <p>{t('mcpClientsDesktop')}</p>}
      {error && <ConnectionError>{error}</ConnectionError>}
      {desktop && (
        <div className="connection-actions">
          <Button icon={<AddRegular />} disabled={!!busy} onClick={() => edit()}>
            {t('mcpClientAdd')}
          </Button>
          <Button appearance="subtle" icon={<ArrowSyncRegular />} disabled={!!busy} onClick={reload}>
            {t('refresh')}
          </Button>
        </div>
      )}
      {busy === 'load' && <Spinner size="tiny" label={t('loading')} />}
      {loaded && !clients.length && <p className="connection-secondary">{t('mcpClientEmpty')}</p>}
      {clients.map((client) => (
        <article key={client.config.id} className="connection-group connection-client">
          <div className="connection-heading">
            <h3>{client.config.name}</h3>
            {!client.config.enabled && <small>{t('assistantModelDisabled')}</small>}
          </div>
          <p className="connection-secondary">{t(`mcpClientTransport_${client.config.transport}`)}</p>
          <code>{client.config.transport === 'stdio' ? client.config.command : client.config.url}</code>
          <small>
            {client.credential_names.length
              ? client.credential_names.map(credentialName).join(' · ')
              : t(client.credential_saved ? 'credentialSaved' : 'mcpClientNoCredentials')}
          </small>
          <div className="connection-actions">
            <Button disabled={!!busy} onClick={() => edit(client)}>
              {t('mcpClientEdit')}
            </Button>
            <Button disabled={!!busy} onClick={() => discover(client)}>
              {t(client.config.transport === 'stdio' ? 'mcpClientStartDiscover' : 'mcpClientDiscover')}
            </Button>
            <Button appearance="subtle" disabled={!!busy} onClick={() => setRemoving(client)}>
              {t('remove')}
            </Button>
          </div>
          {client.discovered_at && !client.tools.length && (
            <p role="status">{t('mcpClientDiscovered', { count: 0 })}</p>
          )}
          {client.tools.length > 0 && (
            <div aria-live="polite">
              <ToolList client={client} t={t} />
            </div>
          )}
        </article>
      ))}
      {draft && (
        <ClientEditor
          draft={draft}
          argumentsText={argumentsText}
          secrets={secrets}
          clear={clear}
          busy={!!busy}
          change={change}
          setArguments={setArguments}
          changeClear={changeClear}
          addSecret={addSecret}
          changeSecret={changeSecret}
          removeSecret={removeSecret}
          save={save}
          cancel={cancel}
          t={t}
        />
      )}
      <Dialog
        open={!!removing}
        modalType="alert"
        onOpenChange={(_, { open }) => {
          if (!open) setRemoving(null)
        }}
      >
        <DialogSurface className="mcp-client-remove-dialog" backdrop={{ className: 'mcp-client-remove-backdrop' }}>
          <DialogBody>
            <DialogTitle>{t('remove')}</DialogTitle>
            <DialogContent>{t('mcpClientDeleteConfirm', { name: removing?.config.name ?? '' })}</DialogContent>
            <DialogActions>
              <Button onClick={() => setRemoving(null)}>{t('cancel')}</Button>
              <Button
                appearance="primary"
                onClick={() => {
                  if (removing) remove(removing)
                  setRemoving(null)
                }}
              >
                {t('remove')}
              </Button>
            </DialogActions>
          </DialogBody>
        </DialogSurface>
      </Dialog>
    </ConnectionSection>
  )
}
