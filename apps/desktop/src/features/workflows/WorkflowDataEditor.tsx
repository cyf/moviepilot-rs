import { createElement } from 'react'
import type { WorkflowNode } from '@/shared/api/generated'
import { component, derived, desktopStrings } from '@/shared/controller'
import { WorkflowData } from './WorkflowData'

const WorkflowDataEditor = component<{ node: WorkflowNode }>((_scope, props) => {
  const { t, locale } = desktopStrings()
  const targets = derived(
    () =>
      (
        ({
          notify: ['message'],
          notify_workflow_result: ['channel_ids'],
          note: ['text'],
          wait: ['seconds'],
          invoke_plugin: ['params'],
          fetch_media: ['request'],
          filter_media: ['medias', 'filter'],
          add_subscriptions: ['medias', 'policy'],
          search_resources: ['request', 'medias'],
          filter_resources: ['resources', 'filter'],
          download_resources: ['resources', 'policy'],
          organize_downloads: ['task_ids'],
          fetch_downloads: ['task_ids', 'wait_seconds'],
          await_downloads: ['task_ids', 'wait_seconds'],
          fetch_rss: ['feed_id', 'max_items'],
          organize_intake: ['entries'],
          transfer_storage: ['review', 'reviews'],
          scan_storage: ['request'],
          scan_storage_changes: ['request'],
          recognize_storage: ['files'],
          preview_storage_organization: ['files', 'target'],
          organize_storage: ['files', 'target'],
          scrape_webdav: ['files'],
          scrape_library_files: ['batch_id', 'item_ids'],
        }) as Partial<Record<WorkflowNode['action']['kind'], string[]>>
      )[props.node.action.kind] ?? [],
  )
  function hint(target: string) {
    if (props.node.action.kind === 'scan_storage' || props.node.action.kind === 'scan_storage_changes')
      return 'workflowStorageScanInput'
    if (props.node.action.kind === 'recognize_storage') return 'workflowStorageRecognitionInput'
    if (['preview_storage_organization', 'organize_storage'].includes(props.node.action.kind)) {
      return target === 'files' ? 'workflowStorageRecognitionInput' : 'workflowStorageScanInput'
    }
    if (props.node.action.kind === 'scrape_webdav') return 'workflowWebdavScrapeInput'
    if (props.node.action.kind === 'search_resources' && target === 'request') return 'workflowResourceRequestInput'
    if (props.node.action.kind === 'filter_resources' && target === 'filter') return 'workflowResourceFilterInput'
    if (props.node.action.kind === 'download_resources' && target === 'policy') return 'workflowDownloadPolicyInput'
    return `workflowInput_${target}`
  }
  function setExpression(target: string, value: string) {
    props.node.inputs ??= {}
    if (value.trim()) props.node.inputs[target] = value
    else delete props.node.inputs[target]
  }
  const renderContent = () => {
    const language = locale.value
    const node = props.node
    return createElement(WorkflowData, {
      id: node.id,
      when: node.when ?? '',
      bindings: targets.value.map((target) => ({ target, value: node.inputs?.[target] ?? '', hint: t(hint(target)) })),
      changeCondition: (value) => {
        node.when = value
      },
      changeBinding: setExpression,
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default WorkflowDataEditor
