import {
  Button,
  FluentProvider,
  MessageBar,
  MessageBarBody,
  MessageBarTitle,
  Spinner,
} from '@fluentui/react-components'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { Settings } from '@/shared/api/generated'
import { type Appearance, applyAppearance, normalizeAppearance, rememberAppearance } from '@/shared/appearance'
import { setLanguage, translate } from '@/shared/i18n'
import { moviePilotTheme, useDarkMode } from './theme'
import { WorkspaceHost } from './WorkspaceHost'
import './desktop.css'

export function Desktop({ initialAppearance }: { initialAppearance: Appearance }) {
  const [settings, setSettings] = useState<Settings>()
  const [failure, setFailure] = useState('')
  const [starting, setStarting] = useState(desktop)
  const retry = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const request = useRef(0)
  const pending = useRef(false)
  const dark = useDarkMode(initialAppearance.theme)
  const theme = useMemo(() => moviePilotTheme(initialAppearance.hue, dark), [initialAppearance.hue, dark])

  const start = useCallback(async function start() {
    if (pending.current) return
    const id = ++request.current
    pending.current = true
    clearTimeout(retry.current)
    setStarting(true)
    try {
      const saved = await api({ type: 'get_settings' })
      if (id !== request.current) return
      const appearance = normalizeAppearance(saved)
      rememberAppearance(appearance)
      applyAppearance(appearance)
      setLanguage(appearance.language)
      setSettings(saved)
    } catch (error) {
      if (id !== request.current) return
      setFailure(errorMessage(error))
      if (typeof error === 'object' && error && 'retryable' in error && error.retryable === true) {
        retry.current = setTimeout(() => void start(), 1500)
      }
    } finally {
      if (id === request.current) {
        pending.current = false
        setStarting(false)
      }
    }
  }, [])

  useEffect(() => {
    if (desktop) void start()
    return () => {
      request.current++
      pending.current = false
      clearTimeout(retry.current)
    }
  }, [start])

  if (!desktop || settings) return <WorkspaceHost settings={settings} />

  const t = (key: 'startupFailed' | 'startupRetry' | 'startupQuit' | 'startupConnecting') =>
    translate(key, {}, initialAppearance.language)
  return (
    <FluentProvider theme={theme}>
      <main className="startup">
        <section className="startup-card" aria-labelledby="startup-title">
          <h1 id="startup-title">MoviePilot Desktop</h1>
          {failure ? (
            <>
              <MessageBar intent="error" role="alert">
                <MessageBarBody>
                  <MessageBarTitle>{t('startupFailed')}</MessageBarTitle>
                  {failure}
                </MessageBarBody>
              </MessageBar>
              <div className="startup-actions">
                <Button appearance="primary" disabled={starting} onClick={() => void start()}>
                  {t('startupRetry')}
                </Button>
                <Button onClick={() => void getCurrentWindow().close()}>{t('startupQuit')}</Button>
              </div>
            </>
          ) : (
            <div role="status">
              <Spinner size="small" label={t('startupConnecting')} labelPosition="after" />
            </div>
          )}
        </section>
      </main>
    </FluentProvider>
  )
}
