import { createElement } from 'react'
import type { Workflow } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'
import { type TriggerKind, WorkflowTriggerFields } from './WorkflowTriggerFields'

const WorkflowTriggerEditor = component<
  { draft: Workflow } & { onSetKind?: (...args: [kind: TriggerKind]) => unknown }
>((_scope, props) => {
  const { t, locale } = desktopStrings()
  const renderContent = () => {
    const language = locale.value
    return createElement(WorkflowTriggerFields, {
      name: props.draft.name,
      maxWorkers: props.draft.max_workers,
      enabled: props.draft.enabled,
      trigger: { ...props.draft.trigger },
      change: (patch) => {
        Object.assign(props.draft, patch)
      },
      setKind: (kind) => props.onSetKind?.(kind),
      setTrigger: (trigger) => {
        props.draft.trigger = trigger
      },
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default WorkflowTriggerEditor
