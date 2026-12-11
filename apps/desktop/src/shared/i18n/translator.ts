import { createInstance, type TFunction } from 'i18next'
import { initReactI18next } from 'react-i18next'
import { type Locale, supportedLocales } from '@/shared/appearance'

type Catalog = Record<string, string>
export type MessageKey<T> = {
  [K in keyof T]: K extends `${infer Base}_${'zero' | 'one' | 'other'}` ? (Base extends keyof T ? never : K) : K
}[keyof T]
export type TranslationValues = Readonly<Record<string, unknown>> | number

export function createTranslator(catalogs: Record<Locale, Catalog>, lng: Locale = 'en') {
  const translator = createInstance()
  void translator.use(initReactI18next).init({
    lng,
    fallbackLng: 'en',
    supportedLngs: [...supportedLocales],
    resources: {
      en: { translation: catalogs.en },
      'zh-Hans': { translation: catalogs['zh-Hans'] },
    },
    initAsync: false,
    keySeparator: false,
    nsSeparator: false,
    react: { useSuspense: false },
    missingInterpolationHandler: (_message, match) => match[0],
    interpolation: {
      escapeValue: false,
      prefix: '{',
      suffix: '}',
    },
  })
  return translator
}

export function localized(t: TFunction, key: string, values: TranslationValues = {}) {
  const params = typeof values === 'number' ? { count: values, n: values } : values
  const count = typeof params.count === 'number' ? params.count : undefined
  return t(key, { count, replace: params, nest: false })
}
