import { createElement } from 'react'
import type { WorkflowAction, WorkflowNode } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'
import { WorkflowNodeFields } from './WorkflowNodeFields'

const WorkflowNodeEditor = component<
  { node: WorkflowNode; kinds: WorkflowAction['kind'][] } & {
    onSetKind?: (...args: [kind: WorkflowAction['kind']]) => unknown
  }
>((_scope, props) => {
  const { t, locale } = desktopStrings()
  const renderContent = () => {
    const language = locale.value
    const node = props.node
    return createElement(WorkflowNodeFields, {
      key: node.action.kind,
      node: { ...node, timing: node.timing && { ...node.timing } },
      kinds: props.kinds,
      change: (patch) => {
        Object.assign(node, patch)
      },
      setKind: (value) => props.onSetKind?.(value),
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default WorkflowNodeEditor
