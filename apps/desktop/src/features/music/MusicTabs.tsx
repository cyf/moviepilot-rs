import { Tab, TabList } from '@fluentui/react-components'
import { createElement } from 'react'
import './music-controls.css'
import { component, controlled, desktopStrings } from '@/shared/controller'

const tabs = {
  catalog: 'musicCatalog',
  library: 'musicLocalLibrary',
  lyrics: 'musicLyrics',
  subscriptions: 'musicSubscriptions',
  'recording-subscriptions': 'recordingSubscriptions',
} as const
const MusicTabs = component<{ modelValue: keyof typeof tabs; onModelValueChange?: (value: keyof typeof tabs) => void }>(
  (scope, props) => {
    const views = Object.keys(tabs) as (keyof typeof tabs)[]
    const view = controlled<keyof typeof tabs>(
      () => props.modelValue,
      (value) => props.onModelValueChange?.(value),
      props.modelValue,
    )
    const { t } = desktopStrings()
    function navigate(event: KeyboardEvent) {
      if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return
      const list = event.target instanceof HTMLElement ? event.target.closest('.music-view-tabs') : null
      if (!list) return
      event.preventDefault()
      event.stopPropagation()
      const current = views.indexOf(view.value)
      const index =
        event.key === 'Home'
          ? 0
          : event.key === 'End'
            ? views.length - 1
            : (current + (event.key === 'ArrowRight' ? 1 : -1) + views.length) % views.length
      const next = views[index]
      view.value = next
      list.querySelector<HTMLButtonElement>(`#music-${next}-tab`)?.focus()
    }
    scope.mount(() => window.addEventListener('keydown', navigate, true))
    scope.dispose(() => window.removeEventListener('keydown', navigate, true))

    const renderContent = () =>
      createElement(TabList, {
        className: 'music-view-tabs',
        'aria-label': t('musicViews'),
        selectedValue: view.value,
        onTabSelect: (_, { value }) => {
          if (typeof value === 'string' && Object.hasOwn(tabs, value)) view.value = value as keyof typeof tabs
        },
        children: views.map((item) =>
          createElement(Tab, {
            key: item,
            id: `music-${item}-tab`,
            value: item,
            tabIndex: item === view.value ? 0 : -1,
            'aria-controls': `music-${item}-panel`,
            children: t(tabs[item]),
          }),
        ),
      })
    return () => {
      return <div className={'shell-component'}>{renderContent()}</div>
    }
  },
)
export default MusicTabs
