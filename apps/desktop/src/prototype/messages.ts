import { useTranslation } from 'react-i18next'
import { en, zhHans } from '@/shared/i18n'
import previewEn from '@/shared/i18n/locales/en/preview.json' with { type: 'json' }
import previewZhHans from '@/shared/i18n/locales/zh-Hans/preview.json' with { type: 'json' }
import { localized } from '@/shared/i18n/translator'

export const messages = { en: { ...en, ...previewEn }, 'zh-Hans': { ...zhHans, ...previewZhHans } }

export type Label = keyof typeof messages.en

export function useLabels() {
  const { i18n, t } = useTranslation()
  return {
    locale: i18n.language,
    t: (id: Label, values?: Record<string, string | number>) => localized(t, id, values),
  }
}
