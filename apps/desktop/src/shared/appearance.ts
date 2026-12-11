export const supportedLocales = ['en', 'zh-Hans'] as const
export const supportedThemes = ['system', 'light', 'dark'] as const
export type Locale = (typeof supportedLocales)[number]
export type Theme = (typeof supportedThemes)[number]
export type Appearance = { language: Locale; theme: Theme; hue: number }

// Matches fuwari's default `themeColor.hue` so a fresh profile opens on the same
// blue the reference theme ships with.
export const defaultHue = 250
export const minHue = 0
export const maxHue = 360

const cacheKey = 'moviepilot.appearance.v1'

export function normalizeHue(value: unknown): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) return defaultHue
  return Math.min(maxHue, Math.max(minHue, Math.round(value)))
}

export function normalizeAppearance(value: { language?: unknown; theme?: unknown; hue?: unknown }): Appearance {
  return {
    language: value.language === 'zh-Hans' || value.language === 'zh' ? 'zh-Hans' : 'en',
    theme: value.theme === 'light' || value.theme === 'dark' ? value.theme : 'system',
    hue: normalizeHue(value.hue),
  }
}

// Only saved, nonsecret appearance preferences are cached. Fjall remains authoritative.
export function readAppearance(): Appearance {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(cacheKey) ?? 'null')
    if (value && typeof value === 'object') return normalizeAppearance(value)
  } catch {
    /* Storage can be unavailable; startup must still work. */
  }
  return normalizeAppearance({})
}

export function rememberAppearance(value: Appearance): void {
  try {
    localStorage.setItem(cacheKey, JSON.stringify(normalizeAppearance(value)))
  } catch {
    /* Preferences are still persisted by the Rust engine. */
  }
}

export function applyAppearance(value: Appearance): void {
  document.documentElement.dataset.theme = value.theme
  document.documentElement.lang = value.language
  applyHue(value.hue)
}

// The hue lives on `:root` so every `oklch(… var(--hue))` token recalculates.
export function applyHue(hue: number): void {
  document.documentElement.style.setProperty('--hue', String(normalizeHue(hue)))
}

let transitionTimer: number | undefined

// Repeated slider input extends the same transition; an older timeout must not
// interrupt the latest preview. Startup applies appearance without animation.
export function animateThemeChange<T>(apply: () => T): T {
  const root = document.documentElement
  window.clearTimeout(transitionTimer)
  if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
    root.classList.remove('theme-transition')
    return apply()
  }
  root.classList.add('theme-transition')
  try {
    return apply()
  } finally {
    transitionTimer = window.setTimeout(() => root.classList.remove('theme-transition'), 220)
  }
}
