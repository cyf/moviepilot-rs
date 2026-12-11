import { createElement } from 'react'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { OrganizationForm } from './OrganizationControls'

const OrganizationFormPanel = component<
  { count: number; locked: boolean; ready: boolean } & {
    destination: string
    onDestinationChange?: (value: string) => void
  } & { template: string; onTemplateChange?: (value: string) => void } & {
    companions: boolean
    onCompanionsChange?: (value: boolean) => void
  } & { onPreview?: (...args: []) => unknown }
>((_scope, props) => {
  const destination = controlled<string>(
    () => props.destination,
    (value) => props.onDestinationChange?.(value),
    props.destination,
  )
  const template = controlled<string>(
    () => props.template,
    (value) => props.onTemplateChange?.(value),
    props.template,
  )
  const companions = controlled<boolean>(
    () => props.companions,
    (value) => props.onCompanionsChange?.(value),
    props.companions,
  )

  const { t, locale } = desktopStrings()

  const renderContent = () => {
    const language = locale.value
    return createElement(OrganizationForm, {
      ...props,
      destination: destination.value,
      template: template.value,
      companions: companions.value,
      setDestination: (value) => {
        destination.value = value
      },
      setTemplate: (value) => {
        template.value = value
      },
      setCompanions: (value) => {
        companions.value = value
      },
      preview: () => props.onPreview?.(),
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default OrganizationFormPanel
