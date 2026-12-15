import {
  Button,
  Checkbox,
  Field,
  Input,
  MessageBar,
  MessageBarBody,
  Select,
  Textarea,
} from '@fluentui/react-components'
import { invoke } from '@tauri-apps/api/core'
import { type FormEvent, useState } from 'react'
import { currentServerGeneration, desktop, errorMessage } from '@/shared/api/client'
import { useTranslation } from '@/shared/i18n/useTranslation'
import { ConnectionSection } from './Connections'

const roles = ['super_admin', 'admin', 'operator', 'viewer'] as const
type Role = (typeof roles)[number]
type Account = { id: string; username: string; role: Role; enabled: boolean }
type Token = {
  id: string
  expires_at: string
  access: { kind: 'desktop' } | { kind: 'rest'; operations: string[] } | { kind: 'mcp'; tools: string[] }
}

export default function Accounts() {
  const { t } = useTranslation()
  const [open, setOpen] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [self, setSelf] = useState<Account | null>(null)
  const [accounts, setAccounts] = useState<Account[]>([])
  const [selected, setSelected] = useState('')
  const [tokens, setTokens] = useState<Token[]>([])
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [role, setRole] = useState<Role>('viewer')
  const [kind, setKind] = useState<'rest' | 'mcp'>('rest')
  const [scope, setScope] = useState('')
  const [days, setDays] = useState('30')
  const [issued, setIssued] = useState('')

  const manager = !self || self.role === 'super_admin'
  const tokenAccount = self?.id ?? selected
  const call = <T,>(request: Record<string, unknown>) =>
    invoke<T>('manage_accounts', { generation: currentServerGeneration(), request })

  async function perform(work: () => Promise<void>) {
    setBusy(true)
    setError('')
    try {
      await work()
    } catch (reason) {
      setError(errorMessage(reason))
    } finally {
      setBusy(false)
    }
  }
  async function load() {
    const account = await invoke<Account | null>('active_account', { generation: currentServerGeneration() })
    const list = !account || account.role === 'super_admin' ? await call<Account[]>({ type: 'list' }) : []
    const id = account?.id ?? list[0]?.id ?? ''
    setSelf(account)
    setAccounts(list)
    setSelected(id)
    await loadTokens(id)
  }
  async function loadTokens(id: string) {
    setTokens(id ? await call<Token[]>({ type: 'tokens', account_id: id }) : [])
  }
  function create(event: FormEvent) {
    event.preventDefault()
    void perform(async () => {
      const account = await call<Account>({ type: 'create', username: username.trim(), password, role })
      setAccounts((list) => [...list, account])
      setUsername('')
      setPassword('')
    })
  }
  function update(account: Account, role: Role, enabled: boolean) {
    void perform(async () => {
      const next = await call<Account>({ type: 'set_access', id: account.id, role, enabled })
      setAccounts((list) => list.map((entry) => (entry.id === next.id ? next : entry)))
    })
  }
  function issue(event: FormEvent) {
    event.preventDefault()
    setIssued('')
    void perform(async () => {
      const names = scope.trim().split(/\s+/)
      const access = kind === 'rest' ? { kind, operations: names } : { kind, tools: names }
      const result = await call<{ token: string }>({
        type: 'issue_token',
        account_id: tokenAccount,
        access,
        days: Number(days),
      })
      setIssued(result.token)
      await loadTokens(tokenAccount)
    })
  }

  if (!desktop) return null
  return (
    <ConnectionSection
      label={t('accountManagement')}
      open={open}
      toggle={(value) => {
        setOpen(value)
        if (value) void perform(load)
        else {
          setPassword('')
          setIssued('')
        }
      }}
    >
      {error && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{error}</MessageBarBody>
        </MessageBar>
      )}
      {manager && (
        <>
          <form className="connection-group" onSubmit={create}>
            <Field label={t('remoteAccountUsername')} required>
              <Input value={username} onChange={(_, data) => setUsername(data.value)} />
            </Field>
            <Field label={t('initialAdminPassword')} hint={t('initialPasswordHint')} required>
              <Input
                type="password"
                autoComplete="new-password"
                value={password}
                onChange={(_, data) => setPassword(data.value)}
              />
            </Field>
            <Field label={t('accountRole')}>
              <Select value={role} onChange={(_, data) => setRole(data.value as Role)}>
                {roles.map((value) => (
                  <option value={value} key={value}>
                    {t(`accountRole_${value}`)}
                  </option>
                ))}
              </Select>
            </Field>
            <Button type="submit" disabled={busy}>
              {t('accountCreate')}
            </Button>
          </form>
          {accounts.map((account) => (
            <div key={account.id} className="connection-group">
              <strong>{account.username}</strong>
              <Field label={t('accountRole')}>
                <Select
                  value={account.role}
                  disabled={busy}
                  onChange={(_, data) => update(account, data.value as Role, account.enabled)}
                >
                  {roles.map((value) => (
                    <option value={value} key={value}>
                      {t(`accountRole_${value}`)}
                    </option>
                  ))}
                </Select>
              </Field>
              <Checkbox
                label={t('accountEnabled')}
                checked={account.enabled}
                disabled={busy}
                onChange={(_, data) => update(account, account.role, data.checked === true)}
              />
            </div>
          ))}
        </>
      )}
      {tokenAccount && (
        <form className="connection-group" onSubmit={issue}>
          <h3>{t('accountTokens')}</h3>
          {!self && (
            <Field label={t('tokenAccount')}>
              <Select
                value={selected}
                disabled={busy}
                onChange={(_, data) => {
                  setSelected(data.value)
                  setIssued('')
                  void perform(() => loadTokens(data.value))
                }}
              >
                {accounts.map((account) => (
                  <option value={account.id} key={account.id}>
                    {account.username}
                  </option>
                ))}
              </Select>
            </Field>
          )}
          <Field label={t('tokenKind')}>
            <Select
              value={kind}
              onChange={(_, data) => {
                setKind(data.value as 'rest' | 'mcp')
                setScope('')
              }}
            >
              <option value="rest">REST API</option>
              <option value="mcp">HTTP MCP</option>
            </Select>
          </Field>
          <Field label={t(kind === 'rest' ? 'tokenOperations' : 'tokenTools')} hint={t('tokenScopeHint')} required>
            <Textarea value={scope} onChange={(_, data) => setScope(data.value)} />
          </Field>
          <Field label={t('tokenLifetime')} required>
            <Input type="number" min={1} max={365} value={days} onChange={(_, data) => setDays(data.value)} />
          </Field>
          <Button type="submit" disabled={busy || !scope.trim()}>
            {t('tokenIssue')}
          </Button>
          {issued && (
            <Field label={t('mcpNewToken')}>
              <Input value={issued} readOnly />
              <Button type="button" onClick={() => void perform(() => navigator.clipboard.writeText(issued))}>
                {t('mcpCopyToken')}
              </Button>
              <Button type="button" onClick={() => setIssued('')}>
                {t('mcpDismissToken')}
              </Button>
            </Field>
          )}
          {tokens
            .filter((token) => token.access.kind !== 'desktop')
            .map((token) => (
              <div key={token.id} className="connection-actions">
                <span>
                  {token.access.kind === 'rest' ? 'REST API' : 'HTTP MCP'} ·{' '}
                  {new Date(token.expires_at).toLocaleString()}
                </span>
                <code>
                  {token.access.kind === 'rest'
                    ? token.access.operations.join(', ')
                    : token.access.kind === 'mcp'
                      ? token.access.tools.join(', ')
                      : ''}
                </code>
                <Button
                  type="button"
                  disabled={busy}
                  onClick={() =>
                    void perform(async () => {
                      await call({ type: 'revoke_token', account_id: tokenAccount, token_id: token.id })
                      setIssued('')
                      await loadTokens(tokenAccount)
                    })
                  }
                >
                  {t('tokenRevoke')}
                </Button>
              </div>
            ))}
        </form>
      )}
    </ConnectionSection>
  )
}
