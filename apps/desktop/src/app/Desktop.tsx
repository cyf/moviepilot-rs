import {
  Button,
  Dialog,
  DialogBody,
  DialogSurface,
  DialogTitle,
  Field,
  FluentProvider,
  Input,
  MessageBar,
  MessageBarBody,
  Radio,
  RadioGroup,
  Spinner,
} from '@fluentui/react-components'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { type FormEvent, useEffect, useState } from 'react'
import { desktop, errorMessage, setServerGeneration } from '@/shared/api/client'
import type { Settings } from '@/shared/api/generated'
import {
  type Appearance,
  applyAppearance,
  normalizeAppearance,
  readAppearance,
  rememberAppearance,
} from '@/shared/appearance'
import { setLanguage, translate } from '@/shared/i18n'
import { moviePilotTheme, useDarkMode } from './theme'
import { WorkspaceHost } from './WorkspaceHost'
import './desktop.css'

export type ServerTarget = 'local' | 'remote'
export interface ServerSession {
  generation: number
  target: ServerTarget
  endpoint: string | null
  settings: Settings
}
interface ServerSelection {
  target: ServerTarget
  endpoint: string | null
  session: ServerSession | null
}

function applySession(session: ServerSession) {
  setServerGeneration(session.generation)
  const appearance = normalizeAppearance(session.settings)
  rememberAppearance(appearance)
  applyAppearance(appearance)
  setLanguage(appearance.language)
}

export function Desktop({ initialAppearance }: { initialAppearance: Appearance }) {
  const [selection, setSelection] = useState<ServerSelection>()
  const [loading, setLoading] = useState(desktop)
  const [failure, setFailure] = useState('')
  const [switching, setSwitching] = useState(false)
  const appearance = switching ? readAppearance() : initialAppearance
  const dark = useDarkMode(appearance.theme)
  const theme = moviePilotTheme(appearance.hue, dark)
  const t: typeof translate = (key, params) => translate(key, params, appearance.language)

  async function load() {
    setLoading(true)
    setFailure('')
    try {
      const saved = await invoke<ServerSelection>('server_selection')
      if (saved.session) applySession(saved.session)
      setSelection(saved)
    } catch (error) {
      setFailure(errorMessage(error))
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    if (desktop) void load()
  }, [])

  function connected(session: ServerSession) {
    if (selection?.session) {
      // Discard the previous document, including drafts, modal state, cached data,
      // pending handlers and module-level stores.
      window.location.reload()
      return
    }
    applySession(session)
    setSelection({ target: session.target, endpoint: session.endpoint ?? selection?.endpoint ?? null, session })
  }

  if (!desktop) return <WorkspaceHost />
  if (selection?.session) {
    return (
      <>
        <WorkspaceHost
          settings={selection.session.settings}
          server={selection.session}
          switchServer={() => setSwitching(true)}
        />
        {switching && (
          <FluentProvider theme={theme}>
            <ServerChooser selection={selection} t={t} connected={connected} cancel={() => setSwitching(false)} />
          </FluentProvider>
        )}
      </>
    )
  }
  return (
    <FluentProvider theme={theme}>
      <main className="startup">
        <section className="startup-card" aria-labelledby="startup-title">
          <h1 id="startup-title">MoviePilot Desktop</h1>
          {selection ? (
            <ServerChooser selection={selection} t={t} connected={connected} />
          ) : loading ? (
            <Spinner size="small" label={t('loading')} labelPosition="after" />
          ) : (
            <>
              <MessageBar intent="error" role="alert">
                <MessageBarBody>{failure}</MessageBarBody>
              </MessageBar>
              <div className="startup-actions">
                <Button appearance="primary" onClick={() => void load()}>
                  {t('startupRetry')}
                </Button>
                <Button onClick={() => void getCurrentWindow().close()}>{t('startupQuit')}</Button>
              </div>
            </>
          )}
        </section>
      </main>
    </FluentProvider>
  )
}

