import { Button, Popover, PopoverSurface, PopoverTrigger, SearchBox, Tooltip } from '@fluentui/react-components'
import {
  AlertRegular,
  AppsRegular,
  ColorRegular,
  DarkThemeRegular,
  DesktopRegular,
  NavigationRegular,
  WeatherSunnyRegular,
} from '@fluentui/react-icons'
import { useEffect, useRef, useState } from 'react'
import { pageIcons } from '@/app/icons'
import { allPages, isSettingsPage, type Page, sectionFor, sections } from '@/app/navigation'
import { HuePicker } from '@/features/settings/HuePicker'
import { type Appearance, normalizeHue } from '@/shared/appearance'
import moviePilotIcon from '../../assets/icon.svg'
import { sampleDownloads } from './fixtures'
import { useLabels } from './messages'
import { Discovery, Downloads } from './pages'
import { modes, Settings, type SettingsDraft, type SettingsGroup } from './Settings'

const narrowScreen = '(max-width: 820px)'
const themeIcons = { light: WeatherSunnyRegular, dark: DarkThemeRegular, system: DesktopRegular }
const previewPages: readonly Page[] = allPages.filter((page) => !isSettingsPage(page) || page === 'settingsAppearance')

type Props = {
  appearance: Appearance
  setAppearance: (appearance: Appearance) => void
  initialDraft: SettingsDraft
  save: (draft: SettingsDraft) => void
}

