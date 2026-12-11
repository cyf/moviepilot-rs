import { useCallback } from 'react'
import { useTranslation as useI18next } from 'react-i18next'
import { i18n, type TranslationKey } from './index'
import { localized, type TranslationValues } from './translator'

export function useTranslation() {
  const { t: translate } = useI18next(undefined, { i18n })
  const language = i18n.language === 'zh-Hans' ? 'zh-Hans' : 'en'
  const t = useCallback(
    (key: TranslationKey, values?: TranslationValues) => localized(translate, key, values),
    [translate],
  )
  return { language, t }
}
