import { createElement } from 'react'
import type { WorkflowResolution, WorkflowRun } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'
import { WorkflowGraph } from './WorkflowGraph'
import type { Translate } from './WorkflowList'
import { WorkflowRunDetails } from './WorkflowRunDetails'

const WorkflowRunView = component<
  {
    run: WorkflowRun
    trigger: string
    error: string
    busy: Set<string>
    decisions: Record<string, WorkflowResolution | ''>
    reviewed: boolean
    reviewable: boolean
  } & { onClose?: (...args: []) => unknown } & { onAbandon?: (...args: []) => unknown } & {
    onResume?: (...args: []) => unknown
  } & { onStop?: (...args: []) => unknown } & {
    onResolve?: (...args: [id: string, resolution: WorkflowResolution]) => unknown
  }
>((_scope, props) => {
  const { t, locale } = desktopStrings()
  const renderContent = () => {
    const language = locale.value
    const translate: Translate = (key, params = {}) => t(key, params, { locale: language })
    const busy = new Set(props.busy)
    return createElement(WorkflowRunDetails, {
      run: props.run,
      graph: createElement(WorkflowGraph, { workflow: props.run.definition, states: props.run.nodes, t: translate }),
      trigger: props.trigger,
      error: props.error,
      decisions: { ...props.decisions },
      reviewed: props.reviewed,
      reviewable: props.reviewable,
      working: (key) => busy.has(key),
      close: () => props.onClose?.(),
      abandon: () => props.onAbandon?.(),
      resume: () => props.onResume?.(),
      stop: () => props.onStop?.(),
      change: (id, resolution) => props.onResolve?.(id, resolution),
      date: (value) => (value ? new Date(value).toLocaleString(language) : translate('emptyValue')),
      t: translate,
    })
  }
  return () => {
    return <div className={'workflow-run-root'}>{renderContent()}</div>
  }
})
export default WorkflowRunView
