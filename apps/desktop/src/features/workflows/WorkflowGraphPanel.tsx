import { createElement } from 'react'
import type { Workflow } from '@/shared/api/generated'
import { component, desktopStrings } from '@/shared/controller'
import { WorkflowGraph } from './WorkflowGraph'

const WorkflowGraphPanel = component<{ workflow: Workflow }>((_scope, props) => {
  const { t, locale } = desktopStrings()
  const renderContent = () => {
    const language = locale.value
    const workflow = props.workflow
    return createElement(WorkflowGraph, {
      workflow: {
        ...workflow,
        nodes: workflow.nodes.map((node) => ({ ...node, action: { ...node.action } })),
        edges: workflow.edges.map((edge) => ({ ...edge })),
      },
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default WorkflowGraphPanel