export function App({ appearance, setAppearance, initialDraft, save }: Props) {
  const { t, locale } = useLabels()
  const pageLabel = (page: Page) => t(page === 'settingsAppearance' ? 'settings' : page)
  const [page, setPage] = useState<Page>('overview')
  const [drawer, setDrawer] = useState(false)
  const [popover, setPopover] = useState<'apps' | 'hue' | null>(null)
  const [query, setQuery] = useState('')
  const [group, setGroup] = useState<SettingsGroup>('appearance')
  const [draft, setDraft] = useState(initialDraft)
  const [saved, setSaved] = useState(false)
  const [rows, setRows] = useState(sampleDownloads)
  const [focusHue, setFocusHue] = useState(false)
  const sidebar = useRef<HTMLElement>(null)
  const drawerTrigger = useRef<HTMLButtonElement>(null)
  const content = useRef<HTMLElement>(null)
  const lastNavFocus = useRef<HTMLElement | null>(null)
  const section = sections.find((entry) => entry.id === sectionFor(page)) ?? sections[0]
  const themeLabel = `${t('theme')} · ${t(modes.find((mode) => mode.value === appearance.theme)?.label ?? 'systemMode')}`
  const ThemeIcon = themeIcons[appearance.theme]
  const filteredPages = previewPages.filter((id) =>
    pageLabel(id).toLocaleLowerCase(locale).includes(query.trim().toLocaleLowerCase(locale)),
  )

  function closeDrawer(restoreFocus: boolean) {
    setDrawer(false)
    if (restoreFocus) drawerTrigger.current?.focus()
  }

  useEffect(() => {
    if (drawer) sidebar.current?.querySelector<HTMLElement>('[aria-current="page"]')?.focus()
  }, [drawer])

  useEffect(() => {
    const layout = matchMedia(narrowScreen)
    function rememberFocus(event: FocusEvent) {
      if (event.target instanceof HTMLElement && event.target !== document.body) lastNavFocus.current = event.target
    }
    function resize(event: MediaQueryListEvent) {
      const focused = document.activeElement === document.body ? lastNavFocus.current : document.activeElement
      setDrawer(false)
      if (event.matches && sidebar.current?.contains(focused)) drawerTrigger.current?.focus()
      if (!event.matches && focused === drawerTrigger.current) {
        sidebar.current?.querySelector<HTMLElement>('[aria-current="page"]')?.focus()
      }
    }
    document.addEventListener('focusin', rememberFocus)
    layout.addEventListener('change', resize)
    return () => {
      document.removeEventListener('focusin', rememberFocus)
      layout.removeEventListener('change', resize)
    }
  }, [])

  function go(target: Page, appearanceShortcut = false) {
    setPage(target)
    setDrawer(false)
    setPopover(null)
    setFocusHue(appearanceShortcut)
    if (appearanceShortcut) setGroup('appearance')
    if (page !== target) content.current?.scrollTo({ top: 0 })
    if (!appearanceShortcut)
      requestAnimationFrame(() => content.current?.querySelector('h1')?.focus({ preventScroll: true }))
  }

  function changeAppearance(value: Appearance) {
    setSaved(false)
    setAppearance(value)
  }

  function setHue(hue: number) {
    changeAppearance({ ...appearance, hue: normalizeHue(hue) })
  }

  function cycleTheme() {
    const order = ['light', 'dark', 'system'] as const
    const theme = order[(order.indexOf(appearance.theme) + 1) % order.length]
    changeAppearance({ ...appearance, theme })
  }

  return (
    <div className="shell">
      <header className="topbar">
        <div className="brand-row">
          <Button
            ref={drawerTrigger}
            className="drawer-trigger"
            appearance="subtle"
            icon={<NavigationRegular />}
            aria-label={t('openNav')}
            aria-controls="preview-navigation"
            aria-expanded={drawer}
            onClick={() => {
              setPopover(null)
              if (drawer) closeDrawer(true)
              else setDrawer(true)
            }}
          />
          <Button
            className="product"
            appearance="transparent"
            icon={<img src={moviePilotIcon} alt="" />}
            aria-label={`MoviePilot · ${t('overview')}`}
            onClick={() => go('overview')}
          >
            MoviePilot
          </Button>
        </div>
        <nav className="top-sections" aria-label={t('navigation')}>
          {sections.map(({ id, pages }) => (
            <Button
              key={id}
              className="top-section"
              appearance="subtle"
              aria-current={section.id === id ? 'true' : undefined}
              onClick={() => go(pages[0])}
            >
              {t(id)}
            </Button>
          ))}
        </nav>
        <div className="top-tools">
          <Popover
            open={popover === 'apps'}
            onOpenChange={(_, data) => {
              setPopover(data.open ? 'apps' : null)
              if (data.open) {
                setQuery('')
                setDrawer(false)
              }
            }}
            positioning="below-end"
            trapFocus
          >
            <PopoverTrigger disableButtonEnhancement>
              <Button
                appearance="subtle"
                icon={<AppsRegular />}
                aria-label={t('appLauncher')}
                title={t('appLauncher')}
              />
            </PopoverTrigger>
            <PopoverSurface className="launcher" aria-label={t('appLauncher')}>
              <SearchBox
                aria-label={t('findPage')}
                placeholder={t('findPage')}
                value={query}
                onChange={(_, data) => setQuery(data.value)}
              />
              <div className="launcher-list">
                {filteredPages.map((id) => {
                  const Icon = pageIcons[id]
                  return (
                    <Button key={id} appearance="subtle" icon={<Icon />} onClick={() => go(id)}>
                      {pageLabel(id)}
                    </Button>
                  )
                })}
                {filteredPages.length === 0 && <p role="status">{t('noPages')}</p>}
              </div>
            </PopoverSurface>
          </Popover>
          <Popover
            open={popover === 'hue'}
            onOpenChange={(_, data) => {
              setPopover(data.open ? 'hue' : null)
              if (data.open) setDrawer(false)
            }}
            positioning="below-end"
            trapFocus
          >
            <PopoverTrigger disableButtonEnhancement>
              <Button
                appearance="subtle"
                icon={<ColorRegular />}
                aria-label={t('themeColorLabel')}
                title={t('themeColorLabel')}
              />
            </PopoverTrigger>
            <PopoverSurface className="palette" aria-label={t('themeColorLabel')}>
              <HuePicker
                label={t('themeColorLabel')}
                resetLabel={t('resetHue')}
                value={appearance.hue}
                onChange={setHue}
              />
              <Button appearance="subtle" onClick={() => go('settingsAppearance', true)}>
                {t('appearance')}
              </Button>
            </PopoverSurface>
          </Popover>
          <Tooltip content={themeLabel} relationship="label">
            <Button appearance="subtle" icon={<ThemeIcon />} onClick={cycleTheme} />
          </Tooltip>
          <Tooltip content={t('notifications')} relationship="label">
            <Button appearance="subtle" icon={<AlertRegular />} onClick={() => go('notifications')} />
          </Tooltip>
        </div>
      </header>
      <div className="body">
        <aside
          ref={sidebar}
          className="sidebar"
          data-open={drawer}
          id="preview-navigation"
          onKeyDown={(event) => {
            if (drawer && event.key === 'Escape') closeDrawer(true)
          }}
          onBlur={(event) => {
            if (
              drawer &&
              !event.currentTarget.contains(event.relatedTarget) &&
              event.relatedTarget !== drawerTrigger.current
            )
              closeDrawer(false)
          }}
        >
          <nav aria-label={t(section.id)}>
            {section.pages
              .filter((id) => previewPages.includes(id))
              .map((id) => {
                const Icon = pageIcons[id]
                return (
                  <Button
                    key={id}
                    className="side-link"
                    appearance="subtle"
                    aria-current={page === id ? 'page' : undefined}
                    icon={<Icon />}
                    onClick={() => go(id)}
                  >
                    {pageLabel(id)}
                  </Button>
                )
              })}
          </nav>
          <span className="scope">{t('previewLabel')}</span>
        </aside>
        {drawer && <div className="scrim" aria-hidden="true" onPointerDown={() => closeDrawer(true)} />}
        <main ref={content} className="content">
          <div className="page" key={page}>
            {(page === 'overview' || page === 'discover') && (
              <Discovery
                overview={page === 'overview'}
                downloads={rows.filter((row) => row.state !== 'complete').length}
                onBrowse={() => go('discover')}
              />
            )}
            {page === 'downloads' && <Downloads rows={rows} setRows={setRows} />}
            {page === 'settingsAppearance' && (
              <Settings
                appearance={appearance}
                setAppearance={changeAppearance}
                draft={draft}
                setDraft={(value) => {
                  setDraft(value)
                  setSaved(false)
                }}
                group={group}
                setGroup={(value) => {
                  setFocusHue(false)
                  setGroup(value)
                }}
                focusHue={focusHue}
                saved={saved}
                save={() => {
                  save(draft)
                  setSaved(true)
                }}
              />
            )}
            {page !== 'overview' && page !== 'discover' && page !== 'downloads' && page !== 'settingsAppearance' && (
              <>
                <div className="page-heading">
                  <h1 tabIndex={-1}>{pageLabel(page)}</h1>
                </div>
                <p className="surface empty" role="status">
                  {t('sampleScope')}
                </p>
              </>
            )}
          </div>
        </main>
      </div>
    </div>
  )
}
