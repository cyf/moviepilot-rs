import { Label, Select } from '@fluentui/react-components'
import { ColorRegular, DarkThemeRegular, LocalLanguageRegular } from '@fluentui/react-icons'
import { useId } from 'react'
import type { Appearance, Locale, Theme } from '@/shared/appearance'
import type { TranslationKey } from '@/shared/i18n'
import { useTranslation } from '@/shared/i18n/useTranslation'
import { HuePicker } from './HuePicker'
import './appearance.css'

const themeLabels: Record<Theme, TranslationKey> = { system: 'systemTheme', light: 'light', dark: 'dark' }

export function AppearanceFields({
  appearance,
  focusHue,
  setTheme,
  setLanguage,
  setHue,
}: {
  appearance: Appearance
  focusHue: boolean
  setTheme: (theme: Theme) => void
  setLanguage: (language: Locale) => void
  setHue: (hue: number) => void
}) {
  const { t } = useTranslation()
  const themeId = useId()
  const languageId = useId()
  const hueId = useId()
  return (
    <div className="appearance-controls">
      <div className="setting-row">
        <DarkThemeRegular aria-hidden />
        <Label htmlFor={themeId}>{t('theme')}</Label>
        <Select
          id={themeId}
          value={appearance.theme}
          onChange={(_, { value }) => {
            if (Object.hasOwn(themeLabels, value)) setTheme(value as Theme)
          }}
        >
          {Object.entries(themeLabels).map(([value, label]) => (
            <option key={value} value={value}>
              {t(label)}
            </option>
          ))}
        </Select>
      </div>
      <div className="setting-row">
        <LocalLanguageRegular aria-hidden />
        <Label htmlFor={languageId}>{t('language')}</Label>
        <Select
          id={languageId}
          value={appearance.language}
          onChange={(_, { value }) => {
            if (value === 'en' || value === 'zh-Hans') setLanguage(value)
          }}
        >
          <option value="en" lang="en">
            English
          </option>
          <option value="zh-Hans" lang="zh-Hans">
            简体中文
          </option>
        </Select>
      </div>
      <div className="setting-row theme-color-field">
        <ColorRegular aria-hidden />
        <Label htmlFor={hueId}>{t('themeColor')}</Label>
        <HuePicker
          controlId={hueId}
          value={appearance.hue}
          onChange={setHue}
          label={t('themeColor')}
          resetLabel={t('resetThemeColor')}
          autoFocus={focusHue}
        />
      </div>
    </div>
  )
}
