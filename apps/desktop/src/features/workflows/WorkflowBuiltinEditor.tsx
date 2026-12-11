import { createElement } from 'react'
import type { PluginManifest, StorageRoot, WorkflowNode } from '@/shared/api/generated'
import { component, controlled, desktopStrings } from '@/shared/controller'
import { WorkflowBuiltinFields } from './WorkflowBuiltinFields'

const WorkflowBuiltinEditor = component<
  {
    node: WorkflowNode
    plugins: PluginManifest[]
    roots: StorageRoot[]
    rootsError: string
    sources: WorkflowNode[]
  } & { params: string; onParamsChange?: (value: string) => void } & { onRetry?: (...args: []) => unknown }
>((_scope, props) => {
  const params = controlled<string>(
    () => props.params,
    (value) => props.onParamsChange?.(value),
    props.params,
  )

  const { t, locale } = desktopStrings()
  const renderContent = () => {
    const language = locale.value
    const node = props.node
    const action = node.action
    return createElement(WorkflowBuiltinFields, {
      action,
      params: params.value ?? '',
      plugins: props.plugins,
      roots: props.roots,
      rootsError: props.rootsError,
      sources: props.sources.map(({ id, name }) => ({ id, name })),
      source: node.inputs.files ?? '',
      targetBound: !!node.inputs.target,
      setAction: (value) => {
        node.action = value
      },
      setParams: (value) => {
        params.value = value
      },
      setSource: (value) => {
        if (value) node.inputs.files = value
        else delete node.inputs.files
      },
      retry: () => props.onRetry?.(),
      t: (key, values = {}) => t(key, values, { locale: language }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default WorkflowBuiltinEditor