function ServerChooser({
  selection,
  t,
  connected,
  cancel,
}: {
  selection: ServerSelection
  t: typeof translate
  connected: (session: ServerSession) => void
  cancel?: () => void
}) {
  const [target, setTarget] = useState(selection.session?.target ?? selection.target)
  const [endpoint, setEndpoint] = useState(selection.endpoint ?? '')
  const [remoteUsername, setRemoteUsername] = useState('')
  const [remotePassword, setRemotePassword] = useState('')
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState('')
  const [setup, setSetup] = useState(false)
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [confirmation, setConfirmation] = useState('')
  const rememberedEndpoint = !!selection.endpoint && endpoint.trim() === selection.endpoint
  const title = t(cancel ? 'switchServer' : 'chooseServer')

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (busy) return
    setBusy(true)
    setFailure('')
    try {
      if (setup && target === 'local') {
        if (password !== confirmation) {
          setFailure(t('initialPasswordMismatch'))
          return
        }
        await invoke('initialize_local', { username: username.trim(), password })
        setSetup(false)
        setPassword('')
        setConfirmation('')
      }
      const session = await invoke<ServerSession>('select_server', {
        target,
        endpoint: target === 'remote' ? endpoint.trim() : null,
        username: target === 'remote' ? remoteUsername.trim() || null : null,
        password: target === 'remote' ? remotePassword || null : null,
      })
      setRemotePassword('')
      connected(session)
    } catch (error) {
      if (
        target === 'local' &&
        error &&
        typeof error === 'object' &&
        'code' in error &&
        error.code === 'setup_required'
      ) {
        setSetup(true)
      } else {
        if (error && typeof error === 'object' && 'code' in error && error.code === 'already_initialized') {
          setSetup(false)
          setPassword('')
          setConfirmation('')
        }
        setFailure(errorMessage(error))
      }
    } finally {
      setBusy(false)
    }
  }

  const form = (
    <form className="server-selection" onSubmit={(event) => void submit(event)}>
      <RadioGroup
        aria-label={title}
        layout="horizontal"
        value={target}
        onChange={(_, { value }) => {
          setTarget(value === 'remote' ? 'remote' : 'local')
          setFailure('')
          setPassword('')
          setConfirmation('')
          setRemotePassword('')
        }}
      >
        <Radio value="local" label={t('serverLocal')} disabled={busy} />
        <Radio value="remote" label={t('serverRemote')} disabled={busy} />
      </RadioGroup>
      {target === 'local' && setup && (
        <>
          <Field label={t('initialAdminUsername')} required>
            <Input
              value={username}
              autoComplete="username"
              maxLength={128}
              onChange={(_, { value }) => setUsername(value)}
            />
          </Field>
          <Field label={t('initialAdminPassword')} hint={t('initialPasswordHint')} required>
            <Input
              type="password"
              value={password}
              autoComplete="new-password"
              onChange={(_, { value }) => setPassword(value)}
            />
          </Field>
          <Field label={t('initialAdminConfirmPassword')} required>
            <Input
              type="password"
              value={confirmation}
              autoComplete="new-password"
              onChange={(_, { value }) => setConfirmation(value)}
            />
          </Field>
        </>
      )}
      {target === 'remote' && (
        <>
          <Field label={t('remoteConnectionEndpoint')} required>
            <Input
              type="url"
              value={endpoint}
              spellCheck={false}
              disabled={busy}
              onChange={(_, { value }) => setEndpoint(value)}
            />
          </Field>
          <Field label={t('remoteAccountUsername')} required={!rememberedEndpoint}>
            <Input
              value={remoteUsername}
              autoComplete="username"
              disabled={busy}
              onChange={(_, { value }) => setRemoteUsername(value)}
            />
          </Field>
          <Field
            label={t('initialAdminPassword')}
            required={!rememberedEndpoint}
            hint={rememberedEndpoint ? t('remoteSavedSession') : undefined}
          >
            <Input
              type="password"
              value={remotePassword}
              autoComplete="current-password"
              disabled={busy}
              onChange={(_, { value }) => setRemotePassword(value)}
            />
          </Field>
        </>
      )}
      {failure && (
        <MessageBar intent="error" role="alert">
          <MessageBarBody>{failure}</MessageBarBody>
        </MessageBar>
      )}
      <div className="startup-actions">
        {cancel ? (
          <Button type="button" disabled={busy} onClick={cancel}>
            {t('cancel')}
          </Button>
        ) : (
          <Button type="button" onClick={() => void getCurrentWindow().close()}>
            {t('startupQuit')}
          </Button>
        )}
        <Button appearance="primary" type="submit" disabled={busy} icon={busy ? <Spinner size="tiny" /> : undefined}>
          {t(
            busy ? 'startupConnecting' : target === 'local' && setup ? 'createInitialAdmin' : 'remoteConnectionConnect',
          )}
        </Button>
      </div>
    </form>
  )
  return cancel ? (
    <Dialog
      open
      onOpenChange={(_, { open }) => {
        if (!open && !busy) cancel()
      }}
    >
      <DialogSurface className="server-dialog">
        <DialogBody>
          <DialogTitle>{title}</DialogTitle>
          {form}
        </DialogBody>
      </DialogSurface>
    </Dialog>
  ) : (
    <>
      <h2>{title}</h2>
      {form}
    </>
  )
}
