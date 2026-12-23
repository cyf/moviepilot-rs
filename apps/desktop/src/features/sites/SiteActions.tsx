import { Button, Spinner } from '@fluentui/react-components'
import { DeleteRegular, PauseRegular, PlayRegular, SettingsRegular } from '@fluentui/react-icons'
import { createElement, Fragment } from 'react'
import type { Site } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'

const SiteActions = component<
  { site: Site; busy: string; loginAvailable: boolean; signingIn: boolean } & { onLogin?: (...args: []) => unknown } & {
    onSaveLogin?: (...args: []) => unknown
  } & { onStatistics?: (...args: []) => unknown } & { onTest?: (...args: []) => unknown } & {
    onEdit?: (...args: []) => unknown
  } & { onToggle?: (...args: []) => unknown } & { onRemove?: (...args: []) => unknown }
>((_scope, props) => {
  const { t } = desktopStrings()

  const renderContent = () => {
    const { config } = props.site
    const disabled = !!props.busy
    return createElement(
      Fragment,
      null,
      props.loginAvailable &&
        createElement(Button, { size: 'small', disabled, onClick: () => props.onLogin?.() }, t('siteOpenLogin')),
      props.loginAvailable &&
        props.signingIn &&
        createElement(Button, { size: 'small', disabled, onClick: () => props.onSaveLogin?.() }, t('siteSaveLogin')),
      createElement(Button, { size: 'small', disabled, onClick: () => props.onStatistics?.() }, t('siteStats')),
      createElement(
        Button,
        {
          size: 'small',
          disabled,
          icon: props.busy === config.id ? createElement(Spinner, { size: 'extra-tiny' }) : undefined,
          onClick: () => props.onTest?.(),
        },
        t('test'),
      ),
      createElement(Button, {
        size: 'small',
        appearance: 'subtle',
        disabled,
        'aria-label': t('siteEdit', { name: config.name }),
        title: t('siteEdit', { name: config.name }),
        icon: createElement(SettingsRegular),
        onClick: () => props.onEdit?.(),
      }),
      createElement(Button, {
        size: 'small',
        appearance: 'subtle',
        disabled,
        'aria-label': t(config.enabled ? 'pause' : 'resume'),
        title: t(config.enabled ? 'pause' : 'resume'),
        icon: createElement(config.enabled ? PauseRegular : PlayRegular),
        onClick: () => props.onToggle?.(),
      }),
      createElement(Button, {
        size: 'small',
        appearance: 'subtle',
        disabled,
        'aria-label': t('siteRemove', { name: config.name }),
        title: t('siteRemove', { name: config.name }),
        icon: createElement(DeleteRegular),
        onClick: () => props.onRemove?.(),
      }),
    )
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default SiteActions
