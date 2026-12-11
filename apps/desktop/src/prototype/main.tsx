import '@fontsource/roboto/400.css'
import '@fontsource/roboto/500.css'
import '@fontsource/roboto/700.css'
import './styles.css'
import { FluentProvider } from '@fluentui/react-components'
import { useEffect, useMemo, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { I18nextProvider } from 'react-i18next'
import { moviePilotTheme, useDarkMode } from '@/app/theme'
import { type Appearance, normalizeAppearance } from '@/shared/appearance'
import { createTranslator } from '@/shared/i18n/translator'
import { App } from './App'
import { messages } from './messages'
import type { SettingsDraft } from './Settings'

const storageKey = 'moviepilot.fluent-preview.settings'
const sampleSettings: SettingsDraft = {
  prowlarr: 'http://localhost:9696',
  library: '/media',
  autoOrganize: true,
  memoryCache: true,
}

function readPreviewSettings(): { appearance: Appearance; draft: SettingsDraft } {
  try {
    const saved: { appearance?: Appearance; draft?: SettingsDraft } = JSON.parse(
      localStorage.getItem(storageKey) ?? '{}',
    )
    return { appearance: normalizeAppearance(saved.appearance ?? {}), draft: { ...sampleSettings, ...saved.draft } }
  } catch {
    return { appearance: normalizeAppearance({}), draft: sampleSettings }
  }
}

function Preview() {
  const [initialSettings] = useState(readPreviewSettings)
  const [i18n] = useState(() => createTranslator(messages, initialSettings.appearance.language))
  const [appearance, setAppearance] = useState(initialSettings.appearance)
  const dark = useDarkMode(appearance.theme)
  const theme = useMemo(() => moviePilotTheme(appearance.hue, dark), [appearance.hue, dark])

  useEffect(() => {
    if (i18n.language !== appearance.language) void i18n.changeLanguage(appearance.language)
    document.documentElement.lang = appearance.language
    document.documentElement.dataset.scheme = dark ? 'dark' : 'light'
    document.documentElement.style.colorScheme = dark ? 'dark' : 'light'
  }, [appearance.language, dark, i18n])

  function save(draft: SettingsDraft) {
    localStorage.setItem(storageKey, JSON.stringify({ appearance, draft }))
  }

  return (
    <I18nextProvider i18n={i18n}>
      <FluentProvider theme={theme} applyStylesToPortals style={{ colorScheme: dark ? 'dark' : 'light' }}>
        <App appearance={appearance} setAppearance={setAppearance} initialDraft={initialSettings.draft} save={save} />
      </FluentProvider>
    </I18nextProvider>
  )
}

const root = document.getElementById('app')
if (root) createRoot(root).render(<Preview />)
