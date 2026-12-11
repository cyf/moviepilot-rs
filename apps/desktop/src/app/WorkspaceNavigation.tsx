import { Button } from '@fluentui/react-components'
import { SettingsRegular } from '@fluentui/react-icons'
import type { ComponentProps, Ref } from 'react'
import { AppCenter } from '@/features/appcenter/AppCenter'
import { HuePicker } from '@/features/settings/HuePicker'
import type { Appearance } from '@/shared/appearance'
import { useTranslation } from '@/shared/i18n/useTranslation'
import { type Page, sectionFor } from './navigation'
import { navigationLabels, Sidebar, Toolbar } from './Shell'
import { WindowControls } from './WindowControls'

export function WorkspaceToolbar({
  page,
  appearance,
  drawer,
  appsOpen,
  hueOpen,
  native,
  toolbar,
  appsPanel,
  palettePanel,
  navigate,
  toggleNavigation,
  toggleApps,
  togglePalette,
  toggleTheme,
  setHue,
  openAppearance,
}: {
  page: Page
  appearance: Appearance
  drawer: boolean
  appsOpen: boolean
  hueOpen: boolean
  native?: ComponentProps<typeof WindowControls> & { drag: (event: MouseEvent) => void }
  toolbar: Ref<HTMLElement>
  appsPanel: Ref<HTMLDivElement>
  palettePanel: Ref<HTMLElement>
  navigate: (page: Page) => void
  toggleNavigation: () => void
  toggleApps: () => void
  togglePalette: () => void
  toggleTheme: () => void
  setHue: (value: number) => void
  openAppearance: () => void
}) {
  const { t } = useTranslation()
  return (
    /* biome-ignore lint/a11y/noStaticElementInteractions: Native window dragging requires the primary pointer press. */
    <header
      ref={toolbar}
      className={native ? 'topbar fluent-topbar native-titlebar' : 'topbar fluent-topbar'}
      onMouseDown={native ? (event) => native.drag(event.nativeEvent) : undefined}
    >
      <Toolbar
        page={page}
        labels={navigationLabels(t)}
        theme={appearance.theme}
        themeLabel={`${t('theme')}: ${t(appearance.theme === 'system' ? 'systemTheme' : appearance.theme)}`}
        sectionsLabel={t('sections')}
        openLabel={t('openNavigation')}
        appsLabel={t('appCenter')}
        hueLabel={t('themeColor')}
        drawer={drawer}
        appsOpen={appsOpen}
        hueOpen={hueOpen}
        navigate={navigate}
        toggleNavigation={toggleNavigation}
        toggleApps={toggleApps}
        togglePalette={togglePalette}
        toggleTheme={toggleTheme}
      />
      {appsOpen && (
        <div id="app-center" ref={appsPanel} className="float-panel app-center-panel">
          <AppCenter navigate={navigate} t={t} />
        </div>
      )}
      {hueOpen && (
        <section
          id="theme-palette"
          ref={palettePanel}
          className="float-panel palette-panel"
          aria-label={t('themeColor')}
        >
          <HuePicker
            value={appearance.hue}
            onChange={setHue}
            label={t('themeColor')}
            resetLabel={t('resetThemeColor')}
            autoFocus
          />
          <Button className="palette-settings" icon={<SettingsRegular />} onClick={openAppearance}>
            {t('openAppearanceSettings')}
          </Button>
        </section>
      )}
      {native && <WindowControls {...native} />}
    </header>
  )
}

export function WorkspaceSidebar({
  page,
  open,
  subscriptions,
  sidebar,
  navigate,
  close,
}: {
  page: Page
  open: boolean
  subscriptions: number
  sidebar: Ref<HTMLElement>
  navigate: (page: Page) => void
  close: () => void
}) {
  const { t } = useTranslation()
  return (
    <>
      <aside
        id="page-navigation"
        ref={sidebar}
        className={open ? 'sidebar fluent-sidebar open' : 'sidebar fluent-sidebar'}
      >
        <Sidebar page={page} labels={navigationLabels(t)} subscriptions={subscriptions} navigate={navigate} />
        {sectionFor(page) !== 'manage' && (
          <div className="sidebar-bottom">
            <Button
              className="profile"
              appearance="subtle"
              icon={<SettingsRegular />}
              onClick={() => navigate('settingsAppearance')}
            >
              {t('settingsAppearance')}
            </Button>
          </div>
        )}
      </aside>
      {open && <button className="sidebar-scrim" type="button" tabIndex={-1} aria-hidden onClick={close} />}
    </>
  )
}
