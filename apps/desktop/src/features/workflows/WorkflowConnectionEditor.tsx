import { createElement } from 'react'
import type { Workflow } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'
import { WorkflowConnections } from './WorkflowConnections'

const WorkflowConnectionEditor = component<
  { draft: Workflow; labels: string[] } & { onAdd?: (...args: []) => unknown }
>((_scope, props) => {
  const { t, locale } = desktopStrings()
  const renderContent = () => {
    const language = locale.value
    const draft = props.draft
    return createElement(WorkflowConnections, {
      edges: draft.edges.map((edge) => ({ ...edge })),
      nodes: draft.nodes.map((node, index) => ({ id: node.id, label: props.labels[index] ?? node.id })),
      add: () => props.onAdd?.(),
      remove: (index) => {
        draft.edges.splice(index, 1)
      },
      change: (index, patch) => {
        Object.assign(draft.edges[index], patch)
      },
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default WorkflowConnectionEditor
