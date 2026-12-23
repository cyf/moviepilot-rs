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
import { DesktopRegular, EyeOffRegular, EyeRegular, ServerRegular } from '@fluentui/react-icons'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { type ComponentProps, type FormEvent, useEffect, useId, useState } from 'react'
import { desktop, errorMessage, setServerGeneration } from '@/shared/api/client'
import type { Settings } from '@/shared/api/generated'
import {
  type Appearance,
  applyAppearance,
  normalizeAppearance,
  readAppearance,
  rememberAppearance,
} from '@/shared/appearance'
import { component } from '@/shared/controller'
import { setLanguage, translate } from '@/shared/i18n'
import appIcon from '../../assets/icon.svg'
import { moviePilotTheme, useDarkMode } from './theme'
import { WindowControls } from './WindowControls'
import { WorkspaceHost } from './WorkspaceHost'
import { useWindowChrome } from './window-chrome'
import './desktop.css'

export type ServerTarget = 'local' | 'remote'
export interface ServerSession {
  generation: number
  target: ServerTarget
  endpoint: string | null
  settings: Settings
}
interface ServerSelection {
  local_available: boolean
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
  const [switching, setSwitching] = useState<ServerSelection>()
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

  async function switchServer() {
    try {
      setSwitching(await invoke<ServerSelection>('server_selection', { switching: true }))
    } catch {
      // The last selection can still be used if the native check is temporarily unavailable.
      setSwitching(selection)
    }
  }

  function connected(session: ServerSession) {
    if (!selection) return
    if (selection.session) {
      // Discard the previous document, including drafts, modal state, cached data,
      // pending handlers and module-level stores.
      window.location.reload()
      return
    }
    applySession(session)
    setSelection({ ...selection, target: session.target, endpoint: session.endpoint ?? selection.endpoint, session })
  }

  if (!desktop) return <WorkspaceHost />
  if (selection?.session) {
    return (
      <>
        <WorkspaceHost
          settings={selection.session.settings}
          server={selection.session}
          switchServer={() => void switchServer()}
        />
        {switching && (
          <FluentProvider theme={theme}>
            <ServerChooser selection={switching} t={t} connected={connected} cancel={() => setSwitching(undefined)} />
          </FluentProvider>
        )}
      </>
    )
  }
  return (
    <FluentProvider theme={theme} className="startup-window">
      {!loading && <StartupTitlebar />}
      <main className="startup">
        <section className={selection ? 'startup-card' : 'startup-card startup-status'} aria-labelledby="startup-title">
          {selection ? (
            <ServerChooser selection={selection} t={t} connected={connected} />
          ) : (
            <>
              <StartupBrand />
              {loading ? (
                <Spinner size="medium" label={t('loading')} labelPosition="after" />
              ) : (
                <>
                  <MessageBar intent="error" role="alert">
                    <MessageBarBody>{failure}</MessageBarBody>
                  </MessageBar>
                  <div className="startup-actions">
                    <Button size="large" onClick={() => void getCurrentWindow().close()}>
                      {t('startupQuit')}
                    </Button>
                    <Button size="large" appearance="primary" onClick={() => void load()}>
                      {t('startupRetry')}
                    </Button>
                  </div>
                </>
              )}
            </>
          )}
        </section>
      </main>
    </FluentProvider>
  )
}

const StartupTitlebar = component((scope) => {
  const chrome = useWindowChrome(scope)
  const bindTitlebar = (element: HTMLElement | null) => {
    if (!element) return
    element.addEventListener('mousedown', chrome.drag)
    return () => element.removeEventListener('mousedown', chrome.drag)
  }
  return () =>
    chrome.available && (
      <header className="startup-titlebar native-titlebar" ref={bindTitlebar}>
        <WindowControls
          resize={chrome.resize}
          maximized={chrome.maximized.value}
          busy={chrome.busy.value}
          failed={chrome.failed.value}
          minimize={chrome.minimize}
          maximize={chrome.toggleMaximize}
          close={chrome.close}
          closeToTray={false}
          dismiss={() => {
            chrome.failed.value = false
          }}
        />
      </header>
    )
})

function StartupBrand() {
  return (
    <div className="startup-brand">
      <img src={appIcon} alt="" width={48} height={48} />
      <h1 id="startup-title">MoviePilot Desktop</h1>
    </div>
  )
}

