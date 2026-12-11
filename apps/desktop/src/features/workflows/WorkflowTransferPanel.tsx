import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { CommunityWorkflow, Workflow, WorkflowImportPreview, WorkflowImportResult } from '@/shared/api/generated'
import { afterRender, component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { WorkflowSharing } from './WorkflowSharing'

const WorkflowTransferPanel = component<{ workflows: Workflow[] } & { onRefresh?: (...args: []) => unknown }>(
  (scope, props) => {
    const { t, locale } = desktopStrings()
    const payload = observableState('')
    const exported = observableState('')
    const preview = observableState<WorkflowImportPreview | null>(null)
    const result = observableState<WorkflowImportResult | null>(null)
    const busy = observableState(false)
    const error = observableState<unknown>(null)
    const errorText = derived(() => (error.value ? errorMessage(error.value) : ''))
    const communityQuery = observableState('')
    const communityPage = observableState(1)
    const community = observableState<CommunityWorkflow[] | null>(null)
    const publishId = observableState('')
    const publicTitle = observableState('')
    const publicAuthor = observableState('')
    const publicComment = observableState('')
    const published = observableState(false)
    let appliedQuery = ''
    let revision = 0
    let reviewedPayload: string | null = null

    scope.watch(payload, () => {
      revision++
      preview.value = null
      result.value = null
      reviewedPayload = null
      error.value = null
    })
    scope.dispose(() => {
      revision++
    })

    async function run(action: (request: number) => Promise<void>) {
      if (busy.value) return
      const request = ++revision
      busy.value = true
      error.value = null
      try {
        await action(request)
      } catch (reason) {
        if (request === revision) error.value = reason
      } finally {
        busy.value = false
      }
    }

    async function exportWorkflows() {
      await run(async (request) => {
        const value = await api({ type: 'export_workflows' })
        if (request === revision) exported.value = value
      })
    }

    async function loadCommunity(page: number, query = appliedQuery) {
      await run(async (request) => {
        const items = await api({ type: 'community_workflows', args: { query, page } })
        if (request === revision) {
          community.value = items
          communityPage.value = page
          appliedQuery = query
        }
      })
    }

    async function reviewCommunity(item: CommunityWorkflow) {
      if (busy.value || !item.payload) return
      payload.value = item.payload
      await afterRender()
      await review()
    }

    async function publish() {
      const workflow = props.workflows.find(({ id }) => id === publishId.value)
      if (!workflow || !desktop || busy.value) return
      published.value = false
      await run(async (request) => {
        await api({
          type: 'publish_community_workflow',
          args: {
            id: workflow.id,
            revision: workflow.revision,
            title: publicTitle.value,
            author: publicAuthor.value,
            comment: publicComment.value,
          },
        })
        if (request === revision) published.value = true
      })
    }

    async function withdraw(item: CommunityWorkflow) {
      if (!desktop || busy.value || !window.confirm(t('workflowWithdrawConfirm', { title: item.title }))) return
      await run(async (request) => {
        await api({ type: 'withdraw_community_workflow', args: { id: item.id } })
        if (request === revision) community.value = community.value?.filter(({ id }) => id !== item.id) ?? null
      })
    }

    function download() {
      const url = URL.createObjectURL(new Blob([exported.value], { type: 'application/json' }))
      const link = document.createElement('a')
      link.href = url
      link.download = 'moviepilot-workflows.json'
      link.click()
      setTimeout(() => URL.revokeObjectURL(url), 1000)
    }

    async function readFile(input: HTMLInputElement) {
      const file = input.files?.[0]
      if (!file) return
      await run(async (request) => {
        if (file.size > 4 * 1024 * 1024) throw { code: 'workflow_share' }
        const value = await file.text()
        if (request === revision) payload.value = value
      })
      input.value = ''
    }

    async function review() {
      const value = payload.value
      preview.value = null
      result.value = null
      reviewedPayload = null
      await run(async (request) => {
        const response = await api({ type: 'preview_workflow_import', args: { payload: value } })
        if (request === revision) {
          preview.value = response
          reviewedPayload = value
        }
      })
    }

    async function confirm() {
      if (reviewedPayload !== payload.value || !preview.value?.new_count) return
      const value = reviewedPayload
      await run(async (request) => {
        const response = await api({ type: 'import_workflows', args: { payload: value } })
        if (request === revision) {
          result.value = response
          preview.value = null
          reviewedPayload = null
          props.onRefresh?.()
        }
      })
    }
    const renderContent = () => {
      const language = locale.value
      return createElement(WorkflowSharing, {
        workflows: props.workflows,
        available: desktop,
        busy: busy.value,
        error: errorText.value,
        payload: payload.value,
        exported: exported.value,
        preview: preview.value,
        result: result.value,
        catalog: { query: communityQuery.value, page: communityPage.value, entries: community.value },
        publication: {
          id: publishId.value,
          title: publicTitle.value,
          author: publicAuthor.value,
          comment: publicComment.value,
          done: published.value,
        },
        actions: {
          export: exportWorkflows,
          download,
          read: readFile,
          setPayload: (value) => {
            payload.value = value
          },
          review,
          confirm,
          setQuery: (value) => {
            communityQuery.value = value
          },
          search: () => void loadCommunity(1, communityQuery.value.trim()),
          page: loadCommunity,
          reviewCommunity,
          withdraw,
          publish,
          editPublication: ({ id, title, author, comment }) => {
            if (id !== undefined) {
              publishId.value = id
              publicTitle.value = props.workflows.find((workflow) => workflow.id === id)?.name ?? ''
              published.value = false
            }
            if (title !== undefined) publicTitle.value = title
            if (author !== undefined) publicAuthor.value = author
            if (comment !== undefined) publicComment.value = comment
          },
        },
        t: (key, params = {}) => t(key, params, { locale: language }),
      })
    }
    return () => {
      return <div>{renderContent()}</div>
    }
  },
)
export default WorkflowTransferPanel
