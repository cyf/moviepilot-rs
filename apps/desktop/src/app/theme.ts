import { type BrandVariants, createDarkTheme, createLightTheme } from '@fluentui/react-components'
import { useSyncExternalStore } from 'react'
import type { Theme } from '@/shared/appearance'

const ramp = {
  10: [0.13, 0.025],
  20: [0.18, 0.045],
  30: [0.23, 0.065],
  40: [0.28, 0.08],
  50: [0.33, 0.1],
  60: [0.38, 0.12],
  70: [0.43, 0.145],
  80: [0.48, 0.155],
  90: [0.55, 0.16],
  100: [0.62, 0.15],
  110: [0.69, 0.13],
  120: [0.75, 0.105],
  130: [0.81, 0.075],
  140: [0.87, 0.055],
  150: [0.92, 0.035],
  160: [0.97, 0.015],
} satisfies Record<keyof BrandVariants, readonly [number, number]>

const darkPreference = '(prefers-color-scheme: dark)'

function watchSystemTheme(notify: () => void) {
  const query = matchMedia(darkPreference)
  query.addEventListener('change', notify)
  return () => query.removeEventListener('change', notify)
}

function systemDark() {
  return matchMedia(darkPreference).matches
}

export function useDarkMode(theme: Theme) {
  const prefersDark = useSyncExternalStore(watchSystemTheme, systemDark)
  return theme === 'dark' || (theme === 'system' && prefersDark)
}

export function moviePilotTheme(hue: number, dark: boolean) {
  const brand = Object.fromEntries(
    Object.entries(ramp).map(([step, [lightness, chroma]]) => [step, `oklch(${lightness} ${chroma} ${hue})`]),
  ) as BrandVariants
  const theme = dark ? createDarkTheme(brand) : createLightTheme(brand)
  return {
    ...theme,
    fontFamilyBase: 'Roboto, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif',
    colorNeutralBackground1: dark ? `oklch(0.284 0.004 ${hue})` : theme.colorNeutralBackground1,
    colorNeutralBackground2: dark ? `oklch(0.247 0.004 ${hue})` : `oklch(0.982 0.004 ${hue})`,
  }
}
