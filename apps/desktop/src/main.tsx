import '@fontsource/roboto/400.css'
import '@fontsource/roboto/500.css'
import '@fontsource/roboto/700.css'
import '@fontsource-variable/jetbrains-mono'
import '@/styles/base.css'
import '@/styles/themes.css'
import '@/styles/fuwari.css'
import '@/styles/window-chrome.css'
import { createRoot } from 'react-dom/client'
import { applyAppearance, readAppearance } from '@/shared/appearance'
import { setLanguage } from '@/shared/i18n'

const appearance = readAppearance()
applyAppearance(appearance)
setLanguage(appearance.language)

const root = document.getElementById('app')
export const desktopRoot = root ? createRoot(root) : undefined

if (desktopRoot) {
  void import('@/app/Desktop').then(({ Desktop }) => desktopRoot.render(<Desktop initialAppearance={appearance} />))
}
