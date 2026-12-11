import { createElement } from 'react'
import { api, desktop } from '@/shared/api/client'
import type { Webhook, WebhookConfig, WebhookReceiptPage, Workflow } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { Webhooks } from './Webhooks'

const WorkflowWebhooksPanel = component<{ workflows: Workflow[]; revision: number }>((scope, props) => {
  const { t, locale } = desktopStrings()
  const opened = observableState(false)
  const hooks = observableState<Webhook[]>([])
  const selected = observableState('')
  const draft = observableState<WebhookConfig | null>(null)
  const token = observableState('')
  const showToken = observableState(false)
  const receipts = observableState<WebhookReceiptPage>({ items: [], page: 1, pages: 0, total: 0 })
  const busy = observableState(false)
  const error = observableState('')
  const status = observableState('')
  let generation = 0
  let historyGeneration = 0
  let sessionGeneration = 0
  let disposed = false
  const available = derived(() => props.workflows.filter((workflow) => workflow.trigger.kind === 'webhook'))
  const current = derived(() => hooks.value.find((hook) => hook.config.id === draft.value?.id))
  const endpoint = derived(() => current.value?.endpoint)

  function failure(value: unknown) {
    const code = typeof value === 'object' && value && 'code' in value ? String(value.code) : ''
    return code === 'webhook_changed'
      ? 'webhookChanged'
      : code === 'webhook_validation' || code === 'webhook_workflow'
        ? 'webhookValidation'
        : code === 'webhook_credential' || code === 'credential_store'
          ? 'webhookCredential'
          : 'webhookFailure'
  }
  async function task(fn: () => Promise<void>) {
    if (busy.value) return
    const own = sessionGeneration
    busy.value = true
    error.value = ''
    status.value = ''
    try {
      await fn()
    } catch (value) {
      if (own === sessionGeneration && !disposed && opened.value) error.value = failure(value)
    } finally {
      busy.value = false
    }
  }
  async function loadReceipts(page = 1) {
    const id = draft.value?.id
    if (!id || !current.value) {
      receipts.value = { items: [], page: 1, pages: 0, total: 0 }
      return
    }
    const own = ++historyGeneration
    const result = await api({ type: 'webhook_receipts', args: { id, page } })
    if (own === historyGeneration && !disposed && opened.value && draft.value?.id === id) receipts.value = result
  }
  function choose() {
    historyGeneration++
    token.value = ''
    showToken.value = false
    receipts.value = { items: [], page: 1, pages: 0, total: 0 }
    error.value = ''
    status.value = ''
    const workflow = available.value.find((workflow) => workflow.id === selected.value)
    if (workflow?.trigger.kind !== 'webhook') {
      draft.value = null
      return
    }
    const webhookId = workflow.trigger.webhook_id
    const found = hooks.value.find((hook) => hook.config.id === webhookId)
    draft.value = found
      ? { ...found.config }
      : { id: webhookId, workflow_id: workflow.id, name: workflow.name, revision: '', enabled: true }
  }
  async function load() {
    if (!desktop || !opened.value) return
    const own = ++generation
    const result = await api({ type: 'webhooks' })
    if (own !== generation || disposed || !opened.value) return
    hooks.value = result
    if (!selected.value || !available.value.some((workflow) => workflow.id === selected.value)) {
      selected.value = available.value[0]?.id ?? ''
      choose()
    }
    await loadReceipts(receipts.value.page)
  }
  function generated() {
    token.value = crypto.randomUUID().replaceAll('-', '') + crypto.randomUUID().replaceAll('-', '')
    showToken.value = true
  }
  function update(hook: Webhook) {
    hooks.value = [...hooks.value.filter((value) => value.config.id !== hook.config.id), hook]
    draft.value = { ...hook.config }
  }
  async function save() {
    await task(async () => {
      if (!draft.value) return
      const own = sessionGeneration
      const result = await api({
        type: 'save_webhook',
        args: { config: { ...draft.value }, token: token.value || null },
      })
      if (own !== sessionGeneration || disposed || !opened.value) return
      update(result)
      token.value = ''
      showToken.value = false
      status.value = 'webhookSaved'
    })
  }
  async function rotate() {
    if (!draft.value || !window.confirm(t('webhookRotateConfirm'))) return
    await task(async () => {
      if (!draft.value) return
      const own = sessionGeneration
      const result = await api({
        type: 'rotate_webhook_token',
        args: { id: draft.value.id, revision: draft.value.revision },
      })
      if (own !== sessionGeneration || disposed || !opened.value) return
      update(result.webhook)
      token.value = result.token
      showToken.value = true
      status.value = 'webhookRotated'
    })
  }
  async function remove() {
    if (!draft.value || !window.confirm(t('webhookDeleteConfirm'))) return
    await task(async () => {
      if (!draft.value) return
      const own = sessionGeneration
      const id = draft.value.id
      await api({ type: 'delete_webhook', args: { id, revision: draft.value.revision } })
      if (own !== sessionGeneration || disposed || !opened.value) return
      hooks.value = hooks.value.filter((hook) => hook.config.id !== id)
      choose()
      status.value = 'webhookRemoved'
    })
  }
  function toggle(open: boolean) {
    opened.value = open
    if (open) void task(load)
    else {
      sessionGeneration++
      generation++
      historyGeneration++
      token.value = ''
      showToken.value = false
    }
  }
  scope.watch(
    () => props.revision,
    () => {
      if (opened.value && !busy.value) void task(load)
    },
  )
  scope.watch(selected, () => {
    choose()
    if (desktop) void task(() => loadReceipts())
  })
  scope.dispose(() => {
    disposed = true
    sessionGeneration++
    generation++
    historyGeneration++
    token.value = ''
  })
  const renderContent = () => {
    const language = locale.value
    const config = draft.value
    return createElement(Webhooks, {
      workflows: available.value,
      selected: selected.value,
      draft: config && { ...config },
      endpoint: endpoint.value,
      token: token.value,
      tokenSaved: current.value?.token_saved,
      showToken: showToken.value,
      receipts: receipts.value,
      date: (value) => new Date(value).toLocaleString(language),
      busy: busy.value,
      error: error.value ? t(error.value) : '',
      status: status.value ? t(status.value) : '',
      actions: {
        toggle,
        select: (id) => {
          selected.value = id
        },
        rename: (value) => {
          if (config) config.name = value
        },
        setToken: (value) => {
          token.value = value
        },
        generate: generated,
        toggleToken: () => {
          showToken.value = !showToken.value
        },
        enable: (value) => {
          if (config) config.enabled = value
        },
        save,
        reload: () =>
          void task(async () => {
            await load()
            choose()
            await loadReceipts()
          }),
        rotate: current.value ? rotate : undefined,
        remove: current.value ? remove : undefined,
        page: (value) => void task(() => loadReceipts(value)),
      },
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default WorkflowWebhooksPanel
