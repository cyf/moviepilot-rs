import { createElement } from 'react'
import { connections, loadConnections } from '@/features/downloads/connections'
import { desktop } from '@/shared/api/client'
import type { Subscription } from '@/shared/api/generated'
import { component, controlled, desktopStrings, state as observableState } from '@/shared/controller'
import { SubscriptionEditor } from './SubscriptionEditor'

const SubscriptionEditorPanel = component<
  {
    inherited?: string | null
    routedDefault: boolean
    systemHours?: number
    saving: boolean
    ready: boolean
    failure: string
  } & { modelValue: Subscription | null; onModelValueChange?: (value: Subscription | null) => void } & {
    onReady?: (...args: [boolean]) => unknown
  } & { onSubmit?: (...args: []) => unknown } & { onClose?: (...args: []) => unknown }
>((scope, props) => {
  const draft = controlled<Subscription | null>(
    () => props.modelValue,
    (value) => props.onModelValueChange?.(value),
    props.modelValue,
  )

  const { t } = desktopStrings()
  const registryFailure = observableState<unknown>(null)
  let request = 0

  async function load() {
    const version = ++request
    registryFailure.value = null
    if (!desktop || !draft.value) return
    try {
      await loadConnections()
    } catch (error) {
      if (version === request) registryFailure.value = error
    }
  }
  scope.watch(
    () => !!draft.value,
    () => void load(),
  )

  function update(change: (current: Subscription) => Subscription) {
    if (draft.value) draft.value = change(draft.value)
  }

  function setReady(value: boolean) {
    props.onReady?.(value)
  }

  const renderContent = () =>
    createElement(SubscriptionEditor, {
      ...props,
      draft: draft.value,
      instances: connections.value.instances,
      registryFailure: registryFailure.value,
      retry: load,
      update,
      setReady,
      submit: () => props.onSubmit?.(),
      close: () => props.onClose?.(),
      t,
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default SubscriptionEditorPanel
