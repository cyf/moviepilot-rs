import { Button, FluentProvider } from '@fluentui/react-components'
import {
  AlertRegular,
  AppsRegular,
  ColorRegular,
  DarkThemeRegular,
  DesktopRegular,
  DismissRegular,
  NavigationRegular,
  WeatherSunnyRegular,
} from '@fluentui/react-icons'
import { Fragment, type ReactNode, useMemo } from 'react'
import type { Appearance } from '@/shared/appearance'
import type { TranslationKey } from '@/shared/i18n'
import appIcon from '../../assets/icon.svg'
import { pageIcons } from './icons'
import { manageGroups, type Page, type Section, sectionFor, sections } from './navigation'
import { moviePilotTheme, useDarkMode } from './theme'
import './shell.css'

type Labels = Record<Page | Section, string>

const groupLabels = new Map<Page, TranslationKey>(manageGroups.map(({ label, pages }) => [pages[0], label]))

export function ShellTheme({ appearance, children }: { appearance: Appearance; children: ReactNode }) {
  const dark = useDarkMode(appearance.theme)
  const theme = useMemo(() => moviePilotTheme(appearance.hue, dark), [appearance.hue, dark])
  return (
    <FluentProvider className="shell-theme" theme={theme} applyStylesToPortals>
      {children}
    </FluentProvider>
  )
}

type ToolbarProps = {
  page: Page
  labels: Labels
  theme: Appearance['theme']
  themeLabel: string
  sectionsLabel: string
  openLabel: string
  appsLabel: string
  hueLabel: string
  drawer: boolean
  appsOpen: boolean
  hueOpen: boolean
  navigate: (page: Page) => void
  toggleNavigation: () => void
  toggleApps: () => void
  togglePalette: () => void
  toggleTheme: () => void
}

export function Toolbar({
  page,
  labels,
  theme,
  themeLabel,
  sectionsLabel,
  openLabel,
  appsLabel,
  hueLabel,
  drawer,
  appsOpen,
  hueOpen,
  navigate,
  toggleNavigation,
  toggleApps,
  togglePalette,
  toggleTheme,
}: ToolbarProps) {
  const activeSection = sectionFor(page)
  const ThemeIcon = theme === 'light' ? WeatherSunnyRegular : theme === 'dark' ? DarkThemeRegular : DesktopRegular
  return (
    <>
      <Button
        type="button"
        appearance="subtle"
        className="mobile-menu-button icon-button"
        data-control="drawer"
        icon={drawer ? <DismissRegular /> : <NavigationRegular />}
        aria-label={openLabel}
        aria-controls="page-navigation"
        aria-expanded={drawer}
        onClick={toggleNavigation}
      />
      <Button
        as="a"
        href="/"
        appearance="transparent"
        className="brand"
        icon={<img src={appIcon} alt="" />}
        aria-label={`MoviePilot · ${labels.overview}`}
        onClick={(event) => {
          event.preventDefault()
          navigate('overview')
        }}
      >
        <span>MoviePilot</span>
      </Button>
      <nav className="section-nav" aria-label={sectionsLabel}>
        {sections.map(({ id, pages }) => (
          <Button
            key={id}
            type="button"
            appearance="subtle"
            data-section={id}
            className={`section-tab${activeSection === id ? ' active' : ''}`}
            aria-current={activeSection === id ? 'page' : undefined}
            aria-label={labels[id]}
            onClick={() => navigate(pages[0])}
          >
            <span>{labels[id]}</span>
          </Button>
        ))}
      </nav>
      <div className="topbar-right">
        <div className="topbar-tools">
          <Button
            type="button"
            appearance="subtle"
            data-control="apps"
            icon={<AppsRegular />}
            aria-label={appsLabel}
            title={appsLabel}
            aria-controls="app-center"
            aria-expanded={appsOpen}
            onClick={toggleApps}
          />
          <Button
            type="button"
            appearance="subtle"
            data-control="hue"
            icon={<ColorRegular />}
            aria-label={hueLabel}
            title={hueLabel}
            aria-controls="theme-palette"
            aria-expanded={hueOpen}
            onClick={togglePalette}
          />
          <Button
            type="button"
            appearance="subtle"
            icon={<ThemeIcon />}
            aria-label={themeLabel}
            title={themeLabel}
            onClick={toggleTheme}
          />
          <Button
            type="button"
            appearance="subtle"
            icon={<AlertRegular />}
            aria-label={labels.notifications}
            title={labels.notifications}
            onClick={() => navigate('notifications')}
          />
        </div>
      </div>
    </>
  )
}

export function Sidebar({
  page,
  labels,
  subscriptions,
  groupLabel,
  navigate,
}: {
  page: Page
  labels: Labels
  subscriptions: number
  groupLabel: (key: TranslationKey) => string
  navigate: (page: Page) => void
}) {
  const activeSection = sectionFor(page)
  return (
    <nav aria-label={labels[activeSection]}>
      {sections.map(({ id, pages }) => (
        <div className="nav-group" key={id} hidden={id !== activeSection}>
          {pages.map((item) => {
            const Icon = pageIcons[item]
            const group = groupLabels.get(item)
            return (
              <Fragment key={item}>
                {group && (
                  <div className="sidebar-group-label">
                    <span>{groupLabel(group)}</span>
                  </div>
                )}
                <Button
                  title={labels[item]}
                  type="button"
                  appearance="subtle"
                  className={`nav-item${page === item ? ' active' : ''}`}
                  data-page={item}
                  data-section={id}
                  aria-label={labels[item]}
                  aria-current={page === item ? 'page' : undefined}
                  icon={<Icon />}
                  onClick={() => navigate(item)}
                >
                  <span>{labels[item]}</span>
                  {item === 'subscriptions' && subscriptions > 0 && <span className="nav-count">{subscriptions}</span>}
                </Button>
              </Fragment>
            )
          })}
        </div>
      ))}
    </nav>
  )
}

export function navigationLabels(translate: (key: TranslationKey) => string): Labels {
  return Object.fromEntries(
    sections.flatMap(({ id, pages }) => [id, ...pages].map((key) => [key, translate(key)])),
  ) as Labels
}