function PasswordInput({ t, ...props }: ComponentProps<typeof Input> & { t: typeof translate }) {
  const [visible, setVisible] = useState(false)
  const label = t(visible ? 'startupHidePassword' : 'startupShowPassword')
  return (
    <Input
      {...props}
      type={visible ? 'text' : 'password'}
      contentAfter={
        <Button
          type="button"
          appearance="subtle"
          size="small"
          aria-label={label}
          title={label}
          disabled={props.disabled}
          icon={visible ? <EyeOffRegular /> : <EyeRegular />}
          onClick={() => setVisible(!visible)}
        />
      }
    />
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
  const [target, setTarget] = useState<ServerTarget>(
    selection.local_available ? (selection.session?.target ?? selection.target) : 'remote',
  )
  const [endpoint, setEndpoint] = useState(selection.endpoint ?? '')
  const [remoteUsername, setRemoteUsername] = useState('')
  const [remotePassword, setRemotePassword] = useState('')
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState('')
  const [setup, setSetup] = useState(false)
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [confirmation, setConfirmation] = useState('')
  const localDescriptionId = useId()
  const remoteDescriptionId = useId()
  const failureId = useId()
  const rememberedEndpoint = !!selection.endpoint && endpoint.trim() === selection.endpoint
  const title = t(cancel ? 'switchServer' : 'chooseServer')
  const localSetup = target === 'local' && setup
  const passwordMismatch = localSetup && failure === t('initialPasswordMismatch')
  const detailTitle = t(
    target === 'remote' ? 'startupRemoteSignIn' : localSetup ? 'createInitialAdmin' : 'startupLocalConnect',
  )
  const DetailHeading = cancel ? 'h3' : 'h2'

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
    <form className="server-selection" aria-busy={busy} onSubmit={(event) => void submit(event)}>
      {selection.local_available && (
        <div className="server-options">
          {!cancel && (
            <>
              <StartupBrand />
              <h2 className="server-options-title">{title}</h2>
            </>
          )}
          <RadioGroup
            className="server-options-list"
            aria-label={title}
            value={target}
            disabled={busy}
            onChange={(_, { value }) => {
              setTarget(value === 'remote' ? 'remote' : 'local')
              setFailure('')
              setPassword('')
              setConfirmation('')
              setRemotePassword('')
            }}
          >
            <Radio
              className="server-option"
              value="local"
              aria-label={t('serverLocal')}
              aria-describedby={localDescriptionId}
              label={{
                children: (
                  <>
                    <DesktopRegular className="server-option-icon" aria-hidden />
                    <span className="server-option-copy">
                      <strong>{t('serverLocal')}</strong>
                      <span id={localDescriptionId}>{t('startupLocalDescription')}</span>
                    </span>
                  </>
                ),
              }}
            />
            <Radio
              className="server-option"
              value="remote"
              aria-label={t('serverRemote')}
              aria-describedby={remoteDescriptionId}
              label={{
                children: (
                  <>
                    <ServerRegular className="server-option-icon" aria-hidden />
                    <span className="server-option-copy">
                      <strong>{t('serverRemote')}</strong>
                      <span id={remoteDescriptionId}>{t('startupRemoteDescription')}</span>
                    </span>
                  </>
                ),
              }}
            />
          </RadioGroup>
        </div>
      )}
      <div className="server-details">
        {!selection.local_available && !cancel && <StartupBrand />}
        <header className="server-details-heading">
          <DetailHeading>{detailTitle}</DetailHeading>
          {target === 'local' && <p>{t(localSetup ? 'startupInitialAdminDescription' : 'startupLocalAccess')}</p>}
        </header>
        {localSetup && (
          <div className="server-fields">
            <Field label={t('initialAdminUsername')} required>
              <Input
                size="large"
                value={username}
                autoComplete="username"
                maxLength={128}
                disabled={busy}
                onChange={(_, { value }) => setUsername(value)}
              />
            </Field>
            <Field label={t('initialAdminPassword')} hint={t('initialPasswordHint')} required>
              <PasswordInput
                t={t}
                size="large"
                value={password}
                autoComplete="new-password"
                disabled={busy}
                onChange={(_, { value }) => {
                  setPassword(value)
                  if (passwordMismatch) setFailure('')
                }}
              />
            </Field>
            <Field
              label={t('initialAdminConfirmPassword')}
              required
              validationState={passwordMismatch ? 'error' : 'none'}
            >
              <PasswordInput
                t={t}
                size="large"
                value={confirmation}
                autoComplete="new-password"
                disabled={busy}
                aria-describedby={passwordMismatch ? failureId : undefined}
                onChange={(_, { value }) => {
                  setConfirmation(value)
                  if (passwordMismatch) setFailure('')
                }}
              />
            </Field>
          </div>
        )}
        {target === 'remote' && (
          <div className="server-fields">
            <Field label={t('remoteConnectionEndpoint')} required>
              <Input
                size="large"
                type="url"
                value={endpoint}
                placeholder="https://moviepilot.example.com"
                spellCheck={false}
                disabled={busy}
                onChange={(_, { value }) => setEndpoint(value)}
              />
            </Field>
            <Field label={t('remoteAccountUsername')} required={!rememberedEndpoint}>
              <Input
                size="large"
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
              <PasswordInput
                t={t}
                size="large"
                value={remotePassword}
                autoComplete="current-password"
                disabled={busy}
                onChange={(_, { value }) => setRemotePassword(value)}
              />
            </Field>
          </div>
        )}
        {failure && (
          <MessageBar id={failureId} intent="error" role="alert">
            <MessageBarBody>{failure}</MessageBarBody>
          </MessageBar>
        )}
        <div className="startup-actions">
          {cancel ? (
            <Button type="button" size="large" disabled={busy} onClick={cancel}>
              {t('cancel')}
            </Button>
          ) : (
            <Button type="button" size="large" onClick={() => void getCurrentWindow().close()}>
              {t('startupQuit')}
            </Button>
          )}
          <Button
            appearance="primary"
            size="large"
            type="submit"
            disabled={busy}
            icon={busy ? <Spinner size="tiny" /> : undefined}
          >
            {t(busy ? 'startupConnecting' : localSetup ? 'createInitialAdmin' : 'remoteConnectionConnect')}
          </Button>
        </div>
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
    form
  )
}
